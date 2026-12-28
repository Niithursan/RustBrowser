//! What own-engine tabs load from real websites: the one network process of the running
//! browser profile, and for each tab the rules that decide what it is asked for.
//!
//! [`Fetching`] is shared by all tabs. A tab that opens a real site takes a [`SiteLoads`]
//! and keeps it while it shows one; the first request starts the network process, and the
//! process ends with the last `SiteLoads`. Test pages have none.
//!
//! The rules (`request_rules::Loader`) decide everything here, and the network process
//! only does what they say. What it says about a request goes back to them, and a page
//! process gets what they pass on ([`ForPage`]), never why a file is missing. Why there is
//! no page becomes a [`Refusal`], which the browser shows on its own page.
//!
//! The rules also keep some files in memory for the tab's next pages on the same site, which
//! then cause no request.
//!
//! When the network process ends, whatever is still loading fails, and nothing more is
//! asked for by the pages that were loading: only another page starts a new process.
use page_bridge::{
    host::{FileId, Wanted},
    message::{self, FilePart, Sent},
    network::host::{Asked, Event, Network, Stop},
    windows::Launcher,
};
use request_rules::{
    self as rules, Answer, CertificateProblem, Connections, End, Failure, Impossible, Load, Loader,
    OtherKind, Part, Reason, Request, RequestId, Rules, Step, Text,
};
use rust_browser::own_place::{self, Refusal};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use web_address::WebAddress;

type Wake = Arc<dyn Fn() + Send + Sync>;

/// The network process, if one runs, and who asked it for what.
#[derive(Clone)]
pub struct Fetching(Rc<RefCell<Shared>>);

struct Shared {
    network: Network,
    /// What calls [`Fetching::pump`].
    wake: Wake,
    /// The tabs that show real sites, by a number of their own.
    tabs: HashMap<u64, Listening>,
    next_tab: u64,
    asked: HashMap<Asked, (u64, RequestId)>,
    /// Why the last network process ended, for tests.
    #[cfg(test)]
    stopped: Option<Stop>,
}

struct Listening {
    wake: Wake,
    /// Not taken by the tab yet. The network process sends no more than there is room for
    /// until the tab has used it.
    heard: Vec<(RequestId, Heard)>,
    /// Whether the tab's page has asked the network process that runs for anything.
    has_asked: bool,
    /// Why that one has ended since, if it has. It comes after everything in `heard`.
    ended: Option<Refusal>,
}

/// What a tab hears of a request.
enum Heard {
    Answered(Result<Answer, Failure>),
    Arrived(Asked, Result<Option<Vec<u8>>, Failure>),
}

/// How long what was put off waits, so that everything else has its turn.
const PUT_OFF: Duration = Duration::from_millis(10);

impl Fetching {
    /// Starts nothing yet. `wake` is called, also from other threads, whenever
    /// [`Fetching::pump`] has something to do.
    pub fn new(wake: Wake) -> Fetching {
        Fetching(Rc::new(RefCell::new(Shared {
            network: Network::new(Arc::clone(&wake)),
            wake,
            tabs: HashMap::new(),
            next_tab: 0,
            asked: HashMap::new(),
            #[cfg(test)]
            stopped: None,
        })))
    }

    /// Hands what the network process said to the tabs that asked, and wakes them.
    pub fn pump(&self) {
        self.0.borrow_mut().hand_out();
    }

    /// Puts [`Fetching::pump`] off: `wake` is called again in a moment.
    pub fn wake_later(&self) {
        let shared = self.0.borrow();
        if shared.network.is_running() {
            shared.network.wake_later();
        } else {
            wake_after(&shared.wake, PUT_OFF);
        }
    }

    /// Calls `look` with the network process's side, for tests.
    #[cfg(test)]
    pub fn with_network<R>(&self, look: impl FnOnce(&Network) -> R) -> R {
        look(&self.0.borrow().network)
    }

    /// Why the last network process ended by itself, for tests.
    #[cfg(test)]
    pub fn stopped(&self) -> Option<Stop> {
        self.0.borrow().stopped.clone()
    }
}

