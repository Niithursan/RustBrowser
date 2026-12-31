//! The browser's rules for what the network process may say, and when.
//!
//! [`Session`] knows nothing about processes. It numbers what the browser asks for and
//! decides for each message that passed the format's checks what it means. A message
//! that no correct network process could send at that point stops the session for good.
//! What a website could cause is never one of those: it would let any page end every
//! tab's requests.

use super::message::FromNetwork;
use crate::session::{ACCESS_DENIED, Fault, Questions};
use request_rules::{Answer, Failure};
use std::{collections::BTreeMap, time::Duration};

/// The most pieces of one answer that may wait in the browser, or be on their way to
/// it: 1 MiB. The network process reads no more from the server until the browser says
/// that it has used one.
pub const WINDOW: u32 = 16;

/// How long the browser waits for the next word about a request before it ends it itself. The
/// network process gives a server 30 seconds for the same (`fetching::Patience`) and says so
/// when they are over; the rest is for what it does before it asks and for a busy computer.
/// Beside one that does not keep to that, only a server gets here that sends so little that
/// no part of its answer can be passed on for so long: TLS decrypts whole records only.
pub const LONGEST_SILENCE: Duration = Duration::from_secs(45);

/// What the browser does with a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The lockdown is confirmed: requests may now be sent.
    Confirmed,
    /// The answer to the latest "are you still there?".
    StillHere,
    /// How the answer to a request starts, or why there is none.
    Answered(u64, Result<Answer, Failure>),
    /// The next contents of an answer, nothing once that was all, or why no more come.
    Arrived(u64, Result<Option<Vec<u8>>, Failure>),
    /// About a request that the browser has stopped.
    Late,
    /// End the network process.
    Stop(Fault),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Starting,
    Running,
    Stopped,
}

/// A request whose last message has not arrived.
#[derive(Debug)]
struct UnderWay {
    connections: u64,
    /// The browser wants nothing more of it.
    stopped: bool,
    /// Once its answer has started, how many more pieces may come.
    room: Option<u32>,
    /// How long nothing was said about it although something could be.
    silent: Duration,
}

#[derive(Debug)]
pub struct Session {
    phase: Phase,
    questions: Questions,
    under_way: BTreeMap<u64, UnderWay>,
}

impl Default for Session {
    fn default() -> Self {
        Session::new()
    }
}

impl Session {
    pub fn new() -> Session {
        Session {
            phase: Phase::Starting,
            questions: Questions::default(),
            under_way: BTreeMap::new(),
        }
    }

    pub fn confirmed(&self) -> bool {
        self.phase == Phase::Running
    }

    /// Request `id` is sent. No other ever had this number.
    pub fn ask(&mut self, id: u64, connections: u64) {
        let request = UnderWay {
            connections,
            stopped: false,
            room: None,
            silent: Duration::ZERO,
        };
        self.under_way.insert(id, request);
    }

    /// The browser has used a piece of this answer. Whether to say so: nobody listens
    /// once the request is over or stopped.
    pub fn go_on(&mut self, id: u64) -> bool {
        let request = self.under_way.get_mut(&id);
        let Some(request) = request.filter(|request| !request.stopped) else {
            return false;
        };
        let Some(room) = &mut request.room else {
            return false;
        };
        *room += 1;
        true
    }

    /// The browser has looked at all that was said, this long after the last time. Gives what
    /// it hears of the requests about which nothing was said for `longest`: they fail, and the
    /// network process is to be told to stop each.
    pub fn waited(&mut self, time: Duration, longest: Duration) -> Vec<(u64, Outcome)> {
        if !self.confirmed() {
            return Vec::new();
        }
        let mut failed = Vec::new();
        for (&id, request) in &mut self.under_way {
            // Without room it may say nothing.
            if request.stopped || request.room == Some(0) {
                continue;
            }
            request.silent += time;
            if request.silent >= longest {
                request.stopped = true;
                let failure = match request.room {
                    None => Failure::NoAnswer,
                    Some(_) => Failure::FellSilent,
                };
                failed.push((id, request.failed(id, failure)));
            }
        }
        failed
    }

    /// The browser wants nothing more of this request. Whether to say so.
    pub fn stop(&mut self, id: u64) -> bool {
        let request = self.under_way.get_mut(&id);
        request.is_some_and(|request| !std::mem::replace(&mut request.stopped, true))
    }

    /// The browser wants nothing more of any request with these connections.
    pub fn forget(&mut self, connections: u64) {
        for request in self.under_way.values_mut() {
            request.stopped |= request.connections == connections;
        }
    }

