//! Opens a saved page in a real page process, as the browser does, and says how much memory
//! that took at most, or how long it took (`times.rs`).

mod times;

use crate::failed::Failed;
use crate::folder::{Got, SavedPage};
use crate::own;
use crate::recording::View;
use own_engine::{Delivery, FileKind, Sent};
use page_bridge::host::{Change, PageProcess, SharedFonts, Stop, Wanted};
use page_bridge::message::{self, FONT_FILES, FilePart, Opening};
use page_bridge::windows::{Launcher, Lockdown, Program};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long a page may take to open. While it is scrolled, one that does not answer for a
/// few seconds counts as hung before that.
const LIMIT: Duration = Duration::from_secs(60);
/// Files that a page asks for although nobody saved them, because the system engine does not:
/// a small picture of Frankenstein's.
const KNOWN_NOT_SAVED: [&str; 1] = ["https://www.gutenberg.org/cache/epub/84/pg84.qrcode.png"];
/// How long a page rests once it is open, and after each step: the times of the system
/// engine's measuring (`windows/measure.rs`), in which pictures near the screen are decoded.
const AFTER_OPENING: Duration = Duration::from_secs(1);
const AFTER_A_STEP: Duration = Duration::from_millis(100);

/// What starts page processes, and the fonts that they share.
pub struct PageProcesses {
    launcher: Launcher,
    fonts: SharedFonts,
}

impl PageProcesses {
    /// `program` is the page program. It is locked down as in the browser, or as CI's machines
    /// can (`PAGE_LOCKDOWN=appcontainer`), like the tests of the page process.
    pub fn new(program: &Path) -> Result<PageProcesses, String> {
        let lockdown = match std::env::var("PAGE_LOCKDOWN").as_deref() {
            Ok("appcontainer") => Lockdown::AppContainer,
            _ => Lockdown::Lpac,
        };
        let launcher = Launcher::new(lockdown, &[(Program::Page, program)]);
        let launcher = launcher.map_err(|e| format!("the page program cannot be started: {e}"))?;
        launcher.memory_reading().map_err(|e| e.to_string())?;
        let folder = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../fonts"));
        let mut fonts = [const { Vec::new() }; FONT_FILES.len()];
        for (font, name) in fonts.iter_mut().zip(FONT_FILES) {
            *font = std::fs::read(folder.join(name)).map_err(|e| format!("{name}: {e}"))?;
        }
        let fonts = SharedFonts::new(fonts.each_ref().map(Vec::as_slice));
        let fonts = fonts.map_err(|e| format!("the fonts cannot be shared: {e}"))?;
        Ok(PageProcesses { launcher, fonts })
    }

    /// Opens a saved page with its files, the page itself first, and scrolls it from start to
    /// end. Gives the most memory in bytes that its page process used meanwhile, its own and
    /// shared, with the browser's copy of the page's picture.
    pub fn most_memory(&self, page: &SavedPage, files: &[Got], view: View) -> Result<u64, Failed> {
        let first = files.first().ok_or(Failed::Incomplete)?;
        let mut tab = self.tab(page, files, view)?;
        tab.open(first);
        tab.until(|change| *change == Change::Complete)?;
        tab.rest(AFTER_OPENING)?;
        let screen = view.height as f32 / scale(view);
        while tab.scroll(screen)?.is_some() {
            tab.rest(AFTER_A_STEP)?;
        }
        let picture = tab.process.picture().filter(|picture| picture.complete);
        let picture = picture.ok_or(Failed::Incomplete)?.pixels.len() as u64;
        Ok(tab.process.most_memory().ok_or(Failed::Ended)? + picture)
    }

    /// Starts a page process for this page, with a page area. It is not opened yet.
    fn tab<'a>(
        &self,
        page: &'a SavedPage,
        files: &'a [Got],
        view: View,
    ) -> Result<Tab<'a>, Failed> {
        let bell = Arc::new(Bell::default());
        let rings = Arc::clone(&bell);
        let process =
            PageProcess::start(&self.launcher, &self.fonts, Arc::new(move || rings.ring()));
        let mut tab = Tab {
            process: process.map_err(|_| Failed::NotStarted)?,
            files: files.iter().map(|f| (f.address.as_str(), f)).collect(),
            left_out: page.left_out.iter().map(|l| l.address.as_str()).collect(),
            bell,
            is_complete: false,
            pictures: 0,
        };
        tab.process.set_shown(true);
        tab.size(view)?;
        Ok(tab)
    }
}

fn scale(view: View) -> f32 {
    view.zoom as f32 / 100.0
}

/// The browser's side of one page.
struct Tab<'a> {
    process: PageProcess,
    files: HashMap<&'a str, &'a Got>,
    /// What was not saved on purpose and is missing to the page.
    left_out: HashSet<&'a str>,
    bell: Arc<Bell>,
    /// The page has said that it is.
    is_complete: bool,
    /// How many have come.
    pictures: usize,
}

