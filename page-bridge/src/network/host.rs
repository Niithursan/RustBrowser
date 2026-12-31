//! The browser's side of the network process: starts one when something is asked for,
//! checks everything it says and ends it when it misbehaves.
//!
//! [`Network`] is for one running browser profile, which so has at most one network
//! process. When that ends, every request under way fails, nothing is asked for again,
//! and the next request starts another (decision record 0008).
//!
//! The thread that calls it waits only for a process to start, not for what one says or
//! for its end (`conversation.rs`). What the process said waits
//! until [`Network::pump`], and `wake` is called for it and once a second,
//! so that somebody pumps. Each second it is asked "are you still there?"; one that
//! does not answer for [`HANG`] is ended. A server that does not answer is no reason,
//! because each request there has a thread of its own and a limit on its time. If nothing is
//! said about a request for [`LONGEST_SILENCE`] all the same, the browser ends that request
//! itself, and no other.

#[cfg(feature = "misbehave")]
use crate::windows::ContainerDetails;
use crate::{
    conversation::{Conversation, Incoming, Wake},
    network::{
        message::{FromNetwork, Reader, ToNetwork, Writer},
        session::{LONGEST_SILENCE, Outcome, Session},
    },
    outgoing::Message,
    session::Fault,
    windows::{Child, Ending, Launcher, LockdownError, OUT_OF_MEMORY, Program},
};
use request_rules::{Answer, Connections, Failure, Request};
use std::{
    mem,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

pub use crate::conversation::{HANG, TICK};

/// A request that was made. No two in one browser are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Asked(u64);

/// What came of what was asked for. The first two are what `request_rules::Loader` is
/// told with `answered` and `arrived`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// How the answer starts, or why there is none.
    Answered(Asked, Result<Answer, Failure>),
    /// The next contents, nothing once that was all, or why no more come. The browser
    /// says with [`Network::used`] when it has room for more.
    Arrived(Asked, Result<Option<Vec<u8>>, Failure>),
    /// The network process has ended. What was under way has failed before this.
    Ended(Stop),
}

/// Why a network process ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The lockdown could not be set up, or its effect not confirmed. It was asked for
    /// nothing.
    Lockdown(String),
    /// It said something no correct network process says.
    BadMessage(String),
    /// It used more than its hard limit ([`Program::memory_limit`]), shared memory
    /// included, or could not get the memory it asked for.
    OverMemory,
    /// It stopped answering, or did not read what it was told.
    Hung,
    /// It ended by itself, with this exit code.
    Crashed { code: Option<u32> },
}

/// The network process of one running browser profile, if there is one.
pub struct Network {
    running: Option<Running>,
    wake: Wake,
    asked: u64,
    longest_silence: Duration,
    /// Not yet handed out by [`Network::pump`].
    events: Vec<Event>,
}

struct Running {
    child: Arc<Child>,
    conversation: Conversation<FromNetwork, ToNetwork>,
    session: Session,
    /// Waiting for the lockdown to be confirmed. The rules allow a tab few requests at once.
    not_sent: Vec<ToNetwork>,
    /// How long its start or its answer has been waited for.
    waited: Duration,
    last_look: Instant,
    /// When the next "are you still there?" is due.
    next_question: Instant,
}

impl Network {
    /// Starts nothing yet. `wake` is called from other threads.
    pub fn new(wake: Wake) -> Network {
        Network {
            running: None,
            wake,
            asked: 0,
            longest_silence: LONGEST_SILENCE,
            events: Vec::new(),
        }
    }

    /// Asks for this, in a new network process if none is running. Whatever comes of it,
    /// also that none could be started, is an [`Event`].
    pub fn ask(&mut self, launcher: &Launcher, over: Connections, request: Request) -> Asked {
        self.asked += 1;
        let (id, connections) = (self.asked, over.number());
        let running = match &mut self.running {
            Some(running) => running,
            none => match Running::start(launcher, self.wake.clone()) {
                Ok(running) => none.insert(running),
                Err(error) => {
                    let failed = Err(Failure::ProcessEnded);
                    self.events.push(Event::Answered(Asked(id), failed));
                    let why = Stop::Lockdown(error.to_string());
                    self.events.push(Event::Ended(why));
                    // Nobody else would have the browser look at these.
                    (self.wake)();
                    return Asked(id);
                }
            },
        };
        running.session.ask(id, connections);
        running.tell(ToNetwork::Ask {
            id,
            connections,
            request,
        });
        Asked(id)
    }

