//! How often titles are told to the toolbar and saved with the session.
//!
//! A page may change its title as often as it likes. Each tab always has its latest one;
//! only passing it on takes turns, and what waits for its turn is passed on by itself.

use rust_browser::tabs::TabId;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// One turn each `every`, of which up to `at_once` can be saved up.
#[derive(Debug)]
pub struct Pace {
    pub every: Duration,
    pub at_once: u32,
}

/// For each window. A page that opens changes its title twice within moments.
pub const TITLES_TOLD: Pace = Pace {
    every: Duration::from_millis(250),
    at_once: 4,
};

/// For the whole session, when nothing but titles changed.
pub const TITLES_SAVED: Pace = Pace {
    every: Duration::from_secs(5),
    at_once: 1,
};

/// Whose turn it is by a [`Pace`].
#[derive(Debug)]
pub struct Turns {
    pace: &'static Pace,
    /// When as many turns are saved up as can be.
    full_at: Option<Instant>,
    /// Something was turned down and nothing has taken its place since.
    waits: bool,
}

impl Turns {
    pub fn new(pace: &'static Pace) -> Self {
        Self {
            pace,
            full_at: None,
            waits: false,
        }
    }

    /// Takes a turn if there is one. Otherwise something waits from now on.
    pub fn take(&mut self, now: Instant) -> bool {
        self.waits = self.next().is_some_and(|next| next > now);
        if !self.waits {
            let from = self.full_at.map_or(now, |full_at| full_at.max(now));
            self.full_at = Some(from + self.pace.every);
        }
        !self.waits
    }

    /// What waited is no longer needed.
    pub fn nothing_waits(&mut self) {
        self.waits = false;
    }

    /// When what waits has its turn, if anything does.
    pub fn due(&self) -> Option<Instant> {
        self.next().filter(|_| self.waits)
    }

    /// Whether something waited and its turn has come. It waits no longer then: the caller
    /// asks for the turn again if it is still needed.
    pub fn has_come(&mut self, now: Instant) -> bool {
        let has_come = self.due().is_some_and(|due| due <= now);
        if has_come {
            self.waits = false;
        }
        has_come
    }

    /// From when on there is a turn.
    fn next(&self) -> Option<Instant> {
        self.full_at?
            .checked_sub(self.pace.every * self.pace.at_once.saturating_sub(1))
    }
}

/// The titles that a window's toolbar shows for its tabs.
#[derive(Debug)]
pub struct ToldTitles {
    titles: HashMap<TabId, String>,
    pub turns: Turns,
}

impl Default for ToldTitles {
    fn default() -> Self {
        Self {
            titles: HashMap::new(),
            turns: Turns::new(&TITLES_TOLD),
        }
    }
}

impl ToldTitles {
    /// The titles to tell now for these tabs, in their order: the latest ones if there is
    /// a turn for them, else those told last. A new tab's title needs no turn.
    pub fn tell<'a>(
        &mut self,
        tabs: impl Iterator<Item = (TabId, &'a str)> + Clone,
        now: Instant,
    ) -> Vec<String> {
        let has_changed = tabs
            .clone()
            .any(|(id, title)| self.titles.get(&id).is_some_and(|told| told != title));
        if !has_changed {
            self.turns.nothing_waits();
        }
        let is_latest = !has_changed || self.turns.take(now);
        let mut before = std::mem::take(&mut self.titles);
        tabs.map(|(id, title)| {
            let told = before.remove(&id).filter(|_| !is_latest);
            let told = told.unwrap_or_else(|| title.to_owned());
            self.titles.insert(id, told.clone());
            told
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACE: Pace = Pace {
        every: Duration::from_millis(100),
        at_once: 3,
    };

    fn after(start: Instant, milliseconds: u64) -> Instant {
        start + Duration::from_millis(milliseconds)
    }

    #[test]
    fn turns_come_a_few_at_once_and_then_one_by_one() {
        let start = Instant::now();
        let mut turns = Turns::new(&PACE);
        let taken: Vec<u64> = (0..1000)
            .filter(|at| turns.take(after(start, *at)))
            .collect();
        assert_eq!(
            taken,
            [0, 1, 2, 100, 200, 300, 400, 500, 600, 700, 800, 900]
        );
        // Not more are saved up, however long nothing happens.
        let taken = (0..50).filter(|at| turns.take(after(start, 60_000 + at)));
        assert_eq!(taken.count(), 3);
    }

    #[test]
    fn what_waits_has_its_turn_once() {
        let start = Instant::now();
        let mut turns = Turns::new(&TITLES_SAVED);
        assert!(turns.take(start));
        assert_eq!(turns.due(), None);
        assert!(!turns.take(after(start, 1)));
        assert_eq!(turns.due(), Some(start + TITLES_SAVED.every));
        assert!(!turns.has_come(after(start, 4999)));
        assert!(turns.has_come(after(start, 5000)));
        // Nothing asked for the turn again.
        assert_eq!(turns.due(), None);
        assert!(!turns.has_come(after(start, 6000)));
        assert!(turns.take(after(start, 6000)));
        assert!(!turns.take(after(start, 6001)));
        turns.nothing_waits();
        assert_eq!(turns.due(), None);
    }

    #[test]
    fn the_last_title_is_told_and_other_tabs_do_not_wait() {
        let start = Instant::now();
        let mut told = ToldTitles::default();
        assert_eq!(told.tell([(1, "0")].into_iter(), start), ["0"]);
        for title in ["1", "2", "3", "4"] {
            assert_eq!(told.tell([(1, title)].into_iter(), start), [title]);
        }
        assert_eq!(told.tell([(1, "5")].into_iter(), start), ["4"]);
        // Tabs keep their own titles when they move, and a new one has its title at once.
        let tabs = [(2, "New tab"), (1, "6")];
        assert_eq!(told.tell(tabs.into_iter(), start), ["New tab", "4"]);
        let due = told.turns.due().unwrap();
        assert_eq!(due, start + TITLES_TOLD.every);
        assert!(told.turns.has_come(due));
        assert_eq!(told.tell(tabs.into_iter(), due), ["New tab", "6"]);
        assert_eq!(told.turns.due(), None);
        // A title that is back to the one told has nothing to wait for.
        assert_eq!(told.tell([(1, "7")].into_iter(), due), ["6"]);
        assert_eq!(told.tell([(1, "6")].into_iter(), due), ["6"]);
        assert_eq!(told.turns.due(), None);
    }
}