impl Shared {
    fn hand_out(&mut self) {
        for event in self.network.pump() {
            let (asked, heard, is_last) = match event {
                Event::Answered(asked, answer) => {
                    let is_last = answer.is_err();
                    (asked, Heard::Answered(answer), is_last)
                }
                Event::Arrived(asked, contents) => {
                    let is_last = !matches!(contents, Ok(Some(_)));
                    (asked, Heard::Arrived(asked, contents), is_last)
                }
                Event::Ended(stop) => {
                    self.ended(stop);
                    continue;
                }
            };
            // A tab that stopped a request, or is gone, wants nothing of it.
            let Some(&(tab, id)) = self.asked.get(&asked) else {
                continue;
            };
            if is_last {
                self.asked.remove(&asked);
            }
            if let Some(tab) = self.tabs.get_mut(&tab) {
                tab.heard.push((id, heard));
            }
        }
        let tabs = self.tabs.values();
        for tab in tabs.filter(|tab| tab.ended.is_some() || !tab.heard.is_empty()) {
            (tab.wake)();
        }
    }

    /// The network process has ended, and every request under way was heard to fail. A
    /// page that never asked it for anything can still ask the next one.
    fn ended(&mut self, stop: Stop) {
        let why = match stop {
            Stop::Lockdown(_) => Refusal::NetworkNotLockedDown,
            _ => Refusal::NetworkStopped,
        };
        #[cfg(test)]
        {
            self.stopped = Some(stop);
        }
        for tab in self.tabs.values_mut() {
            if std::mem::take(&mut tab.has_asked) {
                tab.ended = Some(why);
            }
        }
    }
}

/// Calls `wake` after this time. False if that cannot be done.
fn wake_after(wake: &Wake, wait: Duration) -> bool {
    let wake = Arc::clone(wake);
    let thread = thread::Builder::new().name("own engine wait".to_owned());
    let started = thread.spawn(move || {
        thread::sleep(wait);
        wake();
    });
    started.is_ok()
}

/// What a tab does with its page process, in this order.
#[derive(Debug)]
pub enum ForPage {
    /// The page is there, from this address in the end.
    Open {
        address: WebAddress,
        sent: Sent,
        /// What the server answered with, which the page process is not told.
        status: u16,
        /// Where a header of the answer would forward the page to, which it is not told either.
        forwards_to: Option<String>,
    },
    Contents(Vec<u8>),
    /// The page's contents end here, which may not have been all of them.
    End(End),
    /// There is no page to show.
    Nothing(NoPage),
    File(FileId, FilePart),
    /// This file is missing. The reason is for the browser alone.
    NoFile(FileId, Reason),
}

/// Why there is no page.
#[derive(Debug, PartialEq, Eq)]
pub struct NoPage {
    pub why: Refusal,
    /// Where the site forwarded to, if it is not the address that was asked for.
    pub forwarded_to: Option<String>,
}

impl NoPage {
    /// `asked` is the address that was opened, `at` the one that gave no page and
    /// `network` why the network process ended, if it did.
    fn of(reason: Reason, asked: &WebAddress, at: &WebAddress, network: Option<Refusal>) -> NoPage {
        let forwarded = asked != at;
        let why = match reason {
            Reason::Refused(refusal) => refused(refusal, forwarded),
            Reason::Failed(Failure::ProcessEnded) => network.unwrap_or(Refusal::NetworkStopped),
            Reason::Failed(failure) => failed(failure, at.scheme() == "http"),
            // Only files are.
            Reason::TooLarge | Reason::TooMuch => Refusal::UnreadableAnswer,
        };
        NoPage {
            why,
            forwarded_to: own_place::without_login(at.as_str()).filter(|_| forwarded),
        }
    }
}

