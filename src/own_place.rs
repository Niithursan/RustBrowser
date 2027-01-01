//! Where an own-engine tab can be: a test page, a web address or words that are no
//! address. Decides what opens, what the browser's own page says when nothing
//! does, and keeps the tab's back/forward list.
//!
//! Nothing here looks a name up or asks a server for anything.

use crate::{
    diagnostics::Code,
    engine_api::WebLocation,
    navigation::{self, MAX_ADDRESS, Typed},
    settings::SearchEngine,
    test_pages,
};
use serde::{Deserialize, Serialize};
use url::Url;

/// The opening gate (decision record 0014). While this is false every build, the
/// owner's included, refuses real addresses before anything is looked up or
/// requested. A flaw that breaks one of the gate's promises turns it off first, before
/// the fix ("Shutting the opening gate again" in `SECURITY.md`). Only a pull request of
/// its own, with the evidence for each of the gate's conditions and the owner's approval,
/// may turn it on.
pub const OPENING_GATE_PASSED: bool = true;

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

/// The proxy that Windows is set to use for websites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proxy {
    /// None, or only that networks may announce one, which is not looked for.
    None,
    /// A proxy, or a script that names one.
    Set,
    /// Windows did not say.
    Unknown,
}

/// What decides whether this copy of the browser opens websites in the own engine at
/// all, whatever the address.
#[derive(Clone, Copy, Debug)]
pub struct Sites {
    /// [`OPENING_GATE_PASSED`] in every build but tests, where only a server of their own
    /// opens it.
    pub gate_passed: bool,
    /// [`BUILT`] everywhere but in tests.
    pub built: Option<u64>,
    /// The build number of the Windows it runs on, if Windows told it.
    pub windows_build: Option<u32>,
    /// Looked up again for each page.
    pub proxy: Proxy,
    /// Whether the memory of a page process can be read, shared memory included. Looked
    /// up again for each page.
    pub reads_memory: bool,
}