    /// The network process has ended, and every request with it: what the browser hears
    /// of those of which it still wants something.
    pub fn all_failed(&mut self) -> Vec<Outcome> {
        self.phase = Phase::Stopped;
        let requests = std::mem::take(&mut self.under_way).into_iter();
        let wanted = requests.filter(|(_, request)| !request.stopped);
        wanted
            .map(|(id, request)| request.failed(id, Failure::ProcessEnded))
            .collect()
    }

    /// Numbers a new "are you still there?", once the last one was answered.
    pub fn next_ping(&mut self) -> u32 {
        self.questions.next()
    }

    /// Whether the latest "are you still there?" is still unanswered.
    pub fn waiting_for_answer(&self) -> bool {
        self.questions.waiting()
    }

    pub fn receive(&mut self, message: FromNetwork) -> Outcome {
        let outcome = self.decide(message).unwrap_or_else(Outcome::Stop);
        if let Outcome::Stop(_) = outcome {
            self.phase = Phase::Stopped;
        }
        outcome
    }

    fn decide(&mut self, message: FromNetwork) -> Result<Outcome, Fault> {
        let bad = |what| Err(Fault::BadMessage(what));
        match self.phase {
            Phase::Stopped => return bad("after it was stopped"),
            Phase::Starting => {
                return match message {
                    FromNetwork::Started {
                        refused: ACCESS_DENIED,
                    } => {
                        self.phase = Phase::Running;
                        Ok(Outcome::Confirmed)
                    }
                    FromNetwork::Started { refused } => {
                        Err(Fault::LockdownNotConfirmed { error: refused })
                    }
                    _ => bad("before it started"),
                };
            }
            Phase::Running => {}
        }
        match message {
            FromNetwork::Started { .. } => bad("started twice"),
            FromNetwork::StillHere { number } => {
                if !self.questions.answered(number) {
                    return bad("an answer to a question never asked");
                }
                Ok(Outcome::StillHere)
            }
            FromNetwork::Answered { id, answer } => {
                let request = self.request(id)?;
                if request.room.is_some() {
                    return bad("a second answer to a request");
                }
                request.room = Some(WINDOW);
                request.silent = Duration::ZERO;
                Ok(request.unless_stopped(Outcome::Answered(id, Ok(answer))))
            }
            FromNetwork::Piece { id, bytes } => {
                let request = self.request(id)?;
                let Some(room) = &mut request.room else {
                    return bad("contents before their answer");
                };
                let Some(left) = room.checked_sub(1) else {
                    return bad("more contents than there was room for");
                };
                *room = left;
                request.silent = Duration::ZERO;
                Ok(request.unless_stopped(Outcome::Arrived(id, Ok(Some(bytes)))))
            }
            FromNetwork::Whole { id } => {
                if self.request(id)?.room.is_none() {
                    return bad("the end of an answer that never started");
                }
                let request = self.over(id)?;
                Ok(request.unless_stopped(Outcome::Arrived(id, Ok(None))))
            }
            FromNetwork::Failed { id, failure } => {
                // Nobody but the browser ends a request by choice.
                if failure == Failure::Ended && !self.request(id)?.stopped {
                    return bad("ended a request by itself");
                }
                let request = self.over(id)?;
                Ok(request.unless_stopped(request.failed(id, failure)))
            }
        }
    }

    fn request(&mut self, id: u64) -> Result<&mut UnderWay, Fault> {
        self.under_way.get_mut(&id).ok_or(NOT_UNDER_WAY)
    }

    /// This was the last message about this request.
    fn over(&mut self, id: u64) -> Result<UnderWay, Fault> {
        self.under_way.remove(&id).ok_or(NOT_UNDER_WAY)
    }
}

const NOT_UNDER_WAY: Fault = Fault::BadMessage("about a request that is not under way");

impl UnderWay {
    fn unless_stopped(&self, outcome: Outcome) -> Outcome {
        if self.stopped { Outcome::Late } else { outcome }
    }

