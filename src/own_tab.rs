//! A tab drawn by the own engine: its page runs in a locked-down page process,
//! which sends pictures the browser copies and paints itself into the tab's
//! page area window.
//!
//! Starting the process, checking what it sends and copying its pictures are
//! in `page_bridge::host`; this is the tab's side of [`ContentEngine`].
use crate::page_area::PageAreaWindow;
use page_bridge::{
    host::{Change, PageProcess, SharedFonts},
    message::Content,
    windows::Launcher,
};
use rust_browser::engine_api::{
    ContentEngine, EngineResult, HostIntegration, InputRouting, LoadTarget, NavigationCommand,
    PageArea, Presentation,
};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};
use windows::Win32::Foundation::HWND;

/// What an own-engine tab says when asked to open anything but a test page.
pub const ONLY_TEST_PAGES: &str = "The own engine opens only test pages for now";

#[cfg(test)]
use page_bridge::host::{Picture, Status};

pub struct OwnTab {
    process: RefCell<PageProcess>,
    area: PageAreaWindow,
    /// Screen pixels per logical pixel: the window's display scale.
    scale: Cell<f64>,
    /// The page size (screen pixels) and scale last sent to the page process.
    sent: Cell<Option<(u32, u32, f64)>>,
}

impl OwnTab {
    /// Starts a page process for `content`, shown in a new page area in
    /// `parent` (hidden until shown). `wake` is called from another thread
    /// whenever the page process sent something; then call [`OwnTab::pump`].
    pub fn start(
        launcher: &Launcher,
        fonts: &SharedFonts,
        content: Content,
        parent: Option<HWND>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<OwnTab, String> {
        let area = PageAreaWindow::new(parent)
            .map_err(|e| format!("The page area could not be made ({e})."))?;
        let mut process = PageProcess::start(launcher, fonts, wake).map_err(|e| e.to_string())?;
        process.load(content);
        Ok(OwnTab {
            process: RefCell::new(process),
            area,
            scale: Cell::new(1.0),
            sent: Cell::new(None),
        })
    }

    /// Handles what the page process sent since the last call; a new picture
    /// is painted into the page area.
    pub fn pump(&self) -> Vec<Change> {
        let changes = self.process.borrow_mut().pump();
        if changes.contains(&Change::Picture)
            && let Some(picture) = self.process.borrow().picture()
        {
            self.area.show(picture);
        }
        changes
    }

    #[cfg(test)]
    pub fn status(&self) -> Status {
        self.process.borrow().status().clone()
    }

    /// Calls `paint` with the browser's own copy of the latest picture: the only
    /// pixels an own-engine tab ever shows.
    #[cfg(test)]
    pub fn with_picture<R>(&self, paint: impl FnOnce(Option<&Picture>) -> R) -> R {
        paint(self.process.borrow().picture())
    }

    #[cfg(test)]
    pub fn visible(&self) -> bool {
        self.area.is_visible()
    }

    /// The window's display scale, used for the next `set_area`.
    pub fn set_scale(&self, scale: f64) {
        if scale.is_finite() && scale > 0.0 {
            self.scale.set(scale);
        }
    }

    pub fn area(&self) -> &PageAreaWindow {
        &self.area
    }
}

impl Drop for OwnTab {
    fn drop(&mut self) {
        self.process.get_mut().close();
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

    fn navigate(&self, command: NavigationCommand) -> EngineResult<()> {
        match command {
            // A test page arrives whole with its content; there is no load to stop.
            NavigationCommand::Stop => Ok(()),
            NavigationCommand::Back | NavigationCommand::Forward | NavigationCommand::Reload => {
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

    /// The browser keeps the keyboard and will forward input to the page.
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
            self.process
                .borrow_mut()
                .resize(width, height, scale as f32)?;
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
        let content = crate::own_engine::content("rules").unwrap();
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        let wake = {
            let signal = Arc::clone(&signal);
            Arc::new(move || {
                *signal.0.lock().unwrap() = true;
                signal.1.notify_all();
            })
        };
        let tab = OwnTab::start(&launcher, &fonts, content, None, wake).unwrap();
        tab.set_scale(1.5);

        let integration = tab.integration();
        assert_eq!(integration.presentation, Presentation::HostPresented);
        assert_eq!(integration.input, InputRouting::Forwarded);
        let refused = tab.load(&LoadTarget::web("https://example.com/").unwrap());
        assert_eq!(refused.unwrap_err().to_string(), ONLY_TEST_PAGES);
        assert!(tab.load(&LoadTarget::Blank).is_err());

        let mut title = None;
        let mut wait_for = |size: (u32, u32)| {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                for change in tab.pump() {
                    if let Change::Title(text) = change {
                        title = Some(text);
                    }
                }
                let shown = tab.with_picture(|p| p.map(|p| (p.width, p.height)));
                if shown == Some(size) {
                    return;
                }
                let left = deadline
                    .checked_duration_since(Instant::now())
                    .unwrap_or_else(|| panic!("no {size:?} picture: {:?}", tab.status()));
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
        wait_for((1200, 900));
        tab.set_area(area(400.0, 300.0)).unwrap();
        wait_for((600, 450));

        assert_eq!(tab.status(), Status::Running);
        assert!(title.is_some_and(|t| !t.is_empty()));
        // A new tab's page area stays hidden until the browser shows it.
        assert!(!tab.visible());
        tab.set_visible(true).unwrap();
        assert!(tab.visible());
        tab.set_visible(false).unwrap();
        assert!(!tab.visible());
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