impl Sites {
    /// None open before the proxy and the memory were looked up.
    pub fn of_this_build(windows_build: Option<u32>) -> Sites {
        Sites {
            gate_passed: OPENING_GATE_PASSED,
            built: BUILT,
            windows_build,
            proxy: Proxy::Unknown,
            reads_memory: false,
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
        if let Some(Err(refusal)) = self.time_left(now) {
            return Some(refusal);
        }
        match self.proxy {
            // What the person relies on a proxy for would not hold.
            Proxy::Set => Some(Refusal::Proxy),
            Proxy::Unknown => Some(Refusal::ProxyUnknown),
            Proxy::None => (!self.reads_memory).then_some(Refusal::MemoryUnread),
        }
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
    /// A shipped test page, by name, and the part of it that its address names.
    TestPage {
        name: &'static str,
        part: Option<String>,
    },
    Address(WebLocation),
    /// The address of a website that had a username or password in it, without them.
    WithLogin(WebLocation),
    /// The address of a website that no engine opens, because it is too long. Without a
    /// username and password too.
    TooLong(String),
    /// What was typed when it is not an address.
    Words(String),
}

impl Place {
    /// A shipped test page as a whole.
    pub fn test_page(name: &'static str) -> Place {
        Place::TestPage { name, part: None }
    }

    /// The test page at `address`, or a part of it.
    fn any_test_page(address: &str) -> Option<Place> {
        let (name, part) = test_pages::page_and_part(address)?;
        Some(Place::TestPage { name, part })
    }

    /// Whether this is a part of the page at `shown`, or its top named as one, so that the
    /// page only has to go there.
    fn is_part_of(&self, shown: &Place) -> bool {
        // An address with a login is refused, also when it leads to the page shown.
        if std::mem::discriminant(self) != std::mem::discriminant(shown) {
            return false;
        }
        self.address().contains('#') && self.page_address() == shown.page_address()
    }

    /// Its address without the part that it names.
    fn page_address(&self) -> String {
        let address = self.address();
        let page = address.split_once('#').map(|(page, _)| page.to_owned());
        page.unwrap_or(address)
    }

    /// What was typed into the address field. Anything that is neither a website's
    /// address nor words, such as `file:`, is an error.
    pub fn typed(input: &str) -> Result<Place, String> {
        if let Some(page) = Place::any_test_page(input.trim()) {
            return Ok(page);
        }
        let input = input.trim();
        let (address, wrong) = match navigation::typed(input) {
            Ok(Typed::Words(words)) => return Ok(Place::Words(words)),
            Ok(Typed::Address(address)) => (address, None),
            // Only one with its scheme is taken for an address whatever its length.
            Err(wrong) if input.len() > MAX_ADDRESS => (input.to_owned(), Some(wrong)),
            Err(wrong) => (navigation::with_scheme(input), Some(wrong)),
        };
        match (Place::website(&address), wrong) {
            // Text that was refused never becomes an address after all: in
            // `my_name:12/secret@host.example` the path would be part of the password.
            (Some(Place::Address(_)) | None, Some(wrong)) => Err(wrong),
            // The same where an `@` is left, as in `my_name:pass@word/x@host.example`.
            (Some(Place::WithLogin(address)), Some(wrong)) if address.as_str().contains('@') => {
                Err(wrong)
            }
            (Some(place), _) => Ok(place),
            (None, None) => Err("That website address is invalid.".into()),
        }
    }

    /// The website at an address that is written out with its scheme, also if it cannot
    /// be opened there. `None` for anything else, such as the new-tab page or a mail address.
    pub fn website(address: &str) -> Option<Place> {
        if let Ok(address) = WebLocation::parse(address) {
            return Some(Place::Address(address));
        }
        let scheme = address.split_once("://")?.0;
        if !navigation::is_web(scheme) {
            return None;
        }
        let read = without_login(address)?;
        // A link's address may have been cut, so what is left of it is not to be opened.
        if address.len() > MAX_ADDRESS || read.len() > MAX_ADDRESS {
            return Some(Place::TooLong(read));
        }
        WebLocation::parse(&read).ok().map(Place::WithLogin)
    }

    /// Where a link to `address` leads from here, or what to say when it is not followed.
    /// Only a test page leads to test pages: a website opens none of the browser's own
    /// pages. A website it leads to is still asked for under every rule, like a typed one.
    pub fn linked(&self, address: &str) -> Result<Place, &'static str> {
        let test_page =
            Place::any_test_page(address).filter(|_| matches!(self, Place::TestPage { .. }));
        test_page
            .or_else(|| Place::website(address))
            .ok_or(NO_SUCH_LINKS)
    }

    /// What the address field shows for it.
    pub fn text(&self) -> String {
        match self {
            Place::TestPage { name, part: None } => test_pages::address(name),
            Place::TestPage {
                name,
                part: Some(part),
            } => format!("{}#{part}", test_pages::address(name)),
            Place::Address(address) | Place::WithLogin(address) => address.as_str().into(),
            Place::TooLong(text) | Place::Words(text) => text.clone(),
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

    /// Where a tab comes back to that is saved here. Words, and an address that had a
    /// username or password or is too long, are not written down.
    pub fn saved(&self) -> Place {
        match self {
            Place::TestPage { .. } | Place::Address(_) => self.clone(),
            _ => Place::test_page(test_pages::START),
        }
    }

    /// The tab's title while the place is refused.
    pub fn title(&self) -> String {
        match self {
            Place::Address(address) | Place::WithLogin(address) => address.host().into(),
            _ => "Not opened".into(),
        }
    }

    /// Why the own engine does not open it at `now` (seconds since 1970), if it does not.
    pub fn refusal(&self, sites: Sites, now: u64) -> Option<Refusal> {
        match self {
            Place::TestPage { .. } => None,
            Place::Address(_) => sites.refusal(now),
            Place::WithLogin(_) => Some(Refusal::Login),
            Place::TooLong(_) => Some(Refusal::TooLong),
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
            Place::TestPage { .. } => Err("Test pages open only in the own engine.".into()),
            _ => navigation::resolve(&self.text(), search),
        }
    }
}

/// What the menu of an own-engine page is about: a link on it, or the page itself. The
/// browser keeps this while the menu is open, and the toolbar only says which item was
/// chosen.
#[derive(Clone, Debug)]
pub struct PageMenu {
    page: Place,
    /// It was opened on marked text.
    marked: bool,
    link: Option<MenuLink>,
}

#[derive(Clone, Debug)]
struct MenuLink {
    place: Result<Place, &'static str>,
    /// Its address as it is copied, unless that is too long.
    copied: Option<String>,
}

/// What a [`PageMenu`] offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct MenuOffers {
    /// It is about a link.
    pub link: bool,
    /// Marked text can be copied.
    pub copies_text: bool,
    pub opens_link: bool,
    pub copies_link: bool,
    /// The link, or the page, can open in the system engine.
    pub system_engine: bool,
}

impl PageMenu {
    /// `link` is what the page process says is under the pointer. It is only shown as a link
    /// if it is an address at all.
    pub fn new(page: Place, link: Option<&str>, marked: bool) -> PageMenu {
        let link = link.and_then(|address| {
            let read = without_login(address)?;
            let is_whole = address.len() <= MAX_ADDRESS && read.len() <= MAX_ADDRESS;
            Some(MenuLink {
                place: page.linked(address),
                copied: is_whole.then_some(read),
            })
        });
        PageMenu { page, marked, link }
    }

    /// Whether it is about this page, or a link on it.
    pub fn is_of(&self, page: &Place) -> bool {
        self.page == *page
    }

    pub fn offers(&self) -> MenuOffers {
        MenuOffers {
            link: self.link.is_some(),
            copies_text: self.marked,
            opens_link: self.link().is_ok(),
            copies_link: self.link_to_copy().is_some(),
            system_engine: self.in_system_engine().is_ok(),
        }
    }

    /// Where its link leads, under the same rules as when it is followed.
    pub fn link(&self) -> Result<Place, &'static str> {
        let link = self.link.as_ref().ok_or(NO_SUCH_LINKS)?;
        link.place.clone()
    }

    pub fn link_to_copy(&self) -> Option<&str> {
        self.link.as_ref()?.copied.as_deref()
    }

    /// The address the system engine opens for its link, or for the page.
    pub fn in_system_engine(&self) -> Result<String, String> {
        let place = match &self.link {
            Some(link) => link.place.as_ref().map_err(|&why| why.to_owned())?,
            None => &self.page,
        };
        // Neither is ever words to search for.
        place.in_system_engine(SearchEngine::default())
    }
}

/// The internal identity of words that were typed, like the new-tab page's:
/// never a website address.
const WORDS: &str = "rust-browser:words";

/// The same address without a username and password; `None` for what is no address.
pub fn without_login(address: &str) -> Option<String> {
    let mut address = Url::parse(address).ok()?;
    // Both fail only for an address without a server, which has neither.
    let _ = address.set_username("");
    let _ = address.set_password(None);
    Some(address.into())
}

/// What it says of a link to anything but a page the own engine may open from there.
pub const NO_SUCH_LINKS: &str = "The own engine cannot open this link";

/// Why an address was not opened. The browser decided it, and no site or page
/// process has any say in the refusal page. The local diagnostics count each by the name
/// written here, without the address.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum Refusal {
    /// The opening gate is shut.
    #[serde(rename = "refused_gate_shut")]
    GateShut,
    /// The attack tests did not pass on this version of Windows.
    #[serde(rename = "refused_old_windows")]
    OldWindows,
    /// This public build is too old.
    #[serde(rename = "refused_expired")]
    Expired,
    /// The clock says that this public build has not been made yet.
    #[serde(rename = "refused_clock_before_build")]
    ClockBeforeBuild,
    /// Windows is set to use a proxy, or a script that names one.
    #[serde(rename = "refused_proxy")]
    Proxy,
    /// Windows did not say whether it is set to use a proxy.
    #[serde(rename = "refused_proxy_unknown")]
    ProxyUnknown,
    /// This computer cannot hold a page process to its memory limit.
    #[serde(rename = "refused_memory_unread")]
    MemoryUnread,
    /// Words were typed.
    #[serde(rename = "refused_not_an_address")]
    NotAnAddress,
    /// The address is longer than any engine takes.
    #[serde(rename = "refused_too_long")]
    TooLong,
    /// A username or password is in the address.
    #[serde(rename = "refused_login")]
    Login,
    /// A port other than 443.
    #[serde(rename = "refused_port")]
    Port,
    /// It belongs to this computer, the local network or another part of the internet that is not public.
    #[serde(rename = "refused_not_public")]
    NotPublic,
    /// The site forwards to something that is no website.
    #[serde(rename = "refused_not_a_website")]
    NotAWebsite,
    /// No encrypted connection came about, or the site was named without one and did not answer to one.
    #[serde(rename = "refused_no_https")]
    NoHttps,
    /// No server has this name, or it could not be looked up.
    #[serde(rename = "refused_name_not_found")]
    NameNotFound,
    /// The server could not be reached.
    #[serde(rename = "refused_no_connection")]
    NoConnection,
    /// Nothing came of the page for 30 seconds.
    #[serde(rename = "refused_no_answer")]
    NoAnswer,
    /// The connection ended before any text of the page had arrived.
    #[serde(rename = "refused_broke_off")]
    BrokeOff,
    /// It forwarded more than 20 times.
    #[serde(rename = "refused_too_many_redirects")]
    TooManyRedirects,
    /// It forwards, but not to one address that can be used.
    #[serde(rename = "refused_no_new_address")]
    NoNewAddress,
    /// The site sent a document, a picture or another file.
    #[serde(rename = "refused_file")]
    File,
    /// The site sent text that is not HTML.
    #[serde(rename = "refused_other_text")]
    OtherText,
    /// The site did not say that it sent a page, or not clearly.
    #[serde(rename = "refused_unclear_kind")]
    UnclearKind,
    /// It is packed in a way we did not offer.
    #[serde(rename = "refused_packing")]
    Packing,
    /// The answer breaks the rules of the web, or answers another question.
    #[serde(rename = "refused_unreadable_answer")]
    UnreadableAnswer,
    /// Today is not within the dates of its certificate.
    #[serde(rename = "refused_certificate_expired")]
    CertificateExpired,
    /// Its certificate belongs to another server.
    #[serde(rename = "refused_certificate_wrong_name")]
    CertificateWrongName,
    /// Nobody this computer trusts has issued its certificate.
    #[serde(rename = "refused_certificate_unknown_issuer")]
    CertificateUnknownIssuer,
    /// Its certificate was revoked.
    #[serde(rename = "refused_certificate_revoked")]
    CertificateRevoked,
    /// Something else is wrong with its certificate.
    #[serde(rename = "refused_certificate_other")]
    CertificateOther,
    /// The network process ended while it was asked for the page.
    #[serde(rename = "refused_network_stopped")]
    NetworkStopped,
    /// The network process could not be locked down.
    #[serde(rename = "refused_network_not_locked_down")]
    NetworkNotLockedDown,
}

