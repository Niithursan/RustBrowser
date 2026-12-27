//! Opens a saved page in a real page process, as the browser does, and says how much memory
//! that took at most.

use crate::budget::Failed;
use crate::folder::Got;
use crate::own;
use crate::recording::View;
use own_engine::{Delivery, FileKind, Sent};
use page_bridge::host::{Change, PageProcess, SharedFonts, Stop, Wanted};
use page_bridge::message::{self, FONT_FILES, FilePart, Opening};
use page_bridge::windows::{Launcher, Lockdown, Program};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long opening a page, or one step through it, may take.
const LIMIT: Duration = Duration::from_secs(60);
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

    /// Opens the page of these files, the page itself first, and scrolls it from start to
    /// end. Gives the most memory in bytes that its page process used meanwhile, its own and
    /// shared, with the browser's copy of the page's picture.
    pub fn most_memory(&self, files: &[Got], view: View) -> Result<u64, Failed> {
        let first = files.first().ok_or(Failed::Incomplete)?;
        let bell = Arc::new(Bell::default());
        let rings = Arc::clone(&bell);
        let process =
            PageProcess::start(&self.launcher, &self.fonts, Arc::new(move || rings.ring()));
        let mut tab = Tab {
            process: process.map_err(|_| Failed::NotStarted)?,
            files: files.iter().map(|f| (f.address.as_str(), f)).collect(),
            bell,
        };
        let scale = view.zoom as f32 / 100.0;
        tab.process.set_shown(true);
        let sized = tab
            .process
            .resize(view.width, view.height, scale, own::SCROLLBAR);
        sized.map_err(|_| Failed::NotStarted)?;
        tab.process.open(Opening {
            address: own::address(first).to_owned(),
            sent: as_message(own::sent(first, "text/html")),
            scroll: None,
        });
        tab.process.add(&first.bytes);
        tab.process.end();
        tab.until(|change| *change == Change::Complete)?;
        tab.rest(AFTER_OPENING)?;
        while tab.scroll(view.height as f32 / scale)? {
            tab.rest(AFTER_A_STEP)?;
        }
        let picture = tab.process.picture().filter(|picture| picture.complete);
        let picture = picture.ok_or(Failed::Incomplete)?.pixels.len() as u64;
        Ok(tab.process.most_memory().ok_or(Failed::Ended)? + picture)
    }
}

/// The browser's side of one page.
struct Tab<'a> {
    process: PageProcess,
    files: HashMap<&'a str, &'a Got>,
    bell: Arc<Bell>,
}

impl Tab<'_> {
    /// Scrolls down this far. False at the end of the page.
    fn scroll(&mut self, by: f32) -> Result<bool, Failed> {
        self.process.wheel(0.0, by);
        // Answered once the wheel was, so that what has not moved by then is at its end.
        if !self.process.ask_menu(0.0, 0.0) {
            return Err(Failed::TooSlow);
        }
        let mut moved = false;
        self.until(|change| {
            moved |= matches!(change, Change::Scrolled(_));
            matches!(change, Change::MenuAt(_))
        })?;
        Ok(moved)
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
            match change {
                Change::Wanted(wanted) => self.give(&wanted),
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
    fn give(&mut self, wanted: &Wanted) {
        let kind = match wanted.kind {
            message::FileKind::StyleSheet => FileKind::StyleSheet,
            message::FileKind::Picture => FileKind::Picture,
        };
        let file = self.files.get(wanted.address.as_str());
        let bytes = match file.map_or(Delivery::Missing, |file| own::deliver(file, kind)) {
            Delivery::Missing => return self.process.tell(wanted.file, FilePart::Missing),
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
