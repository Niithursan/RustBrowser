//! The own engine's test pages: pages written by this project that ship with the
//! browser and are the only pages an own-engine tab opens.
//!
//! A test page's address is `rust-browser:test/<name>`. It is an internal
//! identity like the new-tab page's: never a website address, never handed to
//! the system engine.

/// Whether this build offers the own engine: only on Windows, and never in a
/// public release. The release workflow builds public releases with
/// `RUST_BROWSER_PUBLIC_RELEASE` set, which leaves out the switch, the Menu
/// item and own-engine tabs.
pub const AVAILABLE: bool = cfg!(windows) && option_env!("RUST_BROWSER_PUBLIC_RELEASE").is_none();

/// The start of every test page's address.
pub const PREFIX: &str = "rust-browser:test/";

/// The page the Menu item "Own engine test pages" opens.
pub const START: &str = "start";

/// Every test page that ships, by name.
pub const NAMES: [&str; 11] = [
    START, "article", "boxes", "broken", "flexbox", "forms", "lists", "long", "magazine",
    "pictures", "rules",
];

/// The address of the test page `name`.
pub fn address(name: &str) -> String {
    format!("{PREFIX}{name}")
}

/// The name of the test page at `address`, if it is exactly a shipped test
/// page's address.
pub fn name(address: &str) -> Option<&'static str> {
    let wanted = address.strip_prefix(PREFIX)?;
    NAMES.into_iter().find(|name| *name == wanted)
}

/// The most pages one tab's list holds; the oldest go first.
const MAX_ENTRIES: usize = 50;

/// One page in a tab's list: its name and how far down it was last scrolled,
/// in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub name: &'static str,
    pub scroll: f32,
}

/// An own-engine tab's back/forward list. The browser keeps it; a page process
/// knows only the page it shows.
#[derive(Clone, Debug)]
pub struct History {
    /// Never empty.
    entries: Vec<Entry>,
    at: usize,
}

impl History {
    /// A list of one page, `name`, at its top.
    pub fn new(name: &'static str) -> History {
        History {
            entries: vec![Entry { name, scroll: 0.0 }],
            at: 0,
        }
    }

    pub fn current(&self) -> Entry {
        self.entries[self.at]
    }

    /// The current page reported how far down it is scrolled.
    pub fn scrolled(&mut self, y: f32) {
        self.entries[self.at].scroll = y;
    }

    /// Goes to page `name` at its top. The pages forward of this one are
    /// forgotten; going to the page already shown adds nothing to the list.
    pub fn follow(&mut self, name: &'static str) {
        if self.current().name == name {
            self.scrolled(0.0);
            return;
        }
        self.entries.truncate(self.at + 1);
        self.entries.push(Entry { name, scroll: 0.0 });
        if self.entries.len() > MAX_ENTRIES {
            self.entries.remove(0);
        }
        self.at = self.entries.len() - 1;
    }

    /// Whether there is a page to go back to, and one to go forward to.
    pub fn ways(&self) -> (bool, bool) {
        (self.at > 0, self.at + 1 < self.entries.len())
    }

    /// Goes one page back, if there is one.
    pub fn back(&mut self) -> bool {
        let (back, _) = self.ways();
        self.at -= usize::from(back);
        back
    }

    /// Goes one page forward, if there is one.
    pub fn forward(&mut self) -> bool {
        let (_, forward) = self.ways();
        self.at += usize::from(forward);
        forward
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(name: &'static str, scroll: f32) -> Entry {
        Entry { name, scroll }
    }

    #[test]
    fn back_and_forward_return_to_the_last_scroll_position() {
        let mut history = History::new("start");
        assert_eq!(history.ways(), (false, false));
        assert!(!history.back() && !history.forward());
        history.scrolled(120.0);
        history.follow("boxes");
        assert_eq!(history.current(), at("boxes", 0.0));
        history.scrolled(300.0);
        assert!(history.back());
        assert_eq!(history.current(), at("start", 120.0));
        assert_eq!(history.ways(), (false, true));
        history.scrolled(40.0);
        assert!(history.forward());
        assert_eq!(history.current(), at("boxes", 300.0));
        assert!(history.back());
        assert_eq!(history.current(), at("start", 40.0));
    }

    #[test]
    fn following_a_link_forgets_the_pages_forward() {
        let mut history = History::new("start");
        history.follow("boxes");
        history.back();
        history.follow("rules");
        assert_eq!(history.ways(), (true, false));
        history.back();
        assert_eq!(history.current().name, "start");
    }

    #[test]
    fn a_link_to_the_same_page_goes_to_its_top_and_adds_nothing() {
        let mut history = History::new("start");
        history.follow("boxes");
        history.back();
        history.scrolled(90.0);
        history.follow("start");
        assert_eq!(history.current(), at("start", 0.0));
        assert_eq!(history.ways(), (false, true));
    }

    #[test]
    fn the_list_keeps_the_latest_fifty_pages() {
        let mut history = History::new("rules");
        for _ in 0..60 {
            history.follow("boxes");
            history.follow("start");
        }
        let mut steps = 0;
        while history.back() {
            steps += 1;
        }
        assert_eq!(steps, 49);
        assert_eq!(history.current().name, "boxes");
    }

    #[test]
    fn only_shipped_pages_have_addresses() {
        for page in NAMES {
            assert_eq!(name(&address(page)), Some(page));
        }
        for other in [
            "rust-browser:test/",
            "rust-browser:test/first",
            "rust-browser:test/start/",
            "rust-browser:test/START",
            "rust-browser:test/start?x",
            "rust-browser:new-tab",
            "https://example.com/",
            " rust-browser:test/start",
        ] {
            assert_eq!(name(other), None, "{other}");
        }
    }

    #[test]
    fn a_test_page_is_never_a_website_address() {
        for page in NAMES {
            assert!(crate::navigation::address(&address(page)).is_err());
            assert!(!crate::navigation::allowed(&address(page)));
        }
    }
}
