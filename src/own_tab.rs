//! A tab drawn by the own engine: its page runs in a locked-down page process,
//! which sends pictures the browser copies and paints itself into the tab's
//! page area window.
//!
//! Starting the process, checking what it sends and copying its pictures are
//! in `page_bridge::host`; this is the tab's side of [`ContentEngine`].
//!
//! When the page process crashes, sends something no correct page process
//! could send, cannot be locked down, uses more than 1 GiB, has to go because
//! the computer runs low on memory, or its engine stops the page, the browser
//! shows its own stopped page for that [`Cause`] in the toolbar page, in place
//! of the page area.
//! While it does not answer, its last picture is dimmed and the browser asks
//! whether to wait for it or close it ([`OwnTab::hung`]). Only Reload, or going
//! to another page of the tab's list, starts a page again, always in a fresh
//! page process under the full lockdown: nothing restarts by itself and nothing
//! falls back to the system engine.
//!
//! What was typed is a [`Place`]. One the browser refuses is never opened: no page
//! process runs for it, nothing is looked up or requested, and the browser shows
//! its own refusal page, which has the place's entry in the tab's list.
//!
//! The tab keeps its own back/forward list ([`History`]): a followed link is
//! only a request the browser checks ([`Place::linked`]) before it calls
//! [`OwnTab::follow`], and going back or forward sends the page process that page
//! and where it was scrolled to. If that is a part of the page shown, or that page from one of
//! its parts ([`Step::Jump`]), the page process only goes there: nothing is loaded. A page process holds one site only, and all test
//! pages are one, so they share theirs. Reload always starts a new one.
//!
//! A page is sent in pieces, and asks for its style sheets and pictures. For test pages
//! the browser answers from the files built into it ([`own_engine::file`]). A real site
//! and its files are fetched by the network process, and the rules of [`SiteLoads`]
//! decide each request; the page process learns of a file only that it could not be
//! loaded. Until such a site answers the tab keeps the page before, and Stop returns to
//! it.
//!
//! Once there is an answer, or for a test page at once, the new page is opened, and the
//! tab goes by its address; but the page before ([`Before`]) stays in the page area, alive
//! and without input, until the new one shows for the first time. Two page processes can
//! run for that time. Stop then shows what has arrived, or returns to the page before if
//! there is no text in that. The next move returns to it first, too.
//!
//! A hidden tab never sleeps: it keeps its page process and gives up only the
//! memory of its picture, there and here. Shown again, it asks for a new one.
use crate::{
    own_engine,
    own_fetch::{Fetching, ForPage, NoPage, SiteLoads},
    own_warning::{Partial, Warning},
    page_area::{Input, Listener, PageAreaWindow},
};
use page_bridge::{
    host::{Change, MenuAbout, PageProcess, Picture as PagePicture, SharedFonts, Stop, Wanted},
    message::{Button, FileKind, FilePart, Found, Opening, Sent},
    windows::Launcher,
};
use request_rules::Load;
use rust_browser::engine_api::{
    ContentEngine, EngineResult, HostIntegration, InputRouting, LoadTarget, NavigationCommand,
    PageArea, Presentation, WebLocation, is_error_page,
};
use rust_browser::own_place::{
    Entry, History, InsteadPage, Place, Proxy, Refusal, Sites, Step, WayOn,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::UNIX_EPOCH,
};
use web_address::{Site, WebAddress};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow};

/// What the find command says while no page shows, it does not answer, or the tab goes by the
/// next one already.
pub const NOTHING_TO_SEARCH: &str = "This page cannot be searched right now.";
/// What a copy that brought nothing says, as the clipboard keeps what it had.
pub const NOT_COPIED: &str = "The page did not answer, so nothing was copied.";
pub const TOO_LONG_TO_COPY: &str = "The selected text is over 8 MB, so nothing was copied.";
/// What the print command says there. "Open in system engine" stands beside it for a website.
pub const NO_PRINT: &str = "Printing is not available in the own engine yet.";

#[cfg(test)]
use page_bridge::host::Status;

/// The window the person is in, of any program.
fn window_in_front() -> HWND {
    // SAFETY: only asks which window it is; there may be none.
    unsafe { GetForegroundWindow() }
}

/// Where a menu opens that was asked for with the keyboard: just inside the page area.
const KEYBOARD_MENU_AT: (f64, f64) = (8.0, 8.0);

/// What starts page processes and fetches; every own-engine tab keeps it, so Reload can
/// start a fresh one.
pub struct Starter {
    pub launcher: Launcher,
    pub fonts: SharedFonts,
    pub fetching: Fetching,
    /// Whether real addresses are opened, as it was when one was last asked for.
    pub sites: Cell<Sites>,
    /// What tells the proxy that Windows is set to use. Only tests change it.
    pub proxy: Cell<fn() -> Proxy>,
    /// The notice that this build soon opens none was put away, for this run of the browser.
    pub expiry_dismissed: Cell<bool>,
}

/// Why an own-engine tab shows the stopped page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Crashed,
    BadMessage,
    /// The engine stopped the page itself.
    BrokenStructure,
    /// The lockdown could not be set up or confirmed.
    Lockdown,
    /// It used more than 1 GiB, shared memory included.
    OverMemory,
    /// Windows reported low memory, and it was the first to go.
    LowMemory,
    /// It stopped answering and was closed.
    Hung,
}

impl Cause {
    /// The cause of a stop; `None` for a page process the browser closed.
    pub fn of(stop: &Stop) -> Option<Cause> {
        match stop {
            Stop::Crashed { .. } => Some(Cause::Crashed),
            Stop::BadMessage(_) => Some(Cause::BadMessage),
            Stop::BrokenStructure => Some(Cause::BrokenStructure),
            Stop::Lockdown(_) => Some(Cause::Lockdown),
            Stop::OverMemory => Some(Cause::OverMemory),
            Stop::LowMemory => Some(Cause::LowMemory),
            Stop::Hung => Some(Cause::Hung),
            Stop::Closed => None,
        }
    }

    /// The one sentence the stopped page gives for this cause. It is the
    /// browser's own text: nothing on the stopped page comes from the page.
    pub fn sentence(self) -> &'static str {
        match self {
            Cause::Crashed => "Its page process ended unexpectedly.",
            Cause::BadMessage => {
                "Its page process sent something a correct page process never sends, so it was ended."
            }
            Cause::BrokenStructure => {
                "The own engine stopped it because the page's structure broke."
            }
            Cause::Lockdown => {
                "Its page process could not be locked down, so the page was not opened."
            }
            Cause::OverMemory => {
                "Its page process used more than 1 GiB of memory, so it was ended."
            }
            Cause::LowMemory => {
                "The computer was running low on memory, so its page process was ended."
            }
            Cause::Hung => "It stopped responding and was closed.",
        }
    }

    /// The stopped page for this cause. No other engine can open a test page.
    fn page(self, is_test_page: bool) -> InsteadPage {
        let (title, ways): (_, &[WayOn]) = if is_test_page {
            ("This test page stopped", &[WayOn::TryAgain])
        } else {
            let ways = &[WayOn::TryAgain, WayOn::OpenInSystemEngine];
            ("This page stopped", ways)
        };
        InsteadPage {
            title,
            reason: self.sentence(),
            hint: "Try again starts it in a new page process.",
            ways,
        }
    }
}

/// The PC's clock in seconds since 1970; a clock before that reads as 1970.
fn now() -> u64 {
    UNIX_EPOCH.elapsed().map_or(0, |time| time.as_secs())
}

pub struct OwnTab {
    starter: Rc<Starter>,
    history: RefCell<History>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// `None` when no page process could be started, or its load was stopped.
    process: RefCell<Option<PageProcess>>,
    /// Whose pages the page process has held.
    holds: RefCell<Holds>,
    /// What the tab loads while it shows, or asks for, a real site.
    loads: RefCell<Option<SiteLoads>>,
    /// The real site asked for, until it answers.
    asking: RefCell<Option<Asking>>,
    /// The page that the page area shows until the page opened last does. Never while a site
    /// is asked for: the page opened last is then given up.
    before: RefCell<Option<Before>>,
    /// Since [`OwnTab::take_moved`] a real site answered or failed, or a page without text
    /// gave way to the page before.
    moved: Cell<bool>,
    /// From a request to open a page until all of it is there and it has shown.
    loading: Cell<bool>,
    /// The page process said that the page opened last can be shown: pictures are of it.
    ready: Cell<bool>,
    /// The page opened last has shown its first picture. More of it may still load.
    shows: Cell<bool>,
    /// The page process said that all of that page is there.
    complete: Cell<bool>,
    /// Whether the page gave a title since it was opened.
    titled: Cell<bool>,
    /// That title, until the page shows in place of the page before.
    held_title: RefCell<Option<String>>,
    /// The site said that the page it answered with last is an error page.
    is_error: Cell<bool>,
    /// How many websites' pages it has shown.
    visits: Cell<u64>,
    /// The last of them is not yet handed out by [`OwnTab::take_visit`].
    visited: Cell<bool>,
    /// Why the stopped page is shown, if it is.
    stopped: Cell<Option<Cause>>,
    /// Why the refusal page is shown, if it is.
    refused: Cell<Option<Refusal>>,
    /// Where the site forwarded to that was refused, if it did.
    forwarded_to: RefCell<Option<String>>,
    /// Where the last refusal page was that offered no way to the system engine, until a
    /// site answers: trying there again, or stopping that, opens no way either.
    no_way_from: RefCell<Option<Place>>,
    /// Not yet handed out by [`OwnTab::take_refusals`].
    refusals: RefCell<Vec<Refusal>>,
    /// The window the person was in when they last asked to copy.
    copied_in: Cell<HWND>,
    /// What is missing from the page shown, for its warning.
    partial: RefCell<Partial>,
    /// Changes not from a page process (a start that failed), handed out by
    /// the next [`OwnTab::pump`].
    pending: RefCell<Vec<Change>>,
    menu_at: Cell<(f64, f64)>,
    find: RefCell<FindBar>,
    area: PageAreaWindow,
    /// Screen pixels per logical pixel: the window's display scale.
    scale: Cell<f64>,
    /// The tab's zoom, 1.0 for 100%. It stays through every page the tab opens and
    /// every page process. The page process is told only the scale it makes with the
    /// display's.
    zoom: Cell<f64>,
    /// The size last sent to the page process.
    sent: Cell<Option<PageSize>>,
    showing: Cell<Showing>,
    /// The picture was given up while hidden, so showing asks for a new one.
    gave_up: Cell<bool>,
}

