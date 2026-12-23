//! Whose turn it is among the own-engine tabs whose page processes sent something, and
//! the network process.
//!
//! Windows hands out the browser's events before the mouse, the keyboard and timers, so a
//! process that goes on sending would keep those waiting for as long as it likes. So
//! each is looked at once, and again only when nothing else waits.

use rust_browser::tabs::TabId;

/// Whose process sent something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sender {
    Tab(TabId),
    /// The one that fetches for all tabs.
    Network,
}

#[derive(Default)]
pub struct OwnLooks {
    /// Looked at since nothing else waited.
    had: Vec<Sender>,
    /// Those of them that sent more since.
    put_off: Vec<Sender>,
}

impl OwnLooks {
    /// Whether this one may be looked at now. If not, it is put off: the caller has to ask
    /// again after a moment, in which everything else has its turn. That answer is yes,
    /// because while a window is moved or sized [`OwnLooks::nothing_else_waits`] never
    /// comes: Windows runs a loop of its own then.
    pub fn may_look(&mut self, sender: Sender) -> bool {
        if let Some(at) = self.put_off.iter().position(|id| *id == sender) {
            self.put_off.swap_remove(at);
            return true;
        }
        let first = !self.had.contains(&sender);
        let list = if first {
            &mut self.had
        } else {
            &mut self.put_off
        };
        list.push(sender);
        first
    }

    /// Everything else had its turn. Gives those that were put off, to look at now.
    pub fn nothing_else_waits(&mut self) -> Vec<Sender> {
        self.had.clear();
        std::mem::take(&mut self.put_off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_that_goes_on_sending_waits_and_another_does_not() {
        let (flooding, other) = (Sender::Tab(1), Sender::Network);
        let mut looks = OwnLooks::default();
        assert!(looks.may_look(flooding));
        assert!(!looks.may_look(flooding));
        assert!(looks.may_look(other));
        assert_eq!(looks.nothing_else_waits(), [flooding]);
        assert!(looks.may_look(flooding));
    }

    #[test]
    fn while_a_window_is_sized_a_tab_put_off_has_every_second_turn() {
        let mut looks = OwnLooks::default();
        let turns = [(); 5].map(|()| looks.may_look(Sender::Tab(1)));
        assert_eq!(turns, [true, false, true, false, true]);
        assert!(looks.nothing_else_waits().is_empty());
    }
}
