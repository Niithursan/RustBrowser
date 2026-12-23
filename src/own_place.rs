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

/// When this public build was made, in seconds since 1970 (UTC); `None` in a build
/// from source. The release workflow gives it as `RUST_BROWSER_PUBLIC_RELEASE`, which
/// is also what makes a build public, so none is without its time.
pub const BUILT: Option<u64> = match option_env!("RUST_BROWSER_PUBLIC_RELEASE") {
    Some(seconds) => Some(build_time(seconds)),
    None => None,
};

/// Fails the build on anything but a time in seconds after this was written
/// (2026-12-23); milliseconds and a bare `1` are none.
const fn build_time(seconds: &str) -> u64 {
    match u64::from_str_radix(seconds, 10) {
        Ok(time) if time >= 1_797_984_000 && time < 10_000_000_000 => time,
        _ => panic!("RUST_BROWSER_PUBLIC_RELEASE has to be the time of the build in seconds"),
    }
}

const DAY: u64 = 24 * 60 * 60;
/// How long a public build opens websites. There is no updater, so whoever does not
/// update would otherwise read strangers' pages with known flaws for years.
const OPENS_FOR: u64 = 60 * DAY;
/// The last part of [`OPENS_FOR`], in which a notice says that it ends.
const NOTICE_FOR: u64 = 14 * DAY;

/// The build number of the first Windows 11. The attack tests passed on Windows 11
/// and on nothing before it. Later versions need no new test, because the lockdown is
/// confirmed at every start.
const OLDEST_WINDOWS: u32 = 22_000;

/// What decides whether this copy of the browser opens websites in the own engine at
/// all, whatever the address.
#[derive(Clone, Copy, Debug)]
pub struct Sites {
    /// [`OPENING_GATE_PASSED`] in every build but a test with a server of its own.
    pub gate_passed: bool,
    /// [`BUILT`] everywhere but in tests.
    pub built: Option<u64>,
    /// The build number of the Windows it runs on, if Windows told it.
    pub windows_build: Option<u32>,
}

impl Sites {
    pub fn of_this_build(windows_build: Option<u32>) -> Sites {
        Sites {
            gate_passed: OPENING_GATE_PASSED,
            built: BUILT,
            windows_build,
        }
    }

    /// Why no website opens at `now` (seconds since 1970, by the PC's clock).
    fn refusal(self, now: u64) -> Option<Refusal> {
        if !self.gate_passed {
            return Some(Refusal::GateShut);
        }
        // Before the build's age, because a newer version would not help here.
        if self
            .windows_build
            .is_none_or(|build| build < OLDEST_WINDOWS)
        {
            return Some(Refusal::OldWindows);
        }
        self.time_left(now)?.err()
    }