fn refused(refusal: rules::Refusal, forwarded: bool) -> Refusal {
    match refusal {
        rules::Refusal::Scheme => Refusal::NotAWebsite,
        rules::Refusal::Login => Refusal::Login,
        rules::Refusal::Port => Refusal::Port,
        // The address asked for may be one that can be opened.
        rules::Refusal::TooLong if forwarded => Refusal::NoNewAddress,
        rules::Refusal::TooLong => Refusal::TooLong,
        rules::Refusal::LocalName | rules::Refusal::NotPublic => Refusal::NotPublic,
        rules::Refusal::NoNewAddress => Refusal::NoNewAddress,
        rules::Refusal::TooManyRedirects => Refusal::TooManyRedirects,
        rules::Refusal::NotHtml(OtherKind::Unclear) => Refusal::UnclearKind,
        rules::Refusal::NotHtml(OtherKind::Text) => Refusal::OtherText,
        rules::Refusal::NotHtml(OtherKind::File) => Refusal::File,
        rules::Refusal::Packing => Refusal::Packing,
        rules::Refusal::NotAsked
        // Only files are refused for these.
        | rules::Refusal::NotCss
        | rules::Refusal::NotFound
        | rules::Refusal::NotPicture
        | rules::Refusal::KeptBack => Refusal::UnreadableAnswer,
    }
}

/// `named_http`: the address was named without encryption, so that its site may have
/// none.
fn failed(failure: Failure, named_http: bool) -> Refusal {
    match failure {
        Failure::NoConnection if named_http => Refusal::NoHttps,
        Failure::Encryption => Refusal::NoHttps,
        Failure::NameNotFound => Refusal::NameNotFound,
        Failure::NotPublic => Refusal::NotPublic,
        Failure::NoConnection => Refusal::NoConnection,
        Failure::NoAnswer | Failure::FellSilent => Refusal::NoAnswer,
        Failure::Certificate(problem) => match problem {
            CertificateProblem::Expired => Refusal::CertificateExpired,
            CertificateProblem::WrongName => Refusal::CertificateWrongName,
            CertificateProblem::UnknownIssuer => Refusal::CertificateUnknownIssuer,
            CertificateProblem::Revoked => Refusal::CertificateRevoked,
            CertificateProblem::Other => Refusal::CertificateOther,
        },
        Failure::BadAnswer | Failure::LongHeaders | Failure::Request => Refusal::UnreadableAnswer,
        Failure::BrokeOff | Failure::KeptConnectionEnded | Failure::Ended => Refusal::BrokeOff,
        Failure::ProcessEnded => Refusal::NetworkStopped,
    }
}

/// What one tab loads while it shows real sites. Its requests, its connections and what is
/// remembered of them end with it.
pub struct SiteLoads {
    shared: Fetching,
    tab: u64,
    wake: Wake,
    loader: Loader,
    /// Those that the site shown, or asked for, uses.
    connections: Option<Connections>,
    under_way: HashMap<RequestId, Asked>,
    /// To be asked for once a busy server's wait is over.
    waiting: Vec<Waiting>,
    files: HashMap<rules::FileId, FileId>,
    /// The page asked for last.
    asked: Option<WebAddress>,
    /// Whether it is there.
    has_page: bool,
    /// Why the network process ended that it was asked of.
    ended: Option<Refusal>,
    /// Files of a page before it, which are not loaded any more.
    too_late: Vec<FileId>,
}

struct Waiting {
    until: Instant,
    id: RequestId,
    connections: Connections,
    request: Request,
}

impl SiteLoads {
    /// `wake` is called, also from other threads, whenever [`SiteLoads::go_on`] has
    /// something to do.
    pub fn new(shared: &Fetching, wake: Wake) -> SiteLoads {
        let mut inner = shared.0.borrow_mut();
        inner.next_tab += 1;
        let tab = inner.next_tab;
        let listening = Listening {
            wake: Arc::clone(&wake),
            heard: Vec::new(),
            has_asked: false,
            ended: None,
        };
        inner.tabs.insert(tab, listening);
        drop(inner);
        SiteLoads {
            shared: shared.clone(),
            tab,
            wake,
            loader: Loader::new(Rules::new(env!("CARGO_PKG_VERSION"))),
            connections: None,
            under_way: HashMap::new(),
            waiting: Vec::new(),
            files: HashMap::new(),
            asked: None,
            has_page: false,
            ended: None,
            too_late: Vec::new(),
        }
    }

    /// Asks for a page in place of the one before, whose requests end.
    pub fn open(&mut self, address: &WebAddress, load: Load) {
        self.forget_page();
        self.asked = Some(address.clone());
        self.loader.open(address, load, Instant::now());
    }

    /// Asks for no page any more; the requests of the last one end.
    pub fn leave(&mut self) {
        self.forget_page();
        self.loader.leave();
    }

