//! Where an own-engine tab can be: a test page, a web address or words that are no
//! address. Decides what opens, what the browser's own page says when nothing
//! does, and keeps the tab's back/forward list.
//!
//! Nothing here looks a name up or asks a server for anything.

use crate::{
    engine_api::WebLocation,
    navigation::{self, Typed},
    settings::SearchEngine,
    test_pages,
};
use serde::Serialize;

/// The opening gate (decision record 0014). While this is false every build, the
/// owner's included, refuses real addresses before anything is looked up or
/// requested. Only a pull request of its own, with the evidence for each of the
/// gate's conditions and the owner's approval, may turn it on.
pub const OPENING_GATE_PASSED: bool = false;

/// Where an own-engine tab was asked to go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// A shipped test page, by name.
    TestPage(&'static str),
    Address(WebLocation),
    /// What was typed when it is not an address.
    Words(String),
}

impl Place {
    /// What was typed into the address field. An address the browser opens in no
    /// engine, such as `file:` or one with a password in it, is an error.
    pub fn typed(input: &str) -> Result<Place, String> {
        if let Some(name) = test_pages::name(input.trim()) {
            return Ok(Place::TestPage(name));
        }
        Ok(match navigation::typed(input)? {
            Typed::Address(address) => {
                Place::Address(WebLocation::parse(&address).map_err(|e| e.to_string())?)
            }
            Typed::Words(words) => Place::Words(words),
        })
    }

    /// What the address field shows for it.
    pub fn text(&self) -> String {
        match self {
            Place::TestPage(name) => test_pages::address(name),
            Place::Address(address) => address.as_str().into(),
            Place::Words(words) => words.clone(),
        }
    }

    /// Its address, for whatever keeps or compares addresses. Words have none,
    /// so that nothing takes them for a website.
    pub fn address(&self) -> String {
        match self {
            Place::Words(_) => WORDS.into(),
            _ => self.text(),
        }
    }

    /// The tab's title while the place is refused.
    pub fn title(&self) -> String {
        match self {
            Place::Address(address) => address.host().into(),
            _ => "Not opened".into(),
        }
    }

    /// Why the own engine does not open it, if it does not. `opens_sites` is
    /// [`OPENING_GATE_PASSED`] in every build but a test with a server of its own.
    pub fn refusal(&self, opens_sites: bool) -> Option<Refusal> {
        match self {
            Place::TestPage(_) => None,
            Place::Address(_) => (!opens_sites).then_some(Refusal::GateShut),
            Place::Words(_) => Some(Refusal::NotAnAddress),
        }
    }

    /// The address the system engine opens for it: a search for words. A test page
    /// has none, because no other engine can open one.
    pub fn in_system_engine(&self, search: SearchEngine) -> Result<String, String> {
        match self {
            Place::TestPage(_) => Err("Test pages open only in the own engine.".into()),
            _ => navigation::resolve(&self.text(), search),
        }
    }
}

/// The internal identity of words that were typed, like the new-tab page's:
/// never a website address.
const WORDS: &str = "rust-browser:words";

/// Why an address was not opened. The browser decided it, and no site or page
/// process has any say in the refusal page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The opening gate is shut.
    GateShut,
    /// Words were typed.
    NotAnAddress,
    /// The rules forbid it, no page came, or this computer cannot hold a page process to
    /// its memory limit. Which of these it was is not said yet (issue #218).
    NotLoaded,
}

impl Refusal {
    pub fn page(self) -> InsteadPage {
        match self {
            Refusal::GateShut => InsteadPage {
                title: "The own engine does not open websites yet",
                reason: "This build opens only the test pages that come with it.",
                hint: "Nothing was sent to this site.",
                ways: &[WayOn::OpenInSystemEngine],
            },
            Refusal::NotAnAddress => InsteadPage {
                title: "That is not a web address",
                reason: "The own engine cannot search, because search pages need forms.",
                hint: "",
                ways: &[WayOn::SearchInSystemEngine],
            },
            // Not the way to the system engine: the reason may be a bad certificate, and
            // there a person could go on past the warning.
            Refusal::NotLoaded => InsteadPage {
                title: "This page could not be opened",
                reason: "The own engine could not load a page from this address.",
                hint: "",
                ways: &[WayOn::TryAgain],
            },
        }
    }
}

