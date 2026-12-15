//! The browser's rules for what a page process may send, and when.
//!
//! [`Session`] knows nothing about processes or memory: it numbers the sizes
//! the browser sets and decides, for each message that passed the format's
//! checks, what the browser does with it. A message no correct page process
//! could send stops the session for good.

use crate::message::{Notice, ToBrowser, ToPage};

/// The Windows error for a refused file open (`ERROR_ACCESS_DENIED`). The page
/// process must get exactly this opening the file it must not open.
pub const ACCESS_DENIED: u32 = 5;

/// Why a page process was stopped by its messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The page process could open the file it must not open, or reported
    /// something other than a refusal: the lockdown is not confirmed.
    LockdownNotConfirmed { error: u32 },
    /// A message no correct page process could send at that point.
    BadMessage(&'static str),
}

/// What the browser does with a message.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The lockdown is confirmed: the page may now be sent.
    Confirmed,
    /// The picture for the current size is ready: copy it, then give the
    /// memory back.
    Copy {
        size: u32,
        complete: bool,
        background: [u8; 3],
    },
    /// A picture for a size that has since changed: ignored.
    Late,
    Title(String),
    Notice(Notice),
    /// The answer to the latest "are you still there?".
    StillHere,
    /// The page is scrolled this many CSS pixels down.
    Scrolled(f32),
    /// A pointer move or wheel turn was handled; the ones merged since may go.
    MotionHandled,
    /// End the page process.
    Stop(Fault),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Starting,
    Running,
    Stopped,
}

#[derive(Debug)]
pub struct Session {
    phase: Phase,
    /// The number of the latest size sent, 0 before the first.
    size: u32,
    /// The number of the latest "are you still there?" sent, 0 before the first.
    ping: u32,
    /// Whether that one was answered.
    answered: bool,
    motion: Motion,
}

