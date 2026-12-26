//! Work in processes of their own, several at once. The program starts itself again for
//! each part (`src/main.rs`): a process can have only one window with the system engine,
//! and memory is read of one that has done nothing else.

use super::browser::Result;
use crate::folder::Folder;
use serde::de::DeserializeOwned;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

/// Starts this program for one part of the work on one page.
pub fn start(part: &str, folder: &Folder, more: &[String]) -> Result<Child> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(program);
    command.arg(part).arg(folder.path()).args(more);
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
    begin: impl Fn(&Job) -> Result<Child> + Sync,
) -> Vec<Result<T>> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..at_once {
            scope.spawn(|| {
                loop {
                    let number = next.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = jobs.get(number) else { return };
                    let said = begin(job).and_then(answer);
                    let said = said.or_else(|_| begin(job).and_then(answer));
                    eprintln!("  {} of {}", number + 1, jobs.len());
                    done.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((number, said));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_by_key(|(number, _)| *number);
    done.into_iter().map(|(_, said)| said).collect()
}