/// The size a page is drawn at, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PageSize {
    width: u32,
    height: u32,
    /// With the tab's zoom.
    scale: f64,
    /// How wide its scrollbars are. They are the browser's as much as the page's, so
    /// zooming does not change them.
    scrollbar: u32,
}

/// Whose pages a page process holds. It never holds another's.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Holds {
    TestPages,
    Site(Site),
}

/// A real site was asked for and has not answered.
struct Asking {
    /// The list as it was, unless the tab has just been made. An address that is replaced
    /// or stopped before it answers has no entry in it.
    list: Option<History>,
    /// Whether the tab still shows the page before.
    keeps_page: bool,
    /// The page needs a new page process even on the same site.
    load: Load,
    /// The tab goes by the address of the page it still shows, which therefore takes input
    /// and may look different: a link of it was followed, or it is loaded again.
    goes_by_page: bool,
    /// The number of the size for which the latest picture shown of that page was drawn.
    drawn: u32,
}

/// The page that stays until the one opened after it shows.
struct Before {
    /// The list as it was with that page.
    list: History,
    holds: Holds,
    /// Its page process, unless that holds the new page too.
    process: Option<PageProcess>,
    partial: Partial,
    /// Its page process gave its picture up while the tab was hidden.
    gave_up: bool,
    /// As in [`Asking`].
    drawn: u32,
}

impl Before {
    fn close(self) {
        if let Some(mut process) = self.process {
            process.close();
        }
    }

    /// Shows the latest picture of the page if it was drawn for another size. It draws
    /// nothing else that is new, as the tab goes by another address.
    fn show(&mut self, picture: Option<&PagePicture>, area: &PageAreaWindow) {
        if let Some(picture) = picture
            && std::mem::replace(&mut self.drawn, picture.size) != picture.size
        {
            area.show(picture);
        }
    }
}

/// Who had the tab go somewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    Person,
    /// The page shown, by a link. Until the site it leads to has answered, the tab goes by
    /// the address of the page it still shows: that page chose the other one, and may
    /// look like the site there.
    Page,
}

/// The find bar of a tab. Its words stay in memory, for the next time it opens.
#[derive(Default)]
struct FindBar {
    is_open: bool,
    words: String,
    /// The page process was given the words since the bar opened.
    is_asked: bool,
    /// What it said last of them.
    found: Option<Found>,
}

/// What an open find bar says beside its words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindStatus {
    /// The page process was given the words.
    pub is_asked: bool,
    /// `None` until it answered.
    pub found: Option<Found>,
    /// More of the page is still to come.
    pub is_loading: bool,
    /// Some of the page is missing from what is searched.
    pub is_only_part: bool,
}

/// Whether the browser shows a tab's page area. When memory runs low, page
/// processes of tabs that are not shown are ended first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Showing {
    /// A new tab: not shown so far, but its page may already draw.
    NotYet,
    Shown,
    /// The browser hid it, so its page gives up its picture.
    Hidden,
}

impl OwnTab {
    /// Opens `place` as [`OwnTab::open`] does, shown in a new page area in
    /// `parent` (hidden until shown). `listener.wake` is called, also from
    /// another thread, whenever the page process sent something or input is
    /// waiting; then call [`OwnTab::pump`].
    /// A page process that cannot be locked down still gives a tab, showing
    /// the stopped page; only a page area that cannot be made fails.
    pub fn start(
        starter: Rc<Starter>,
        place: Place,
        parent: Option<HWND>,
        listener: Listener,
    ) -> Result<OwnTab, String> {
        let wake = Arc::clone(&listener.wake);
        let area = PageAreaWindow::new(parent, listener)
            .map_err(|e| format!("The page area could not be made ({e})."))?;
        let tab = OwnTab {
            starter,
            history: RefCell::new(History::new(place)),
            wake,
            process: RefCell::new(None),
            holds: RefCell::new(Holds::TestPages),
            loads: RefCell::new(None),
            asking: RefCell::new(None),
            before: RefCell::new(None),
            moved: Cell::new(false),
            loading: Cell::new(false),
            ready: Cell::new(false),
            shows: Cell::new(false),
            complete: Cell::new(false),
            titled: Cell::new(false),
            held_title: RefCell::new(None),
            is_error: Cell::new(false),
            visits: Cell::new(0),
            visited: Cell::new(false),
            stopped: Cell::new(None),
            refused: Cell::new(None),
            forwarded_to: RefCell::new(None),
            no_way_from: RefCell::new(None),
            refusals: RefCell::new(Vec::new()),
            copied_in: Cell::new(HWND::default()),
            partial: RefCell::new(Partial::default()),
            pending: RefCell::new(Vec::new()),
            menu_at: Cell::new(KEYBOARD_MENU_AT),
            find: RefCell::new(FindBar::default()),
            area,
            scale: Cell::new(1.0),
            zoom: Cell::new(1.0),
            sent: Cell::new(None),
            showing: Cell::new(Showing::NotYet),
            gave_up: Cell::new(false),
        };
        tab.open_current(None, Load::Open, Who::Person)?;
        Ok(tab)
    }

    /// Starts a fresh page process under the full lockdown, sent the page's opening and
    /// the last size.
    fn start_process(&self, opening: Opening) {
        self.stopped.set(None);
        self.gave_up.set(false);
        match PageProcess::start(
            &self.starter.launcher,
            &self.starter.fonts,
            Arc::clone(&self.wake),
        ) {
            Ok(mut process) => {
                process.set_shown(self.showing.get() == Showing::Shown);
                process.open(opening);
                process.set_focused(self.area.is_focused());
                let _ = self.send_size(&mut process);
                *self.process.borrow_mut() = Some(process);
            }
            Err(error) => {
                self.pending
                    .borrow_mut()
                    .push(Change::Stopped(Stop::Lockdown(error.to_string())));
                (self.wake)();
            }
        }
    }

    fn end_process(&self) {
        if let Some(mut process) = self.process.borrow_mut().take() {
            process.close();
        }
    }

    /// Opens a page without its contents, where the list's current entry was scrolled to:
    /// in the page process that runs, if that holds the same site's pages and answers, or
    /// in a fresh one. The page the tab shows stays until this one does; `list` is the list
    /// as it was with that page.
    fn open_page(
        &self,
        address: String,
        sent: Sent,
        holds: Holds,
        load: Load,
        list: Option<History>,
    ) -> Result<(), String> {
        self.close_find();
        let opening = Opening {
            address,
            sent,
            scroll: self.history.borrow().current().scroll,
        };
        let list = self.give_up_opened().or(list);
        if !self.complete.get() {
            self.partial.borrow_mut().stop();
        }
        let old = self.holds.replace(holds.clone());
        let same_process = old == holds && load != Load::Reload && self.works();
        let mut before = list.filter(|_| self.shows_page()).map(|list| Before {
            list,
            holds: old,
            process: None,
            partial: self.partial.borrow().clone(),
            gave_up: false,
            drawn: self.drawn(),
        });
        self.begin_loading();
        if same_process && let Some(process) = self.process.borrow_mut().as_mut() {
            process.open(opening);
            *self.before.borrow_mut() = before;
            // Opened while hidden, it draws once, which ends its load.
            if self.gave_up.replace(false) {
                self.send_size(process)?;
            }
            return Ok(());
        }
        match &mut before {
            Some(before) => {
                before.gave_up = self.gave_up.get();
                before.process = self.process.take();
                if let Some(process) = &mut before.process {
                    process.cut_off();
                }
            }
            None => {
                self.end_process();
                self.area.clear();
            }
        }
        *self.before.borrow_mut() = before;
        self.start_process(opening);
        Ok(())
    }

    /// Whether a site or test page answered with the page this tab is at. After Stop before
    /// that, or a refusal, there is none.
    pub fn has_page(&self) -> bool {
        self.process.borrow().is_some()
    }

    /// Whether a page process runs that answers.
    fn works(&self) -> bool {
        self.process.borrow().is_some() && self.stopped.get().is_none() && !self.hung()
    }

    /// Whether the page area shows the page opened last, which still works.
    fn shows_page(&self) -> bool {
        self.shows.get() && self.works()
    }

    /// The number of the size that the latest picture was drawn for.
    fn drawn(&self) -> u32 {
        let process = self.process.borrow();
        let picture = process.as_ref().and_then(|process| process.picture());
        picture.map_or(0, |picture| picture.size)
    }

    /// Gives up the page opened last if it has not shown yet: the tab is at the page before
    /// again, whose list this returns.
    fn give_up_opened(&self) -> Option<History> {
        let before = self.before.take()?;
        self.close_find();
        let is_there = match self.process.borrow_mut().as_mut() {
            Some(process) if before.process.is_none() => process.go_back(),
            _ => before.process.is_some(),
        };
        if !is_there {
            self.leave_page();
            return None;
        }
        Some(self.take_back(before))
    }