/// Pointer moves and wheel turns, which can come far faster than a page is
/// drawn. While one sent is unanswered, later ones merge: the moves into the
/// latest, the turns into their sum.
#[derive(Debug, Default)]
struct Motion {
    pointer: Option<(f32, f32)>,
    wheel: Option<f32>,
    unanswered: u32,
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
            size: 0,
            ping: 0,
            answered: true,
            motion: Motion::default(),
        }
    }

    /// The pointer moved to this point of the page area.
    pub fn pointer_moved(&mut self, x: f32, y: f32) {
        self.motion.pointer = Some((x, y));
    }

    /// The wheel turned, asking to go `y` CSS pixels down the page.
    pub fn wheel(&mut self, y: f32) {
        *self.motion.wheel.get_or_insert(0.0) += y;
    }

    /// The merged pointer move and wheel turn to send now: none while the last
    /// ones are unanswered.
    pub fn motion_due(&mut self) -> Vec<ToPage> {
        if self.motion.unanswered > 0 {
            return Vec::new();
        }
        self.motion_now()
    }

    /// The same without waiting for an answer: a key must not overtake them.
    pub fn motion_now(&mut self) -> Vec<ToPage> {
        let pointer = self.motion.pointer.take();
        let wheel = self.motion.wheel.take();
        let due: Vec<ToPage> = pointer
            .map(|(x, y)| ToPage::PointerMoved { x, y })
            .into_iter()
            .chain(wheel.map(|y| ToPage::Wheel { y }))
            .collect();
        self.motion.unanswered += due.len() as u32;
        due
    }

    /// Numbers a new size of the page area.
    pub fn next_size(&mut self) -> u32 {
        self.size += 1;
        self.size
    }

    /// Numbers a new "are you still there?". The browser asks again only once
    /// the last one was answered, so at most one is ever unanswered.
    pub fn next_ping(&mut self) -> u32 {
        self.ping += 1;
        self.answered = false;
        self.ping
    }

    /// Whether the latest "are you still there?" is still unanswered.
    pub fn waiting_for_answer(&self) -> bool {
        !self.answered
    }

    /// The number of the latest size, if one was set.
    pub fn size(&self) -> Option<u32> {
        (self.size > 0).then_some(self.size)
    }

    pub fn confirmed(&self) -> bool {
        self.phase == Phase::Running
    }

    pub fn stopped(&self) -> bool {
        self.phase == Phase::Stopped
    }

    pub fn receive(&mut self, message: ToBrowser) -> Outcome {
        let outcome = self.decide(message);
        if let Outcome::Stop(_) = outcome {
            self.phase = Phase::Stopped;
        }
        outcome
    }

    fn decide(&mut self, message: ToBrowser) -> Outcome {
        match (self.phase, message) {
            (Phase::Stopped, _) => Outcome::Stop(Fault::BadMessage("after the page was stopped")),
            (Phase::Starting, ToBrowser::Started { refused }) => {
                if refused == ACCESS_DENIED {
                    self.phase = Phase::Running;
                    Outcome::Confirmed
                } else {
                    Outcome::Stop(Fault::LockdownNotConfirmed { error: refused })
                }
            }
            (Phase::Starting, _) => Outcome::Stop(Fault::BadMessage("before it started")),
            (Phase::Running, ToBrowser::Started { .. }) => {
                Outcome::Stop(Fault::BadMessage("started twice"))
            }
            (
                Phase::Running,
                ToBrowser::Picture {
                    size,
                    complete,
                    background,
                },
            ) => {
                if size == 0 || size > self.size {
                    Outcome::Stop(Fault::BadMessage("a picture for a size never set"))
                } else if size < self.size {
                    Outcome::Late
                } else {
                    Outcome::Copy {
                        size,
                        complete,
                        background,
                    }
                }
            }
            (Phase::Running, ToBrowser::Title(title)) => Outcome::Title(title),
            (Phase::Running, ToBrowser::Notice(notice)) => Outcome::Notice(notice),
            (Phase::Running, ToBrowser::Scrolled { y }) => Outcome::Scrolled(y),
            (Phase::Running, ToBrowser::MotionHandled) => {
                match self.motion.unanswered.checked_sub(1) {
                    Some(left) => {
                        self.motion.unanswered = left;
                        Outcome::MotionHandled
                    }
                    None => Outcome::Stop(Fault::BadMessage("an answer to input never sent")),
                }
            }
            (Phase::Running, ToBrowser::StillHere { number }) => {
                if number == self.ping && !self.answered {
                    self.answered = true;
                    Outcome::StillHere
                } else {
                    Outcome::Stop(Fault::BadMessage("an answer to a question never asked"))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> Session {
        let mut session = Session::new();
        assert_eq!(
            session.receive(ToBrowser::Started {
                refused: ACCESS_DENIED
            }),
            Outcome::Confirmed
        );
        session
    }

    #[test]
    fn only_a_refused_file_confirms_the_lockdown() {
        for error in [0, 2, 3, 1314] {
            let mut session = Session::new();
            assert_eq!(
                session.receive(ToBrowser::Started { refused: error }),
                Outcome::Stop(Fault::LockdownNotConfirmed { error })
            );
            assert!(session.stopped());
        }
        assert!(running().confirmed());
    }

    #[test]
    fn nothing_but_started_comes_first() {
        for message in [
            ToBrowser::Title("T".into()),
            ToBrowser::Notice(Notice::TooLarge),
            ToBrowser::Picture {
                size: 1,
                complete: true,
                background: [9; 3],
            },
        ] {
            let mut session = Session::new();
            session.next_size();
            assert!(matches!(
                session.receive(message),
                Outcome::Stop(Fault::BadMessage(_))
            ));
        }
        let mut session = running();
        assert!(matches!(
            session.receive(ToBrowser::Started {
                refused: ACCESS_DENIED
            }),
            Outcome::Stop(Fault::BadMessage(_))
        ));
    }

    #[test]
    fn a_picture_for_an_old_size_is_ignored_and_one_never_set_stops_the_page() {
        let mut session = running();
        assert!(matches!(
            session.receive(ToBrowser::Picture {
                size: 1,
                complete: true,
                background: [9; 3],
            }),
            Outcome::Stop(_)
        ));

        let mut session = running();
        let first = session.next_size();
        let second = session.next_size();
        assert_eq!(
            session.receive(ToBrowser::Picture {
                size: first,
                complete: true,
                background: [9; 3],
            }),
            Outcome::Late
        );
        assert_eq!(
            session.receive(ToBrowser::Picture {
                size: second,
                complete: false,
                background: [9; 3],
            }),
            Outcome::Copy {
                size: second,
                complete: false,
                background: [9; 3],
            }
        );
        assert!(matches!(
            session.receive(ToBrowser::Picture {
                size: second + 1,
                complete: true,
                background: [9; 3],
            }),
            Outcome::Stop(_)
        ));
        assert!(matches!(
            session.receive(ToBrowser::Title("after".into())),
            Outcome::Stop(_)
        ));
    }

    #[test]
    fn titles_and_notices_pass_once_running() {
        let mut session = running();
        assert_eq!(
            session.receive(ToBrowser::Title("Start".into())),
            Outcome::Title("Start".into())
        );
        assert_eq!(
            session.receive(ToBrowser::Notice(Notice::BrokenStructure)),
            Outcome::Notice(Notice::BrokenStructure)
        );
    }

    #[test]
    fn only_the_latest_question_may_be_answered_and_only_once() {
        let mut session = running();
        assert!(matches!(
            session.receive(ToBrowser::StillHere { number: 1 }),
            Outcome::Stop(Fault::BadMessage(_))
        ));

        let mut session = running();
        assert!(!session.waiting_for_answer());
        let first = session.next_ping();
        assert!(session.waiting_for_answer());
        assert_eq!(
            session.receive(ToBrowser::StillHere { number: first }),
            Outcome::StillHere
        );
        assert!(!session.waiting_for_answer());
        assert!(matches!(
            session.receive(ToBrowser::StillHere { number: first }),
            Outcome::Stop(Fault::BadMessage(_))
        ));

        let mut session = running();
        let first = session.next_ping();
        let second = session.next_ping();
        assert!(matches!(
            session.receive(ToBrowser::StillHere { number: first }),
            Outcome::Stop(Fault::BadMessage(_))
        ));
        let mut session = running();
        session.next_ping();
        assert!(matches!(
            session.receive(ToBrowser::StillHere { number: second + 1 }),
            Outcome::Stop(Fault::BadMessage(_))
        ));
    }

    #[test]
    fn moves_and_wheel_turns_merge_until_the_last_ones_are_answered() {
        let mut session = running();
        assert_eq!(session.motion_due(), []);
        session.wheel(100.0);
        assert_eq!(session.motion_due(), [ToPage::Wheel { y: 100.0 }]);
        session.wheel(100.0);
        session.wheel(-30.0);
        session.pointer_moved(1.0, 2.0);
        session.pointer_moved(3.0, 4.0);
        assert_eq!(session.motion_due(), []);
        assert_eq!(
            session.receive(ToBrowser::MotionHandled),
            Outcome::MotionHandled
        );
        assert_eq!(
            session.motion_due(),
            [
                ToPage::PointerMoved { x: 3.0, y: 4.0 },
                ToPage::Wheel { y: 70.0 }
            ]
        );
        // Both have to be answered before the next.
        session.wheel(5.0);
        session.receive(ToBrowser::MotionHandled);
        assert_eq!(session.motion_due(), []);
        // A key does not wait, nor does what came before it.
        assert_eq!(session.motion_now(), [ToPage::Wheel { y: 5.0 }]);
    }

    #[test]
    fn an_answer_to_input_never_sent_stops_the_page() {
        let mut session = running();
        session.wheel(1.0);
        session.motion_due();
        session.receive(ToBrowser::MotionHandled);
        assert!(matches!(
            session.receive(ToBrowser::MotionHandled),
            Outcome::Stop(Fault::BadMessage(_))
        ));
    }

    #[test]
    fn the_scroll_position_passes_once_running() {
        assert_eq!(
            running().receive(ToBrowser::Scrolled { y: 40.0 }),
            Outcome::Scrolled(40.0)
        );
    }
}
