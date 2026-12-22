//! Crash tests: servers' answers that once broke how they are read, or were made to.
//! Fuzzing (engine/fuzz/README.md) starts from them too. Each only has to be read
//! without a panic and in time.

#[path = "crashes/reader.rs"]
mod reader;

use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Longer than any of them may take in a debug build on a busy machine.
const LIMIT: Duration = Duration::from_secs(30);

#[test]
fn no_answer_that_once_broke_the_reader_does_it_again() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/crashes/answer");
    let files = std::fs::read_dir(folder).unwrap();
    let mut files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
    files.sort();
    assert!(!files.is_empty());
    for file in files {
        let bytes = std::fs::read(&file).unwrap();
        let (done, read) = mpsc::channel();
        // A thread of its own, because a hang could not be stopped.
        thread::spawn(move || {
            reader::answer(&bytes);
            let _ = done.send(());
        });
        match read.recv_timeout(LIMIT) {
            Ok(()) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("{} hangs", file.display()),
            Err(mpsc::RecvTimeoutError::Disconnected) => panic!("{} crashes", file.display()),
        }
    }
}