    fn forget_page(&mut self) {
        // All of it is about that page, and the next one has asked for nothing yet.
        self.hear();
        if let Some(tab) = self.shared.0.borrow_mut().tabs.get_mut(&self.tab) {
            tab.has_asked = false;
        }
        let files = self.files.drain().map(|(_, file)| file);
        self.too_late.extend(files);
        self.has_page = false;
        self.ended = None;
    }

    /// Loads nothing more for the page; what has arrived stays.
    pub fn cut_off(&mut self) {
        self.loader.cut_off(Failure::Ended);
    }

    /// The page process wants this file for the page it has. That can still be the one
    /// before the page asked for, for which nothing is loaded any more.
    pub fn want(&mut self, wanted: &Wanted) -> Result<(), Impossible> {
        if !self.has_page {
            self.too_late.push(wanted.file);
            return Ok(());
        }
        let kind = match wanted.kind {
            message::FileKind::StyleSheet => rules::FileKind::StyleSheet,
            message::FileKind::Picture => rules::FileKind::Picture,
        };
        let file = self.loader.want(&wanted.address, kind)?;
        self.files.insert(file, wanted.file);
        Ok(())
    }

    /// Tells the rules what the network process said, has it do what they say next, and
    /// gives what the page process gets.
    pub fn go_on(&mut self, launcher: &Launcher) -> Vec<ForPage> {
        let (heard, ended) = self.hear();
        let mut cut_off = ended.is_some();
        self.ended = self.ended.or(ended);
        for (id, heard) in heard {
            let told = match heard {
                Heard::Answered(answer) => {
                    if answer.is_err() {
                        self.under_way.remove(&id);
                    }
                    let answer = answer.as_ref().map_err(|failure| *failure);
                    self.loader.answered(id, answer)
                }
                Heard::Arrived(asked, contents) => {
                    match &contents {
                        Ok(Some(_)) => self.shared.0.borrow_mut().network.used(asked),
                        _ => drop(self.under_way.remove(&id)),
                    }
                    let piece = contents.as_ref().map(Option::as_deref);
                    self.loader.arrived(id, piece.map_err(|failure| *failure))
                }
            };
            if told == Err(Impossible) {
                let network = &mut self.shared.0.borrow_mut().network;
                network.impossible("something about a request that the rules find impossible");
                cut_off = true;
                break;
            }
        }
        // Before the next steps, so that nothing that failed with the process is asked of
        // a new one.
        if cut_off {
            self.loader.cut_off(Failure::ProcessEnded);
        }
        let too_late = self.too_late.drain(..);
        let mut for_page: Vec<ForPage> = too_late
            .map(|file| ForPage::File(file, FilePart::Missing))
            .collect();
        while let Some(step) = self.loader.next_step() {
            for_page.extend(self.take(step, launcher));
        }
        self.ask_after_waiting(launcher);
        for_page
    }

    /// Puts [`SiteLoads::go_on`] off: `wake` is called again in a moment.
    pub fn wake_later(&self) {
        wake_after(&self.wake, PUT_OFF);
    }

    /// What the tab has not heard yet, and why the network process has ended after it, if
    /// it has.
    fn hear(&mut self) -> (Vec<(RequestId, Heard)>, Option<Refusal>) {
        let tabs = &mut self.shared.0.borrow_mut().tabs;
        let Some(tab) = tabs.get_mut(&self.tab) else {
            return (Vec::new(), None);
        };
        let ended = tab.ended.take();
        (std::mem::take(&mut tab.heard), ended)
    }