    /// How long this public build still opens websites, never zero; `None` without an end.
    fn time_left(self, now: u64) -> Option<Result<u64, Refusal>> {
        let built = self.built?;
        Some(match now.checked_sub(built) {
            // The clock is wrong, so nobody knows how old this build is.
            None => Err(Refusal::ClockBeforeBuild),
            Some(age) if age < OPENS_FOR => Ok(OPENS_FOR - age),
            Some(_) => Err(Refusal::Expired),
        })
    }
}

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

    /// Where a link to `address` leads from here, or what to say when it is not followed.
    /// Only a test page leads to test pages: a website opens none of the browser's own
    /// pages. A website it leads to is still asked for under every rule, like a typed one.
    pub fn linked(&self, address: &str) -> Result<Place, &'static str> {
        let same_page = self.address();
        let same_page = same_page.split('#').next();
        if matches!(address.split_once('#'), Some((page, _)) if Some(page) == same_page) {
            return Err(NO_PARTS);
        }
        let test_page = test_pages::name(address).filter(|_| matches!(self, Place::TestPage(_)));
        match test_page {
            Some(name) => Ok(Place::TestPage(name)),
            None => WebLocation::parse(address)
                .map(Place::Address)
                .map_err(|_| NO_SUCH_LINKS),
        }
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

    /// Why the own engine does not open it at `now` (seconds since 1970), if it does not.
    pub fn refusal(&self, sites: Sites, now: u64) -> Option<Refusal> {
        match self {
            Place::TestPage(_) => None,
            Place::Address(_) => sites.refusal(now),
            Place::Words(_) => Some(Refusal::NotAnAddress),
        }
    }

    /// What to say beside a website during the last days in which this build opens any.
    pub fn expiry_notice(&self, sites: Sites, now: u64) -> Option<String> {
        if !matches!(self, Place::Address(_)) || sites.refusal(now).is_some() {
            return None;
        }
        let left = sites.time_left(now)?.ok()?;
        let days = left.div_ceil(DAY);
        let unit = if days == 1 { "day" } else { "days" };
        (left <= NOTICE_FOR).then(|| {
            format!(
                "This version stops opening websites in the own engine in {days} {unit}. Install a newer version of Rust Browser."
            )
        })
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

/// What the browser says of a link to another part of the page it is on (issue #228).
pub const NO_PARTS: &str = "The own engine cannot jump to a part of a page yet";
/// What it says of a link to anything but a page the own engine may open from there.
pub const NO_SUCH_LINKS: &str = "The own engine does not follow this kind of link";

/// Why an address was not opened. The browser decided it, and no site or page
/// process has any say in the refusal page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The opening gate is shut.
    GateShut,
    /// The attack tests did not pass on this version of Windows.
    OldWindows,
    /// This public build is too old.
    Expired,
    /// The clock says that this public build has not been made yet.
    ClockBeforeBuild,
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
            Refusal::OldWindows => InsteadPage {
                title: "The own engine does not open websites on this Windows",
                reason: "It needs Windows 11 or later, where its protection against harmful pages was tested.",
                hint: "This time nothing was sent to this site.",
                ways: &[WayOn::OpenInSystemEngine],
            },
            Refusal::Expired => InsteadPage {
                title: "This version is too old to open websites",
                reason: "A newer version of Rust Browser is needed. For your safety, each version opens websites in the own engine for 60 days only.",
                hint: "This time nothing was sent to this site.",
                ways: &[WayOn::OpenInSystemEngine],
            },
            Refusal::ClockBeforeBuild => InsteadPage {
                title: "The clock of this PC is wrong",
                reason: "It is set to a time before this version was made, so the own engine cannot tell whether a newer version is needed.",
                hint: "This time nothing was sent to this site. Set the date and time, then try again.",
                ways: &[WayOn::TryAgain, WayOn::OpenInSystemEngine],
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

    /// 2027-01-15, 08:00 UTC.
    const NOW: u64 = 1_800_000_000;
    const WINDOWS_11: u32 = 22_000;
    /// A build from source with the gate open, on Windows 11.
    const OPEN: Sites = Sites {
        gate_passed: true,
        built: None,
        windows_build: Some(WINDOWS_11),
    };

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
                place.refusal(Sites::of_this_build(Some(WINDOWS_11)), NOW),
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
        assert_eq!(place.refusal(OPEN, NOW), None);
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
    fn only_a_time_in_seconds_makes_a_public_build() {
        assert_eq!(build_time("1800000000"), NOW);
        for wrong in ["", "1", "yes", "2027-01-15", "1800000000000", "-1800000000"] {
            assert!(
                std::panic::catch_unwind(|| build_time(wrong)).is_err(),
                "{wrong}"
            );
        }
    }

    /// The release workflow and CI run this with `RUST_BROWSER_PUBLIC_RELEASE` set as for
    /// the public build itself.
    #[test]
    #[ignore = "Requires RUST_BROWSER_PUBLIC_RELEASE"]
    fn a_public_build_has_its_time_and_no_switch() {
        let built = BUILT.expect("not a public build");
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        assert!(now.abs_diff(built) < DAY, "built at {built}, now {now}");
        assert_eq!(Sites::of_this_build(None).built, Some(built));
        let has_switch = test_pages::AVAILABLE;
        assert!(!has_switch);
    }

    #[test]
    fn a_public_build_stops_opening_websites_after_60_days() {
        let website = typed("example.com");
        let public = Sites {
            built: Some(NOW),
            ..OPEN
        };
        let ends = NOW + 60 * DAY;
        for (now, refusal) in [
            (0, Some(Refusal::ClockBeforeBuild)),
            (NOW - 1, Some(Refusal::ClockBeforeBuild)),
            (NOW, None),
            (ends - DAY, None),
            (ends - 1, None),
            (ends, Some(Refusal::Expired)),
            (ends + DAY, Some(Refusal::Expired)),
            (u64::MAX, Some(Refusal::Expired)),
        ] {
            assert_eq!(website.refusal(public, now), refusal, "at {now}");
        }
        // A build from source never does.
        for now in [0, ends, u64::MAX] {
            assert_eq!(website.refusal(OPEN, now), None);
            assert_eq!(website.expiry_notice(OPEN, now), None);
        }
        assert_eq!(Refusal::Expired.page().ways, [WayOn::OpenInSystemEngine]);
        // Once the clock is set, trying again works.
        assert_eq!(
            Refusal::ClockBeforeBuild.page().ways,
            [WayOn::TryAgain, WayOn::OpenInSystemEngine]
        );
        assert!(Refusal::Expired.page().reason.contains("newer version"));
    }

    #[test]
    fn a_notice_counts_down_the_last_14_days() {
        let website = typed("example.com");
        let public = Sites {
            built: Some(NOW),
            ..OPEN
        };
        let ends = NOW + 60 * DAY;
        for (now, left) in [
            (NOW - 1, None),
            (NOW, None),
            (ends - 14 * DAY - 1, None),
            (ends - 14 * DAY, Some("in 14 days")),
            (ends - 13 * DAY - 1, Some("in 14 days")),
            (ends - 13 * DAY, Some("in 13 days")),
            (ends - DAY - 1, Some("in 2 days")),
            (ends - DAY, Some("in 1 day.")),
            (ends - 1, Some("in 1 day.")),
            (ends, None),
        ] {
            let notice = website.expiry_notice(public, now);
            assert_eq!(notice.is_some(), left.is_some(), "at {now}: {notice:?}");
            let has_days = left.is_none_or(|left| notice.as_ref().unwrap().contains(left));
            assert!(has_days, "at {now}: {notice:?}");
        }
        // Not where websites do not open anyway, and not for words.
        let last_day = ends - 1;
        for shut in [
            Sites {
                gate_passed: false,
                ..public
            },
            Sites {
                windows_build: None,
                ..public
            },
        ] {
            assert_eq!(website.expiry_notice(shut, last_day), None);
        }
        assert_eq!(typed("two words").expiry_notice(public, last_day), None);
    }

    #[test]
    fn websites_open_only_on_windows_11_and_later() {
        let website = typed("example.com");
        for (build, opens) in [
            (None, false),
            // The last Windows 10 and Windows Server 2022.
            (Some(19_045), false),
            (Some(20_348), false),
            (Some(21_999), false),
            (Some(22_000), true),
            (Some(26_300), true),
        ] {
            let sites = Sites {
                windows_build: build,
                ..OPEN
            };
            let refusal = (!opens).then_some(Refusal::OldWindows);
            assert_eq!(website.refusal(sites, NOW), refusal, "{build:?}");
        }
        // A newer version would not help there.
        let expired_too = Sites {
            built: Some(NOW - 61 * DAY),
            windows_build: Some(19_045),
            ..OPEN
        };
        assert_eq!(website.refusal(expired_too, NOW), Some(Refusal::OldWindows));
        let page = Refusal::OldWindows.page();
        assert_eq!(page.ways, [WayOn::OpenInSystemEngine]);
        assert!(page.reason.contains("Windows 11"));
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
            assert_eq!(place.refusal(OPEN, NOW), Some(Refusal::NotAnAddress));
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
        // Whatever keeps websites shut.
        for sites in [
            Sites::of_this_build(None),
            Sites {
                built: Some(NOW - 1000 * DAY),
                windows_build: Some(19_045),
                ..OPEN
            },
        ] {
            assert_eq!(place.refusal(sites, NOW), None);
            assert_eq!(place.expiry_notice(sites, NOW), None);
        }
        assert_eq!(place.address(), "rust-browser:test/boxes");
        assert!(place.in_system_engine(SearchEngine::Google).is_err());
    }

    #[test]
    fn a_link_on_a_website_leads_to_websites_only() {
        let site = typed("https://a.example/page?x#here");
        for address in [
            "https://a.example/next",
            "https://b.example/",
            "http://b.example/",
            // The same page without a part of it is opened again.
            "https://a.example/page?x",
            "https://a.example/page?y#here",
            // Refused later, with a page that says so.
            "https://localhost/",
            "https://a.example:8443/",
        ] {
            assert_eq!(site.linked(address), Ok(typed(address)), "{address}");
        }
        for address in [
            "rust-browser:test/start",
            "RUST-BROWSER:test/start",
            "rust-browser:new-tab",
            "rust-browser:words",
            "mailto:someone@a.example",
            "javascript:alert(1)",
            "data:text/html,x",
            "file:///C:/test",
            "about:blank",
            "ftp://a.example/",
            "https://name:word@a.example/",
            "two words",
            "a.example",
            "",
        ] {
            assert_eq!(site.linked(address), Err(NO_SUCH_LINKS), "{address}");
        }
        for address in [
            "https://a.example/page?x#",
            "https://a.example/page?x#there",
        ] {
            assert_eq!(site.linked(address), Err(NO_PARTS), "{address}");
        }
    }

    #[test]
    fn a_link_on_a_test_page_leads_to_test_pages_too() {
        let start = Place::TestPage("start");
        let boxes = start.linked("rust-browser:test/boxes");
        assert_eq!(boxes, Ok(Place::TestPage("boxes")));
        let website = start.linked("https://a.example/");
        assert_eq!(website, Ok(typed("https://a.example/")));
        assert_eq!(start.linked("rust-browser:test/start#x"), Err(NO_PARTS));
        for address in [
            "rust-browser:test/first",
            "rust-browser:test/boxes#x",
            "rust-browser:new-tab",
            "mailto:someone@a.example",
        ] {
            assert_eq!(start.linked(address), Err(NO_SUCH_LINKS), "{address}");
        }
    }

    #[test]
    fn the_list_holds_websites_and_test_pages_together() {
        let mut history = History::new(Place::TestPage("start"));
        for number in 0..30 {
            history.follow(typed(&format!("https://a.example/{number}")));
            history.follow(Place::TestPage("boxes"));
        }
        let addresses = history.addresses();
        assert_eq!(addresses.len(), 50);
        assert_eq!(addresses[0], "https://a.example/5");
        assert_eq!(addresses[49], "rust-browser:test/boxes");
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
