//! The one thread that works beside a page's own (decision record 0007), so that a page that
//! takes long to make is there sooner.
//!
//! Only one runs at a time in the whole process: whoever finds it busy does the work alone.
//! What comes of the work is therefore never allowed to go by whether it ran, or by which of
//! the two was done first. Whoever needs what it makes waits for it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{Builder, JoinHandle};

static IS_BUSY: AtomicBool = AtomicBool::new(false);

/// The right to use the second core, until it is dropped.
#[derive(Debug)]
pub struct SecondCore(());

impl SecondCore {
    /// `None` if it is busy.
    pub fn take() -> Option<SecondCore> {
        let was_busy = IS_BUSY.swap(true, Ordering::Acquire);
        // Made only when it is this one's: dropping one frees the core.
        (!was_busy).then(|| SecondCore(()))
    }
}

impl Drop for SecondCore {
    fn drop(&mut self) {
        IS_BUSY.store(false, Ordering::Release);
    }
}

/// Something that the second core makes on its own. If it is dropped, the work still goes on
/// to its end, and nothing else starts on the second core before that.
#[derive(Debug)]
pub struct Job<T>(JoinHandle<T>);

impl<T: Send + 'static> Job<T> {
    /// `None`, with nothing done, if the second core is busy or there is no thread.
    pub fn start(work: impl FnOnce() -> T + Send + 'static) -> Option<Job<T>> {
        let core = SecondCore::take()?;
        let work = move || {
            let _core = core;
            work()
        };
        Builder::new().spawn(work).ok().map(Job)
    }

    pub fn is_done(&self) -> bool {
        self.0.is_finished()
    }

    /// Waits for what comes of it.
    pub fn wait(self) -> T {
        let made = self.0.join();
        made.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_has_the_second_core_until_it_is_done() {
        // Other tests use it too.
        let core = loop {
            if let Some(core) = SecondCore::take() {
                break core;
            }
            std::thread::yield_now();
        };
        for _ in 0..3 {
            assert!(SecondCore::take().is_none());
            assert!(Job::start(|| ()).is_none());
        }
        drop(core);
        let job = loop {
            if let Some(job) = Job::start(|| 7) {
                break job;
            }
            std::thread::yield_now();
        };
        assert_eq!(job.wait(), 7);
    }
}