/// What the browser itself shows in an own-engine tab instead of a page: a
/// refusal page or a stopped page. All of it is the browser's own text; the
/// address is shown beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct InsteadPage {
    pub title: &'static str,
    pub reason: &'static str,
    /// Empty when there is nothing more to say.
    pub hint: &'static str,
    /// Its buttons, the main one first.
    pub ways: &'static [WayOn],
}

/// A button on an [`InsteadPage`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WayOn {
    TryAgain,
    OpenInSystemEngine,
    SearchInSystemEngine,
}

/// The most entries one tab's list holds; the oldest go first.
const MAX_ENTRIES: usize = 50;

/// One entry in a tab's list: where it is and how far down it was last
/// scrolled, in CSS pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub place: Place,
    pub scroll: f32,
}

/// An own-engine tab's back/forward list. The browser keeps it; a page process
/// knows only the page it shows. A place that was refused has its entry like any
/// other, so Back from its refusal page returns to the page before.
#[derive(Clone, Debug)]
pub struct History {
    /// Never empty.
    entries: Vec<Entry>,
    at: usize,
}

impl History {
    /// A list of one place, at its top.
    pub fn new(place: Place) -> History {
        History {
            entries: vec![Entry { place, scroll: 0.0 }],
            at: 0,
        }
    }

    pub fn current(&self) -> &Entry {
        &self.entries[self.at]
    }

    /// Every address in it, the oldest first.
    pub fn addresses(&self) -> Vec<String> {
        let entries = self.entries.iter();
        entries.map(|entry| entry.place.address()).collect()
    }

    /// The current page reported how far down it is scrolled.
    pub fn scrolled(&mut self, y: f32) {
        self.entries[self.at].scroll = y;
    }

    /// The current page turned out to be at this address.
    pub fn moved(&mut self, address: WebLocation) {
        self.entries[self.at].place = Place::Address(address);
    }

    /// Goes to `place` at its top. The entries forward of this one are
    /// forgotten; going to the place already shown adds nothing to the list.
    pub fn follow(&mut self, place: Place) {
        if self.current().place == place {
            self.scrolled(0.0);
            return;
        }
        self.entries.truncate(self.at + 1);
        self.entries.push(Entry { place, scroll: 0.0 });
        if self.entries.len() > MAX_ENTRIES {
            self.entries.remove(0);
        }
        self.at = self.entries.len() - 1;
    }

    /// Whether there is an entry to go back to, and one to go forward to.
    pub fn ways(&self) -> (bool, bool) {
        (self.at > 0, self.at + 1 < self.entries.len())
    }

    /// Goes one entry back, if there is one.
    pub fn back(&mut self) -> bool {
        let (back, _) = self.ways();
        self.at -= usize::from(back);
        back
    }

