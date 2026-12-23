//! Crash tests: files that crashed or hung the engine, most of them found by
//! fuzzing (engine/fuzz/README.md), and some made to. Each only has to be shown, in
//! time and without a panic, also one that the engine catches.

#[path = "crashes/readers.rs"]
mod readers;

use std::path::Path;
use std::sync::{Mutex, PoisonError, mpsc};
use std::time::Duration;

/// Longer than any of them may take in a debug build on a busy machine.
const LIMIT: Duration = Duration::from_secs(30);

/// The panics in the engine's own code, by the name of the thread.
static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Takes those so far, as keeping the lock would stop the next panic.
fn take_panics() -> Vec<String> {
    std::mem::take(&mut PANICS.lock().unwrap_or_else(PoisonError::into_inner))
}

fn record_panics() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if !readers::in_picture_decoder(panic) {
            let thread = std::thread::current().name().unwrap_or("").to_owned();
            let mut panics = PANICS.lock().unwrap_or_else(PoisonError::into_inner);
            panics.push(format!("{thread}: {panic}"));
        }
        before(panic);
    }));
}

#[test]
fn nothing_that_once_broke_the_engine_does_it_again() {
    record_panics();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/crashes");
    for (reader, show) in readers::READERS {
        let files = std::fs::read_dir(folder.join(reader)).unwrap();
        let mut files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
        files.sort();
        assert!(!files.is_empty(), "no crash tests for {reader}");
        for file in files {
            let bytes = std::fs::read(&file).unwrap();
            let (done, shown) = mpsc::channel();
            // A thread of its own, because a hang could not be stopped. Rust
            // names the thread when its stack overflows, which ends the program.
            let name = file.display().to_string();
            let thread = std::thread::Builder::new().name(name);
            let run = move || {
                show(&bytes);
                let _ = done.send(());
            };
            thread.spawn(run).unwrap();
            match shown.recv_timeout(LIMIT) {
                Ok(()) => assert_eq!(take_panics(), [""; 0], "caught panics"),
                Err(mpsc::RecvTimeoutError::Timeout) => panic!("{} hangs", file.display()),
                Err(mpsc::RecvTimeoutError::Disconnected) => panic!("{} crashes", file.display()),
            }
        }
    }
}