    /// One of the contents of this answer was used, so more may come: at most
    /// [`WINDOW`](super::session::WINDOW) wait to be used.
    pub fn used(&mut self, Asked(id): Asked) {
        if let Some(running) = &mut self.running
            && running.session.go_on(id)
        {
            running.tell(ToNetwork::GoOn { id });
        }
    }

    /// Ends this request. The next [`Network::pump`] may still have something about it, if
    /// the network process has just ended; whoever asked then ignores that.
    pub fn stop(&mut self, Asked(id): Asked) {
        if let Some(running) = &mut self.running
            && running.session.stop(id)
        {
            running.tell(ToNetwork::Stop { id });
        }
    }

    /// The tab that had these connections is closed or shows another site: ends every
    /// request with them, as [`Network::stop`] does, closes them, and remembers nothing.
    pub fn forget(&mut self, over: Connections) {
        let connections = over.number();
        if let Some(running) = &mut self.running {
            running.session.forget(connections);
            running.tell(ToNetwork::Forget { connections });
        }
    }

    /// Ends the network process for something that only shows once the rules judge what
    /// it said (`request_rules::Impossible`).
    pub fn impossible(&mut self, what: &str) {
        self.end(Stop::BadMessage(what.to_owned()));
        (self.wake)();
    }

    /// No tab shows a real site any more. What is under way is dropped without a word.
    pub fn close(&mut self) {
        self.events.clear();
        // Its pipes close, and it is ended (`Drop`).
        self.running = None;
    }

