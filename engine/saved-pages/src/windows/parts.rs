//! Work in processes of their own, several at once. The program starts itself again for
//! each part (`src/main.rs`): a process can have only one window with the system engine,
//! and memory is read of one that has done nothing else.

use super::browser::Result;
use crate::folder::Folder;
use serde::de::DeserializeOwned;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// Starts this program for one part of the work on one page. Those that run at once need
/// different slots.
pub fn start(part: &str, folder: &Folder, slot: &str, more: &[String]) -> Result<Child> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(program);
    command.arg(part).arg(folder.path()).arg(slot).args(more);
    command
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())
}

/// What such a process says when it is done.
pub fn answer<T: DeserializeOwned>(part: Child) -> Result<T> {
    let output = part.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("a part of the work failed; its reason is above".to_owned());
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

/// Starts a part for every job, so many at once, and gives what each says, in their order.
/// One that fails gets a second try.
pub fn each<Job: Sync, T: DeserializeOwned + Send>(
    jobs: &[Job],
    at_once: usize,
    begin: impl Fn(&Job, &str) -> Result<Child> + Sync,
) -> Result<Vec<T>> {
    let next = &AtomicUsize::new(0);
    let begin = &begin;
    let work = move |slot: usize| {
        let mut done = Vec::new();
        loop {
            let number = next.fetch_add(1, Ordering::Relaxed);
            let Some(job) = jobs.get(number) else {
                return Ok::<_, String>(done);
            };
            let slot = format!("slot-{slot}");
            let said = begin(job, &slot).and_then(answer);
            let said = said.or_else(|_| begin(job, &slot).and_then(answer))?;
            done.push((number, said));
            eprintln!("  {} of {}", number + 1, jobs.len());
        }
    };
    let mut done: Vec<(usize, T)> = Vec::new();
    thread::scope(|scope| {
        let threads: Vec<_> = (0..at_once)
            .map(|slot| scope.spawn(move || work(slot)))
            .collect();
        for thread in threads {
            done.extend(thread.join().map_err(|_| "a part of the work stopped")??);
        }
        Ok::<_, String>(())
    })?;
    done.sort_by_key(|(number, _)| *number);
    Ok(done.into_iter().map(|(_, said)| said).collect())
}