    fn take(&mut self, step: Step, launcher: &Launcher) -> Option<ForPage> {
        match step {
            Step::Ask {
                id,
                connections,
                request,
                wait,
            } => {
                // From before the waking is set up, so that it never comes too early.
                let until = Instant::now() + wait;
                if wait.is_zero() || !wake_after(&self.wake, wait) {
                    self.ask(launcher, id, connections, request);
                } else {
                    self.waiting.push(Waiting {
                        until,
                        id,
                        connections,
                        request,
                    });
                }
                None
            }
            Step::End(id) => {
                self.waiting.retain(|waiting| waiting.id != id);
                if let Some(asked) = self.under_way.remove(&id) {
                    let shared = &mut *self.shared.0.borrow_mut();
                    shared.asked.remove(&asked);
                    shared.network.stop(asked);
                }
                None
            }
            Step::Page {
                text,
                status,
                forwards_to,
            } => {
                self.has_page = true;
                let (address, sent) = opening(text);
                Some(ForPage::Open {
                    address,
                    sent,
                    status,
                    forwards_to: forwards_to.map(|to| to.as_str().to_owned()),
                })
            }
            Step::PageContents(piece) => Some(ForPage::Contents(piece)),
            Step::PageEnd(end) => Some(ForPage::End(end)),
            Step::NoPage { reason, at } => {
                let asked = self.asked.as_ref().unwrap_or(&at);
                let no_page = NoPage::of(reason, asked, &at, self.ended);
                Some(ForPage::Nothing(no_page))
            }
            Step::File(file, part) => self.file(file, part),
        }
    }

    fn file(&mut self, file: rules::FileId, part: Part) -> Option<ForPage> {
        let is_last = matches!(part, Part::Whole | Part::Missing(_));
        let of_page = self.files.get(&file).copied();
        if is_last {
            self.files.remove(&file);
        }
        let part = match part {
            Part::StyleSheet(text) => {
                let (address, sent) = opening(text);
                let address = address.as_str().to_owned();
                FilePart::StyleSheet { address, sent }
            }
            Part::Contents(piece) => FilePart::Contents(piece),
            Part::Whole => FilePart::Whole,
            Part::Missing(why) => return Some(ForPage::NoFile(of_page?, why)),
        };
        Some(ForPage::File(of_page?, part))
    }

    fn ask(
        &mut self,
        launcher: &Launcher,
        id: RequestId,
        connections: Connections,
        request: Request,
    ) {
        let shared = &mut *self.shared.0.borrow_mut();
        if !shared.network.is_running() {
            // That the last one ended is not to be taken for the end of the next.
            shared.hand_out();
        }
        match shared.tabs.get_mut(&self.tab) {
            Some(tab) if tab.ended.is_none() => tab.has_asked = true,
            // This page was loading from it, and is about to be cut off.
            _ => return,
        }
        let before = self.connections.replace(connections);
        if let Some(before) = before.filter(|before| *before != connections) {
            // The tab has left that site.
            shared.network.forget(before);
        }
        let asked = shared.network.ask(launcher, connections, request);
        shared.asked.insert(asked, (self.tab, id));
        self.under_way.insert(id, asked);
    }

    /// Asks for what a busy server wanted to be asked for later, if it is time.
    fn ask_after_waiting(&mut self, launcher: &Launcher) {
        let now = Instant::now();
        let due = self.waiting.extract_if(.., |waiting| waiting.until <= now);
        for due in due.collect::<Vec<_>>() {
            self.ask(launcher, due.id, due.connections, due.request);
        }
    }
}

impl Drop for SiteLoads {
    fn drop(&mut self) {
        let shared = &mut *self.shared.0.borrow_mut();
        shared.tabs.remove(&self.tab);
        shared.asked.retain(|_, (tab, _)| *tab != self.tab);
        if let Some(connections) = self.connections {
            shared.network.forget(connections);
        }
        if shared.tabs.is_empty() {
            shared.network.close();
        }
    }
}

