//! A tab drawn by the own engine: its page runs in a locked-down page process,
//! which sends pictures the browser copies and paints itself into the tab's
//! page area window.
//!
//! Starting the process, checking what it sends and copying its pictures are
//! in `page_bridge::host`; this is the tab's side of [`ContentEngine`].
//!
//! When the page process crashes, sends something no correct page process
//! could send, cannot be locked down, uses more than 1 GiB, or its engine stops
//! the page, the tab shows the browser's own stopped page for that [`Cause`].
//! While it does not answer, its last picture is dimmed and the browser asks
//! whether to wait for it or close it ([`OwnTab::hung`]). Only Reload starts
//! the page again, always in a fresh page process under the full lockdown:
//! nothing restarts by itself and nothing falls back to the system engine.
use crate::page_area::{Input, Listener, PageAreaWindow};
use page_bridge::{
    host::{Change, PageProcess, SharedFonts, Stop},
    message::Content,
    windows::Launcher,
};
use rust_browser::engine_api::{
    ContentEngine, EngineResult, HostIntegration, InputRouting, LoadTarget, NavigationCommand,
    PageArea, Presentation,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
use windows::Win32::Foundation::HWND;

/// What an own-engine tab says when asked to open anything but a test page.
pub const ONLY_TEST_PAGES: &str = "The own engine opens only test pages for now";

/// The stopped page's heading and its hint, the same for every cause.
const STOPPED_HEADING: &str = "This test page stopped";
const STOPPED_HINT: &str = "Reload starts it again in a new page process.";

#[cfg(test)]
use page_bridge::host::{Picture, Status};

/// What starts page processes; every own-engine tab keeps it, so Reload can
/// start a fresh one.
pub struct Starter {
    pub launcher: Launcher,
    pub fonts: SharedFonts,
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
            Cause::Hung => "It stopped responding and was closed.",
        }
    }
}

pub struct OwnTab {
    starter: Rc<Starter>,
    content: Content,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// `None` when no page process could be started.
    process: RefCell<Option<PageProcess>>,
    /// Why the stopped page is shown, if it is.
    stopped: Cell<Option<Cause>>,
    /// Changes not from a page process (a start that failed), handed out by
    /// the next [`OwnTab::pump`].
    pending: RefCell<Vec<Change>>,
    area: PageAreaWindow,
    /// Screen pixels per logical pixel: the window's display scale.
    scale: Cell<f64>,
    /// The page size (screen pixels) and scale last sent to the page process.
    sent: Cell<Option<(u32, u32, f64)>>,
}

impl OwnTab {
    /// Starts a page process for `content`, shown in a new page area in
    /// `parent` (hidden until shown). `listener.wake` is called, also from
    /// another thread, whenever the page process sent something or input is
    /// waiting; then call [`OwnTab::pump`].
    /// A page process that cannot be locked down still gives a tab, showing
    /// the stopped page; only a page area that cannot be made fails.
    pub fn start(
        starter: Rc<Starter>,
        content: Content,
        parent: Option<HWND>,
        listener: Listener,
    ) -> Result<OwnTab, String> {
        let wake = Arc::clone(&listener.wake);
        let area = PageAreaWindow::new(parent, listener)
            .map_err(|e| format!("The page area could not be made ({e})."))?;
        let tab = OwnTab {
            starter,
            content,
            wake,
            process: RefCell::new(None),
            stopped: Cell::new(None),
            pending: RefCell::new(Vec::new()),
            area,
            scale: Cell::new(1.0),
            sent: Cell::new(None),
        };
        tab.start_process();
        Ok(tab)
    }