    /// The page before, which its page process shows, is the tab's page again. Returns its
    /// list.
    fn take_back(&self, before: Before) -> History {
        let Before {
            mut list,
            holds,
            process,
            partial,
            gave_up,
            ..
        } = before;
        if let Some(process) = process {
            self.end_process();
            *self.process.borrow_mut() = Some(process);
            self.gave_up.set(gave_up);
        }
        if let Some(process) = self.process.borrow_mut().as_mut() {
            process.set_focused(self.area.is_focused());
            // Zooming moved it meanwhile, which nobody was told.
            list.scrolled(process.scroll());
        }
        // The start of the page process for the other page may have failed.
        self.pending.borrow_mut().clear();
        self.area.set_dimmed(self.hung());
        *self.holds.borrow_mut() = holds;
        *self.partial.borrow_mut() = partial;
        self.stopped.set(None);
        self.held_title.take();
        self.titled.set(true);
        self.ready.set(true);
        self.shows.set(true);
        self.complete.set(true);
        self.loading.set(false);
        list
    }

    fn begin_loading(&self) {
        self.loading.set(true);
        self.ready.set(false);
        self.shows.set(false);
        self.complete.set(false);
        self.titled.set(false);
        self.held_title.take();
        *self.partial.borrow_mut() = Partial::default();
        self.area.set_dimmed(false);
    }

    /// What to warn of as long as the tab shows this page: that it wants to forward the
    /// person, that some of it is missing, or else that websites soon open no more in this build.
    pub fn warning(&self) -> Option<Warning> {
        if self.stopped.get().is_some() || self.refused.get().is_some() {
            return None;
        }
        if let Some(warning) = self.page_warning() {
            return Some(warning);
        }
        if self.starter.expiry_dismissed.get() {
            return None;
        }
        let notice = self
            .place()
            .expiry_notice(self.starter.sites.get(), now())?;
        Some(Warning {
            text: notice.into(),
            way: None,
        })
    }

    /// Whether the tab goes by the page it shows, not by a typed address that has not
    /// answered.
    pub fn goes_by_page(&self) -> bool {
        let asking = self.asking.borrow();
        asking.as_ref().is_none_or(|asking| asking.goes_by_page)
    }

    /// What is missing from the page shown, or where that wants to forward to. Its button is
    /// about where the tab goes by, so there is none while that is another page: one opened
    /// that has not shown yet, or a typed address that has not answered.
    fn page_warning(&self) -> Option<Warning> {
        if !self.shows.get() || !self.goes_by_page() {
            return None;
        }
        self.partial.borrow().warning(&self.place_shown())
    }

    /// Where "Go to" leads, while the notice with that button shows: to [`OwnTab::follow`],
    /// like a link of the page shown.
    pub fn way_forward(&self) -> Option<Place> {
        let is_offered = self.warning()?.way == Some(WayOn::GoTo);
        let forward = self.partial.borrow().forward(&self.place_shown());
        forward.filter(|_| is_offered)?.ok()
    }

    /// The person put the warning away. One about the page stays away until the next
    /// page, the one about this build in every tab until the browser starts again.
    pub fn dismiss_warning(&self) {
        if self.page_warning().is_some() {
            self.partial.borrow_mut().dismiss();
        } else {
            self.starter.expiry_dismissed.set(true);
        }
    }

    /// The way from here to the system engine, if there is one: from every website, but
    /// from a refusal page or stopped page only what that page offers itself. One for a bad
    /// certificate offers none, because the system engine may let a person go on past the
    /// warning; nor does the tab while it tries there again. No other engine can open a test page.
    pub fn way_to_system_engine(&self) -> Option<WayOn> {
        use WayOn::{OpenInSystemEngine, SearchInSystemEngine};
        match self.instead() {
            Some(page) => {
                let mut ways = page.ways.iter().copied();
                ways.find(|way| matches!(way, OpenInSystemEngine | SearchInSystemEngine))
            }
            None => {
                let place = self.place_shown();
                let is_open = !matches!(place, Place::TestPage { .. })
                    && self.no_way_from.borrow().as_ref() != Some(&place);
                is_open.then_some(OpenInSystemEngine)
            }
        }
    }

    /// Opens the list's current page where it was scrolled to. Whether the place is
    /// refused is decided each time. `before` is the list as it was until now, unless the
    /// tab has just been made.
    fn open_current(&self, before: Option<History>, load: Load, who: Who) -> Result<(), String> {
        let place = self.place();
        if matches!(place, Place::Address(_)) {
            self.refresh_sites();
        }
        self.refused.set(None);
        self.forwarded_to.take();
        if let Some(why) = place.refusal(self.starter.sites.get(), now()) {
            self.refuse(why, None);
            return Ok(());
        }
        let name = match place {
            Place::Address(address) => {
                self.ask_for(&address, before, load, who);
                return Ok(());
            }
            Place::TestPage { name, .. } => name,
            Place::WithLogin(_) | Place::TooLong(_) | Place::Words(_) => {
                return Err("This is no page.".into());
            }
        };
        let html = own_engine::page(name).ok_or("There is no such test page.")?;
        // The page still shown is not where a list with an address asked for is.
        let asking = self.asking.take();
        let before = asking.map_or(before, |asking| asking.list);
        self.forget_loads();
        self.open_page(
            place.address(),
            Sent::default(),
            Holds::TestPages,
            load,
            before,
        )?;
        if let Some(process) = self.process.borrow_mut().as_mut() {
            process.add(html);
            process.end();
        }
        Ok(())
    }

    /// Looks up what may keep every real site shut on this computer, and may have changed
    /// since the last one was asked for.
    fn refresh_sites(&self) {
        let sites = Sites {
            proxy: (self.starter.proxy.get())(),
            // The hard limit on memory has to hold before a stranger's page runs.
            reads_memory: self.starter.launcher.memory_reading().is_ok(),
            ..self.starter.sites.get()
        };
        self.starter.sites.set(sites);
    }

    /// Asks a real site for a page. Until it answers the tab keeps the page before, if
    /// that has shown and still works.
    fn ask_for(&self, address: &WebLocation, before: Option<History>, load: Load, who: Who) {
        // Both kinds of address follow the same standard, and only the length has a limit.
        let Ok(address) = WebAddress::parse(address.as_str()) else {
            return self.refuse(Refusal::TooLong, None);
        };
        let (list, keeps_page, drawn) = match self.asking.take() {
            // It still shows that one.
            Some(asking) => (asking.list, asking.keeps_page, asking.drawn),
            None => {
                let list = self.give_up_opened().or(before);
                (list, self.shows_page(), self.drawn())
            }
        };
        let is_reload = load == Load::Reload;
        let is_there = |list: &History| list.current().place == self.place();
        let goes_by_page = who == Who::Page || is_reload && list.as_ref().is_some_and(is_there);
        if !goes_by_page {
            self.close_find();
        }
        if !keeps_page {
            self.leave_page();
        } else if !self.complete.get() {
            // Its requests end, so it is what has arrived, also if Stop brings it back.
            self.partial.borrow_mut().stop();
            self.tell(PageProcess::end);
        }
        self.loading.set(true);
        *self.asking.borrow_mut() = Some(Asking {
            list,
            keeps_page,
            load,
            goes_by_page,
            drawn,
        });
        let mut loads = self.loads.borrow_mut();
        let new = || SiteLoads::new(&self.starter.fetching, Arc::clone(&self.wake));
        loads.get_or_insert_with(new).open(&address, load);
        (self.wake)();
    }

    /// The tab shows no real site and asks for none.
    fn forget_loads(&self) {
        *self.asking.borrow_mut() = None;
        *self.loads.borrow_mut() = None;
    }

    /// Shows the refusal page. The next look at the tab hands the reason out.
    fn refuse(&self, why: Refusal, forwarded_to: Option<String>) {
        self.show_nothing();
        self.refused.set(Some(why));
        let is_shut = self.way_to_system_engine().is_none();
        *self.no_way_from.borrow_mut() = is_shut.then(|| self.place());
        *self.forwarded_to.borrow_mut() = forwarded_to;
        self.refusals.borrow_mut().push(why);
        (self.wake)();
    }

    /// The tab was closed: nothing loads any more and no page process runs.
    pub fn close(&self) {
        self.show_nothing();
    }

    /// Leaves the page before for a refusal page, which needs no page process.
    fn show_nothing(&self) {
        self.forget_loads();
        self.leave_page();
    }

    fn leave_page(&self) {
        self.close_find();
        self.end_process();
        self.close_before();
        // Nothing about the page before is left to tell.
        self.pending.borrow_mut().clear();
        self.stopped.set(None);
        self.gave_up.set(false);
        self.loading.set(false);
        self.shows.set(false);
        *self.partial.borrow_mut() = Partial::default();
        self.area.clear();
    }

    /// The page before is not needed any more.
    fn close_before(&self) {
        if let Some(before) = self.before.take() {
            before.close();
        }
    }

    /// Sends the last size, if there was one, for a new picture. If that fails,
    /// the next `set_area` asks again.
    fn send_size(&self, process: &mut PageProcess) -> Result<(), String> {
        let Some(size) = self.sent.get() else {
            return Ok(());
        };
        process
            .resize(size.width, size.height, size.scale as f32, size.scrollbar)
            .map_err(|error| {
                self.sent.set(None);
                format!("The page could not be drawn ({error}).")
            })
    }

    /// Goes to `place`, which was typed: opens it, or shows the refusal page if it is
    /// refused.
    pub fn open(&self, place: Place) -> Result<(), String> {
        self.open_for(Who::Person, place)
    }