    /// Goes one entry forward, if there is one.
    pub fn forward(&mut self) -> bool {
        let (_, forward) = self.ways();
        self.at += usize::from(forward);
        forward
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(input: &str) -> Place {
        Place::typed(input).unwrap()
    }

    fn at(name: &'static str, scroll: f32) -> Entry {
        let place = Place::TestPage(name);
        Entry { place, scroll }
    }

    #[test]
    fn a_typed_address_is_refused_while_the_gate_is_shut() {
        for (input, address, host) in [
            ("example.com", "https://example.com/", "example.com"),
            (
                " https://a.example/b?c#d ",
                "https://a.example/b?c#d",
                "a.example",
            ),
            (
                "http://127.0.0.1:8080/x",
                "http://127.0.0.1:8080/x",
                "127.0.0.1",
            ),
            ("localhost:8080", "https://localhost:8080/", "localhost"),
        ] {
            let place = typed(input);
            assert_eq!(
                place.refusal(OPENING_GATE_PASSED),
                Some(Refusal::GateShut),
                "{input}"
            );
            assert_eq!(place.text(), address);
            assert_eq!(place.address(), address);
            assert_eq!(place.title(), host);
            assert_eq!(
                place.in_system_engine(SearchEngine::Google).as_deref(),
                Ok(address)
            );
        }
        // Where the gate is open it is asked for, and becomes what it turns out to be.
        let place = typed("http://a.example/old");
        assert_eq!(place.refusal(true), None);
        let mut history = History::new(place);
        history.scrolled(30.0);
        history.moved(WebLocation::parse("https://b.example/new").unwrap());
        assert_eq!(history.current().place, typed("https://b.example/new"));
        assert_eq!(
            (history.current().scroll, history.ways()),
            (30.0, (false, false))
        );
        let ways = Refusal::GateShut.page().ways;
        assert_eq!(ways, [WayOn::OpenInSystemEngine]);
    }

    #[test]
    fn typed_words_offer_a_search_in_the_system_engine() {
        for (input, search) in [
            (
                " rust web browser ",
                "https://duckduckgo.com/?q=rust+web+browser",
            ),
            ("rust", "https://duckduckgo.com/?q=rust"),
        ] {
            let place = typed(input);
            assert_eq!(place, Place::Words(input.trim().into()));
            assert_eq!(place.refusal(true), Some(Refusal::NotAnAddress));
            assert_eq!(place.text(), input.trim());
            assert_eq!(
                place.in_system_engine(SearchEngine::DuckDuckGo).as_deref(),
                Ok(search)
            );
            // Nothing may take the words for a website, as "https://rust/".
            assert!(!navigation::allowed(&place.address()));
            assert!(navigation::address(&place.address()).is_err());
        }
        let ways = Refusal::NotAnAddress.page().ways;
        assert_eq!(ways, [WayOn::SearchInSystemEngine]);
    }

    #[test]
    fn a_typed_test_page_opens() {
        let place = typed(" rust-browser:test/boxes ");
        assert_eq!(place, Place::TestPage("boxes"));
        assert_eq!(place.refusal(false), None);
        assert_eq!(place.address(), "rust-browser:test/boxes");
        assert!(place.in_system_engine(SearchEngine::Google).is_err());
    }

    #[test]
    fn what_no_engine_opens_is_an_error() {
        for input in [
            "",
            "  ",
            "javascript:alert(1)",
            "file:///C:/test",
            "https://user:secret@example.com/",
            "rust-browser:test/first",
            "rust-browser:new-tab",
            "rust-browser:words",
        ] {
            assert!(Place::typed(input).is_err(), "{input}");
        }
    }

    #[test]
    fn a_refused_place_has_its_entry_in_the_list() {
        let mut history = History::new(Place::TestPage("start"));
        history.scrolled(120.0);
        history.follow(typed("example.com"));
        assert_eq!(history.ways(), (true, false));
        // Typed again, the same address adds nothing.
        history.follow(typed("https://example.com"));
        history.follow(typed("two words"));
        assert!(history.back());
        assert_eq!(history.current().place, typed("example.com"));
        assert!(history.back());
        assert_eq!(*history.current(), at("start", 120.0));
        assert!(!history.back());
        assert!(history.forward());
        assert_eq!(history.current().place, typed("example.com"));
    }

    #[test]
    fn back_and_forward_return_to_the_last_scroll_position() {
        let mut history = History::new(Place::TestPage("start"));
        assert_eq!(history.ways(), (false, false));
        assert!(!history.back() && !history.forward());
        history.scrolled(120.0);
        history.follow(Place::TestPage("boxes"));
        assert_eq!(*history.current(), at("boxes", 0.0));
        history.scrolled(300.0);
        assert!(history.back());
        assert_eq!(*history.current(), at("start", 120.0));
        assert_eq!(history.ways(), (false, true));
        history.scrolled(40.0);
        assert!(history.forward());
        assert_eq!(*history.current(), at("boxes", 300.0));
        assert!(history.back());
        assert_eq!(*history.current(), at("start", 40.0));
    }

    #[test]
    fn following_a_link_forgets_the_pages_forward() {
        let mut history = History::new(Place::TestPage("start"));
        history.follow(Place::TestPage("boxes"));
        history.back();
        history.follow(Place::TestPage("rules"));
        assert_eq!(history.ways(), (true, false));
        history.back();
        assert_eq!(history.current().place, Place::TestPage("start"));
    }

    #[test]
    fn a_link_to_the_same_page_goes_to_its_top_and_adds_nothing() {
        let mut history = History::new(Place::TestPage("start"));
        history.follow(Place::TestPage("boxes"));
        history.back();
        history.scrolled(90.0);
        history.follow(Place::TestPage("start"));
        assert_eq!(*history.current(), at("start", 0.0));
        assert_eq!(history.ways(), (false, true));
    }

    #[test]
    fn the_list_keeps_the_latest_fifty_pages() {
        let mut history = History::new(Place::TestPage("rules"));
        for _ in 0..60 {
            history.follow(Place::TestPage("boxes"));
            history.follow(Place::TestPage("start"));
        }
        let mut steps = 0;
        while history.back() {
            steps += 1;
        }
        assert_eq!(steps, 49);
        assert_eq!(history.current().place, Place::TestPage("boxes"));
    }
}