/// A second line of protection stands in the way of some VPNs (decision record 0008), and
/// is never lowered to get past one.
const VPN: &str = "If you use a VPN, it may not work with the own engine.";
const BAD_CERTIFICATE: &str = "The own engine never opens a site with a bad certificate.";
const BAD_CERTIFICATE_DATE: &str = "The own engine never opens a site with a bad certificate. If the date or time of this PC is wrong, set it, then try again.";

impl Refusal {
    pub fn code(self) -> Code {
        Code::Refused(self)
    }

    pub fn page(self) -> InsteadPage {
        use WayOn::{OpenInSystemEngine, SearchInSystemEngine, TryAgain};
        let (title, reason, hint, ways): (_, _, _, &[WayOn]) = match self {
            Refusal::GateShut => (
                "The own engine does not open websites yet",
                "This build opens only the test pages that come with it.",
                "Nothing was sent to this site.",
                &[OpenInSystemEngine],
            ),
            Refusal::OldWindows => (
                "The own engine does not open websites on this Windows",
                "It needs Windows 11 or later, where its protection against harmful pages was tested.",
                "This time nothing was sent to this site.",
                &[OpenInSystemEngine],
            ),
            Refusal::Expired => (
                "This version is too old to open websites",
                "A newer version of Rust Browser is needed. For your safety, each version opens websites in the own engine for 60 days only.",
                "This time nothing was sent to this site.",
                &[OpenInSystemEngine],
            ),
            Refusal::ClockBeforeBuild => (
                "The clock of this PC is wrong",
                "It is set to a time before this version was made, so the own engine cannot tell whether a newer version is needed.",
                "This time nothing was sent to this site. Set the date and time, then try again.",
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::Proxy => (
                "The own engine cannot use your proxy yet",
                "Windows is set to use a proxy, and connecting around it could bypass something you rely on. While it is, no website opens in the own engine.",
                "This time nothing was sent to this site.",
                &[OpenInSystemEngine],
            ),
            Refusal::ProxyUnknown => (
                "The own engine could not start safely",
                "Windows did not say whether it is set to use a proxy, and connecting around one could bypass something you rely on.",
                "This time nothing was sent to this site.",
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::MemoryUnread => (
                "The own engine could not start safely",
                "Windows did not say how much memory a page uses, so the own engine could not limit it.",
                "This time nothing was sent to this site. Installing updates for Windows may help.",
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::NotAnAddress => (
                "That is not a web address",
                "The own engine cannot search, because search pages need forms.",
                "",
                &[SearchInSystemEngine],
            ),
            Refusal::TooLong => (
                "This address is too long",
                "Rust Browser opens addresses of up to 8,192 bytes.",
                "Nothing was sent to this site.",
                &[],
            ),
            Refusal::Login => (
                "The own engine cannot open this address",
                "It contains a username or password. The own engine does not send sign-in details.",
                "They are left out of the address shown here.",
                &[OpenInSystemEngine],
            ),
            Refusal::Port => (
                "The own engine cannot open this address",
                "It names a port of its own. The own engine connects only to the standard port, 443.",
                "",
                &[OpenInSystemEngine],
            ),
            Refusal::NotPublic => (
                "The own engine opens only public sites",
                "This address belongs to this computer, your own network or another one that is not public.",
                "",
                &[OpenInSystemEngine],
            ),
            Refusal::NotAWebsite => (
                "The own engine cannot open this address",
                "The site forwarded to an address that is not a website.",
                "",
                &[OpenInSystemEngine],
            ),
            Refusal::NoHttps => (
                "This site has no secure connection",
                "Rust Browser tried HTTPS, and no encrypted connection came about. The own engine opens only encrypted pages.",
                VPN,
                &[OpenInSystemEngine, TryAgain],
            ),
            Refusal::NameNotFound => (
                "This site could not be found",
                "No site answers to this name. Check the address for typing mistakes, or your internet connection.",
                VPN,
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::NoConnection => (
                "This site could not be reached",
                "No connection to its server came about.",
                VPN,
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::NoAnswer => (
                "This site is not answering",
                "Nothing came back within 30 seconds.",
                VPN,
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::BrokeOff => (
                "This page did not arrive",
                "The connection ended before anything readable had arrived.",
                "",
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::TooManyRedirects => (
                "This page keeps forwarding",
                "It forwarded more than 20 times without arriving anywhere.",
                "",
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::NoNewAddress => (
                "This page has moved, but not to a usable address",
                "The site forwarded without naming one address that the own engine can read.",
                "",
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::File => (
                "This is a file, not a page",
                "The site sent something that is not a page, such as a document or a picture. The own engine cannot show or download files.",
                "",
                &[OpenInSystemEngine],
            ),
            Refusal::OtherText => (
                "The own engine cannot show this kind of page",
                "The site sent plain text or another kind of text. The own engine opens only HTML pages for now.",
                "",
                &[OpenInSystemEngine],
            ),
            Refusal::UnclearKind => (
                "The own engine cannot show this kind of page",
                "The site did not say clearly what it sent. The own engine opens only what is said to be an HTML page.",
                "",
                &[OpenInSystemEngine],
            ),
            Refusal::Packing => (
                "This page could not be read",
                "The site packed it in a way the own engine did not ask for.",
                "",
                &[OpenInSystemEngine],
            ),
            Refusal::UnreadableAnswer => (
                "This page could not be read",
                "The site sent an answer that the own engine does not understand.",
                "",
                &[TryAgain, OpenInSystemEngine],
            ),
            // A bad certificate never offers the system engine: there a person could go on
            // past the warning.
            Refusal::CertificateExpired => (
                "This site’s certificate is not valid",
                "It has expired or is not valid yet, so nobody can tell whether this is really the site.",
                BAD_CERTIFICATE_DATE,
                &[TryAgain],
            ),
            Refusal::CertificateWrongName => (
                "This site’s certificate is not valid",
                "It does not name this site as it should, so somebody may be pretending to be this one.",
                BAD_CERTIFICATE,
                &[TryAgain],
            ),
            Refusal::CertificateUnknownIssuer => (
                "This site’s certificate is not valid",
                "It was not issued by anyone this computer trusts, so nobody can tell whether this is really the site.",
                BAD_CERTIFICATE,
                &[TryAgain],
            ),
            Refusal::CertificateRevoked => (
                "This site’s certificate was withdrawn",
                "The company that issued it has revoked it. Someone else may hold its key.",
                BAD_CERTIFICATE,
                &[TryAgain],
            ),
            Refusal::CertificateOther => (
                "This site’s certificate could not be accepted",
                "Windows does not accept it, or could not check it in time, so nobody can tell whether this is really the site.",
                BAD_CERTIFICATE,
                &[TryAgain],
            ),
            Refusal::NetworkStopped => (
                "Loading was interrupted",
                "The program that fetches websites stopped unexpectedly. Trying again starts it anew.",
                "",
                &[TryAgain, OpenInSystemEngine],
            ),
            Refusal::NetworkNotLockedDown => (
                "The own engine could not start safely",
                "The program that fetches websites could not be locked down, so nothing was fetched.",
                "Restarting Rust Browser may help.",
                &[TryAgain, OpenInSystemEngine],
            ),
        };
        InsteadPage {
            title,
            reason,
            hint,
            ways,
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

/// A button on an [`InsteadPage`] or beside a notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WayOn {
    TryAgain,
    OpenInSystemEngine,
    SearchInSystemEngine,
    /// Only beside the notice of a page that wants to forward the person: there.
    GoTo,
}

/// The most entries one tab's list holds; the oldest go first.
const MAX_ENTRIES: usize = 50;

/// One entry in a tab's list: where it is and how far to the right and down it was last
/// scrolled, in CSS pixels, if it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub place: Place,
    pub scroll: Option<[f32; 2]>,
    /// A number for the page, the same for all entries that are parts of it.
    page: u32,
    /// The jump of the page process that led to it last, if a position may still come for it.
    jump: Option<u32>,
}

/// An own-engine tab's back/forward list. The browser keeps it; a page process
/// knows only the page it shows. A place that was refused has its entry like any
/// other, so Back from its refusal page returns to the page before.
#[derive(Clone, Debug)]
pub struct History {
    /// Never empty.
    entries: Vec<Entry>,
    at: usize,
    /// The number of the page added last.
    pages: u32,
}

/// How a tab gets to where its list is after a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The page has to be loaded, also if it is the one shown.
    Load,
    /// It is a part of the page that was current before, which only has to go there.
    Jump,
}

impl History {
    /// A list of one place, at its top.
    pub fn new(place: Place) -> History {
        History {
            entries: vec![Entry {
                place,
                scroll: None,
                page: 0,
                jump: None,
            }],
            at: 0,
            pages: 0,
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

    /// The current page reported how far to the right and down it is scrolled.
    pub fn scrolled(&mut self, to: [f32; 2]) {
        self.entries[self.at].scroll = Some(to);
    }

    /// The page process counts what it says of the current entry to the jump with this number.
    /// Only one entry has a number, as a new page process starts at 0 again.
    pub fn reached_by(&mut self, jump: u32) {
        for entry in &mut self.entries {
            entry.jump.take_if(|of| *of == jump);
        }
        self.entries[self.at].jump = Some(jump);
    }

    /// The page process reported how far the entry was scrolled that this jump had led to,
    /// after the list went on to another.
    pub fn scrolled_before(&mut self, jump: u32, to: [f32; 2]) {
        let mut entries = self.entries.iter_mut();
        if let Some(entry) = entries.find(|entry| entry.jump == Some(jump)) {
            entry.scroll = Some(to);
        }
    }

    /// The current page turned out to be at this address.
    pub fn moved(&mut self, address: WebLocation) {
        let place = Place::Address(address);
        // Entries that are parts of the page asked for are none of the page that came.
        if place.page_address() != self.current().place.page_address() {
            self.pages += 1;
            self.entries[self.at].page = self.pages;
        }
        self.entries[self.at].place = place;
    }

    /// Goes to `place`, at its top or at the part it names. The entries forward of this one
    /// are forgotten; going to the place already shown adds nothing to the list.
    pub fn follow(&mut self, place: Place) -> Step {
        let is_part = place.is_part_of(&self.current().place);
        let way = if is_part { Step::Jump } else { Step::Load };
        if self.current().place == place {
            self.entries[self.at].scroll = None;
            return way;
        }
        if !is_part {
            self.pages += 1;
        }
        let page = if is_part {
            self.current().page
        } else {
            self.pages
        };
        self.entries.truncate(self.at + 1);
        self.entries.push(Entry {
            place,
            scroll: None,
            page,
            jump: None,
        });
        if self.entries.len() > MAX_ENTRIES {
            self.entries.remove(0);
        }
        self.at = self.entries.len() - 1;
        way
    }

    /// Whether there is an entry to go back to, and one to go forward to.
    pub fn ways(&self) -> (bool, bool) {
        (self.at > 0, self.at + 1 < self.entries.len())
    }

    /// Goes one entry back, if there is one.
    pub fn back(&mut self) -> Option<Step> {
        self.go(self.at.checked_sub(1)?)
    }

    /// Goes one entry forward, if there is one.
    pub fn forward(&mut self) -> Option<Step> {
        self.go(self.at + 1)
    }

    fn go(&mut self, to: usize) -> Option<Step> {
        let is_same_page = self.entries.get(to)?.page == self.current().page;
        self.at = to;
        Some(if is_same_page { Step::Jump } else { Step::Load })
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
        proxy: Proxy::None,
        reads_memory: true,
    };

    /// The same with the gate shut.
    const SHUT: Sites = Sites {
        gate_passed: false,
        ..OPEN
    };

    /// A test page scrolled this far, as [`now`] gives it.
    fn at(name: &'static str, scroll: impl Into<Option<[f32; 2]>>) -> (Place, Option<[f32; 2]>) {
        (Place::test_page(name), scroll.into())
    }

    fn now(history: &History) -> (Place, Option<[f32; 2]>) {
        let Entry { place, scroll, .. } = history.current().clone();
        (place, scroll)
    }

    /// What typing or following each of these gives, one after the other.
    #[test]
    fn a_part_of_the_page_shown_is_jumped_to() {
        let mut history = History::new(typed("https://a.example/page"));
        for (address, way) in [
            ("https://a.example/page#x", Step::Jump),
            ("https://a.example/page#", Step::Jump),
            // Jumped to again, which adds nothing.
            ("https://a.example/page#", Step::Jump),
            ("https://a.example/page#%C3%BC", Step::Jump),
            ("https://a.example/page", Step::Load),
            ("https://a.example/page?y#x", Step::Load),
            ("https://b.example/page#x", Step::Load),
            ("rust-browser:test/lists#x", Step::Load),
            ("rust-browser:test/lists#y", Step::Jump),
            ("rust-browser:test/rules#y", Step::Load),
        ] {
            let place = typed(address);
            assert_eq!(place.address(), address);
            assert_eq!(history.follow(place), way, "{address}");
        }
        assert_eq!(history.addresses().len(), 10);
        let ways: Vec<Step> = std::iter::from_fn(|| history.back()).collect();
        use Step::{Jump, Load};
        assert_eq!(ways, [Load, Jump, Load, Load, Load, Load, Jump, Jump, Jump]);
        assert_eq!(history.forward(), Some(Jump));
    }

    #[test]
    fn an_address_with_a_login_is_no_part_of_the_page_shown() {
        let mut history = History::new(typed("https://a.example/page"));
        let login = typed("https://me:secret@a.example/page#x");
        assert_eq!(history.follow(login), Step::Load);
    }

    #[test]
    fn a_page_that_moved_shares_no_entries_with_the_one_asked_for() {
        let mut history = History::new(typed("https://a.example/page"));
        history.follow(typed("https://a.example/page#x"));
        history.back();
        let moved = |address| WebLocation::parse(address).unwrap();
        history.moved(moved("https://a.example/page"));
        assert_eq!(history.forward(), Some(Step::Jump));
        history.back();
        history.moved(moved("https://a.example/new"));
        assert_eq!(history.forward(), Some(Step::Load));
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
            assert_eq!(place.refusal(SHUT, NOW), Some(Refusal::GateShut), "{input}");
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
        history.scrolled([0.0, 30.0]);
        history.moved(WebLocation::parse("https://b.example/new").unwrap());
        assert_eq!(history.current().place, typed("https://b.example/new"));
        assert_eq!(
            (history.current().scroll, history.ways()),
            (Some([0.0, 30.0]), (false, false))
        );
        let ways = Refusal::GateShut.page().ways;
        assert_eq!(ways, [WayOn::OpenInSystemEngine]);
    }

    /// The constant alone opens and shuts it.
    #[test]
    fn this_build_opens_websites_only_if_the_opening_gate_is_passed() {
        let looked_up = Sites {
            proxy: Proxy::None,
            reads_memory: true,
            ..Sites::of_this_build(Some(WINDOWS_11))
        };
        let shut = (!OPENING_GATE_PASSED).then_some(Refusal::GateShut);
        let now = BUILT.unwrap_or(NOW);
        assert_eq!(typed("https://a.example/").refusal(looked_up, now), shut);
    }

    #[test]
    fn a_late_position_goes_to_the_entry_that_was_left() {
        let page = |part: &str| typed(&format!("https://a.example/page{part}"));
        let scrolls = |history: &History| -> Vec<_> {
            let entries = history.entries.iter();
            entries.map(|entry| entry.scroll.map(|[_, y]| y)).collect()
        };
        let mut history = History::new(page(""));
        history.reached_by(0);
        for (jump, part) in [(1, "#x"), (2, "#y")] {
            assert_eq!(history.follow(page(part)), Step::Jump);
            history.reached_by(jump);
        }
        history.scrolled_before(0, [0.0, 40.0]);
        history.scrolled_before(1, [0.0, 50.0]);
        history.scrolled([0.0, 60.0]);
        assert_eq!(scrolls(&history), [Some(40.0), Some(50.0), Some(60.0)]);

        // Once gone to again, an entry takes nothing from the time before.
        assert_eq!(history.back(), Some(Step::Jump));
        history.reached_by(3);
        history.scrolled_before(1, [0.0, 7.0]);
        assert_eq!(scrolls(&history), [Some(40.0), Some(50.0), Some(60.0)]);

        // The numbers of a new page process are none of the one before.
        assert_eq!(history.follow(typed("https://b.example/")), Step::Load);
        history.reached_by(0);
        history.follow(typed("https://b.example/#z"));
        history.reached_by(1);
        history.scrolled_before(0, [0.0, 80.0]);
        assert_eq!(
            scrolls(&history),
            [Some(40.0), Some(50.0), Some(80.0), None]
        );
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
        assert_eq!(place, Place::test_page("boxes"));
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
            "https://a.example/page?x",
            "https://a.example/page?x#",
            "https://a.example/page?x#there",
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
            "https://name:word@/",
            "two words",
            "a.example",
            "",
        ] {
            assert_eq!(site.linked(address), Err(NO_SUCH_LINKS), "{address}");
        }
    }

    #[test]
    fn a_link_on_a_test_page_leads_to_test_pages_too() {
        let start = Place::test_page("start");
        let boxes = start.linked("rust-browser:test/boxes");
        assert_eq!(boxes, Ok(Place::test_page("boxes")));
        let website = start.linked("https://a.example/");
        assert_eq!(website, Ok(typed("https://a.example/")));
        let part = |name, part: &str| {
            let part = Some(part.to_owned());
            Ok(Place::TestPage { name, part })
        };
        assert_eq!(
            start.linked("rust-browser:test/start#x"),
            part("start", "x")
        );
        assert_eq!(
            start.linked("rust-browser:test/boxes#x"),
            part("boxes", "x")
        );
        for address in [
            "rust-browser:test/first",
            "rust-browser:test/first#x",
            "rust-browser:new-tab",
            "mailto:someone@a.example",
        ] {
            assert_eq!(start.linked(address), Err(NO_SUCH_LINKS), "{address}");
        }
    }

    /// What the menu for `link` on a page offers: to open it, to copy it, and the system
    /// engine.
    fn offered(page: &Place, link: &str) -> [bool; 3] {
        let offers = PageMenu::new(page.clone(), Some(link), false).offers();
        assert!(offers.link);
        [offers.opens_link, offers.copies_link, offers.system_engine]
    }

    #[test]
    fn the_menu_of_a_link_offers_what_the_rules_allow() {
        let (site, start) = (typed("https://a.example/page"), Place::test_page("start"));
        for page in [&site, &start] {
            assert_eq!(offered(page, "https://b.example/x"), [true; 3]);
            assert_eq!(offered(page, "https://localhost/"), [true; 3]);
            for address in ["mailto:someone@a.example", "javascript:alert(1)"] {
                assert_eq!(offered(page, address), [false, true, false], "{address}");
            }
            let long = format!("https://a.example/{}", "x".repeat(9000));
            assert_eq!(offered(page, &long), [true, false, false]);
        }
        assert_eq!(offered(&site, "https://a.example/page#part"), [true; 3]);
        // A test page opens in no other engine, and from no website.
        let boxes = "rust-browser:test/boxes";
        assert_eq!(offered(&start, boxes), [true, true, false]);
        assert_eq!(offered(&site, boxes), [false, true, false]);
    }

    #[test]
    fn a_menu_acts_on_the_link_without_its_password() {
        let link = Some("https://name:secret@b.example/x");
        let menu = PageMenu::new(typed("https://a.example/"), link, false);
        assert_eq!(menu.link_to_copy(), Some("https://b.example/x"));
        assert_eq!(
            menu.in_system_engine().as_deref(),
            Ok("https://b.example/x")
        );
        let refusal = menu.link().unwrap().refusal(OPEN, NOW);
        assert_eq!(refusal, Some(Refusal::Login));
        assert!(!format!("{menu:?}").contains("secret"));
    }

    #[test]
    fn the_menu_of_a_page_offers_the_system_engine_for_websites_only() {
        for (page, system_engine) in [
            (typed("https://a.example/page"), true),
            (Place::test_page("start"), false),
        ] {
            // A page process that names no address gets the page's menu.
            for (link, marked) in [(None, false), (Some("two words"), true), (Some(""), false)] {
                let menu = PageMenu::new(page.clone(), link, marked);
                assert_eq!(
                    menu.offers(),
                    MenuOffers {
                        link: false,
                        copies_text: marked,
                        opens_link: false,
                        copies_link: false,
                        system_engine,
                    }
                );
                assert!(menu.link().is_err() && menu.link_to_copy().is_none());
                let address = system_engine.then_some("https://a.example/page");
                assert_eq!(menu.in_system_engine().ok().as_deref(), address);
            }
        }
    }

    #[test]
    fn the_list_holds_websites_and_test_pages_together() {
        let mut history = History::new(Place::test_page("start"));
        for number in 0..30 {
            history.follow(typed(&format!("https://a.example/{number}")));
            history.follow(Place::test_page("boxes"));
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
            "mailto:someone@example.com",
            "https://user:secret@/",
            "rust-browser:test/first",
            "rust-browser:new-tab",
            "rust-browser:words",
        ] {
            assert!(Place::typed(input).is_err(), "{input}");
        }
    }

    /// The spec's table of buttons, each the main one first.
    #[test]
    fn each_situation_has_its_buttons() {
        use Refusal::*;
        const SYSTEM: WayOn = WayOn::OpenInSystemEngine;
        const AGAIN: WayOn = WayOn::TryAgain;
        let table: [(&[WayOn], &[Refusal]); 6] = [
            (&[SYSTEM, AGAIN], &[NoHttps]),
            (
                &[SYSTEM],
                &[
                    File,
                    OtherText,
                    UnclearKind,
                    Packing,
                    NotPublic,
                    Port,
                    Login,
                    Proxy,
                    GateShut,
                    Expired,
                    OldWindows,
                ],
            ),
            (
                &[AGAIN, SYSTEM],
                &[
                    NameNotFound,
                    NoAnswer,
                    TooManyRedirects,
                    NetworkStopped,
                    NetworkNotLockedDown,
                    // Not in the spec's table: another try may well help.
                    NoConnection,
                    BrokeOff,
                    NoNewAddress,
                    UnreadableAnswer,
                    ProxyUnknown,
                    MemoryUnread,
                    ClockBeforeBuild,
                ],
            ),
            (
                &[AGAIN],
                &[
                    CertificateExpired,
                    CertificateWrongName,
                    CertificateUnknownIssuer,
                    CertificateRevoked,
                    CertificateOther,
                ],
            ),
            (&[WayOn::SearchInSystemEngine], &[NotAnAddress]),
            // No engine opens it.
            (&[], &[TooLong]),
        ];
        let mut listed = Vec::new();
        for (ways, refusals) in table {
            for refusal in refusals {
                let page = refusal.page();
                assert_eq!(page.ways, ways, "{refusal:?}");
                assert!(!page.title.is_empty() && page.reason.ends_with('.'));
                listed.push(refusal.code());
            }
        }
        // Each is counted on its own, by a code that says no more than this.
        for (at, code) in listed.iter().enumerate() {
            assert!(!listed[..at].contains(code), "{code:?}");
            let written = serde_json::to_string(code).unwrap();
            assert!(written.starts_with("\"refused_"), "{written}");
            assert_eq!(serde_json::from_str::<Code>(&written).unwrap(), *code);
        }
    }

    #[test]
    fn a_site_that_a_vpn_may_keep_away_says_so() {
        for refusal in [
            Refusal::NameNotFound,
            Refusal::NoConnection,
            Refusal::NoAnswer,
            Refusal::NoHttps,
        ] {
            assert!(refusal.page().hint.contains("VPN"), "{refusal:?}");
        }
    }

    #[test]
    fn no_website_opens_past_a_proxy_or_without_a_memory_limit() {
        let website = typed("example.com");
        for (proxy, reads_memory, refusal) in [
            (Proxy::None, true, None),
            (Proxy::Set, true, Some(Refusal::Proxy)),
            (Proxy::Unknown, true, Some(Refusal::ProxyUnknown)),
            (Proxy::None, false, Some(Refusal::MemoryUnread)),
        ] {
            let sites = Sites {
                proxy,
                reads_memory,
                ..OPEN
            };
            assert_eq!(website.refusal(sites, NOW), refusal);
            assert_eq!(Place::test_page("boxes").refusal(sites, NOW), None);
        }
        // Until somebody has looked, none does.
        let not_looked = Sites {
            gate_passed: true,
            ..Sites::of_this_build(Some(WINDOWS_11))
        };
        assert!(website.refusal(not_looked, NOW).is_some());
    }

    #[test]
    fn a_username_or_password_is_refused_and_not_kept() {
        for (input, address) in [
            (
                "https://user:secret@example.com/a?b#c",
                "https://example.com/a?b#c",
            ),
            ("http://user@example.com:8080", "http://example.com:8080/"),
            ("user:secret@example.com", "https://example.com/"),
            ("https://:secret@example.com/", "https://example.com/"),
            // Whatever the username looks like, with `https://` or without.
            ("my_name:secret@intranet", "https://intranet/"),
            ("1name:secret@intranet", "https://intranet/"),
            ("me%40work:secret@intranet", "https://intranet/"),
            ("me@work:secret@intranet", "https://intranet/"),
            ("name:secret@intranet", "https://intranet/"),
            ("my_name:secret@host.example", "https://host.example/"),
            ("https://my_name:secret@intranet", "https://intranet/"),
        ] {
            let place = typed(input);
            assert_eq!(place.text(), address);
            assert_eq!(place.address(), address);
            assert!(!format!("{place:?}").contains("secret"));
            // Also while the gate is shut: that is what is wrong with it.
            for sites in [OPEN, Sites::of_this_build(None)] {
                assert_eq!(place.refusal(sites, NOW), Some(Refusal::Login));
            }
            let opened = place.in_system_engine(SearchEngine::Google);
            assert_eq!(opened.as_deref(), Ok(address));
        }
        let link = typed("https://a.example/").linked("https://name:word@b.example/");
        let refused = link.unwrap().refusal(OPEN, NOW);
        assert_eq!(refused, Some(Refusal::Login));
    }

    #[test]
    fn a_login_that_is_no_address_is_an_error_without_its_password() {
        for input in [
            "my_name:se/cret@host.example",
            "my_name:se?cret@host.example",
            "name:se/cret@host.example",
            // Could be read as the port and path of a server called `my_name`.
            "my_name:12/cret@host.example",
            "my_name:/cret@host.example",
            // Could be read as a login at the server `cret`, or at one called `work`.
            "my_name:se@cret/x@host.example",
            "my_name:se@cret?x@host.example",
            "me@work:12/cret@host.example",
        ] {
            let wrong = Place::typed(input).unwrap_err();
            assert!(wrong.contains("usernames or passwords"), "{input}: {wrong}");
            assert!(!wrong.contains("cret"), "{input}: {wrong}");
        }
        // Not a login: still words and an address.
        assert_eq!(typed("user@intranet"), Place::Words("user@intranet".into()));
        assert_eq!(
            typed("localhost:8080/@name").text(),
            "https://localhost:8080/@name"
        );
    }

    #[test]
    fn an_address_too_long_for_any_engine_is_refused() {
        let start = "https://a.example/";
        let long = |length: usize| format!("{start}{}", "x".repeat(length - start.len()));
        assert_eq!(typed(&long(8192)).refusal(OPEN, NOW), None);
        // Short as typed, but each of these letters is written with six bytes.
        let grows = format!("{start}{}", "\u{e9}".repeat(2000));
        for address in [long(8193), grows] {
            let place = typed(&address);
            assert_eq!(place.refusal(OPEN, NOW), Some(Refusal::TooLong));
            assert!(place.text().len() > 8192);
            assert!(place.in_system_engine(SearchEngine::Google).is_err());
            let link = Place::test_page("start").linked(&address);
            assert!(matches!(link, Ok(Place::TooLong(_))));
        }
        // Neither is the password of one kept, wherever its length comes from.
        let long_login = format!("https://name:{}@a.example/", "secret".repeat(1500));
        let long_path = long(9000).replace("//", "//name:secret@");
        let grows = format!("https://name:secret@a.example/{}", "\u{e9}".repeat(2000));
        for address in [long_login, long_path, grows] {
            for place in [
                typed(&address),
                Place::test_page("start").linked(&address).unwrap(),
            ] {
                assert!(!format!("{place:?}").contains("secret"));
                assert!(place.text().starts_with("https://a.example/"));
                assert!(place.refusal(OPEN, NOW).is_some());
            }
        }
        // Not everything long is an address.
        assert!(Place::typed(&"x".repeat(9000)).is_err());
    }

    #[test]
    fn a_refused_place_has_its_entry_in_the_list() {
        let mut history = History::new(Place::test_page("start"));
        history.scrolled([15.0, 120.0]);
        history.follow(typed("example.com"));
        assert_eq!(history.ways(), (true, false));
        // Typed again, the same address adds nothing.
        history.follow(typed("https://example.com"));
        history.follow(typed("two words"));
        assert!(history.back().is_some());
        assert_eq!(history.current().place, typed("example.com"));
        assert!(history.back().is_some());
        assert_eq!(now(&history), at("start", [15.0, 120.0]));
        assert!(history.back().is_none());
        assert!(history.forward().is_some());
        assert_eq!(history.current().place, typed("example.com"));
    }

    #[test]
    fn back_and_forward_return_to_the_last_scroll_position() {
        let mut history = History::new(Place::test_page("start"));
        assert_eq!(history.ways(), (false, false));
        assert!(history.back().is_none() && history.forward().is_none());
        history.scrolled([15.0, 120.0]);
        history.follow(Place::test_page("boxes"));
        assert_eq!(now(&history), at("boxes", None));
        history.scrolled([0.0, 300.0]);
        assert!(history.back().is_some());
        assert_eq!(now(&history), at("start", [15.0, 120.0]));
        assert_eq!(history.ways(), (false, true));
        history.scrolled([0.0, 40.0]);
        assert!(history.forward().is_some());
        assert_eq!(now(&history), at("boxes", [0.0, 300.0]));
        assert!(history.back().is_some());
        assert_eq!(now(&history), at("start", [0.0, 40.0]));
    }

    #[test]
    fn following_a_link_forgets_the_pages_forward() {
        let mut history = History::new(Place::test_page("start"));
        history.follow(Place::test_page("boxes"));
        history.back();
        history.follow(Place::test_page("rules"));
        assert_eq!(history.ways(), (true, false));
        history.back();
        assert_eq!(history.current().place, Place::test_page("start"));
    }

    #[test]
    fn a_link_to_the_same_page_goes_to_its_top_and_adds_nothing() {
        let mut history = History::new(Place::test_page("start"));
        history.follow(Place::test_page("boxes"));
        history.back();
        history.scrolled([0.0, 90.0]);
        history.follow(Place::test_page("start"));
        assert_eq!(now(&history), at("start", None));
        assert_eq!(history.ways(), (false, true));
    }

    #[test]
    fn the_list_keeps_the_latest_fifty_pages() {
        let mut history = History::new(Place::test_page("rules"));
        for _ in 0..60 {
            history.follow(Place::test_page("boxes"));
            history.follow(Place::test_page("start"));
        }
        let mut steps = 0;
        while history.back().is_some() {
            steps += 1;
        }
        assert_eq!(steps, 49);
        assert_eq!(history.current().place, Place::test_page("boxes"));
    }
}