    /// The same for a place that a link of the page shown led to and the browser allowed.
    pub fn follow(&self, place: Place) -> Result<(), String> {
        self.open_for(Who::Page, place)
    }

    fn open_for(&self, who: Who, place: Place) -> Result<(), String> {
        // An address that has not answered yet is replaced.
        let asking = self
            .asking
            .borrow()
            .as_ref()
            .map(|asking| asking.list.clone());
        self.go(Load::Open, who, |history| {
            match asking {
                Some(None) => {
                    *history = History::new(place);
                    return Some(Step::Load);
                }
                Some(Some(list)) => *history = list,
                None => {}
            }
            // Typed once more, the address of the page shown loads it once more.
            let is_there = who == Who::Person && history.current().place == place;
            let way = history.follow(place);
            Some(if is_there { Step::Load } else { way })
        })
    }

    /// Opens where the list is after this step, if there is such a step.
    fn go(
        &self,
        load: Load,
        who: Who,
        step: impl FnOnce(&mut History) -> Option<Step>,
    ) -> Result<(), String> {
        let before = self.list_shown();
        let mut list = before.clone();
        if let Some(process) = self.process.borrow().as_ref() {
            list.reached_by(process.jump());
        }
        match step(&mut list) {
            Some(Step::Jump) if self.shows_page() && self.goes_by_page() => {
                if let Some(asking) = self.asking.take() {
                    self.stop_asking(asking);
                }
                *self.history.borrow_mut() = list;
                self.jump();
            }
            Some(_) => {
                *self.history.borrow_mut() = list;
                self.open_current(Some(before), load, who)?;
            }
            None => {}
        }
        Ok(())
    }

    /// Has the page shown go to the part of it that the list is at now, or back to where that
    /// was scrolled to. Whatever still loads of it goes on, and the find bar stays.
    fn jump(&self) {
        let (address, scroll) = {
            let history = self.history.borrow();
            let Entry { place, scroll, .. } = history.current();
            (place.address(), *scroll)
        };
        self.tell(|process| {
            process.go_to(address, scroll);
            self.history.borrow_mut().reached_by(process.jump());
        });
    }

    /// The list, or while a link of the page shown or that page again is waited for, the list
    /// with the page shown.
    fn list_shown(&self) -> History {
        let asking = self.asking.borrow();
        let still_shown = asking
            .as_ref()
            .filter(|asking| asking.goes_by_page && asking.keeps_page)
            .and_then(|asking| asking.list.clone());
        still_shown.unwrap_or_else(|| self.history.borrow().clone())
    }

    /// Whether the tab's address or what it shows changed since the last call without the
    /// browser's doing: a real site has answered or failed, or a stopped page had no text.
    pub fn take_moved(&self) -> bool {
        self.moved.take()
    }

    /// The number of the visit to the website the tab shows, once its page is seen: the
    /// first in this tab is 1. Given once. A refusal page, a stopped page and a site's
    /// error page are no visits.
    pub fn take_visit(&self) -> Option<u64> {
        self.visited.take().then(|| self.visits.get())
    }

    /// Where the tab is: what it shows, opens or was refused.
    pub fn place(&self) -> Place {
        self.history.borrow().current().place.clone()
    }

    /// What the tab goes by for the person: where it is, or the page it still shows while
    /// a link of that is waited for.
    pub fn place_shown(&self) -> Place {
        self.list_shown().current().place.clone()
    }

    /// Why the tab shows the refusal page, if it does.
    pub fn refused(&self) -> Option<Refusal> {
        self.refused.get()
    }

    /// Every refusal since the last call, for counting them.
    pub fn take_refusals(&self) -> Vec<Refusal> {
        self.refusals.take()
    }

    /// The refusal page or stopped page the browser shows instead of a page.
    pub fn instead(&self) -> Option<InsteadPage> {
        if let Some(refusal) = self.refused.get() {
            return Some(refusal.page());
        }
        let is_test_page = matches!(self.place(), Place::TestPage { .. });
        Some(self.stopped.get()?.page(is_test_page))
    }

    /// Where the refused address forwarded to, which is where it went wrong.
    pub fn forwarded_to(&self) -> Option<String> {
        self.forwarded_to.borrow().clone()
    }

    /// A page whose load ended without a title goes by its address, not by the
    /// title of the page before.
    fn missing_title(&self) -> Option<Change> {
        (!self.titled.replace(true)).then(|| Change::Title(self.address()))
    }

    /// The address of the page shown, being opened or refused.
    pub fn address(&self) -> String {
        self.history.borrow().current().place.address()
    }

    /// Whether a page was asked for and is not all there yet. It may show already.
    pub fn loading(&self) -> bool {
        self.loading.get()
    }

    /// Sends the page the input waiting in the page area and handles what the
    /// page process sent since the last call: a new picture is painted into the
    /// page area, and a stop empties it for the stopped page.
    pub fn pump(&self) -> Vec<Change> {
        let was_loading = self.loading.get();
        let has_shown = self.shows.get();
        let takes_input = self.takes_input();
        let mut changes = std::mem::take(&mut *self.pending.borrow_mut());
        let input = self.area.take_input();
        let mut opens_menu = false;
        for input in input {
            let mut process = self.process.borrow_mut();
            let process = process.as_mut();
            match (input, process) {
                (Input::Menu { at }, process) => {
                    opens_menu = !self.ask_menu(process, at, takes_input);
                }
                (_, None) => {}
                (Input::Focus(gained), Some(process)) => process.set_focused(gained),
                // A box would go on scrolling by itself if the page did not hear of this.
                (
                    Input::PointerButton {
                        x,
                        y,
                        button: Button::Up { .. },
                    },
                    Some(process),
                ) if !takes_input => process.pointer_moved(x, y, false),
                // Meant for the picture of the page before: it must not
                // move the next page from where it was left.
                _ if !takes_input => {}
                (Input::Copy, Some(process)) => self.ask_text(process),
                (Input::Key { key, modifiers }, Some(process)) => process.key(key, modifiers),
                (Input::Text(text), Some(process)) => process.text(text),
                (Input::PointerMoved { x, y, held }, Some(process)) => {
                    process.pointer_moved(x, y, held);
                }
                (Input::Wheel { x, y }, Some(process)) => process.wheel(x, y),
                (Input::PointerButton { x, y, button }, Some(process)) => {
                    process.pointer_button(x, y, button);
                }
            }
        }
        if let Some(process) = self.process.borrow_mut().as_mut() {
            let mut loads = self.loads.borrow_mut();
            for change in process.pump() {
                match change {
                    Change::Wanted(wanted) => match &mut *loads {
                        Some(loads) => {
                            if loads.want(&wanted).is_err() {
                                process.impossible("a request the rules find impossible");
                                // The next look tells of it, and nothing else calls it.
                                (self.wake)();
                            }
                        }
                        None => answer(process, &wanted),
                    },
                    // The person is in another program or window by now, where they may have
                    // copied something else.
                    Change::Copied(_) if window_in_front() != self.copied_in.get() => {}
                    Change::Found(found) => {
                        let mut find = self.find.borrow_mut();
                        if find.is_open {
                            find.found = Some(found);
                            changes.push(change);
                        }
                    }
                    change => changes.push(change),
                }
            }
        }
        let was_asking = self.asking.borrow().is_some();
        if was_asking {
            self.keep_page_asked_from(&mut changes);
        } else {
            self.pump_before();
        }
        self.load_site();
        if was_asking && self.asking.borrow().is_none() {
            // Whether the page before answered is no matter of this one.
            changes.clear();
        }
        if !was_asking {
            changes = self.heard(changes);
        } else if changes.contains(&Change::Complete) {
            self.complete.set(true);
        }
        self.dim(&changes);
        let asks = self.asking.borrow().is_some();
        // A tab opened behind another draws nothing before it is shown for the first time.
        let has_drawn = self.shows.get() || self.sent.get().is_none();
        if !asks && has_drawn && self.complete.get() {
            self.loading.set(false);
        }
        let has_ended = was_loading && !self.loading.get();
        if !asks && (has_ended || (!has_shown && self.shows.get())) {
            changes.extend(self.missing_title());
        }
        self.give_up_picture();
        if opens_menu {
            changes.push(Change::MenuAt(MenuAbout::default()));
        }
        changes
    }

    /// Whether the page can do something now for the person.
    pub fn is_ready(&self) -> bool {
        self.process.borrow().is_some() && self.takes_input() && !self.hung()
    }

    /// Whether what the person does goes to the page shown.
    fn takes_input(&self) -> bool {
        self.shows.get() && self.goes_by_page()
    }

    /// Asks for the marked text, for the clipboard: [`Change::Copied`] brings it.
    pub fn copy(&self) {
        if self.takes_input() {
            self.tell(|process| self.ask_text(process));
        }
    }

    fn ask_text(&self, process: &mut PageProcess) {
        self.copied_in.set(window_in_front());
        process.copy();
    }

    /// Marks all text of the page.
    pub fn select_all(&self) {
        if self.takes_input() {
            self.tell(PageProcess::select_all);
        }
    }

    /// Whether the find bar can open: something of the page shows, and the tab goes by it.
    pub fn can_find(&self) -> bool {
        self.process.borrow().is_some() && self.takes_input()
    }

    /// Opens the find bar, or stays with the open one. Returns whether the page process was
    /// asked what is marked, which is what to look for next ([`Change::MarkedLine`]).
    /// Without a page to search it opens none.
    pub fn open_find(&self) -> Option<bool> {
        if !self.can_find() {
            return None;
        }
        self.find.borrow_mut().is_open = true;
        let mut process = self.process.borrow_mut();
        Some(process.as_mut().is_some_and(PageProcess::ask_marked_line))
    }