    /// Ends the page process, if one runs, and starts a fresh one under the
    /// full lockdown, sent the page and the last size.
    fn start_process(&self) {
        if let Some(mut old) = self.process.borrow_mut().take() {
            old.close();
        }
        self.stopped.set(None);
        self.area.clear();
        match PageProcess::start(
            &self.starter.launcher,
            &self.starter.fonts,
            Arc::clone(&self.wake),
        ) {
            Ok(mut process) => {
                process.load(self.content.clone());
                process.set_focused(self.area.is_focused());
                if let Some((width, height, scale)) = self.sent.get()
                    && process.resize(width, height, scale as f32).is_err()
                {
                    self.sent.set(None);
                }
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

    /// Sends the page the input waiting in the page area and handles what the
    /// page process sent since the last call: a new picture is painted into the
    /// page area, and a stop shows the stopped page.
    pub fn pump(&self) -> Vec<Change> {
        let mut changes = std::mem::take(&mut *self.pending.borrow_mut());
        let input = self.area.take_input();
        if let Some(process) = self.process.borrow_mut().as_mut() {
            for input in input {
                match input {
                    Input::Key { key, modifiers } => process.key(key, modifiers),
                    Input::Text(text) => process.text(text),
                    Input::PointerMoved { x, y } => process.pointer_moved(x, y),
                    Input::Wheel { y } => process.wheel(y),
                    Input::Focus(gained) => process.set_focused(gained),
                }
            }
            changes.extend(process.pump());
        }
        for change in &changes {
            match change {
                Change::Stopped(stop) => {
                    if let Some(cause) = Cause::of(stop) {
                        self.stopped.set(Some(cause));
                        self.area
                            .show_stopped(STOPPED_HEADING, cause.sentence(), STOPPED_HINT);
                    }
                }
                Change::Hung => self.area.set_dimmed(true),
                Change::Responding => self.area.set_dimmed(false),
                _ => {}
            }
        }
        if self.stopped.get().is_none()
            && changes.contains(&Change::Picture)
            && let Some(picture) = self.process.borrow().as_ref().and_then(|p| p.picture())
        {
            self.area.show(picture);
        }
        changes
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
        self.process
            .borrow()
            .as_ref()
            .map_or(0.0, PageProcess::scroll)
    }

    /// The number of the page process running the page, for tests.
    #[cfg(test)]
    pub fn process_number(&self) -> Option<u32> {
        self.process.borrow().as_ref().map(PageProcess::number)
    }

    /// Ends the page process as a crash would, for tests.
    #[cfg(test)]
    pub fn crash_for_tests(&self) {
        if let Some(process) = self.process.borrow().as_ref() {
            process.kill_for_tests();
        }
    }

    /// Calls `paint` with the browser's own copy of the latest picture: the only
    /// pixels an own-engine tab ever shows.
    #[cfg(test)]
    pub fn with_picture<R>(&self, paint: impl FnOnce(Option<&Picture>) -> R) -> R {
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

    pub fn area(&self) -> &PageAreaWindow {
        &self.area
    }
}

impl Drop for OwnTab {
    fn drop(&mut self) {
        if let Some(process) = self.process.get_mut() {
            process.close();
        }
    }
}

impl ContentEngine for OwnTab {
    fn integration(&self) -> HostIntegration {
        HostIntegration {
            presentation: Presentation::HostPresented,
            input: InputRouting::Forwarded,
        }
    }

    /// Web addresses and the blank page are never opened here: they belong to
    /// the system engine, and the own engine opens only test pages.
    fn load(&self, _target: &LoadTarget) -> EngineResult<()> {
        Err(ONLY_TEST_PAGES.into())
    }

    /// Reload always starts a fresh page process, whether or not the page
    /// stopped.
    fn navigate(&self, command: NavigationCommand) -> EngineResult<()> {
        match command {
            // A test page arrives whole with its content; there is no load to stop.
            NavigationCommand::Stop => Ok(()),
            NavigationCommand::Reload => {
                self.start_process();
                Ok(())
            }
            NavigationCommand::Back | NavigationCommand::Forward => {
                Err("Own-engine tabs have no history yet".into())
            }
        }
    }

    fn history(&self) -> (bool, bool) {
        (false, false)
    }

    fn set_visible(&self, visible: bool) -> EngineResult<()> {
        self.area.set_visible(visible);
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
        if self.sent.get() != Some((width, height, scale)) {
            if let Some(process) = self.process.borrow_mut().as_mut() {
                process.resize(width, height, scale as f32)?;
            }
            self.sent.set(Some((width, height, scale)));
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use page_bridge::windows::Lockdown;
    use std::{
        path::{Path, PathBuf},
        sync::{Condvar, Mutex},
        time::{Duration, Instant},
    };
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{SendMessageW, WM_CHAR, WM_KEYDOWN},
    };

    /// The page program `cargo build -p rust-browser-page` put beside this
    /// test's own folder.
    fn page_program() -> PathBuf {
        let test = std::env::current_exe().unwrap();
        let profile = test.parent().and_then(Path::parent).unwrap();
        let program = profile.join(page_bridge::windows::PAGE_PROGRAM);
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
        let launcher = Launcher::new(lockdown, &page_program()).unwrap();
        let fonts = SharedFonts::new(
            &engine_file("fonts/LiberationSerif-Regular.ttf"),
            &engine_file("fonts/LiberationSans-Regular.ttf"),
            &engine_file("fonts/LiberationMono-Regular.ttf"),
        )
        .unwrap();
        let starter = Rc::new(Starter { launcher, fonts });
        let content = crate::own_engine::content("rules").unwrap();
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
        let tab = OwnTab::start(starter, content, None, listener).unwrap();
        tab.set_scale(1.5);

        let integration = tab.integration();
        assert_eq!(integration.presentation, Presentation::HostPresented);
        assert_eq!(integration.input, InputRouting::Forwarded);
        let refused = tab.load(&LoadTarget::web("https://example.com/").unwrap());
        assert_eq!(refused.unwrap_err().to_string(), ONLY_TEST_PAGES);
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

        assert_eq!(tab.status(), Some(Status::Running));
        assert!(title.take().is_some_and(|t: String| !t.is_empty()));
        // A new tab's page area stays hidden until the browser shows it.
        assert!(!tab.visible());
        tab.set_visible(true).unwrap();
        assert!(tab.visible());
        tab.set_visible(false).unwrap();
        assert!(!tab.visible());
        // Until a picture for a new size arrives, the old one stays as it is in
        // the top-left corner, with the page's background around it.
        tab.set_visible(true).unwrap();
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
        tab.set_visible(false).unwrap();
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
