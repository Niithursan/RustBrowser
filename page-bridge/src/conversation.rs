//! The browser's end of the pipes with one locked-down process.
//!
//! They are read and written on two threads of their own, so that the thread that
//! runs the browser never waits for what the process says. What was received waits in a
//! queue, and `wake` is called so that somebody looks: once, however much arrives before
//! somebody does. A third thread calls `wake` once a [`TICK`], for as long as the process
//! runs.
//!
//! A process that sends without end harms only itself: the queue has a limit, past which
//! the process has to wait, and one look handles at most [`MOST_AT_ONCE`] messages.

use crate::{
    frame::{ReadError, Refused, send},
    windows::{Child, LockdownError, Started},
};
use std::{
    fs::File,
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    },
    thread,
    time::Duration,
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

/// A message to the process and, if it gives picture memory back, for which size.
type Outgoing = (Vec<u8>, Option<u32>);

pub(crate) struct Conversation<M> {
    outgoing: Option<Sender<Outgoing>>,
    /// The size whose picture memory is given back by a message that still waits to be
    /// sent, or 0.
    giving_back: Arc<AtomicU32>,
    /// Dropped to end the thread that reads, which may wait for room in the queue.
    incoming: Option<Received<M>>,
    /// Asks the thread that calls `wake` to do so in [`A_MOMENT`]. Dropped to end it.
    clock: Option<Sender<()>>,
}

impl<M: Send + 'static> Conversation<M> {
    /// Starts talking with a process that was just started. `read` reads and checks its
    /// next message. No more is read while [`MOST_WAITING`] messages wait to be looked at.
    pub(crate) fn start(
        started: Started,
        wake: Wake,
        read: impl FnMut(&mut File) -> Result<M, ReadError> + Send + 'static,
    ) -> Result<(Arc<Child>, Conversation<M>), LockdownError> {
        let child = Arc::new(started.child);
        let (clock, ticks) = mpsc::channel::<()>();
        let clock_wake = Arc::clone(&wake);
        let clock_thread = move || {
            loop {
                match ticks.recv_timeout(TICK) {
                    Err(RecvTimeoutError::Timeout) => {}
                    Ok(()) => {
                        thread::sleep(A_MOMENT);
                        // Asked for several times by now, it is still one.
                        while ticks.try_recv().is_ok() {}
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                clock_wake();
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
        let (outgoing, to_send) = mpsc::channel();
        let to_process = started.to_process;
        let giving_back = Arc::new(AtomicU32::new(0));
        let given_back = Arc::clone(&giving_back);
        spawn("writer", "start writing to the process", move || {
            write_messages(to_process, &to_send, &given_back);
        })?;
        let conversation = Conversation {
            outgoing: Some(outgoing),
            giving_back,
            incoming: Some(Received {
                queue: received,
                waker,
                left: 0,
            }),
            clock: Some(clock),
        };
        Ok((child, conversation))
    }

    pub(crate) fn send(&self, message: Vec<u8>) {
        self.queue((message, None));
    }

    /// Gives this size's picture memory back with `message`, unless one that does so still
    /// waits to be sent. The process cannot have read that, so it may not have sent another
    /// picture, and answers to one that does so all the same would add up.
    pub(crate) fn give_back(&self, size: u32, message: impl FnOnce() -> Vec<u8>) {
        if self.giving_back.swap(size, Ordering::SeqCst) != size {
            self.queue((message(), Some(size)));
        }
    }

    fn queue(&self, message: Outgoing) {
        if let Some(outgoing) = &self.outgoing {
            // A closed writer means the process is gone; reading notices.
            let _ = outgoing.send(message);
        }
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
        if let Some(clock) = &self.clock {
            // Without a clock the process is gone.
            let _ = clock.send(());
        }
    }

    /// Sends what waits, then closes the browser's end. Nothing more is received.
    pub(crate) fn end(&mut self) {
        self.outgoing = None;
        self.incoming = None;
        self.clock = None;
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

fn write_messages(mut to_process: File, queue: &Receiver<Outgoing>, giving_back: &AtomicU32) {
    while let Ok((bytes, gives_back)) = queue.recv() {
        if let Some(size) = gives_back {
            // Before it is written, so before the process can answer it. Another size's
            // may wait by now.
            let _ = giving_back.compare_exchange(size, 0, Ordering::SeqCst, Ordering::SeqCst);
        }
        if send(&mut to_process, &bytes).is_err() {
            return;
        }
    }
}