    /// The words in the find bar: the page process gets them while the bar is open, and at
    /// no other time.
    pub fn look_for(&self, words: String) {
        let mut find = self.find.borrow_mut();
        if find.is_open {
            find.words.clone_from(&words);
            find.is_asked = true;
            // What it said was about other words.
            find.found = None;
            self.tell(|process| process.find(words));
        }
    }

    /// Goes to the next match, or the one before. False if nothing is looked for.
    pub fn find_next(&self, forward: bool) -> bool {
        let find = self.find.borrow();
        let looks = find.is_open && find.is_asked && !find.words.is_empty();
        if looks {
            self.tell(|process| process.find_next(forward));
        }
        looks
    }

    /// Closes the find bar, if it is open: the current match becomes marked text. Whatever has
    /// the tab go by another page must call this first, so that no page gets words that were
    /// meant for the one before.
    pub fn close_find(&self) -> bool {
        let mut find = self.find.borrow_mut();
        find.is_asked = false;
        find.found = None;
        let was_open = std::mem::take(&mut find.is_open);
        if was_open {
            self.tell(PageProcess::close_find);
        }
        was_open
    }

    /// What was looked for last in this tab.
    pub fn last_words(&self) -> String {
        self.find.borrow().words.clone()
    }

    /// What the find bar says, if it is open.
    pub fn finding(&self) -> Option<FindStatus> {
        let find = self.find.borrow();
        find.is_open.then(|| FindStatus {
            is_asked: find.is_asked,
            found: find.found,
            is_loading: self.loading.get() && !self.complete.get(),
            is_only_part: self.partial.borrow().is_only_part(),
        })
    }

    /// The person asked for a menu at this point, or with the keyboard. Whether the page
    /// process is asked what is there; if not, the menu is the page's and opens at once.
    fn ask_menu(
        &self,
        process: Option<&mut PageProcess>,
        at: Option<(f32, f32)>,
        takes_input: bool,
    ) -> bool {
        self.menu_at.set(at.map_or(KEYBOARD_MENU_AT, |(x, y)| {
            let zoom = self.zoom.get();
            (f64::from(x) * zoom, f64::from(y) * zoom)
        }));
        let Some(process) = process else {
            return false;
        };
        // An answer about an earlier point must not open its menu over this one.
        process.forget_menu();
        at.is_some_and(|(x, y)| takes_input && process.ask_menu(x, y))
    }

    /// Where the menu asked for last opens ([`Change::MenuAt`]), in logical pixels from the
    /// corner of the page area.
    pub fn menu_at(&self) -> (f64, f64) {
        self.menu_at.get()
    }

    /// Dims the picture of a page process that does not answer.
    fn dim(&self, changes: &[Change]) {
        for change in changes {
            match change {
                Change::Hung => self.area.set_dimmed(true),
                Change::Responding => self.area.set_dimmed(false),
                _ => {}
            }
        }
    }

    /// Does what follows from what the page opened last said, and returns what is left of it
    /// for the browser.
    fn heard(&self, changes: Vec<Change>) -> Vec<Change> {
        let mut left = Vec::new();
        for change in changes {
            match &change {
                Change::Scrolled(to) => self.history.borrow_mut().scrolled(*to),
                Change::ScrolledBefore { jump, to } => {
                    self.history.borrow_mut().scrolled_before(*jump, *to);
                }
                Change::Title(title) => {
                    self.titled.set(true);
                    if self.before.borrow().is_some() {
                        *self.held_title.borrow_mut() = Some(title.clone());
                        continue;
                    }
                }
                Change::Notice(_) | Change::StyleSheetMissing { .. } | Change::Forwards(_) => {
                    self.partial.borrow_mut().hear(&change);
                }
                Change::Ready => self.ready.set(true),
                Change::Complete => self.complete.set(true),
                Change::Picture if self.stopped.get().is_some() => {}
                Change::Picture if !self.ready.get() => {
                    // Still of the page before, by the same page process.
                    if let Some(before) = self.before.borrow_mut().as_mut() {
                        let process = self.process.borrow();
                        let picture = process.as_ref().and_then(|process| process.picture());
                        before.show(picture, &self.area);
                    }
                    continue;
                }
                Change::Picture => left.extend(self.show_picture()),
                Change::NoText if self.is_refused_for_breaking_off() => {
                    self.refuse(Refusal::BrokeOff, None);
                    self.moved.set(true);
                    // The page process has ended with this.
                    break;
                }
                Change::NoText => {
                    let has_ended = self.return_to_before();
                    left.push(change);
                    if has_ended {
                        // The rest is of that page process.
                        break;
                    }
                    continue;
                }
                Change::LoadsTooLong if !self.loading.get() => continue,
                // It shows something, and that stays.
                Change::LoadsTooLong if self.shows.get() => self.loading.set(false),
                Change::LoadsTooLong => {
                    self.give_up_stopped();
                    // The rest is about the page that was given up.
                    break;
                }
                Change::BeforeGone => {
                    // What the page area shows of it stays.
                    self.close_before();
                }
                Change::Stopped(stop) => {
                    self.loading.set(false);
                    self.shows.set(false);
                    if let Some(cause) = Cause::of(stop) {
                        self.close_find();
                        self.close_before();
                        self.stopped.set(Some(cause));
                        self.forget_loads();
                        self.area.clear();
                    }
                }
                _ => {}
            }
            left.push(change);
        }
        left
    }

    /// Shows the latest picture of the page opened last. The first ends the page before, and
    /// returns the title that waited for it.
    fn show_picture(&self) -> Option<Change> {
        let process = self.process.borrow();
        let picture = process.as_ref().and_then(|process| process.picture())?;
        self.area.show(picture);
        self.partial.borrow_mut().drawn(picture.complete);
        if self.shows.replace(true) {
            return None;
        }
        self.close_before();
        if !self.is_error.get() && matches!(self.place(), Place::Address(_)) {
            self.visits.set(self.visits.get() + 1);
            self.visited.set(true);
        }
        self.held_title.take().map(Change::Title)
    }

    /// Whether a page without text is one that broke off, for which the browser has a page of
    /// its own. Stopped as well, it gives way to the page before like any other.
    fn is_refused_for_breaking_off(&self) -> bool {
        let partial = self.partial.borrow();
        partial.broke_off() && !(partial.is_stopped() && self.before.borrow().is_some())
    }

    /// The page opened last was stopped and has no text: the page before is the tab's again.
    /// Whether the page process that said so has ended with this.
    fn return_to_before(&self) -> bool {
        self.close_find();
        let before = self.before.take();
        let has_ended = before.as_ref().is_none_or(|b| b.process.is_some());
        match before {
            Some(before) => {
                *self.history.borrow_mut() = self.take_back(before);
                self.leave_site();
            }
            // It ended meanwhile.
            None => self.show_no_page(),
        }
        self.moved.set(true);
        has_ended
    }

    /// The page opened last still shows nothing a while after it was stopped: the page before is
    /// the tab's again, or else the tab is without a page. The page process of the page opened
    /// last ends, unless it is also the one of the page before, which then has to draw that one
    /// or counts as hung.
    fn give_up_stopped(&self) {
        match self.give_up_opened() {
            Some(list) => {
                *self.history.borrow_mut() = list;
                self.leave_site();
            }
            None => self.show_no_page(),
        }
        self.moved.set(true);
    }

    /// Hears the page before, if it has a page process of its own. It is only drawn for a new
    /// size, and if it ends, only its picture stays.
    fn pump_before(&self) {
        let mut before = self.before.borrow_mut();
        let Some(kept) = before.as_mut() else { return };
        let Some(process) = &mut kept.process else {
            return;
        };
        let changes = process.pump();
        changes.iter().for_each(|change| kept.partial.hear(change));
        let has_stopped = |change: &Change| matches!(change, Change::Stopped(_));
        if changes.iter().any(has_stopped) {
            *before = None;
        } else if changes.contains(&Change::Picture) {
            let process = kept.process.take();
            kept.show(process.as_ref().and_then(|p| p.picture()), &self.area);
            kept.process = process;
        }
    }

    /// What the page still shown says counts for little while its tab waits for another. If
    /// the tab goes by the other address already, only its picture stays, drawn again when
    /// the page area has another size and for nothing else.
    fn keep_page_asked_from(&self, changes: &mut Vec<Change>) {
        let has_stopped = |change: &Change| matches!(change, Change::Stopped(_));
        let goes_by_page = {
            let asking = self.asking.borrow();
            asking.as_ref().is_some_and(|asking| asking.goes_by_page)
        };
        if changes.iter().any(has_stopped) {
            self.leave_page();
            self.loading.set(true);
            if let Some(asking) = self.asking.borrow_mut().as_mut() {
                asking.keeps_page = false;
            }
        } else if changes.contains(&Change::Picture)
            && let Some(picture) = self.process.borrow().as_ref().and_then(|p| p.picture())
            && let Some(asking) = self.asking.borrow_mut().as_mut()
        {
            let is_resized = std::mem::replace(&mut asking.drawn, picture.size) != picture.size;
            if is_resized || goes_by_page {
                self.area.show(picture);
            }
        }
        for change in changes.iter() {
            self.partial.borrow_mut().hear(change);
            if let Change::Scrolled(to) = change
                && goes_by_page
            {
                self.scrolled_while_asking(*to);
            }
            if let Change::ScrolledBefore { jump, to } = change {
                if let Some(list) = self
                    .asking
                    .borrow_mut()
                    .as_mut()
                    .and_then(|a| a.list.as_mut())
                {
                    list.scrolled_before(*jump, *to);
                }
                self.history.borrow_mut().scrolled_before(*jump, *to);
            }
        }
        changes.retain(|change| match change {
            Change::Complete | Change::Hung | Change::Responding => true,
            Change::LinkFollowed { .. }
            | Change::MenuAt(_)
            | Change::Copied(_)
            | Change::NotCopied(_)
            | Change::Found(_)
            | Change::MarkedLine(_) => goes_by_page,
            _ => false,
        });
    }

