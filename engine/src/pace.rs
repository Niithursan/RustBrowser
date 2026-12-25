//! How long a piece of loading work may go on. Loading is cut into pieces so that
//! whoever loads a page can do something else in between, such as answer the browser.

use std::time::{Duration, Instant};

/// Asking the time takes longer than the smallest steps of work.
const STEPS_BETWEEN_LOOKS: u32 = 16;

/// The time left for one piece of work.
#[derive(Debug)]
pub struct Pace {
    /// `None` for work that is done in one go.
    until: Option<Instant>,
    /// Steps between two looks at the clock, and those left before the next one.
    every: u32,
    left: u32,
    started: bool,
    over: bool,
}

/// How a piece of work ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// There is more to do.
    More,
    /// It cannot go on before something arrives, or before it is time to show more.
    Waiting,
    Done,
}

impl Pace {
    /// Never over.
    pub fn unlimited() -> Pace {
        Pace {
            until: None,
            every: STEPS_BETWEEN_LOOKS,
            left: STEPS_BETWEEN_LOOKS,
            started: false,
            over: false,
        }
    }

    /// Over after about this long, or after one step when that is no time at all.
    pub fn within(time: Duration) -> Pace {
        let every = if time.is_zero() {
            0
        } else {
            STEPS_BETWEEN_LOOKS
        };
        Pace {
            until: Instant::now().checked_add(time),
            every,
            left: every,
            ..Pace::unlimited()
        }
    }

    /// Whether the piece of work ends before the next step. Asked once before every
    /// step, as it counts them; the first is always allowed, so that work gets on.
    pub fn ends_before_step(&mut self) -> bool {
        if self.started && self.left > 0 {
            self.left -= 1;
            return self.over;
        }
        self.left = self.every;
        self.ends_before_long_step()
    }

    /// The same before a step that takes much longer than a look at the clock.
    pub fn ends_before_long_step(&mut self) -> bool {
        if !std::mem::replace(&mut self.started, true) {
            return false;
        }
        self.over = self.over || self.until.is_some_and(|until| Instant::now() >= until);
        self.over
    }
}