/// What a page process is told of a page or style sheet before its contents.
fn opening(text: Text) -> (WebAddress, Sent) {
    let sent = Sent {
        encoding: text.charset,
        gzip: text.gzip,
    };
    (text.address, sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(address: &str) -> WebAddress {
        WebAddress::parse(address).unwrap()
    }

    /// Why this address shows no page, when it did not forward anywhere.
    fn why(address: &str, reason: Reason) -> Refusal {
        let address = read(address);
        let none = NoPage::of(reason, &address, &address, None);
        assert_eq!(none.forwarded_to, None);
        none.why
    }

    const SITE: &str = "https://a.example/";

    #[test]
    fn a_failure_says_what_happened() {
        use rust_browser::own_place::Refusal::*;
        for (failure, refusal) in [
            (Failure::NameNotFound, NameNotFound),
            (Failure::NotPublic, NotPublic),
            (Failure::NoConnection, NoConnection),
            (Failure::NoAnswer, NoAnswer),
            (Failure::FellSilent, NoAnswer),
            (Failure::Encryption, NoHttps),
            (Failure::BadAnswer, UnreadableAnswer),
            (Failure::LongHeaders, UnreadableAnswer),
            (Failure::BrokeOff, BrokeOff),
            (Failure::KeptConnectionEnded, BrokeOff),
        ] {
            assert_eq!(why(SITE, Reason::Failed(failure)), refusal, "{failure:?}");
        }
        for (refused, refusal) in [
            (rules::Refusal::LocalName, NotPublic),
            (rules::Refusal::NotPublic, NotPublic),
            (rules::Refusal::Port, Port),
            (rules::Refusal::TooManyRedirects, TooManyRedirects),
            (rules::Refusal::Packing, Packing),
            (rules::Refusal::NotHtml(OtherKind::File), File),
            (rules::Refusal::NotHtml(OtherKind::Text), OtherText),
            (rules::Refusal::NotHtml(OtherKind::Unclear), UnclearKind),
            (rules::Refusal::NotAsked, UnreadableAnswer),
        ] {
            assert_eq!(why(SITE, Reason::Refused(refused)), refusal, "{refused:?}");
        }
    }

    /// Whatever it was named with, no engine may help a person past it.
    #[test]
    fn a_bad_certificate_only_offers_another_try() {
        use CertificateProblem::{Expired, Other, Revoked, UnknownIssuer, WrongName};
        for address in [SITE, "http://a.example/"] {
            for problem in [Expired, WrongName, UnknownIssuer, Revoked, Other] {
                let refusal = why(address, Reason::Failed(Failure::Certificate(problem)));
                let ways = refusal.page().ways;
                assert_eq!(ways, [own_place::WayOn::TryAgain], "{problem:?}");
            }
        }
    }

    #[test]
    fn a_site_named_with_http_that_takes_no_connection_has_no_secure_one() {
        for failure in [Failure::NoConnection, Failure::Encryption] {
            let refusal = why("http://a.example/", Reason::Failed(failure));
            assert_eq!(refusal, Refusal::NoHttps, "{failure:?}");
        }
        let refusal = why("http://a.example/", Reason::Failed(Failure::NameNotFound));
        assert_eq!(refusal, Refusal::NameNotFound);
        // It may well be connected, and just say nothing.
        let refusal = why("http://a.example/", Reason::Failed(Failure::NoAnswer));
        assert_eq!(refusal, Refusal::NoAnswer);
        // Also one that a site forwards to.
        let (from, to) = (read(SITE), read("http://b.example/"));
        let none = NoPage::of(Reason::Failed(Failure::NoConnection), &from, &to, None);
        assert_eq!(none.why, Refusal::NoHttps);
        assert_eq!(none.forwarded_to.as_deref(), Some("http://b.example/"));
    }

    #[test]
    fn where_a_site_forwarded_to_is_told_without_a_password() {
        let from = read(SITE);
        for (to, refused, why, told) in [
            (
                "https://name:secret@b.example/x",
                rules::Refusal::Login,
                Refusal::Login,
                "https://b.example/x",
            ),
            (
                "mailto:a@b.example",
                rules::Refusal::Scheme,
                Refusal::NotAWebsite,
                "mailto:a@b.example",
            ),
            (
                "http://b.example/",
                rules::Refusal::TooLong,
                Refusal::NoNewAddress,
                "http://b.example/",
            ),
        ] {
            let none = NoPage::of(Reason::Refused(refused), &from, &read(to), None);
            assert_eq!(none.why, why);
            assert_eq!(none.forwarded_to.as_deref(), Some(told));
        }
    }

    #[test]
    fn a_network_process_that_ended_says_how() {
        let ended = Reason::Failed(Failure::ProcessEnded);
        let site = read(SITE);
        for network in [Refusal::NetworkNotLockedDown, Refusal::NetworkStopped] {
            let none = NoPage::of(ended, &site, &site, Some(network));
            assert_eq!(none.why, network);
        }
        assert_eq!(why(SITE, ended), Refusal::NetworkStopped);
    }
}