    fn failed(&self, id: u64, failure: Failure) -> Outcome {
        match self.room {
            None => Outcome::Answered(id, Err(failure)),
            Some(_) => Outcome::Arrived(id, Err(failure)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STARTED: FromNetwork = FromNetwork::Started {
        refused: ACCESS_DENIED,
    };

    fn running() -> Session {
        let mut session = Session::new();
        assert_eq!(session.receive(STARTED), Outcome::Confirmed);
        session
    }

    /// With requests 1 and 2, which share connections, and 3, which has its own.
    fn asking() -> Session {
        let mut session = running();
        for (id, connections) in [(1, 7), (2, 7), (3, 8)] {
            session.ask(id, connections);
        }
        session
    }

    fn answered(id: u64) -> FromNetwork {
        let answer = Answer {
            status: 200,
            headers: Vec::new(),
        };
        FromNetwork::Answered { id, answer }
    }

    fn piece(id: u64) -> FromNetwork {
        let bytes = b"x".to_vec();
        FromNetwork::Piece { id, bytes }
    }

    fn failed(id: u64, failure: Failure) -> FromNetwork {
        FromNetwork::Failed { id, failure }
    }

    #[track_caller]
    fn refused(session: &mut Session, message: FromNetwork) {
        let outcome = session.receive(message.clone());
        let stopped = matches!(outcome, Outcome::Stop(Fault::BadMessage(_)));
        assert!(stopped, "{message:?}: {outcome:?}");
        // For good, whatever comes next.
        let next = session.receive(answered(3));
        assert!(matches!(next, Outcome::Stop(_)), "{next:?}");
    }

    #[test]
    fn only_a_refused_file_confirms_the_lockdown() {
        for error in [0, 2, 3, 1314] {
            let mut session = Session::new();
            let outcome = session.receive(FromNetwork::Started { refused: error });
            let fault = Fault::LockdownNotConfirmed { error };
            assert_eq!(outcome, Outcome::Stop(fault));
            assert!(!session.confirmed());
        }
        assert!(running().confirmed());
    }

    #[test]
    fn nothing_but_started_comes_first_and_that_only_once() {
        for message in [
            FromNetwork::StillHere { number: 1 },
            answered(1),
            piece(1),
            FromNetwork::Whole { id: 1 },
            failed(1, Failure::NoAnswer),
        ] {
            let mut session = Session::new();
            session.ask(1, 7);
            session.next_ping();
            refused(&mut session, message);
        }
        refused(&mut running(), STARTED);
    }

    #[test]
    fn an_answer_comes_once_then_its_contents_then_their_end() {
        let mut session = asking();
        assert!(matches!(
            session.receive(answered(1)),
            Outcome::Answered(1, _)
        ));
        let contents = Outcome::Arrived(1, Ok(Some(b"x".to_vec())));
        assert_eq!(session.receive(piece(1)), contents);
        // Another request's answer may come in between.
        assert!(matches!(
            session.receive(answered(3)),
            Outcome::Answered(3, _)
        ));
        let whole = FromNetwork::Whole { id: 1 };
        assert_eq!(session.receive(whole), Outcome::Arrived(1, Ok(None)));
        let broke_off = failed(3, Failure::BrokeOff);
        let outcome = Outcome::Arrived(3, Err(Failure::BrokeOff));
        assert_eq!(session.receive(broke_off), outcome);
        let no_answer = failed(2, Failure::NoAnswer);
        let outcome = Outcome::Answered(2, Err(Failure::NoAnswer));
        assert_eq!(session.receive(no_answer), outcome);
        assert_eq!(session.all_failed(), []);
    }

    #[test]
    fn what_comes_too_early_too_late_or_twice_stops_it() {
        // Before the answer.
        refused(&mut asking(), piece(1));
        refused(&mut asking(), FromNetwork::Whole { id: 1 });
        // About a request that nobody made.
        for message in [
            answered(4),
            piece(4),
            FromNetwork::Whole { id: 4 },
            failed(4, Failure::NoAnswer),
        ] {
            refused(&mut asking(), message);
        }
        // A second answer.
        let mut session = asking();
        session.receive(answered(1));
        refused(&mut session, answered(1));
        // After the last message.
        for last in [FromNetwork::Whole { id: 1 }, failed(1, Failure::BrokeOff)] {
            for message in [answered(1), piece(1), last.clone()] {
                let mut session = asking();
                session.receive(answered(1));
                session.receive(last.clone());
                refused(&mut session, message);
            }
        }
    }

    #[test]
    fn no_more_contents_come_than_the_browser_has_room_for() {
        let mut session = asking();
        session.receive(answered(1));
        for _ in 0..16 {
            assert!(matches!(session.receive(piece(1)), Outcome::Arrived(..)));
        }
        // One was used, so one more may come, and not two.
        assert!(session.go_on(1));
        assert!(matches!(session.receive(piece(1)), Outcome::Arrived(..)));
        refused(&mut session, piece(1));
    }

    #[test]
    fn a_stopped_request_says_nothing_more_but_keeps_to_the_rules() {
        let mut session = asking();
        session.receive(answered(1));
        assert!(session.stop(1));
        assert!(!session.stop(1), "told twice");
        assert!(!session.go_on(1));
        // What was on its way already.
        assert_eq!(session.receive(piece(1)), Outcome::Late);
        let ended = failed(1, Failure::Ended);
        assert_eq!(session.receive(ended.clone()), Outcome::Late);
        refused(&mut session, ended);
        // It may as well have ended just before.
        let mut session = asking();
        assert!(session.stop(1));
        assert_eq!(session.receive(answered(1)), Outcome::Late);
        let whole = FromNetwork::Whole { id: 1 };
        assert_eq!(session.receive(whole), Outcome::Late);
        assert!(!session.stop(1), "a request that is over");
    }

    #[test]
    fn the_request_that_a_bad_message_was_about_fails_like_the_others() {
        for message in [
            // No request ends by the choice of anyone but the browser.
            failed(1, Failure::Ended),
            FromNetwork::Whole { id: 1 },
            piece(1),
        ] {
            let mut session = asking();
            assert!(matches!(session.receive(message), Outcome::Stop(_)));
            assert_eq!(session.all_failed().len(), 3);
        }
    }

    const SECOND: Duration = Duration::from_secs(1);

    /// The seconds after which requests fail, as the browser looks once a second.
    fn silent_for(session: &mut Session, seconds: u32) -> Vec<(u32, Outcome)> {
        let looks = (1..=seconds).flat_map(|second| {
            let failed = session.waited(SECOND, 10 * SECOND);
            failed
                .into_iter()
                .map(move |(_, outcome)| (second, outcome))
        });
        looks.collect()
    }

    #[test]
    fn a_request_of_which_nothing_is_heard_fails_and_no_other_does() {
        let mut session = asking();
        assert_eq!(silent_for(&mut session, 6), []);
        session.receive(answered(1));
        session.receive(answered(3));
        assert_eq!(silent_for(&mut session, 3), []);
        session.receive(piece(3));
        let expected = [
            (1, Outcome::Answered(2, Err(Failure::NoAnswer))),
            (7, Outcome::Arrived(1, Err(Failure::FellSilent))),
        ];
        assert_eq!(silent_for(&mut session, 9), expected);
        // Told once. The network process is told too, and may have said more meanwhile.
        assert!(!session.stop(1) && !session.stop(2));
        assert_eq!(session.receive(answered(2)), Outcome::Late);
        assert_eq!(session.receive(piece(1)), Outcome::Late);
        let ended = failed(1, Failure::Ended);
        assert_eq!(session.receive(ended), Outcome::Late);
        let contents = Outcome::Arrived(3, Ok(Some(b"x".to_vec())));
        assert_eq!(session.receive(piece(3)), contents);
    }

    #[test]
    fn what_the_network_process_cannot_say_yet_is_not_silence() {
        // Before its lockdown is confirmed it was asked for nothing.
        let mut session = Session::new();
        session.ask(1, 7);
        assert_eq!(silent_for(&mut session, 60), []);
        session.receive(STARTED);
        assert_eq!(silent_for(&mut session, 9), []);
        // While the browser has no room it has to wait.
        session.receive(answered(1));
        (0..WINDOW).for_each(|_| drop(session.receive(piece(1))));
        assert_eq!(silent_for(&mut session, 60), []);
        session.go_on(1);
        assert_eq!(silent_for(&mut session, 9), []);
        // More room is nothing that it said.
        session.go_on(1);
        let silent = Outcome::Arrived(1, Err(Failure::FellSilent));
        assert_eq!(silent_for(&mut session, 1), [(1, silent)]);
        // Nobody waits for what was stopped.
        session.ask(2, 7);
        session.stop(2);
        assert_eq!(silent_for(&mut session, 60), []);
    }

    #[test]
    fn requests_that_were_under_way_fail_with_the_process() {
        let mut session = asking();
        session.receive(answered(1));
        session.stop(2);
        let gone = Failure::ProcessEnded;
        let expected = [
            Outcome::Arrived(1, Err(gone)),
            Outcome::Answered(3, Err(gone)),
        ];
        assert_eq!(session.all_failed(), expected);
        assert_eq!(session.all_failed(), [], "told twice");
        assert!(matches!(session.receive(answered(3)), Outcome::Stop(_)));
    }

    #[test]
    fn forgetting_connections_stops_the_requests_that_have_them() {
        let mut session = asking();
        session.forget(7);
        for id in [1, 2] {
            let ended = failed(id, Failure::Ended);
            assert_eq!(session.receive(ended), Outcome::Late);
        }
        assert!(matches!(
            session.receive(answered(3)),
            Outcome::Answered(..)
        ));
    }

    #[test]
    fn only_the_latest_question_may_be_answered_and_only_once() {
        let mut session = running();
        let number = session.next_ping();
        assert!(session.waiting_for_answer());
        let answer = FromNetwork::StillHere { number };
        assert_eq!(session.receive(answer.clone()), Outcome::StillHere);
        assert!(!session.waiting_for_answer());
        refused(&mut session, answer);
        let mut session = running();
        session.next_ping();
        refused(&mut session, FromNetwork::StillHere { number: 9 });
    }
}