    /// The page still shown was scrolled, which both lists have to know: the one with it, and
    /// the one that goes on to the page asked for.
    fn scrolled_while_asking(&self, to: [f32; 2]) {
        let mut asking = self.asking.borrow_mut();
        let Some(asking) = asking.as_mut() else {
            return;
        };
        let Some(list) = &mut asking.list else { return };
        list.scrolled(to);
        let mut next = list.clone();
        if asking.load != Load::Reload {
            next.follow(self.place());
        }
        *self.history.borrow_mut() = next;
    }

    /// Has the rules for real sites go on, and gives the page process what they pass on.
    fn load_site(&self) {
        let steps = match self.loads.borrow_mut().as_mut() {
            Some(loads) => loads.go_on(&self.starter.launcher),
            None => return,
        };
        for step in steps {
            match step {
                ForPage::Open {
                    address,
                    sent,
                    status,
                    forwards_to,
                } => {
                    self.is_error.set(is_error_page(status));
                    self.answered(&address, sent);
                    let mut partial = self.partial.borrow_mut();
                    partial.answered(status, forwards_to);
                }
                ForPage::Nothing(NoPage { why, forwarded_to }) => {
                    self.refuse(why, forwarded_to);
                    self.moved.set(true);
                }
                ForPage::Contents(piece) => self.tell(|process| process.add(&piece)),
                ForPage::End(end) => {
                    let broke_off = self.partial.borrow_mut().ended(end);
                    self.tell(if broke_off {
                        PageProcess::break_off
                    } else {
                        PageProcess::end
                    });
                }
                ForPage::File(file, part) => self.tell(|process| process.tell(file, part)),
                ForPage::NoFile(file, why) => {
                    self.partial.borrow_mut().not_loaded(file.number(), why);
                    self.tell(|process| process.tell(file, FilePart::Missing));
                }
            }
        }
    }

    /// Tells the page process something. One that could not be started hears nothing.
    fn tell(&self, tell: impl FnOnce(&mut PageProcess)) {
        if let Some(process) = self.process.borrow_mut().as_mut() {
            tell(process);
        }
    }

    /// The site asked for has a page, at this address after all redirects.
    fn answered(&self, address: &WebAddress, sent: Sent) {
        let asking = self.asking.take();
        let load = asking.as_ref().map_or(Load::Open, |asking| asking.load);
        let list = asking.and_then(|asking| asking.list);
        self.moved.set(true);
        let location = WebLocation::parse(address.as_str());
        let (Ok(location), Some(site)) = (location, address.site()) else {
            return self.refuse(Refusal::UnreadableAnswer, None);
        };
        self.history.borrow_mut().moved(location);
        *self.no_way_from.borrow_mut() = None;
        // If its size cannot be sent, the next `set_area` tries again.
        let address = address.as_str().to_owned();
        let _ = self.open_page(address, sent, Holds::Site(site), load, list);
    }

    /// Stop, before the site has answered: the page before stays, in its place in the
    /// list. Without one the page area is empty until Reload or a move.
    fn stop_asking(&self, asking: Asking) {
        self.loading.set(false);
        let Some(list) = asking.list.filter(|_| asking.keeps_page) else {
            return self.show_no_page();
        };
        *self.history.borrow_mut() = list;
        // Zooming moved it meanwhile, which nobody was told.
        if let Some(process) = self.process.borrow().as_ref() {
            self.history.borrow_mut().scrolled(process.scroll());
            // Nor were the pictures it drew meanwhile shown.
            if let Some(picture) = process.picture() {
                self.area.show(picture);
            }
        }
        self.leave_site();
    }

    /// The tab is without a page: the page area is empty until Reload or a move.
    fn show_no_page(&self) {
        self.show_nothing();
        self.titled.set(false);
        self.pending.borrow_mut().extend(self.missing_title());
        (self.wake)();
    }

    /// The tab is at the page before again, for which nothing is loaded any more.
    fn leave_site(&self) {
        if *self.holds.borrow() == Holds::TestPages {
            *self.loads.borrow_mut() = None;
        } else if let Some(loads) = self.loads.borrow_mut().as_mut() {
            loads.leave();
        }
        // The requests end with the next look.
        (self.wake)();
    }

    /// Puts [`OwnTab::pump`] off: the listener's `wake` is called again in a moment.
    pub fn wake_later(&self) {
        if let Some(process) = self.process.borrow().as_ref() {
            process.wake_later();
        } else if let Some(loads) = self.loads.borrow().as_ref() {
            loads.wake_later();
        }
    }

    /// Gives up the picture of a hidden tab. A page that has not shown yet does so first,
    /// and one that does not answer keeps its last picture to show dimmed.
    fn give_up_picture(&self) {
        if self.showing.get() != Showing::Hidden
            || self.gave_up.get()
            || !self.shows.get()
            || self.asking.borrow().is_some()
            || self.hung()
        {
            return;
        }
        if let Some(process) = self.process.borrow_mut().as_mut() {
            process.hide();
            self.area.give_up_picture();
            self.gave_up.set(true);
        }
    }

    /// Whether the tab is shown but its page has yet to draw what to show.
    pub fn awaits_picture(&self) -> bool {
        self.showing.get() != Showing::Hidden
            && self.process.borrow().is_some()
            && self.stopped.get().is_none()
            && !self.hung()
            && !self.area.has_picture()
    }

    /// Why the tab shows the stopped page, if it does.
    pub fn stopped(&self) -> Option<Cause> {
        self.stopped.get()
    }

    /// Whether its page process has not answered for five seconds.
    pub fn hung(&self) -> bool {
        self.process
            .borrow()
            .as_ref()
            .is_some_and(PageProcess::hung)
    }

    /// Gives a page process that is not answering another five seconds; the
    /// next [`OwnTab::pump`] takes the dimming away.
    pub fn wait(&self) {
        if let Some(process) = self.process.borrow_mut().as_mut() {
            process.wait();
        }
    }

    /// Ends a page process that is not answering; the next [`OwnTab::pump`]
    /// shows the stopped page.
    pub fn close_hung(&self) {
        if let Some(process) = self.process.borrow_mut().as_mut() {
            process.close_hung();
        }
    }

    /// Stops (`true`) or restarts every thread of the page process, so it
    /// stops answering, for tests.
    #[cfg(test)]
    pub fn suspend_for_tests(&self, suspend: bool) {
        if let Some(process) = self.process.borrow().as_ref() {
            process.suspend_for_tests(suspend).unwrap();
        }
    }

    /// Gives a page process that attacks what it is told to an order, for tests.
    #[cfg(test)]
    pub fn order_for_tests(&self, order: &str) {
        if let Some(process) = self.process.borrow_mut().as_mut() {
            process.text(order.into());
        }
    }

    /// Opens `html` in place of the page, under the same address, for tests of
    /// what no shipped test page holds.
    #[cfg(test)]
    pub fn load_for_tests(&self, html: &[u8]) {
        self.begin_loading();
        if let Some(process) = self.process.borrow_mut().as_mut() {
            let opening = Opening {
                address: self.address(),
                sent: Sent::default(),
                scroll: None,
            };
            process.open(opening);
            process.add(html);
            process.end();
        }
    }

    #[cfg(test)]
    pub fn status(&self) -> Option<Status> {
        self.process
            .borrow()
            .as_ref()
            .map(|process| process.status().clone())
    }

    /// How far down the page is scrolled, in CSS pixels, for tests.
    #[cfg(test)]
    pub fn scroll(&self) -> f32 {
        self.scrolled()[1]
    }

    /// How far to the right and down, for tests.
    #[cfg(test)]
    pub fn scrolled(&self) -> [f32; 2] {
        let process = self.process.borrow();
        process.as_ref().map_or([0.0; 2], PageProcess::scroll)
    }

    /// The addresses in the tab's list, for tests.
    #[cfg(test)]
    pub fn list_for_tests(&self) -> Vec<String> {
        self.history.borrow().addresses()
    }

    /// The number of the page process running the page, for tests.
    #[cfg(test)]
    pub fn process_number(&self) -> Option<u32> {
        self.process.borrow().as_ref().map(PageProcess::number)
    }

    /// Windows' numbers of the page process of the page opened last, and of the one that
    /// only the page before still has, for tests.
    #[cfg(test)]
    pub fn process_ids(&self) -> [Option<u32>; 2] {
        let id = |process: &PageProcess| process.id_for_tests();
        let before = self.before.borrow();
        let before = before.as_ref().and_then(|before| before.process.as_ref());
        [self.process.borrow().as_ref().map(id), before.map(id)]
    }

    /// Whether the page before is still shown in place of the one opened last, for tests.
    #[cfg(test)]
    pub fn shows_before(&self) -> bool {
        self.before.borrow().is_some()
    }

    /// Ends the page process as a crash would, for tests.
    #[cfg(test)]
    pub fn crash_for_tests(&self) {
        if let Some(process) = self.process.borrow().as_ref() {
            process.kill_for_tests();
        }
    }

    /// Stops the page for a reason no page process gave, for tests.
    #[cfg(test)]
    pub fn stop_for_tests(&self, stop: Stop) {
        self.pending.borrow_mut().push(Change::Stopped(stop));
        (self.wake)();
    }

