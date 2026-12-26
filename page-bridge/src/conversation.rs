//! The browser's end of the pipes with one locked-down process.
//!
//! They are read and written on two threads of their own, so that the thread that
//! runs the browser never waits for what the process says. What was received waits in a
//! queue, and `wake` is called so that somebody looks: once, however much arrives before
//! somebody does. A third thread calls `wake` once a [`TICK`], for as long as the process
//! runs, and whenever else it was asked to.
//!
//! A process that sends without end harms only itself: the queue has a limit, past which
//! the process has to wait, and one look handles at most [`MOST_AT_ONCE`] messages. So
//! does one that reads nothing: too much that waits for it ends it (`outgoing.rs`).

use crate::{
    frame::{ReadError, Refused, send},
    outgoing::{Message, Outgoing},
    windows::{Child, LockdownError, Started},
};
use std::{
    fs::File,
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

/// How long a process may go without an answer to "are you still there?" before it
/// counts as hung.
pub const HANG: Duration = Duration::from_secs(5);
/// How often the browser asks "are you still there?".
pub const TICK: Duration = Duration::from_secs(1);

/// How long the browser gets on with other things when it puts off a look.
const A_MOMENT: Duration = Duration::from_millis(10);
/// The most messages of a process that wait to be looked at. It has to wait when there are
/// more, so that it cannot fill the browser's memory while the browser is busy with
/// something else.
pub(crate) const MOST_WAITING: usize = 256;
/// The most messages handled in one look, so that the browser gets on with other things.
const MOST_AT_ONCE: usize = 64;
/// How long a process that closed its pipe is given to end.
const LAST_WORDS_MS: u32 = 1000;

pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

/// Has the browser look, but only once until it does: each `wake` may be an event that
/// waits in the browser.
struct Waker {
    wake: Wake,
    called: AtomicBool,
}

impl Waker {
    fn call(&self) {
        if !self.called.swap(true, Ordering::SeqCst) {
            (self.wake)();
        }
    }
}

pub(crate) enum Incoming<M> {
    Message(M),
    Refused(Refused),
    /// The pipe closed, or broke in the middle of a message. The process has ended, or was
    /// given a second to.
    Ended,
}

/// What was received and not looked at yet.
struct Received<M> {
    queue: Receiver<Incoming<M>>,
    waker: Arc<Waker>,
    /// How many more messages this look may handle.
    left: usize,
}

/// `M` is what the process says and `T` what it is told.
pub(crate) struct Conversation<M, T: Message> {
    outgoing: Arc<Outgoing<T>>,
    child: Arc<Child>,
    /// Dropped to end the thread that reads, which may wait for room in the queue.
    incoming: Option<Received<M>>,
    /// Tells the thread that calls `wake` when else to do so. Dropped to end it.
    clock: Option<Sender<Instant>>,
}

impl<M: Send + 'static, T: Message> Conversation<M, T> {
    /// Starts talking with a process that was just started. `read` reads and checks its
    /// next message, and `written` gives the bytes of the next one to it, if it can be
    /// sent. No more is read while [`MOST_WAITING`] messages wait to be looked at.
    pub(crate) fn start(
        started: Started,
        wake: Wake,
        read: impl FnMut(&mut File) -> Result<M, ReadError> + Send + 'static,
        written: impl FnMut(&T) -> Option<Vec<u8>> + Send + 'static,
    ) -> Result<(Arc<Child>, Conversation<M, T>), LockdownError> {
        let child = Arc::new(started.child);
        let (clock, asked) = mpsc::channel::<Instant>();
        let clock_wake = Arc::clone(&wake);
        let clock_thread = move || {
            let mut tick = Instant::now() + TICK;
            let mut others: Vec<Instant> = Vec::new();
            loop {
                let next = others.iter().fold(tick, |next, &at| next.min(at));
                match asked.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(at) => ask_for(&mut others, at),
                    Err(RecvTimeoutError::Timeout) => {
                        let now = Instant::now();
                        asked.try_iter().for_each(|at| ask_for(&mut others, at));
                        others.retain(|&at| at > now);
                        tick = now + TICK;
                        clock_wake();
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        };
        spawn("clock", "start the process's clock", clock_thread)?;
        let (queue, received) = mpsc::sync_channel(MOST_WAITING);
        let waker = Arc::new(Waker {
            wake,
            called: AtomicBool::new(false),
        });
        let reader_waker = Arc::clone(&waker);
        let (reader_child, from_process) = (Arc::clone(&child), started.from_process);
        spawn("reader", "start reading from the process", move || {
            read_messages(from_process, &reader_child, &queue, &reader_waker, read);
        })?;
        let outgoing = Arc::new(Outgoing::new());
        // From here on, so that the thread below ends if the rest fails.
        let conversation = Conversation {
            outgoing: Arc::clone(&outgoing),
            child: Arc::clone(&child),
            incoming: Some(Received {
                queue: received,
                waker,
                left: 0,
            }),
            clock: Some(clock),
        };
        let to_process = started.to_process;
        spawn("writer", "start writing to the process", move || {
            write_messages(to_process, &outgoing, written);
        })?;
        Ok((child, conversation))
    }

    /// Sends it once the process reads it. If too much waits already, the process is
    /// ended instead, and [`Conversation::reads_too_little`] says why.
    pub(crate) fn send(&self, message: T) {
        if !self.outgoing.add(message) {
            self.child.kill();
        }
    }

    /// Gives a size's picture memory back with `message`, unless one that does so still
    /// waits to be sent.
    pub(crate) fn give_back(&self, message: T) {
        self.outgoing.give_back(message);
    }

    /// Drops what still waits to be sent but is of no use any more.
    pub(crate) fn keep_only(&self, of_use: impl Fn(&T) -> bool) {
        self.outgoing.keep_only(of_use);
    }

    /// Whether it was ended because too much waited for it.
    pub(crate) fn reads_too_little(&self) -> bool {
        self.outgoing.is_too_much()
    }

    /// Starts a look at what was received; [`Conversation::next`] gives it.
    pub(crate) fn look(&mut self) {
        if let Some(incoming) = &mut self.incoming {
            incoming.left = MOST_AT_ONCE;
            // Before anything is taken: whatever arrives from here on calls again.
            incoming.waker.called.store(false, Ordering::SeqCst);
        }
    }

    /// Leaves the rest for the next look, because what was just handled took long.
    pub(crate) fn leave_the_rest(&mut self) {
        if let Some(incoming) = &mut self.incoming {
            incoming.left = 0;
        }
    }

    /// What was received and not looked at yet. After as much as one look handles there is
    /// nothing, and `wake` is called for the rest, whether or not there is one.
    pub(crate) fn next(&mut self) -> Option<Incoming<M>> {
        let incoming = self.incoming.as_mut()?;
        if incoming.left == 0 {
            incoming.waker.call();
            return None;
        }
        incoming.left -= 1;
        incoming.queue.try_recv().ok()
    }

    /// Calls `wake` in a moment, for a look that is put off until then.
    pub(crate) fn wake_later(&self) {
        self.wake_in(A_MOMENT);
    }

    /// Calls `wake` once this long has passed.
    pub(crate) fn wake_in(&self, time: Duration) {
        if let Some(clock) = &self.clock {
            // Without a clock the process is gone.
            let _ = clock.send(Instant::now() + time);
        }
    }

    /// Sends what waits, then closes the browser's end. Nothing more is received.
    pub(crate) fn end(&mut self) {
        self.outgoing.close();
        self.incoming = None;
        self.clock = None;
    }
}

impl<M, T: Message> Drop for Conversation<M, T> {
    fn drop(&mut self) {
        // Ends the thread that writes.
        self.outgoing.close();
    }
}

/// Adds a time to call `wake` at. One that comes less than [`A_MOMENT`] earlier stands for it,
/// so that however often somebody asks, `wake` is called at most once in that time.
fn ask_for(times: &mut Vec<Instant>, at: Instant) {
    let stands_for_it = |&other: &Instant| other <= at && at - other < A_MOMENT;
    if !times.iter().any(stands_for_it) {
        times.push(at);
    }
}

fn spawn(
    name: &str,
    step: &'static str,
    run: impl FnOnce() + Send + 'static,
) -> Result<(), LockdownError> {
    let failed = |error: io::Error| LockdownError {
        step,
        code: error.raw_os_error().unwrap_or(0) as u32,
    };
    let thread = thread::Builder::new().name(format!("process {name}"));
    thread.spawn(run).map(drop).map_err(failed)
}

fn read_messages<M>(
    mut from_process: File,
    child: &Child,
    queue: &SyncSender<Incoming<M>>,
    waker: &Waker,
    mut read: impl FnMut(&mut File) -> Result<M, ReadError>,
) {
    loop {
        let incoming = match read(&mut from_process) {
            Ok(message) => Incoming::Message(message),
            Err(ReadError::Refused(refused)) => {
                // Ended at once, before the browser even looks at it.
                child.kill();
                Incoming::Refused(refused)
            }
            Err(ReadError::Closed | ReadError::Io(_)) => {
                // Its exit code says why, and comes a moment later. Waited for here, so
                // that the thread that runs the browser need not.
                child.exit_code(LAST_WORDS_MS);
                Incoming::Ended
            }
        };
        let last = !matches!(incoming, Incoming::Message(_));
        if queue.send(incoming).is_err() {
            return;
        }
        waker.call();
        if last {
            return;
        }
    }
}

fn write_messages<T: Message>(
    mut to_process: File,
    outgoing: &Outgoing<T>,
    mut written: impl FnMut(&T) -> Option<Vec<u8>>,
) {
    while let Some(message) = outgoing.next() {
        if let Some(bytes) = written(&message)
            && send(&mut to_process, &bytes).is_err()
        {
            // The process is gone; reading notices.
            outgoing.drop_all();
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn however_often_it_is_asked_the_clock_wakes_once_in_a_moment() {
        let now = Instant::now();
        let after = |millis| now + Duration::from_millis(millis);
        let mut times = Vec::new();
        for at in [2000, 10, 11, 15, 19, 2003, 10, 20, 5] {
            ask_for(&mut times, after(at));
        }
        assert_eq!(times, [2000, 10, 20, 5].map(after));
    }
}
