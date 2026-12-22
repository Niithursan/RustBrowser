//! The browser's end of the pipes with one locked-down process.
//!
//! They are read and written on two threads of their own, so that the thread that
//! runs the browser never waits for what the process says. What was received waits in a queue;
//! `wake` is called after each message so that somebody looks. A third thread calls
//! `wake` once a [`TICK`], for as long as the process runs.

use crate::{
    frame::{ReadError, Refused, send},
    windows::{Child, LockdownError, Started},
};
use std::{
    fs::File,
    io,
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

/// How long a process may go without an answer to "are you still there?" before it
/// counts as hung.
pub const HANG: Duration = Duration::from_secs(5);
/// How often the browser asks "are you still there?".
pub const TICK: Duration = Duration::from_secs(1);

/// How long a process that closed its pipe is given to end.
const LAST_WORDS_MS: u32 = 1000;

pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

pub(crate) enum Incoming<M> {
    Message(M),
    Refused(Refused),
    /// The pipe closed, or broke in the middle of a message. The process has ended, or was
    /// given a second to.
    Ended,
}

/// Passes on what was received. `false` once nobody listens any more.
type Queue<M> = Box<dyn Fn(Incoming<M>) -> bool + Send>;

pub(crate) struct Conversation<M> {
    outgoing: Option<Sender<Vec<u8>>>,
    incoming: Receiver<Incoming<M>>,
    /// Dropped to end the thread that wakes the caller.
    clock: Option<Sender<()>>,
}

impl<M: Send + 'static> Conversation<M> {
    /// Starts talking with a process that was just started. `read` reads and checks its
    /// next message. With `most_waiting`, no more is read while that many messages wait
    /// to be looked at.
    pub(crate) fn start(
        started: Started,
        wake: Wake,
        most_waiting: Option<usize>,
        read: impl FnMut(&mut File) -> Result<M, ReadError> + Send + 'static,
    ) -> Result<(Arc<Child>, Conversation<M>), LockdownError> {
        let child = Arc::new(started.child);
        let (clock, ticks) = mpsc::channel::<()>();
        let clock_wake = Arc::clone(&wake);
        let clock_thread = move || {
            while let Err(RecvTimeoutError::Timeout) = ticks.recv_timeout(TICK) {
                clock_wake();
            }
        };
        spawn("clock", "start the process's clock", clock_thread)?;
        let (queue, incoming): (Queue<M>, _) = match most_waiting {
            Some(most) => {
                let (queue, incoming) = mpsc::sync_channel(most);
                (Box::new(move |next| queue.send(next).is_ok()), incoming)
            }
            None => {
                let (queue, incoming) = mpsc::channel();
                (Box::new(move |next| queue.send(next).is_ok()), incoming)
            }
        };
        let (reader_child, from_process) = (Arc::clone(&child), started.from_process);
        spawn("reader", "start reading from the process", move || {
            read_messages(from_process, &reader_child, &queue, &*wake, read);
        })?;
        let (outgoing, to_send) = mpsc::channel();
        let to_process = started.to_process;
        spawn("writer", "start writing to the process", move || {
            write_messages(to_process, &to_send);
        })?;
        let conversation = Conversation {
            outgoing: Some(outgoing),
            incoming,
            clock: Some(clock),
        };
        Ok((child, conversation))
    }

    pub(crate) fn send(&self, message: Vec<u8>) {
        if let Some(outgoing) = &self.outgoing {
            // A closed writer means the process is gone; reading notices.
            let _ = outgoing.send(message);
        }
    }

    /// What was received and not looked at yet.
    pub(crate) fn next(&self) -> Option<Incoming<M>> {
        self.incoming.try_recv().ok()
    }

    /// Sends what waits, then closes the browser's end.
    pub(crate) fn end(&mut self) {
        self.outgoing = None;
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
    queue: &Queue<M>,
    wake: &(dyn Fn() + Send + Sync),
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
        if !queue(incoming) {
            return;
        }
        wake();
        if last {
            return;
        }
    }
}

fn write_messages(mut to_process: File, queue: &Receiver<Vec<u8>>) {
    while let Ok(bytes) = queue.recv() {
        if send(&mut to_process, &bytes).is_err() {
            return;
        }
    }
}