    /// Calls `paint` with the browser's own copy of the latest picture: the only
    /// pixels an own-engine tab ever shows.
    #[cfg(test)]
    pub fn with_picture<R>(&self, paint: impl FnOnce(Option<&PagePicture>) -> R) -> R {
        paint(self.process.borrow().as_ref().and_then(|p| p.picture()))
    }

    #[cfg(test)]
    pub fn visible(&self) -> bool {
        self.area.is_visible()
    }

    /// The window's display scale, used for the next `set_area`.
    pub fn set_scale(&self, scale: f64) {
        if scale.is_finite() && scale > 0.0 {
            self.scale.set(scale);
            self.area.set_scale(scale);
        }
    }

    pub fn zoom(&self) -> f64 {
        self.zoom.get()
    }

    /// Zooms the page, which is drawn again for it, and every later one in this tab.
    pub fn set_zoom(&self, zoom: f64) -> Result<(), String> {
        self.zoom.set(zoom);
        self.area.set_zoom(zoom);
        match self.sent.get() {
            Some(size) => self.ask_for_size(size.width, size.height),
            None => Ok(()),
        }
    }

    pub fn zoom_step(&self, increase: bool) -> Result<(), String> {
        self.set_zoom(crate::engine::next_zoom(self.zoom(), increase))
    }

    /// Has the page drawn at a size in screen pixels, unless it already is at the
    /// current scale and zoom.
    fn ask_for_size(&self, width: u32, height: u32) -> Result<(), String> {
        let size = Some(PageSize {
            width,
            height,
            scale: self.scale.get() * self.zoom.get(),
            scrollbar: crate::page_area::scrollbar(self.scale.get()),
        });
        if self.sent.get() == size {
            return Ok(());
        }
        self.sent.set(size);
        // With its picture given up, a page gets the size when it is shown.
        if let Some(before) = self.before.borrow_mut().as_mut().filter(|b| !b.gave_up)
            && let Some(process) = &mut before.process
        {
            self.send_size(process)?;
        }
        match self.process.borrow_mut().as_mut() {
            Some(process) if !self.gave_up.get() => self.send_size(process),
            _ => Ok(()),
        }
    }

    pub fn area(&self) -> &PageAreaWindow {
        &self.area
    }
}

/// Gives a test page the file it asked for, if it is one of those built into the browser.
fn answer(process: &mut PageProcess, wanted: &Wanted) {
    let (file, address) = (wanted.file, wanted.address.as_str());
    let Some(bytes) = own_engine::file(wanted.kind, address) else {
        return process.tell(file, FilePart::Missing);
    };
    if wanted.kind == FileKind::StyleSheet {
        let address = address.to_owned();
        let sent = Sent::default();
        process.tell(file, FilePart::StyleSheet { address, sent });
    }
    process.tell(file, FilePart::Contents(bytes.to_vec()));
    process.tell(file, FilePart::Whole);
}

impl Drop for OwnTab {
    fn drop(&mut self) {
        self.end_process();
        self.close_before();
    }
}

impl ContentEngine for OwnTab {
    fn integration(&self) -> HostIntegration {
        HostIntegration {
            presentation: Presentation::HostPresented,
            input: InputRouting::Forwarded,
        }
    }

    /// What the system engine is told to load is never opened here:
    /// [`OwnTab::open`] is the only way to go to a place.
    fn load(&self, _target: &LoadTarget) -> EngineResult<()> {
        Err("The own engine cannot be told to load this.".into())
    }

    /// Reload always starts a fresh page process, whether or not the page
    /// stopped, and checks a refused place again. Stop keeps what there is: the page before
    /// until a real site has answered, and then what has arrived, or the page before if
    /// there is no text in that or its page process hangs. A page that shows nothing
    /// [`AFTER_STOP`](page_bridge::host::AFTER_STOP) later is given up. Without a page before, a test page that has shown nothing
    /// yet ends with its page process, and the page area is empty until Reload or a move.
    fn navigate(&self, command: NavigationCommand) -> EngineResult<()> {
        match command {
            NavigationCommand::Stop => {
                if let Some(asking) = self.asking.take() {
                    self.stop_asking(asking);
                } else if self.loading.get()
                    && (self.loads.borrow().is_some() || self.before.borrow().is_some())
                {
                    // What has arrived includes what waits here.
                    self.load_site();
                    self.partial.borrow_mut().stop();
                    let before = self.before.borrow().as_ref().map(|b| b.process.is_some());
                    if before == Some(true) && self.hung() {
                        // Whether it has text would never be known.
                        self.return_to_before();
                        (self.wake)();
                        return Ok(());
                    }
                    if before.is_some() {
                        self.tell(PageProcess::stop_page);
                    }
                    if let Some(loads) = self.loads.borrow_mut().as_mut() {
                        loads.cut_off();
                    }
                    self.tell(PageProcess::limit_loading);
                    self.load_site();
                    (self.wake)();
                } else if self.shows.get() && self.loading.get() {
                    // A test page, of which everything has been sent.
                    self.tell(PageProcess::limit_loading);
                } else if self.loading.replace(false) {
                    self.end_process();
                    *self.pending.borrow_mut() = self.missing_title().into_iter().collect();
                    self.area.clear();
                    (self.wake)();
                }
            }
            NavigationCommand::Reload => {
                self.go(Load::Reload, Who::Person, |_| Some(Step::Load))?
            }
            NavigationCommand::Back => self.go(Load::Open, Who::Person, History::back)?,
            NavigationCommand::Forward => self.go(Load::Open, Who::Person, History::forward)?,
        }
        Ok(())
    }

    fn history(&self) -> (bool, bool) {
        self.list_shown().ways()
    }

    fn set_visible(&self, visible: bool) -> EngineResult<()> {
        self.area.set_visible(visible);
        self.showing.set(if visible {
            Showing::Shown
        } else {
            Showing::Hidden
        });
        if let Some(process) = self.process.borrow().as_ref() {
            process.set_shown(visible);
        }
        if let Some(before) = self.before.borrow_mut().as_mut()
            && let Some(process) = &mut before.process
        {
            process.set_shown(visible);
            if visible && std::mem::take(&mut before.gave_up) {
                self.send_size(process)?;
            }
        }
        if !visible {
            self.give_up_picture();
        } else if self.gave_up.replace(false)
            && let Some(process) = self.process.borrow_mut().as_mut()
        {
            self.send_size(process)?;
        }
        Ok(())
    }

    /// The page area takes the keyboard; what is not a browser shortcut is
    /// forwarded to the page.
    fn focus(&self) -> EngineResult<()> {
        self.area.focus()?;
        Ok(())
    }

    /// Places the page area and, when its size or scale changed, sends the page
    /// process the size in screen pixels; it draws a new picture for it.
    fn set_area(&self, area: PageArea) -> EngineResult<()> {
        let scale = self.scale.get();
        let pixels = |logical: f64| (logical * scale).round() as i32;
        let side = |logical: f64| (logical.max(1.0) * scale).round().max(1.0) as u32;
        let (width, height) = (side(area.width), side(area.height));
        self.area
            .place(pixels(area.x), pixels(area.y), width as i32, height as i32)?;
        Ok(self.ask_for_size(width, height)?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use page_bridge::{
        message::FONT_FILES,
        windows::{Lockdown, Program},
    };
    use std::{
        path::{Path, PathBuf},
        sync::{Condvar, Mutex},
        time::{Duration, Instant},
    };
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{SendMessageW, WM_CHAR, WM_KEYDOWN, WM_MOUSEWHEEL},
    };

    /// The page program `cargo build -p rust-browser-page` put beside this
    /// test's own folder.
    fn page_program() -> PathBuf {
        let test = std::env::current_exe().unwrap();
        let profile = test.parent().and_then(Path::parent).unwrap();
        let program = profile.join(Program::Page.file_name());
        assert!(
            program.exists(),
            "build the page program first: cargo build -p rust-browser-page ({})",
            program.display()
        );
        program
    }

    fn engine_file(path: &str) -> Vec<u8> {
        std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("engine")
                .join(path),
        )
        .unwrap()
    }

