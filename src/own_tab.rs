//! A tab drawn by the own engine: its page runs in a locked-down page process,
//! which sends pictures the browser copies and paints itself.
//!
//! Starting the process, checking what it sends and copying its pictures are
//! in `page_bridge::host`; this is the tab's side of [`ContentEngine`]. The
//! page area window it paints into, and the Menu item that opens one, come
//! with "Own engine test pages" (#119), so nothing but its test opens one yet.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "own-engine tabs open from the Menu once #119 adds it"
    )
)]

use page_bridge::{
    host::{Change, PageProcess, Picture, SharedFonts, Status},
    message::Content,
    windows::{Launcher, LockdownError},
};
use rust_browser::engine_api::{
    ContentEngine, EngineResult, HostIntegration, InputRouting, LoadTarget, NavigationCommand,
    PageArea, Presentation,
};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};

/// What an own-engine tab says when asked to open anything but a test page.
pub const ONLY_TEST_PAGES: &str = "The own engine opens only test pages for now";

pub struct OwnTab {
    process: RefCell<PageProcess>,
    /// Screen pixels per logical pixel: the window's display scale.
    scale: Cell<f64>,
    visible: Cell<bool>,
}

impl OwnTab {
    /// Starts a page process for `content`. `wake` is called from another
    /// thread whenever the page process sent something; then call [`OwnTab::pump`].
    pub fn start(
        launcher: &Launcher,
        fonts: &SharedFonts,
        content: Content,
        scale: f64,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<OwnTab, LockdownError> {
        let mut process = PageProcess::start(launcher, fonts, wake)?;
        process.load(content);
        Ok(OwnTab {
            process: RefCell::new(process),
            scale: Cell::new(scale),
            visible: Cell::new(true),
        })
    }

    /// Handles what the page process sent since the last call.
    pub fn pump(&self) -> Vec<Change> {
        self.process.borrow_mut().pump()
    }

    pub fn status(&self) -> Status {
        self.process.borrow().status().clone()
    }

    /// Calls `paint` with the browser's own copy of the latest picture: the only
    /// pixels an own-engine tab ever shows.
    pub fn with_picture<R>(&self, paint: impl FnOnce(Option<&Picture>) -> R) -> R {
        paint(self.process.borrow().picture())
    }

    pub fn visible(&self) -> bool {
        self.visible.get()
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
        self.visible.set(visible);
        Ok(())
    }

    /// The browser keeps the keyboard and forwards input; there is nothing to focus.
    fn focus(&self) -> EngineResult<()> {
        Ok(())
    }

    /// Sends the page process the area's size in screen pixels; it draws a new
    /// picture for it.
    fn set_area(&self, area: PageArea) -> EngineResult<()> {
        let scale = self.scale.get();
        let side = |logical: f64| (logical.max(1.0) * scale).round().max(1.0) as u32;
        self.process
            .borrow_mut()
            .resize(side(area.width), side(area.height), scale as f32)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use page_bridge::{message::StyleSheet, windows::Lockdown};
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

    /// Opens an own-engine tab on the engine's "rules" test page and resizes it
    /// through `ContentEngine`, under the lockdown the browser uses (a standard
    /// AppContainer with `PAGE_LOCKDOWN=appcontainer`, as on CI machines).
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
        let content = Content {
            address: "rust-browser:test/rules".into(),
            html: engine_file("tests/pages/rules.html"),
            style_sheets: [
                "rules.css",
                "rules-alternate.css",
                "rules-imported.css",
                "rules-never.css",
                "rules-print.css",
            ]
            .into_iter()
            .map(|name| StyleSheet {
                address: format!("rust-browser:test/{name}"),
                bytes: engine_file(&format!("tests/pages/{name}")),
            })
            .collect(),
        };
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        let wake = {
            let signal = Arc::clone(&signal);
            Arc::new(move || {
                *signal.0.lock().unwrap() = true;
                signal.1.notify_all();
            })
        };
        let tab = OwnTab::start(&launcher, &fonts, content, 1.5, wake).unwrap();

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
        });
    }
}