    /// Puts [`Network::pump`] off: `wake` is called again in a moment, if a network
    /// process runs.
    pub fn wake_later(&self) {
        if let Some(running) = &self.running {
            running.conversation.wake_later();
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Handles what the network process said since the last call. If that is more than one
    /// call handles, `wake` is called for the rest.
    pub fn pump(&mut self) -> Vec<Event> {
        if let Some(running) = &mut self.running {
            running.conversation.look();
        }
        while let Some(running) = &mut self.running {
            let Some(incoming) = running.conversation.next() else {
                break;
            };
            match incoming {
                Incoming::Message(message) => self.handle(message),
                Incoming::Refused(refused) => self.end(Stop::BadMessage(format!("{refused:?}"))),
                Incoming::Ended => {
                    let why = running.why_it_ended();
                    self.end(why);
                }
            }
        }
        if let Some(running) = &mut self.running {
            let now = Instant::now();
            // Time in which the browser did not look is not held against it: it may have
            // answered since, or not have been able to, because the computer slept.
            let passed = now.saturating_duration_since(running.last_look).min(TICK);
            running.last_look = now;
            if let Some(why) = running.look(now, passed) {
                self.end(why);
            } else {
                self.end_silent(passed);
            }
        }
        mem::take(&mut self.events)
    }

    /// Ends the requests about which the network process said nothing for too long.
    fn end_silent(&mut self, passed: Duration) {
        let Some(running) = &mut self.running else {
            return;
        };
        let silent = running.session.waited(passed, self.longest_silence);
        for &(id, _) in &silent {
            running.tell(ToNetwork::Stop { id });
        }
        for (_, failed) in silent {
            self.report(failed);
        }
    }

    fn handle(&mut self, message: FromNetwork) {
        let Some(running) = &mut self.running else {
            return;
        };
        match running.session.receive(message) {
            Outcome::Confirmed => {
                running.waited = Duration::ZERO;
                for message in mem::take(&mut running.not_sent) {
                    running.tell(message);
                }
            }
            Outcome::StillHere => running.waited = Duration::ZERO,
            Outcome::Late => {}
            Outcome::Stop(Fault::LockdownNotConfirmed { error }) => {
                self.end(Stop::Lockdown(format!(
                    "the network process was not refused the file it must not open (Windows error {error})"
                )));
            }
            Outcome::Stop(Fault::BadMessage(what)) => self.end(Stop::BadMessage(what.to_owned())),
            outcome @ (Outcome::Answered(..) | Outcome::Arrived(..)) => self.report(outcome),
        }
    }

    fn report(&mut self, outcome: Outcome) {
        self.events.extend(match outcome {
            Outcome::Answered(id, answer) => Some(Event::Answered(Asked(id), answer)),
            Outcome::Arrived(id, contents) => Some(Event::Arrived(Asked(id), contents)),
            _ => None,
        });
    }

    fn end(&mut self, why: Stop) {
        if let Some(mut running) = self.running.take() {
            running.child.kill();
            for failed in running.session.all_failed() {
                self.report(failed);
            }
            self.events.push(Event::Ended(why));
        }
    }

    /// Has the browser end requests itself after this much silence, for tests.
    #[cfg(feature = "misbehave")]
    pub fn end_requests_after(&mut self, silence: Duration) {
        self.longest_silence = silence;
    }

    /// Ends the network process as a crash would, for tests: the browser finds out only
    /// from its pipe closing.
    #[cfg(feature = "misbehave")]
    pub fn kill_for_tests(&self) {
        self.child_for_tests().kill();
    }

    /// Stops (`true`) or restarts every thread of the network process, for tests.
    #[cfg(feature = "misbehave")]
    pub fn suspend_for_tests(&self, suspend: bool) -> std::io::Result<()> {
        self.child_for_tests().suspend_for_tests(suspend)
    }

    /// The memory the network process uses, shared memory included, for tests.
    #[cfg(feature = "misbehave")]
    pub fn memory_for_tests(&self) -> Option<u64> {
        self.child_for_tests().memory_for_tests()
    }

    /// The network process's container, as it was before it was deleted, for tests.
    #[cfg(feature = "misbehave")]
    pub fn container_for_tests(&self) -> &ContainerDetails {
        self.child_for_tests().container_for_tests()
    }

    /// The network process's number in Windows, for tests.
    #[cfg(feature = "misbehave")]
    pub fn id_for_tests(&self) -> u32 {
        self.child_for_tests().id_for_tests()
    }

    #[cfg(feature = "misbehave")]
    fn child_for_tests(&self) -> &Child {
        &self.running.as_ref().expect("no network process").child
    }
}

impl Message for ToNetwork {
    fn holds(&self) -> usize {
        match self {
            ToNetwork::Ask { request, .. } => {
                let header = |(name, value): &(String, String)| {
                    size_of::<(String, String)>() + name.capacity() + value.capacity()
                };
                let headers: usize = request.headers.iter().map(header).sum();
                request.host.capacity() + request.target.capacity() + headers
            }
            _ => 0,
        }
    }

    fn join(&mut self, next: ToNetwork) -> Option<ToNetwork> {
        Some(next)
    }
}

impl Running {
    fn start(launcher: &Launcher, wake: Wake) -> Result<Running, LockdownError> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let started = launcher.start(Program::Network, number)?;
        let mut reader = Reader::new(number);
        let read = move |from: &mut std::fs::File| reader.from_network(from);
        let mut writer = Writer::new(number);
        let written = move |message: &ToNetwork| writer.to_network(message);
        let (child, conversation) = Conversation::start(started, wake, read, written)?;
        let now = Instant::now();
        Ok(Running {
            child,
            conversation,
            session: Session::new(),
            not_sent: Vec::new(),
            waited: Duration::ZERO,
            last_look: now,
            next_question: now + TICK,
        })
    }

    /// Tells it this now, or once its lockdown is confirmed.
    fn tell(&mut self, message: ToNetwork) {
        if !self.session.confirmed() {
            self.not_sent.push(message);
        } else {
            self.conversation.send(message);
        }
    }

    /// Asks "are you still there?" once a [`TICK`], if the last one was answered. Gives
    /// why it has to end, or has ended. `passed` is the time since the last look.
    fn look(&mut self, now: Instant, passed: Duration) -> Option<Stop> {
        if self.child.ended_by_check().is_some() {
            return Some(self.why_it_ended());
        }
        if !self.session.confirmed() || self.session.waiting_for_answer() {
            self.waited += passed;
            return (self.waited >= HANG).then_some(Stop::Hung);
        }
        if now >= self.next_question {
            self.next_question = now + TICK;
            let number = self.session.next_ping();
            self.tell(ToNetwork::Ping { number });
        }
        None
    }

    /// Why it is gone, or going.
    fn why_it_ended(&self) -> Stop {
        if self.conversation.reads_too_little() {
            return Stop::Hung;
        }
        match self.child.ended_by_check() {
            Some(Ending::OverLimit) => Stop::OverMemory,
            // Never the network process (`Program::makes_room`).
            Some(Ending::LowMemory) => Stop::Crashed { code: None },
            None => match self.child.exit_code(0) {
                Some(OUT_OF_MEMORY) => Stop::OverMemory,
                code => Stop::Crashed { code },
            },
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The reader thread holds the process too; ending it ends that thread.
        self.child.kill();
    }
}