    /// Opens an own-engine tab on the "rules" test page as it ships with the
    /// browser and resizes it through `ContentEngine`, under the lockdown the
    /// browser uses (a standard AppContainer with `PAGE_LOCKDOWN=appcontainer`,
    /// as on CI machines). Its page area has no parent window here.
    #[test]
    #[ignore = "native: needs the page program built; run with --ignored"]
    fn native_own_tab_shows_a_test_page_from_a_locked_down_page_process() {
        let lockdown = match std::env::var("PAGE_LOCKDOWN").as_deref() {
            Ok("appcontainer") => Lockdown::AppContainer,
            _ => Lockdown::Lpac,
        };
        let launcher = Launcher::new(lockdown, &[(Program::Page, &page_program())]).unwrap();
        let fonts = SharedFonts::new(
            FONT_FILES
                .map(|name| engine_file(&format!("fonts/{name}")))
                .each_ref()
                .map(Vec::as_slice),
        )
        .unwrap();
        let starter = Rc::new(Starter {
            launcher,
            fonts,
            fetching: Fetching::new(Arc::new(|| {})),
            sites: Cell::new(Sites::of_this_build(None)),
            proxy: Cell::new(crate::native_proxy::read),
            expiry_dismissed: Cell::new(false),
        });
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        let wake = {
            let signal = Arc::clone(&signal);
            Arc::new(move || {
                *signal.0.lock().unwrap() = true;
                signal.1.notify_all();
            })
        };
        let shortcuts = Rc::new(RefCell::new(Vec::new()));
        let listener = Listener {
            // F5 is the browser's here.
            shortcut: {
                let shortcuts = Rc::clone(&shortcuts);
                Box::new(move |key, _, repeats| {
                    let taken = key == 0x74;
                    if taken {
                        shortcuts.borrow_mut().push((key, repeats));
                    }
                    taken
                })
            },
            focused: Box::new(|| {}),
            wake,
        };
        let tab = OwnTab::start(starter, Place::test_page("rules"), None, listener).unwrap();
        tab.set_scale(1.5);

        let integration = tab.integration();
        assert_eq!(integration.presentation, Presentation::HostPresented);
        assert_eq!(integration.input, InputRouting::Forwarded);
        assert!(
            tab.load(&LoadTarget::web("https://example.com/").unwrap())
                .is_err()
        );
        assert!(tab.load(&LoadTarget::Blank).is_err());

        let title = RefCell::new(None);
        let wait_until = |what: &str, done: &dyn Fn() -> bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                for change in tab.pump() {
                    if let Change::Title(text) = change {
                        *title.borrow_mut() = Some(text);
                    }
                }
                if done() {
                    return;
                }
                let left = deadline
                    .checked_duration_since(Instant::now())
                    .unwrap_or_else(|| panic!("no {what}: {:?}", tab.status()));
                let sent = signal.0.lock().unwrap();
                *signal.1.wait_timeout_while(sent, left, |s| !*s).unwrap().0 = false;
            }
        };
        let area = |width, height| PageArea {
            x: 0.0,
            y: 80.0,
            width,
            height,
        };
        tab.set_area(area(800.0, 600.0)).unwrap();
        let size = || tab.with_picture(|p| p.map(|p| (p.width, p.height)));
        wait_until("first picture", &|| size() == Some((1200, 900)));
        tab.set_area(area(400.0, 300.0)).unwrap();
        wait_until("smaller picture", &|| size() == Some((600, 450)));

        // A shortcut stays with the browser; another key scrolls the page.
        let send = |message: u32, wparam: usize| {
            // SAFETY: sends a message to this thread's own window.
            unsafe {
                SendMessageW(
                    tab.area().hwnd(),
                    message,
                    Some(WPARAM(wparam)),
                    Some(LPARAM(0)),
                );
            }
        };
        tab.area().take_input();
        send(WM_KEYDOWN, 0x74);
        assert_eq!(*shortcuts.borrow(), [(0x74, false)]);
        assert_eq!(tab.area().take_input(), []);
        // Text arrives in UTF-16 halves; control characters are not text.
        for unit in "é🦀\r".encode_utf16() {
            send(WM_CHAR, unit.into());
        }
        assert_eq!(
            tab.area().take_input(),
            [Input::Text("é".into()), Input::Text("🦀".into())]
        );
        send(WM_KEYDOWN, 0x28);
        wait_until("scrolled page", &|| tab.scroll() == 40.0);
        send(WM_KEYDOWN, 0x24);
        wait_until("page back at its top", &|| tab.scroll() == 0.0);

        // Zoomed, the page has the same screen pixels, and a point or a notch of the wheel
        // is as much less of it.
        let pixels = || tab.with_picture(|p| p.map(|p| p.pixels.clone())).unwrap();
        let at_100 = pixels();
        tab.set_zoom(2.0).unwrap();
        wait_until("zoomed picture", &|| pixels() != at_100);
        assert_eq!(size(), Some((600, 450)));
        let at_200 = pixels();
        let turned = |zoom: f64| {
            tab.set_zoom(zoom).unwrap();
            tab.area().take_input();
            send(WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16);
            match tab.area().take_input()[..] {
                // The box where the pointer is scrolls.
                [
                    Input::PointerMoved {
                        x: 0.0,
                        y: pointer,
                        held: false,
                    },
                    Input::Wheel { x: 0.0, y },
                ] => [pointer, y],
                ref other => panic!("{other:?}"),
            }
        };
        let (near, far) = (turned(2.0), turned(1.0));
        assert_eq!(near.map(|y| y * 2.0), far);
        assert!(far[0] < 0.0, "the screen's corner is above the area");
        tab.set_zoom(2.0).unwrap();

        // Stopped before it shows, a page with text shows what there is of it; after that
        // there is nothing to stop.
        assert!(!tab.loading());
        tab.navigate(NavigationCommand::Stop).unwrap();
        assert_eq!(tab.status(), Some(Status::Running));
        tab.open(Place::test_page("start")).unwrap();
        assert!(tab.loading());
        assert_eq!(tab.address(), "rust-browser:test/start");
        assert_eq!(tab.history(), (true, false));
        assert!(tab.shows_before());
        tab.navigate(NavigationCommand::Stop).unwrap();
        assert!(pixels() == at_200, "the page before stays until then");
        wait_until("stopped page", &|| !tab.loading());
        assert!(!tab.shows_before() && pixels() != at_200);
        assert_eq!(tab.address(), "rust-browser:test/start");
        // Without a page before, Stop ends the load, its page process with it.
        tab.close();
        tab.open(Place::test_page("start")).unwrap();
        tab.navigate(NavigationCommand::Stop).unwrap();
        assert!(!tab.loading());
        assert_eq!(tab.status(), None);
        assert_eq!(tab.area().shown_size(), (0, 0));
        // Its title never came, and the last page's must not stay.
        assert_eq!(tab.pump(), [Change::Title(tab.address())]);
        assert_eq!(tab.pump(), []);
        // Going back opens the page in a fresh page process, at the tab's zoom.
        tab.navigate(NavigationCommand::Back).unwrap();
        assert!(tab.loading());
        // A key pressed before its first picture does not move it.
        send(WM_KEYDOWN, 0x28);
        wait_until("page gone back to", &|| !tab.loading());
        assert_eq!(tab.address(), "rust-browser:test/rules");
        assert_eq!(tab.scroll(), 0.0);
        assert_eq!(tab.history(), (false, true));
        assert_eq!(size(), Some((600, 450)));
        assert_eq!(tab.zoom(), 2.0);
        assert!(pixels() == at_200);
        tab.set_zoom(1.0).unwrap();
        wait_until("picture at 100% again", &|| pixels() == at_100);

        assert_eq!(tab.status(), Some(Status::Running));
        assert!(title.take().is_some_and(|t: String| !t.is_empty()));
        // A new tab's page area stays hidden until the browser shows it.
        assert!(!tab.visible());
        tab.set_visible(true).unwrap();
        assert!(tab.visible());
        // Hidden, it keeps its page process but no picture anywhere; shown, the
        // same page process draws it again.
        let number = tab.process_number();
        tab.set_visible(false).unwrap();
        assert!(!tab.visible());
        assert_eq!(size(), None);
        assert_eq!(tab.area().shown_size(), (0, 0));
        assert_eq!(tab.status(), Some(Status::Running));
        tab.set_visible(true).unwrap();
        assert!(tab.awaits_picture());
        wait_until("picture after hiding", &|| size() == Some((600, 450)));
        assert!(!tab.awaits_picture());
        assert_eq!(tab.process_number(), number);
        // A page hidden while it loads still opens, then gives its picture up.
        tab.navigate(NavigationCommand::Reload).unwrap();
        tab.set_visible(false).unwrap();
        wait_until("page opened while hidden", &|| !tab.loading());
        assert_eq!(size(), None);
        assert_eq!(tab.area().shown_size(), (0, 0));
        // So does one gone to after its picture was given up.
        tab.navigate(NavigationCommand::Forward).unwrap();
        wait_until("next page opened while hidden", &|| !tab.loading());
        tab.navigate(NavigationCommand::Back).unwrap();
        wait_until("page gone back to while hidden", &|| !tab.loading());
        assert_eq!(size(), None);
        // A new size waits until the tab is shown.
        tab.set_area(area(500.0, 400.0)).unwrap();
        let soon = Instant::now() + Duration::from_millis(500);
        wait_until("half a second", &|| {
            assert_eq!(size(), None);
            Instant::now() >= soon
        });
        tab.set_visible(true).unwrap();
        wait_until("its picture", &|| size() == Some((750, 600)));
        tab.set_area(area(400.0, 300.0)).unwrap();
        wait_until("its smaller picture", &|| size() == Some((600, 450)));
        // Until a picture for a new size arrives, the old one stays as it is in
        // the top-left corner, with the page's background around it.
        let background = tab.with_picture(|p| p.unwrap().background);
        let corner = tab.area().shown_pixel(599, 449);
        tab.set_area(area(500.0, 400.0)).unwrap();
        assert_eq!(tab.area().shown_size(), (600, 450));
        assert_eq!(tab.area().painted_pixel(599, 449), corner);
        assert_eq!(tab.area().painted_pixel(700, 100), Some(background));
        assert_eq!(tab.area().painted_pixel(100, 550), Some(background));
        wait_until("larger picture", &|| size() == Some((750, 600)));
        tab.set_area(area(400.0, 300.0)).unwrap();
        wait_until("smaller picture again", &|| size() == Some((600, 450)));
        tab.with_picture(|picture| {
            let picture = picture.unwrap();
            assert!(picture.complete);
            assert!(
                picture.pixels.chunks(4).any(|p| p != [255; 4]),
                "blank picture"
            );
            // The page area shows the same picture.
            let rgb = |x: u32, y: u32| {
                let at = ((y * picture.width + x) * 4) as usize;
                [
                    picture.pixels[at],
                    picture.pixels[at + 1],
                    picture.pixels[at + 2],
                ]
            };
            for (x, y) in [(0, 0), (300, 200), (599, 449)] {
                assert_eq!(tab.area().shown_pixel(x, y), Some(rgb(x, y)));
            }
        });
    }
}
