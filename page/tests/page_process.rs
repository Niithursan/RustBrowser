//! Seam 2: the browser's client of a page process and the real page program,
//! started under the lockdown.
//!
//! The browser always uses LPAC. CI machines check a standard AppContainer
//! instead (`PAGE_LOCKDOWN=appcontainer`); LPAC is checked on a real machine
//! before each release.
#![cfg(windows)]

use own_engine::{Fonts, Page, Picture, Resources, StyleSheetFile, Viewport};
use page_bridge::{
    host::{Change, PageProcess, SharedFonts, Status, Stop},
    message::{Content, StyleSheet},
    windows::{Launcher, Lockdown},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(20);

fn lockdown() -> Lockdown {
    match std::env::var("PAGE_LOCKDOWN").as_deref() {
        Ok("appcontainer") => Lockdown::AppContainer,
        _ => Lockdown::Lpac,
    }
}

fn launcher() -> Launcher {
    Launcher::new(
        lockdown(),
        Path::new(env!("CARGO_BIN_EXE_rust-browser-page")),
    )
    .unwrap()
}

fn engine_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine")
}

fn fonts() -> Fonts {
    let read = |name: &str| std::fs::read(engine_dir().join("fonts").join(name)).unwrap();
    Fonts {
        serif: read("LiberationSerif-Regular.ttf"),
        sans: read("LiberationSans-Regular.ttf"),
        mono: read("LiberationMono-Regular.ttf"),
    }
}

fn shared_fonts() -> SharedFonts {
    let fonts = fonts();
    SharedFonts::new(&fonts.serif, &fonts.sans, &fonts.mono).unwrap()
}

/// A test page of the engine's own tests, with every style sheet beside it.
fn content(name: &str) -> Content {
    let pages = engine_dir().join("tests/pages");
    let mut style_sheets: Vec<StyleSheet> = std::fs::read_dir(&pages)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "css"))
        .map(|path| StyleSheet {
            address: format!(
                "rust-browser:test/{}",
                path.file_name().unwrap().to_str().unwrap()
            ),
            bytes: std::fs::read(&path).unwrap(),
        })
        .collect();
    style_sheets.sort_by(|a, b| a.address.cmp(&b.address));
    Content {
        address: format!("rust-browser:test/{name}"),
        html: std::fs::read(pages.join(format!("{name}.html"))).unwrap(),
        style_sheets,
    }
}

/// The same page drawn by the engine library in this process.
fn engine_picture(content: &Content, width: u32, height: u32, scale: f32) -> Vec<u8> {
    let resources = Resources {
        fonts: fonts(),
        style_sheets: content
            .style_sheets
            .iter()
            .map(|sheet| StyleSheetFile {
                address: sheet.address.clone(),
                bytes: sheet.bytes.clone(),
            })
            .collect(),
    };
    let mut page = Page::load(&content.html, &content.address, resources);
    assert!(page.set_viewport(Viewport {
        width,
        height,
        scale
    }));
    let mut picture = Picture::new(width, height).unwrap();
    page.draw(&mut picture).unwrap();
    picture.pixels().to_vec()
}

/// Wakes the test when the page process sent something.
#[derive(Default)]
struct Signal {
    sent: Mutex<bool>,
    changed: Condvar,
}

impl Signal {
    fn wake(self: &Arc<Self>) -> Arc<dyn Fn() + Send + Sync> {
        let signal = Arc::clone(self);
        Arc::new(move || {
            *signal.sent.lock().unwrap() = true;
            signal.changed.notify_all();
        })
    }

    /// Pumps until `done` holds for what changed so far, or fails after [`WAIT`].
    fn until(
        &self,
        process: &mut PageProcess,
        mut done: impl FnMut(&PageProcess, &[Change]) -> bool,
    ) -> Vec<Change> {
        let deadline = Instant::now() + WAIT;
        let mut changes = Vec::new();
        loop {
            changes.extend(process.pump());
            if done(process, &changes) {
                return changes;
            }
            let left = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| {
                    panic!(
                        "nothing within {WAIT:?}: {changes:?}, {:?}",
                        process.status()
                    )
                });
            let sent = self.sent.lock().unwrap();
            let (mut sent, _) = self
                .changed
                .wait_timeout_while(sent, left, |sent| !*sent)
                .unwrap();
            *sent = false;
        }
    }
}

fn picture_of(process: &PageProcess, size: (u32, u32)) -> bool {
    process
        .picture()
        .is_some_and(|p| (p.width, p.height) == size)
}

#[test]
fn a_test_page_comes_back_identical_to_the_engines_own_picture() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("rules");
    process.load(page.clone());
    process.resize(1200, 820, 1.0).unwrap();
    let changes = signal.until(&mut process, |p, _| picture_of(p, (1200, 820)));

    assert_eq!(process.status(), &Status::Running);
    assert!(
        changes.iter().any(|c| matches!(c, Change::Title(_))),
        "{changes:?}"
    );
    let picture = process.picture().unwrap();
    assert!(picture.complete);
    let expected = engine_picture(&page, 1200, 820, 1.0);
    assert!(
        picture.pixels == expected,
        "the page process's picture differs from the engine's own"
    );
    assert!(
        picture.pixels.chunks(4).any(|p| p != [255; 4]),
        "blank picture"
    );
}

#[test]
fn a_picture_for_an_old_size_is_ignored() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("boxes");
    process.load(page.clone());
    process.resize(400, 300, 1.0).unwrap();
    process.resize(500, 320, 2.0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (500, 320)));
    let picture = process.picture().unwrap();
    assert_eq!(picture.size, 2);
    assert_eq!(picture.pixels, engine_picture(&page, 500, 320, 2.0));

    // After a picture, the next size still wins over any late one.
    process.resize(300, 200, 1.0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (300, 200)));
    assert_eq!(process.picture().unwrap().size, 3);
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn a_hole_in_the_lockdown_is_caught_and_nothing_is_sent() {
    let launcher = launcher();
    // Open the file to every app container, restricted or not.
    for group in ["*S-1-15-2-1:(R)", "*S-1-15-2-2:(R)"] {
        let status = std::process::Command::new("icacls")
            .arg(launcher.sentinel())
            .args(["/grant", group])
            .output()
            .unwrap()
            .status;
        assert!(status.success());
    }
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    process.load(content("first"));
    process.resize(100, 100, 1.0).unwrap();
    let changes = signal.until(&mut process, |p, _| {
        matches!(p.status(), Status::Stopped(_))
    });
    assert!(
        matches!(process.status(), Status::Stopped(Stop::Lockdown(_))),
        "{:?}",
        process.status()
    );
    assert!(
        !changes
            .iter()
            .any(|c| matches!(c, Change::Picture | Change::Title(_))),
        "{changes:?}"
    );
    assert!(process.picture().is_none());
}

#[test]
fn closing_ends_the_page_process() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    process.load(content("first"));
    process.resize(200, 100, 1.0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (200, 100)));
    process.close();
    assert_eq!(process.status(), &Status::Stopped(Stop::Closed));
    assert!(process.has_ended(WAIT), "the page process still runs");
    assert_eq!(process.pump(), [Change::Stopped(Stop::Closed)]);
    // Nothing more is handled once closed.
    assert!(process.pump().is_empty());
}
