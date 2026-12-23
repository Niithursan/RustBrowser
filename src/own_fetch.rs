//! What own-engine tabs load from real websites: the one network process of the running
//! browser profile, and for each tab the rules that decide what it is asked for.
//!
//! [`Fetching`] is shared by all tabs. A tab that opens a real site takes a [`SiteLoads`]
//! and keeps it while it shows one; the first request starts the network process, and the
//! process ends with the last `SiteLoads`. Test pages have none.
//!
//! The rules (`request_rules::Loader`) decide everything here, and the network process
//! only does what they say. What it says about a request goes back to them, and a page
//! process gets what they pass on ([`ForPage`]), never why a file is missing.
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
    self as rules, Answer, Connections, Failure, Impossible, Load, Loader, Part, Request,
    RequestId, Rules, Step, Text,
};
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
    heard: Vec<Heard>,
}

/// What a tab hears of the network process.
enum Heard {
    Answered(RequestId, Result<Answer, Failure>),
    Arrived(RequestId, Asked, Result<Option<Vec<u8>>, Failure>),
    /// It has ended.
    Ended,
}

impl Fetching {
    /// Starts nothing yet. `wake` is called, also from other threads, whenever
    /// [`Fetching::pump`] has something to do.
    pub fn new(wake: Wake) -> Fetching {
        Fetching(Rc::new(RefCell::new(Shared {
            network: Network::new(wake),
            tabs: HashMap::new(),
            next_tab: 0,
            asked: HashMap::new(),
            #[cfg(test)]
            stopped: None,
        })))
    }

    /// Hands what the network process said to the tabs that asked, and wakes them.
    pub fn pump(&self) {
        let shared = &mut *self.0.borrow_mut();
        for event in shared.network.pump() {
            let (asked, last) = match &event {
                Event::Answered(asked, answer) => (*asked, answer.is_err()),
                Event::Arrived(asked, contents) => (*asked, !matches!(contents, Ok(Some(_)))),
                Event::Ended(why) => {
                    shared.ended(why);
                    continue;
                }
            };
            // A tab that stopped a request, or is gone, wants nothing of it.
            let Some(&(tab, id)) = shared.asked.get(&asked) else {
                continue;
            };
            if last {
                shared.asked.remove(&asked);
            }
            if let Some(tab) = shared.tabs.get_mut(&tab) {
                tab.heard.push(match event {
                    Event::Answered(_, answer) => Heard::Answered(id, answer),
                    Event::Arrived(_, contents) => Heard::Arrived(id, asked, contents),
                    Event::Ended(_) => Heard::Ended,
                });
            }
        }
        for tab in shared.tabs.values().filter(|tab| !tab.heard.is_empty()) {
            (tab.wake)();
        }
    }

    /// Puts [`Fetching::pump`] off: `wake` is called again in a moment.
    pub fn wake_later(&self) {
        self.0.borrow().network.wake_later();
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
    fn ended(&mut self, _why: &Stop) {
        #[cfg(test)]
        {
            self.stopped = Some(_why.clone());
        }
        self.asked.clear();
        for tab in self.tabs.values_mut() {
            tab.heard.push(Heard::Ended);
        }
    }
}

/// What a tab does with its page process, in this order.
#[derive(Debug)]
pub enum ForPage {
    /// The page is there, from this address in the end.
    Open(WebAddress, Sent),
    Contents(Vec<u8>),
    /// The page's contents end here, whether or not that was all of them.
    End,
    /// There is no page to show.
    Nothing,
    File(FileId, FilePart),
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
    /// Whether the page asked for last is there.
    has_page: bool,
    /// Files of a page before it, which are not loaded any more.
    too_late: Vec<FileId>,
    is_cut_off: bool,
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
            has_page: false,
            too_late: Vec::new(),
            is_cut_off: false,
        }
    }

    /// Asks for a page in place of the one before, whose requests end.
    pub fn open(&mut self, address: &WebAddress, load: Load) {
        self.forget_page();
        self.loader.open(address, load);
    }

    /// Asks for no page any more; the requests of the last one end.
    pub fn leave(&mut self) {
        self.forget_page();
        self.loader.leave();
    }

    fn forget_page(&mut self) {
        // All of it is about that page.
        self.hear();
        let files = self.files.drain().map(|(_, file)| file);
        self.too_late.extend(files);
        self.has_page = false;
        self.is_cut_off = false;
    }

    /// Loads nothing more for the page; what has arrived stays.
    pub fn cut_off(&mut self) {
        self.is_cut_off = true;
        self.loader.cut_off(Failure::Ended);
    }

    pub fn is_cut_off(&self) -> bool {
        self.is_cut_off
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
        for heard in self.hear() {
            let told = match heard {
                Heard::Answered(id, answer) => {
                    if answer.is_err() {
                        self.under_way.remove(&id);
                    }
                    let answer = answer.as_ref().map_err(|failure| *failure);
                    self.loader.answered(id, answer)
                }
                Heard::Arrived(id, asked, contents) => {
                    match &contents {
                        Ok(Some(_)) => self.shared.0.borrow_mut().network.used(asked),
                        _ => drop(self.under_way.remove(&id)),
                    }
                    let piece = contents.as_ref().map(Option::as_deref);
                    self.loader.arrived(id, piece.map_err(|failure| *failure))
                }
                Heard::Ended => {
                    self.is_cut_off = true;
                    self.loader.cut_off(Failure::ProcessEnded);
                    Ok(())
                }
            };
            if told == Err(Impossible) {
                let network = &mut self.shared.0.borrow_mut().network;
                network.impossible("something about a request that the rules find impossible");
            }
        }
        let too_late = self.too_late.drain(..);
        let mut for_page: Vec<ForPage> = too_late
            .map(|file| ForPage::File(file, FilePart::Missing))
            .collect();
        // Only now, so that nothing that failed with the process is asked of a new one.
        while let Some(step) = self.loader.next_step() {
            for_page.extend(self.take(step, launcher));
        }
        self.ask_after_waiting(launcher);
        for_page
    }

    /// Puts off whatever the network process said, as [`Fetching::wake_later`] does.
    pub fn wake_later(&self) {
        self.shared.wake_later();
    }

    fn hear(&mut self) -> Vec<Heard> {
        let tabs = &mut self.shared.0.borrow_mut().tabs;
        let listening = tabs.get_mut(&self.tab);
        listening.map_or_else(Vec::new, |tab| std::mem::take(&mut tab.heard))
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
                if wait.is_zero() || !self.wake_after(wait) {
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
            Step::Page(text) => {
                self.has_page = true;
                let (address, sent) = opening(text);
                Some(ForPage::Open(address, sent))
            }
            Step::PageContents(piece) => Some(ForPage::Contents(piece)),
            Step::PageEnd(_) => Some(ForPage::End),
            Step::NoPage(_) => Some(ForPage::Nothing),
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
            // The reason is for the browser alone.
            Part::Missing(_) => FilePart::Missing,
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

    /// Has the tab woken after this time. False if that cannot be done.
    fn wake_after(&self, wait: Duration) -> bool {
        let wake = Arc::clone(&self.wake);
        let thread = thread::Builder::new().name("busy server".to_owned());
        let started = thread.spawn(move || {
            thread::sleep(wait);
            wake();
        });
        started.is_ok()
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