impl Tab<'_> {
    /// Gives the page area this size and zoom.
    fn size(&mut self, view: View) -> Result<(), Failed> {
        let View { width, height, .. } = view;
        let sized = self
            .process
            .resize(width, height, scale(view), own::SCROLLBAR);
        sized.map_err(|_| Failed::NotStarted)
    }

    /// Hands over all of the page itself.
    fn open(&mut self, page: &Got) {
        self.process.open(Opening {
            address: own::address(page).to_owned(),
            sent: as_message(own::sent(page, "text/html")),
            scroll: None,
        });
        self.process.add(&page.bytes);
        self.process.end();
    }

    /// Scrolls down this far, or up, and says when the picture of that was there. Nothing at
    /// the end of the page.
    fn scroll(&mut self, by: f32) -> Result<Option<Instant>, Failed> {
        self.process.wheel(0.0, by);
        // Answered once the wheel was, so that what has not moved by then is at its end.
        if !self.process.ask_menu(0.0, 0.0) {
            return Err(Failed::TooSlow);
        }
        let (mut answered, mut moved, mut shown) = (false, false, None);
        self.until(|change| {
            match change {
                Change::Scrolled(_) => (moved, shown) = (true, None),
                Change::Picture if moved => shown = shown.or_else(|| Some(Instant::now())),
                Change::MenuAt(_) => answered = true,
                _ => {}
            }
            answered && (!moved || shown.is_some())
        })?;
        Ok(shown)
    }

    /// Serves the page until this change.
    fn until(&mut self, mut is_it: impl FnMut(&Change) -> bool) -> Result<(), Failed> {
        let end = Instant::now() + LIMIT;
        while !self.serve(end, &mut is_it)? {
            if Instant::now() >= end {
                return Err(Failed::TooSlow);
            }
        }
        Ok(())
    }

    /// Serves the page for this long.
    fn rest(&mut self, time: Duration) -> Result<(), Failed> {
        let end = Instant::now() + time;
        while Instant::now() < end {
            self.serve(end, &mut |_| false)?;
        }
        Ok(())
    }

    /// Gives the page what it asked for, and says whether one of the changes was it. Waits
    /// for the next ones if not, until `end` at the latest.
    fn serve(
        &mut self,
        end: Instant,
        is_it: &mut dyn FnMut(&Change) -> bool,
    ) -> Result<bool, Failed> {
        let mut found = false;
        for change in self.process.pump() {
            found |= is_it(&change);
            self.is_complete |= change == Change::Complete;
            self.pictures += usize::from(change == Change::Picture);
            match change {
                Change::Wanted(wanted) => self.give(&wanted)?,
                Change::Stopped(Stop::OverMemory) => return Err(Failed::OverLimit),
                Change::Stopped(Stop::LowMemory) => return Err(Failed::LowMemory),
                Change::Stopped(_) => return Err(Failed::Ended),
                Change::Hung => return Err(Failed::TooSlow),
                Change::Notice(_) | Change::NoText => return Err(Failed::Incomplete),
                _ => {}
            }
        }
        if !found {
            self.bell.wait(end);
        }
        Ok(found)
    }

    /// Hands over a file as the browser does, or says that it is missing.
    fn give(&mut self, wanted: &Wanted) -> Result<(), Failed> {
        let kind = match wanted.kind {
            message::FileKind::StyleSheet => FileKind::StyleSheet,
            message::FileKind::Picture => FileKind::Picture,
        };
        let address = wanted.address.as_str();
        let file = self.files.get(address);
        if file.is_none() && !self.left_out.contains(address) && !KNOWN_NOT_SAVED.contains(&address)
        {
            return Err(Failed::NotSaved);
        }
        let bytes = match file.map_or(Delivery::Missing, |file| own::deliver(file, kind)) {
            Delivery::Missing | Delivery::Failed => {
                self.process.tell(wanted.file, FilePart::Missing);
                return Ok(());
            }
            Delivery::Picture(bytes) => bytes,
            Delivery::StyleSheet {
                address,
                sent,
                bytes,
            } => {
                let sent = as_message(sent);
                let sheet = FilePart::StyleSheet { address, sent };
                self.process.tell(wanted.file, sheet);
                bytes
            }
        };
        self.process.tell(wanted.file, FilePart::Contents(bytes));
        self.process.tell(wanted.file, FilePart::Whole);
        Ok(())
    }
}

fn as_message(sent: Sent) -> message::Sent {
    message::Sent {
        encoding: sent.encoding,
        gzip: sent.gzip,
    }
}

/// Rung from another thread when the page process sent something.
#[derive(Default)]
struct Bell {
    rung: Mutex<bool>,
    changed: Condvar,
}

impl Bell {
    fn ring(&self) {
        *self.rung.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }

    fn wait(&self, end: Instant) {
        let rung = self.rung.lock().unwrap_or_else(PoisonError::into_inner);
        let left = end.saturating_duration_since(Instant::now());
        let waited = self.changed.wait_timeout_while(rung, left, |rung| !*rung);
        *waited.unwrap_or_else(PoisonError::into_inner).0 = false;
    }
}
