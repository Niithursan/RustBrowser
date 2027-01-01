//! Seam 2: the browser's client of a page process and the real page program,
//! started under the lockdown.
//!
//! The browser always uses LPAC. CI machines check a standard AppContainer
//! instead (`PAGE_LOCKDOWN=appcontainer`); LPAC is checked on a real machine
//! before each release.
#![cfg(windows)]

use own_engine::{Fonts, Input, Page, PageFile, Picture, Resources, Viewport};
use page_bridge::{
    host::{
        AFTER_STOP, COPY_WAIT, Change, HANG, MenuAbout, NotCopied, PageProcess, SharedFonts,
        Status, Stop, TICK, Wanted,
    },
    message::{
        Button, FONT_FILES, FileKind, FilePart, Key, Modifiers, Notice, Opening, Opens, Press,
        Sent, SheetProblem,
    },
    windows::{Launcher, Lockdown, MissingReading, Program, SETTLE, attack},
};
use page_program::{Misbehaviour, NEVER_COMPLETE, NEVER_READY};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(20);

/// The same for a page as large as a page may be, which a build that is not
/// optimised reads slowly on a busy machine.
const LONG_WAIT: Duration = Duration::from_secs(180);

/// Windows' own number.
const ERROR_NOT_FOUND: u32 = 1168;

fn lockdown() -> Lockdown {
    match std::env::var("PAGE_LOCKDOWN").as_deref() {
        Ok("appcontainer") => Lockdown::AppContainer,
        _ => Lockdown::Lpac,
    }
}

fn launcher() -> Launcher {
    Launcher::new(
        lockdown(),
        &[(
            Program::Page,
            Path::new(env!("CARGO_BIN_EXE_rust-browser-page")),
        )],
    )
    .unwrap()
}

fn engine_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine")
}

fn fonts() -> Fonts {
    let read = |name: &str| std::fs::read(engine_dir().join("fonts").join(name)).unwrap();
    Fonts::new(Fonts::NAMES.map(read))
}

fn shared_fonts() -> SharedFonts {
    let files =
        FONT_FILES.map(|name| std::fs::read(engine_dir().join("fonts").join(name)).unwrap());
    SharedFonts::new(files.each_ref().map(Vec::as_slice)).unwrap()
}

/// A page, with the files that this browser has for it.
#[derive(Clone, Default)]
struct Content {
    address: String,
    html: Vec<u8>,
    style_sheets: Vec<PageFile>,
    images: Vec<PageFile>,
}

/// The files with this ending beside the test pages, by their addresses.
fn files(ending: &str) -> Vec<PageFile> {
    let mut files: Vec<PageFile> = std::fs::read_dir(engine_dir().join("pages"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == ending))
        .map(|path| PageFile {
            address: format!(
                "rust-browser:test/{}",
                path.file_name().unwrap().to_str().unwrap()
            ),
            bytes: std::fs::read(&path).unwrap(),
        })
        .collect();
    files.sort_by(|a, b| a.address.cmp(&b.address));
    files
}

/// A test page that ships with the browser, with every style sheet and picture
/// beside it.
fn content(name: &str) -> Content {
    let page = engine_dir().join("pages").join(format!("{name}.html"));
    Content {
        address: format!("rust-browser:test/{name}"),
        html: std::fs::read(page).unwrap(),
        style_sheets: files("css"),
        images: ["png", "jpg", "gif"].into_iter().flat_map(files).collect(),
    }
}

/// The same page drawn by the engine library in this process.
fn engine_picture(content: &Content, width: u32, height: u32, scale: f32) -> Vec<u8> {
    engine_picture_at(content, (width, height), scale, 0.0)
}

/// The same, scrolled `y` CSS pixels down.
fn engine_picture_at(content: &Content, size: (u32, u32), scale: f32, y: f32) -> Vec<u8> {
    engine_picture_after(content, size, scale, [Input::Wheel { x: 0.0, y }])
}

fn engine_picture_after(
    content: &Content,
    (width, height): (u32, u32),
    scale: f32,
    inputs: impl IntoIterator<Item = Input>,
) -> Vec<u8> {
    let area = Viewport {
        width,
        height,
        scale,
        scrollbar: 0,
    };
    engine_picture_in(content, area, inputs)
}

fn engine_picture_in(
    content: &Content,
    area: Viewport,
    inputs: impl IntoIterator<Item = Input>,
) -> Vec<u8> {
    let resources = Resources {
        fonts: fonts(),
        style_sheets: content.style_sheets.clone(),
        images: content.images.clone(),
    };
    let mut page = Page::load(&content.html, &content.address, resources);
    assert!(page.set_viewport(area));
    for input in inputs {
        page.input(input);
    }
    let mut picture = Picture::new(area.width, area.height).unwrap();
    page.draw(&mut picture).unwrap();
    picture.pixels().to_vec()
}

/// The main button came up, without Ctrl.
const UP: Button = Button::Up { control: false };
/// It went down once, without Shift.
const ONCE: Press = Press {
    clicks: 1,
    shift: false,
};

/// Wakes the test when the page process sent something, and has the page's files.
#[derive(Default)]
struct Signal {
    page: Mutex<Content>,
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

    /// Opens a page this far down, all at once; [`Signal::until`] gives it its files.
    fn load(&self, process: &mut PageProcess, page: Content, scroll: f32) {
        process.open(Opening {
            address: page.address.clone(),
            sent: Sent::default(),
            scroll: Some([0.0, scroll]),
        });
        process.add(&page.html);
        process.end();
        *self.page.lock().unwrap() = page;
    }

    /// Gives the page the files that it asks for among these changes.
    fn give_files(&self, process: &mut PageProcess, changes: &[Change]) {
        let page = self.page.lock().unwrap();
        for change in changes {
            let Change::Wanted(Wanted {
                file,
                kind,
                address,
            }) = change
            else {
                continue;
            };
            let files = match kind {
                FileKind::StyleSheet => &page.style_sheets,
                FileKind::Picture => &page.images,
            };
            let address = address.as_str().to_owned();
            let Some(found) = files.iter().find(|file| file.address == address) else {
                process.tell(*file, FilePart::Missing);
                continue;
            };
            if *kind == FileKind::StyleSheet {
                let sent = Sent::default();
                process.tell(*file, FilePart::StyleSheet { address, sent });
            }
            process.tell(*file, FilePart::Contents(found.bytes.clone()));
            process.tell(*file, FilePart::Whole);
        }
    }

    /// Pumps until `done` holds for what changed so far, or fails after [`WAIT`].
    fn until(
        &self,
        process: &mut PageProcess,
        done: impl FnMut(&PageProcess, &[Change]) -> bool,
    ) -> Vec<Change> {
        self.within(WAIT, process, done)
    }

    /// Pumps until all of the page is there and in a picture of this size. It can show
    /// before that.
    fn loaded(&self, process: &mut PageProcess, size: (u32, u32)) -> Vec<Change> {
        self.until(process, |p, changes| {
            changes.contains(&Change::Complete) && picture_of(p, size)
        })
    }

    /// The same as [`Signal::until`], or fails after `wait`.
    fn within(
        &self,
        wait: Duration,
        process: &mut PageProcess,
        mut done: impl FnMut(&PageProcess, &[Change]) -> bool,
    ) -> Vec<Change> {
        let deadline = Instant::now() + wait;
        let mut changes = Vec::new();
        loop {
            let new = process.pump();
            self.give_files(process, &new);
            changes.extend(new);
            if done(process, &changes) {
                return changes;
            }
            let left = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| {
                    panic!(
                        "nothing within {wait:?}: {changes:?}, {:?}",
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
    // The Pictures page also needs files decoded under the lockdown, the Broken
    // page reads the worst HTML and the Long page has the most to send.
    for name in ["rules", "pictures", "broken", "long"] {
        let signal = Arc::new(Signal::default());
        let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
        let page = content(name);
        signal.load(&mut process, page.clone(), 0.0);
        process.resize(1200, 820, 1.0, 0).unwrap();
        let changes = signal.loaded(&mut process, (1200, 820));

        assert_eq!(process.status(), &Status::Running);
        assert!(
            changes.iter().any(|c| matches!(c, Change::Title(_))),
            "{name}: {changes:?}"
        );
        let picture = process.picture().unwrap();
        assert!(picture.complete);
        let expected = engine_picture(&page, 1200, 820, 1.0);
        assert!(
            picture.pixels == expected,
            "{name}: the page process's picture differs from the engine's own"
        );
        assert!(
            picture.pixels.chunks(4).any(|p| p != [255; 4]),
            "{name}: blank picture"
        );
    }
}

/// The most memory a page process may use for one shipped page once it shows
/// it at 1200 by 820, shared memory included, in MiB. Each is half as much
/// again as measured on Windows 11 (the same in debug and release builds): 13
/// to 14.3 MiB, of which the fonts and one picture are about 8, and 42.4 MiB for
/// Long. Far under the page process's limit of 1 GiB, and near enough that a
/// page that suddenly needs much more is noticed.
fn most_memory(name: &str) -> f64 {
    if name == "long" { 64.0 } else { 22.0 }
}

#[test]
fn every_test_page_stays_within_its_memory_limit() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let pages = std::fs::read_dir(engine_dir().join("pages")).unwrap();
    let names: Vec<String> = pages
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "html"))
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(names.len(), 17);
    let mut over = Vec::new();
    for name in names {
        let signal = Arc::new(Signal::default());
        let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
        signal.load(&mut process, content(&name), 0.0);
        process.resize(1200, 820, 1.0, 0).unwrap();
        signal.loaded(&mut process, (1200, 820));
        let memory = process.memory_for_tests().unwrap() as f64 / f64::from(1 << 20);
        let limit = most_memory(&name);
        println!("{name}: {memory:.1} MiB, at most {limit} MiB");
        assert!(memory > 0.0, "{name}");
        if memory > limit {
            over.push(format!("{name}: {memory:.1} MiB, not {limit} MiB"));
        }
    }
    assert!(over.is_empty(), "over the memory limit: {over:?}");
}

#[test]
fn a_picture_for_an_old_size_is_ignored() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("boxes");
    signal.load(&mut process, page.clone(), 0.0);
    process.resize(400, 300, 1.0, 0).unwrap();
    process.resize(500, 320, 2.0, 0).unwrap();
    signal.loaded(&mut process, (500, 320));
    let picture = process.picture().unwrap();
    assert_eq!(picture.size, 2);
    assert_eq!(picture.pixels, engine_picture(&page, 500, 320, 2.0));

    // After a picture, the next size still wins over any late one.
    process.resize(300, 200, 1.0, 0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (300, 200)));
    assert_eq!(process.picture().unwrap().size, 3);
    assert_eq!(process.status(), &Status::Running);
}

/// The memory of a picture is used again for another size, but only for as much as the page
/// process knows of: sizes set before it runs are only sent once it is confirmed.
#[test]
fn an_area_that_shrinks_before_the_page_process_runs_may_grow_again() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("boxes");
    signal.load(&mut process, page.clone(), 0.0);
    process.resize(500, 320, 1.0, 0).unwrap();
    process.resize(400, 300, 1.0, 0).unwrap();
    signal.loaded(&mut process, (400, 300));
    for (width, height) in [(500, 320), (400, 300), (480, 320), (900, 700), (700, 600)] {
        process.resize(width, height, 1.0, 0).unwrap();
        signal.until(&mut process, |p, _| picture_of(p, (width, height)));
        let picture = process.picture().unwrap();
        assert!(picture.pixels == engine_picture(&page, width, height, 1.0));
    }
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn wheel_and_keys_scroll_the_page_and_a_new_size_keeps_the_position() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("boxes");
    signal.load(&mut process, page.clone(), 0.0);
    process.set_focused(true);
    process.resize(600, 450, 1.5, 0).unwrap();
    signal.loaded(&mut process, (600, 450));
    assert_eq!(process.picture().unwrap().background, [0xF3, 0xF1, 0xEC]);

    // However the ten turns are merged, they add up.
    for _ in 0..10 {
        process.wheel(0.0, 30.0);
        process.pointer_moved(10.0, 20.0, false);
    }
    process.key(Key::Down, Modifiers::default());
    process.text("typed".into());
    let wanted = engine_picture_at(&page, (600, 450), 1.5, 340.0);
    let shown = |p: &PageProcess| p.picture().is_some_and(|p| p.pixels == wanted);
    let changes = signal.until(&mut process, |p, _| shown(p));
    let last = changes.iter().rev().find_map(|change| match change {
        Change::Scrolled([_, y]) => Some(*y),
        _ => None,
    });
    assert_eq!(last, Some(340.0));

    process.resize(700, 300, 1.5, 0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (700, 300)));
    let wanted = engine_picture_at(&page, (700, 300), 1.5, 340.0);
    assert!(process.picture().unwrap().pixels == wanted);
    assert_eq!(process.status(), &Status::Running);
}

/// The numbers are Edge's, to a pixel, for a page area of 1200 by 820 with scrollbars.
#[test]
fn a_page_goes_to_its_parts_and_back_without_being_opened_again() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("sections");
    signal.load(&mut process, page.clone(), 0.0);
    process.resize(1200, 820, 1.0, 15).unwrap();
    signal.loaded(&mut process, (1200, 820));
    let area = Viewport {
        width: 1200,
        height: 820,
        scale: 1.0,
        scrollbar: 15,
    };
    let mut go = |part: &str, left_at: Option<[f32; 2]>, y: f32| {
        process.go_to(format!("rust-browser:test/sections{part}"), left_at);
        let changes = signal.until(&mut process, |p, _| (p.scroll()[1] - y).abs() < 1.0);
        let [_, y] = process.scroll();
        let turn = Input::Wheel { x: 0.0, y };
        let wanted = engine_picture_in(&page, area, std::iter::once(turn));
        let shows = |p: &PageProcess| p.picture().is_some_and(|p| p.pixels == wanted);
        if !shows(&process) {
            signal.until(&mut process, |p, _| shows(p));
        }
        let is_opened = |change: &Change| matches!(change, Change::Ready | Change::Complete);
        assert!(!changes.iter().any(is_opened), "{part}: {changes:?}");
    };
    go("#tides", None, 384.0);
    go("#notes", None, 1072.0);
    go("#tides", Some([0.0, 400.0]), 400.0);
    go("#caf%C3%A9%20%E6%BD%AE", None, 802.0);
    go("#nowhere", None, 802.0);
    go("#", None, 0.0);
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn a_page_opened_at_a_part_it_lacks_can_be_gone_back_to() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    process.resize(1200, 820, 1.0, 15).unwrap();
    let page = content("sections");
    let nowhere = "rust-browser:test/sections#nowhere";
    process.open(Opening {
        address: nowhere.into(),
        sent: Sent::default(),
        scroll: None,
    });
    process.add(&page.html);
    process.end();
    *signal.page.lock().unwrap() = page;
    let top = Change::Scrolled([0.0; 2]);
    signal.until(&mut process, |_, changes| changes.contains(&top));
    process.go_to("rust-browser:test/sections#tides".into(), None);
    signal.until(&mut process, |p, _| p.scroll()[1] > 300.0);
    // The browser goes back to what it was told.
    process.go_to(nowhere.into(), Some([0.0; 2]));
    signal.until(&mut process, |p, _| p.scroll() == [0.0; 2]);
}

#[test]
fn the_wheel_scrolls_the_box_at_the_latest_place_of_the_pointer() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("scrolling");
    signal.load(&mut process, page.clone(), 0.0);
    process.resize(1200, 600, 1.0, 15).unwrap();
    signal.loaded(&mut process, (1200, 600));
    let area = Viewport {
        width: 1200,
        height: 600,
        scale: 1.0,
        scrollbar: 15,
    };
    // In the second box of the page, which has far less than this to scroll to.
    let (x, y) = (430.0, 200.0);
    let turns = |count: usize| {
        let turn = Input::Wheel { x: 0.0, y: 500.0 };
        std::iter::once(Input::PointerMoved { x, y, held: false })
            .chain(std::iter::repeat_n(turn, count))
    };
    let shows = |process: &PageProcess, count: usize| {
        let wanted = engine_picture_in(&page, area, turns(count));
        process.picture().is_some_and(|p| p.pixels == wanted)
    };
    process.pointer_moved(10.0, 10.0, false);
    process.pointer_moved(x, y, false);
    process.wheel(0.0, 500.0);
    signal.until(&mut process, |p, _| shows(p, 1));
    assert_eq!(process.scroll(), [0.0; 2], "only the box");
    // It is at its end, so the page is next.
    process.wheel(0.0, 500.0);
    signal.until(&mut process, |p, _| shows(p, 2));
    assert!(process.scroll()[1] > 0.0);
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn scrollbars_scroll_the_page_both_ways() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("boxes");
    signal.load(&mut process, page.clone(), 0.0);
    let area = Viewport {
        width: 600,
        height: 450,
        scale: 1.5,
        scrollbar: 23,
    };
    process.resize(600, 450, 1.5, 23).unwrap();
    signal.loaded(&mut process, (600, 450));
    let shows = |process: &PageProcess, x: f32, y: f32| {
        let wanted = engine_picture_in(&page, area, [Input::Wheel { x, y }]);
        process.picture().is_some_and(|p| p.pixels == wanted)
    };
    assert!(shows(&process, 0.0, 0.0));
    process.wheel(20.0, 30.0);
    process.wheel(10.0, 10.0);
    signal.until(&mut process, |p, _| p.scroll() == [30.0, 40.0]);
    signal.until(&mut process, |p, _| shows(p, 30.0, 40.0));

    // Held below the thumb, at the lower end of the bar at the right, the page goes on for
    // as long as it hears of that, a screen of 427 pixels at 150% at a time.
    let [right, low] = [590.0 / 1.5, 420.0 / 1.5];
    process.pointer_button(right, low, Button::Down(ONCE));
    let screen = 427.0 / 1.5 * 0.875;
    let start = Instant::now();
    while process.scroll()[1] < 40.0 + 2.5 * screen {
        assert!(start.elapsed() < WAIT, "{:?}", process.scroll());
        process.pointer_moved(right, low, true);
        std::thread::sleep(Duration::from_millis(10));
        process.pump();
    }
    assert_eq!(process.scroll()[0], 30.0);
    process.pointer_button(right, low, UP);

    // The thumb goes with the pointer, also where that is out of the area.
    process.key(Key::Home, Modifiers::default());
    process.pointer_button(right, 5.0, Button::Down(ONCE));
    process.pointer_moved(-500.0, 9000.0, true);
    let changes = signal.until(&mut process, |p, _| p.scroll()[1] > 40.0 + 2.5 * screen);
    process.pointer_moved(-500.0, -9000.0, true);
    process.pointer_button(-500.0, -9000.0, UP);
    signal.until(&mut process, |p, _| p.scroll() == [30.0, 0.0]);
    signal.until(&mut process, |p, _| shows(p, 30.0, 0.0));
    let is_link = |change: &Change| matches!(change, Change::LinkFollowed { .. });
    assert!(!changes.iter().any(is_link));
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn text_is_marked_and_the_keyboard_is_known_to_every_page() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("article");
    signal.load(&mut process, page.clone(), 0.0);
    process.set_focused(true);
    let size = (600, 450);
    process.resize(size.0, size.1, 1.0, 0).unwrap();
    signal.loaded(&mut process, size);
    let plain = process.picture().unwrap().pixels.clone();
    let shows = |process: &PageProcess, wanted: &[u8]| {
        assert!(wanted != plain);
        process.picture().is_some_and(|p| p.pixels == wanted)
    };

    // By words, however the moves are merged.
    let twice = Press { clicks: 2, ..ONCE };
    process.pointer_button(100.0, 200.0, Button::Down(twice));
    for x in 0..50 {
        process.pointer_moved(100.0 + x as f32, 200.0 + 2.0 * x as f32, true);
    }
    process.pointer_moved(200.0, 300.0, true);
    process.pointer_button(200.0, 300.0, UP);
    let marked = [
        Input::Focus(true),
        Input::PointerPressed {
            x: 100.0,
            y: 200.0,
            clicks: 2,
            shift: false,
        },
        Input::PointerMoved {
            x: 200.0,
            y: 300.0,
            held: true,
        },
    ];
    let wanted = engine_picture_after(&page, size, 1.0, marked);
    signal.until(&mut process, |p, _| shows(p, &wanted));

    let all = |focused| {
        let control = own_engine::Modifiers {
            control: true,
            ..Default::default()
        };
        let key = own_engine::Key::Character('a');
        let modifiers = control;
        [Input::Focus(focused), Input::Key { key, modifiers }]
    };
    process.select_all();
    process.set_focused(false);
    let wanted = engine_picture_after(&page, size, 1.0, all(false));
    signal.until(&mut process, |p, _| shows(p, &wanted));

    // The next page starts without a selection, and with the keyboard.
    process.set_focused(true);
    let next = content("lists");
    signal.load(&mut process, next.clone(), 0.0);
    signal.loaded(&mut process, size);
    let wanted = engine_picture_after(&next, size, 1.0, []);
    assert!(shows(&process, &wanted));
    process.select_all();
    let wanted = engine_picture_after(&next, size, 1.0, all(true));
    signal.until(&mut process, |p, _| shows(p, &wanted));
    assert_eq!(process.status(), &Status::Running);
}

/// The browser zooms by changing the scale alone; what the engine then keeps in place is
/// tested there.
#[test]
fn a_zoomed_page_reports_where_it_is_and_comes_back_exactly() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let mut page = content("article");
    page.html = b"<!DOCTYPE html>".to_vec();
    for paragraph in 0..20 {
        let text = format!("Paragraph {paragraph} wraps to the window. ").repeat(12);
        page.html.extend(format!("<p>{text}").bytes());
    }
    signal.load(&mut process, page.clone(), 0.0);
    process.resize(600, 450, 1.0, 0).unwrap();
    signal.loaded(&mut process, (600, 450));
    process.wheel(0.0, 500.0);
    signal.until(&mut process, |p, _| p.scroll()[1] == 500.0);
    let before = engine_picture_at(&page, (600, 450), 1.0, 500.0);
    signal.until(&mut process, |p, _| p.picture().unwrap().pixels == before);

    let zoomed_size = process.picture().unwrap().size + 1;
    process.resize(600, 450, 1.5, 0).unwrap();
    signal.until(&mut process, |p, _| {
        p.picture().unwrap().size == zoomed_size
    });
    let y = process.scroll()[1];
    assert!(y > 500.0, "the text above wraps more often: {y}");
    let wanted = engine_picture_at(&page, (600, 450), 1.5, y);
    assert!(process.picture().unwrap().pixels == wanted);

    process.resize(600, 450, 1.0, 0).unwrap();
    signal.until(&mut process, |p, _| {
        p.picture().unwrap().size == zoomed_size + 1
    });
    assert!((process.scroll()[1] - 500.0).abs() < 0.1);
    assert!(process.picture().unwrap().pixels == before);
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn a_hidden_page_gives_up_its_picture_memory_and_comes_back_as_it_was() {
    /// One picture of the area, in bytes.
    const PICTURE: u64 = 2000 * 1500 * 4;
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("boxes");
    signal.load(&mut process, page.clone(), 100.0);
    process.resize(2000, 1500, 2.0, 0).unwrap();
    signal.loaded(&mut process, (2000, 1500));
    let wanted = engine_picture_at(&page, (2000, 1500), 2.0, 100.0);
    assert!(process.picture().unwrap().pixels == wanted);
    let shown = process.memory_for_tests().unwrap();

    process.hide();
    assert!(process.picture().is_none());
    // Both the shared memory and the page process's own picture go.
    signal.until(&mut process, |p, _| {
        p.memory_for_tests().unwrap() + 2 * PICTURE <= shown
    });
    // It still runs and answers.
    let until = Instant::now() + 3 * TICK;
    signal.until(&mut process, |_, _| Instant::now() >= until);
    assert_eq!(process.status(), &Status::Running);
    assert!(process.picture().is_none());

    // Hidden again before its picture came, then shown.
    process.resize(2000, 1500, 2.0, 0).unwrap();
    process.hide();
    process.resize(2000, 1500, 2.0, 0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (2000, 1500)));
    assert!(process.picture().unwrap().pixels == wanted);
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn the_most_memory_a_page_process_used_is_known_after_it_gave_it_up() {
    /// One picture of the area, in bytes.
    const PICTURE: u64 = 4000 * 3000 * 4;
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    signal.load(&mut process, content("boxes"), 0.0);
    process.resize(4000, 3000, 2.0, 0).unwrap();
    signal.loaded(&mut process, (4000, 3000));
    // Its own picture and the shared one are both in it.
    let shown = process.memory_for_tests().unwrap();
    assert!(shown > 2 * PICTURE);

    process.hide();
    signal.until(&mut process, |p, _| {
        p.memory_for_tests().unwrap() + 2 * PICTURE <= shown
    });
    let most = process.most_memory().unwrap();
    assert!(most >= shown, "{most} after {shown}");
    // Nothing is counted twice: loading this page takes much less than another picture.
    assert!(most < shown + PICTURE, "{most} after {shown}");

    process.close();
    assert!(process.has_ended(WAIT));
    assert_eq!(process.most_memory(), None);
}

#[test]
fn a_page_process_uses_no_cycles_once_it_has_nothing_to_do() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    signal.load(&mut process, content("boxes"), 0.0);
    process.resize(800, 600, 1.0, 0).unwrap();
    signal.loaded(&mut process, (800, 600));
    // Nobody pumps meanwhile, so it is not even asked whether it is there.
    let comes_to_rest = |process: &PageProcess| {
        let end = Instant::now() + WAIT;
        loop {
            let before = process.cycles().unwrap();
            std::thread::sleep(Duration::from_millis(50));
            if process.cycles().unwrap() == before {
                return before;
            }
            assert!(Instant::now() < end, "it never rests");
        }
    };
    let at_rest = comes_to_rest(&process);
    process.resize(900, 600, 1.0, 0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (900, 600)));
    assert!(comes_to_rest(&process) > at_rest);
}

#[test]
fn a_hidden_page_gives_up_its_decoded_pictures_and_comes_back_as_it_was() {
    let _turn = much_memory();
    const AREA: (u32, u32) = (800, 600);
    /// What the picture takes at its own size, and both pictures of the area, in bytes.
    const DECODED: u64 = 4096 * 4096 * 4;
    const SHOWN: u64 = 2 * 800 * 600 * 4;
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let mut page = content("pictures");
    page.html = b"<!DOCTYPE html><style>body { margin: 0 }</style><img src=largest.jpg>".to_vec();
    page.images = vec![square_jpeg(4096)];
    signal.load(&mut process, page.clone(), 0.0);
    process.resize(AREA.0, AREA.1, 1.0, 0).unwrap();
    signal.loaded(&mut process, AREA);
    let wanted = engine_picture(&page, AREA.0, AREA.1, 1.0);
    signal.until(&mut process, |p, _| p.picture().unwrap().pixels == wanted);
    let shown = process.memory_for_tests().unwrap();

    process.hide();
    signal.until(&mut process, |p, _| {
        p.memory_for_tests().unwrap() + DECODED + SHOWN <= shown
    });

    process.resize(AREA.0, AREA.1, 1.0, 0).unwrap();
    signal.until(&mut process, |p, _| {
        picture_of(p, AREA) && p.picture().unwrap().pixels == wanted
    });
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn a_loaded_page_gets_the_picture_that_a_new_size_needs() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let mut page = content("pictures");
    page.html = b"<!DOCTYPE html><style>div { height: 300px; background: url(pictures-ring.png) }
        @media (min-width: 500px) { div { background: url(pictures-house.png); width: 50vw } }
        </style><div></div>"
        .to_vec();
    signal.load(&mut process, page.clone(), 0.0);
    for size in [(400, 300), (600, 300), (400, 300)] {
        process.resize(size.0, size.1, 1.0, 0).unwrap();
        let wanted = engine_picture(&page, size.0, size.1, 1.0);
        signal.until(&mut process, |process, _| {
            picture_of(process, size) && process.picture().unwrap().pixels == wanted
        });
    }
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn a_menu_opens_for_the_latest_question_only() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = Content {
        html: b"<style>body { margin: 0 } a { font-size: 50px }</style><a href=boxes>xxxx</a>"
            .to_vec(),
        ..content("start")
    };
    signal.load(&mut process, page, 0.0);
    process.resize(600, 450, 1.0, 0).unwrap();
    signal.loaded(&mut process, (600, 450));

    let menu = |change: &Change| matches!(change, Change::MenuAt(_));
    let about = |marked, link: Option<&str>| {
        let link = link.map(str::to_owned);
        Change::MenuAt(MenuAbout { marked, link })
    };
    let link = about(false, Some("rust-browser:test/boxes"));
    for (y, about) in [(30.0, link.clone()), (300.0, about(false, None))] {
        process.ask_menu(20.0, y);
        let changes = signal.until(&mut process, |_, changes| changes.iter().any(menu));
        assert_eq!(changes.into_iter().find(menu), Some(about));
    }
    // Asked again before the answer came.
    process.ask_menu(20.0, 300.0);
    process.ask_menu(20.0, 30.0);
    let changes = signal.until(&mut process, |_, changes| changes.iter().any(menu));
    assert_eq!(changes.into_iter().filter(menu).collect::<Vec<_>>(), [link]);
    // Something else was done after asking. The link tells that the answer is there too.
    process.ask_menu(20.0, 30.0);
    process.key(Key::Down, Modifiers::default());
    process.pointer_button(20.0, 30.0, Button::MiddleDown);
    process.pointer_button(20.0, 30.0, Button::MiddleUp);
    let behind = |change: &Change| {
        matches!(
            change,
            Change::LinkFollowed {
                opens: Opens::Behind,
                ..
            }
        )
    };
    let changes = signal.until(&mut process, |_, changes| changes.iter().any(behind));
    assert!(!changes.iter().any(menu), "{changes:?}");
    assert_eq!(process.status(), &Status::Running);
}

/// Shows a page with "one", "two" and nothing marked, 200 by 100.
fn with_text(launcher: &Launcher, fonts: &SharedFonts, signal: &Arc<Signal>) -> PageProcess {
    let mut process = PageProcess::start(launcher, fonts, signal.wake()).unwrap();
    let page = Content {
        html: b"<!DOCTYPE html><style>* { margin: 0 }</style><p>one<p>two".to_vec(),
        ..content("start")
    };
    signal.load(&mut process, page, 0.0);
    process.resize(200, 100, 1.0, 0).unwrap();
    signal.loaded(&mut process, (200, 100));
    process
}

fn is_about_copy(change: &Change) -> bool {
    matches!(change, Change::Copied(_) | Change::NotCopied(_))
}

#[test]
fn words_are_found_until_the_bar_closes_or_another_page_opens() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let page = content("article");
    signal.load(&mut process, page.clone(), 0.0);
    let size = (600, 450);
    process.resize(size.0, size.1, 1.0, 0).unwrap();
    signal.loaded(&mut process, size);
    let plain = process.picture().unwrap().pixels.clone();
    let is_found = |change: &Change| matches!(change, Change::Found(_));
    let next = |process: &mut PageProcess| {
        let changes = signal.until(process, |_, changes| changes.iter().any(is_found));
        let mut found = changes.into_iter().rev().find_map(|change| match change {
            Change::Found(found) => Some((found.current, found.count, found.more)),
            _ => None,
        });
        found.take().unwrap()
    };

    process.find("the".into());
    let (current, count, more) = next(&mut process);
    assert!(current == 1 && count > 2 && !more, "{current} of {count}");
    process.find_next(false);
    assert_eq!(next(&mut process), (count, count, false));
    process.find_next(true);
    assert_eq!(next(&mut process), (1, count, false));
    process.find("no such words".into());
    assert_eq!(next(&mut process), (0, 0, false));
    // Nothing is marked, so the picture is as it was.
    process.close_find();
    signal.until(&mut process, |p, _| {
        p.picture().is_some_and(|p| p.pixels == plain)
    });

    // Words asked for just before another page opens are not looked for there.
    process.find("the".into());
    signal.load(&mut process, page, 0.0);
    let changes = signal.until(&mut process, |_, changes| {
        changes.contains(&Change::Complete)
    });
    assert!(!changes.iter().any(is_found));
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn marked_text_is_copied_and_a_menu_knows_of_it() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = with_text(&launcher, &fonts, &signal);
    let copied = |text: &str| Change::Copied(text.into());

    // Nothing is marked: the answer to the next question is the only one that shows.
    process.copy();
    process.select_all();
    process.copy();
    let changes = signal.until(&mut process, |_, changes| changes.iter().any(is_about_copy));
    let copies: Vec<_> = changes.into_iter().filter(is_about_copy).collect();
    assert_eq!(copies, [copied("one\n\ntwo")]);

    process.ask_menu(5.0, 5.0);
    let menu = |change: &Change| matches!(change, Change::MenuAt(_));
    let changes = signal.until(&mut process, |_, changes| changes.iter().any(menu));
    let (marked, link) = (true, None);
    let about = Change::MenuAt(MenuAbout { marked, link });
    assert_eq!(changes.into_iter().find(menu), Some(about));
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn a_page_process_that_does_not_answer_gives_no_text_after_two_seconds() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = with_text(&launcher, &fonts, &signal);
    process.select_all();
    process.suspend_for_tests(true).unwrap();
    // Before it counts as hung, and after.
    for is_hung in [false, true] {
        let asked = Instant::now();
        process.copy();
        let changes = signal.until(&mut process, |_, changes| changes.iter().any(is_about_copy));
        let took = asked.elapsed();
        let copies: Vec<_> = changes.into_iter().filter(is_about_copy).collect();
        assert_eq!(copies, [Change::NotCopied(NotCopied::NoAnswer)]);
        assert!(
            (COPY_WAIT..COPY_WAIT + Duration::from_millis(700)).contains(&took),
            "{took:?}"
        );
        if !is_hung {
            signal.until(&mut process, |_, changes| changes.contains(&Change::Hung));
        }
    }
}

#[test]
fn text_that_a_page_process_must_not_send_is_never_copied() {
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Attack.name());
    let fonts = shared_fonts();
    for order in ["unasked", "twice", "late", "too-long", "invalid"] {
        let signal = Arc::new(Signal::default());
        let mut process = with_text(&launcher, &fonts, &signal);
        process.text(format!("copy {order}"));
        if order != "unasked" {
            process.copy();
        }
        let is_late = order == "late";
        let mut changes = signal.until(&mut process, |process, changes| {
            matches!(process.status(), Status::Stopped(_))
                || is_late && changes.iter().any(is_about_copy)
        });
        if is_late {
            // The text comes after this.
            let since = Instant::now();
            while since.elapsed() < Duration::from_millis(1500) {
                changes.extend(process.pump());
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(process.status(), &Status::Running);
        } else {
            let status = process.status();
            let is_bad = matches!(status, Status::Stopped(Stop::BadMessage(_)));
            assert!(is_bad, "{order}: {status:?}");
        }
        let copies: Vec<_> = changes.into_iter().filter(is_about_copy).collect();
        let expected = match order {
            "twice" => vec![Change::Copied("once".into())],
            "late" => vec![Change::NotCopied(NotCopied::NoAnswer)],
            _ => vec![],
        };
        assert_eq!(copies, expected, "{order}");
    }
}

#[test]
fn a_clicked_link_is_only_reported_and_the_browser_opens_pages_where_it_wants() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    signal.load(&mut process, content("start"), 0.0);
    process.resize(600, 450, 1.0, 0).unwrap();
    signal.loaded(&mut process, (600, 450));

    // A click on every few pixels down the links' first letters: the first
    // link is "Boxes".
    for y in (0..450).step_by(6) {
        process.pointer_button(75.0, y as f32, Button::Down(ONCE));
        process.pointer_button(75.0, y as f32, UP);
    }
    let is_link = |change: &Change| matches!(change, Change::LinkFollowed { .. });
    let changes = signal.until(&mut process, |_, changes| changes.iter().any(is_link));
    assert_eq!(
        changes.into_iter().find(is_link),
        Some(Change::LinkFollowed {
            address: "rust-browser:test/boxes".into(),
            opens: Opens::Here,
        })
    );

    // The same page process opens the next page part way down; its last
    // picture stays until then.
    let number = process.number();
    let boxes = content("boxes");
    signal.load(&mut process, boxes.clone(), 301.0);
    assert!(picture_of(&process, (600, 450)));
    assert_eq!(process.scroll()[1], 301.0);
    let changes = signal.loaded(&mut process, (600, 450));
    assert!(process.picture().unwrap().pixels == engine_picture_at(&boxes, (600, 450), 1.0, 301.0));
    assert!(
        matches!(
            &changes[..],
            [Change::Title(title), Change::Ready, .., Change::Picture, Change::Complete]
                if title.contains("oxes")
        ),
        "{changes:?}"
    );
    assert_eq!(process.number(), number);
    assert_eq!(process.status(), &Status::Running);
}

/// Until a page shows, the page process goes on drawing the page before, and has it back
/// when the new one is stopped without text or given up.
#[test]
fn a_page_process_keeps_the_page_before_until_the_next_shows() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let boxes = content("boxes");
    signal.load(&mut process, boxes.clone(), 301.0);
    process.resize(300, 200, 1.0, 0).unwrap();
    signal.loaded(&mut process, (300, 200));
    let open = |process: &mut PageProcess, html: &str| {
        process.open(Opening {
            address: "rust-browser:test/next".into(),
            sent: Sent::default(),
            scroll: None,
        });
        process.add(html.as_bytes());
    };
    let shows_boxes = |process: &PageProcess, size: (u32, u32)| {
        let expected = engine_picture_at(&boxes, size, 1.0, 301.0);
        process.picture().unwrap().pixels == expected
    };

    open(&mut process, "<!DOCTYPE html><title>Next</title>");
    assert_eq!(process.scroll()[1], 0.0);
    process.resize(400, 250, 1.0, 0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (400, 250)));
    assert!(shows_boxes(&process, (400, 250)));
    process.stop_page();
    let changes = signal.until(&mut process, |_, changes| changes.contains(&Change::NoText));
    assert!(!changes.contains(&Change::Ready), "{changes:?}");
    assert_eq!(process.scroll()[1], 301.0);

    open(&mut process, "<!DOCTYPE html><title>Next</title><p>Text");
    process.end();
    assert!(process.go_back() && !process.go_back());
    process.resize(300, 200, 1.0, 0).unwrap();
    let changes = signal.until(&mut process, |p, _| picture_of(p, (300, 200)));
    assert!(shows_boxes(&process, (300, 200)));
    assert_eq!(process.scroll()[1], 301.0);
    assert!(!changes.contains(&Change::Ready), "{changes:?}");

    // Stopped with text, it shows, and then there is no way back.
    open(&mut process, "<!DOCTYPE html><title>Next</title><p>Text");
    process.stop_page();
    let changes = signal.loaded(&mut process, (300, 200));
    let after = signal.until(&mut process, |p, _| !p.hung());
    assert!(changes.contains(&Change::Ready), "{changes:?}");
    assert!(![changes, after].concat().contains(&Change::NoText));
    assert!(!shows_boxes(&process, (300, 200)) && !process.go_back());
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn a_page_that_broke_off_shows_only_with_text_and_says_which_style_sheet_it_lacks() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    process.resize(300, 200, 1.0, 0).unwrap();
    let mut broken_off = |text: &str| {
        process.open(Opening {
            address: "rust-browser:test/next".into(),
            sent: Sent::default(),
            scroll: None,
        });
        let html = format!("<!DOCTYPE html><link rel=stylesheet href=none.css>{text}");
        process.add(html.as_bytes());
        process.break_off();
        let last = if text.is_empty() {
            Change::NoText
        } else {
            Change::Complete
        };
        let changes = signal.until(&mut process, |_, changes| changes.contains(&last));
        let lacks = changes.iter().any(|change| {
            matches!(
                change,
                Change::StyleSheetMissing {
                    file: Some(_),
                    problem: SheetProblem::Missing
                }
            )
        });
        (changes.contains(&Change::Ready), lacks)
    };
    assert_eq!(broken_off("<p>Text"), (true, true));
    assert!(!broken_off("").0);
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
    signal.load(&mut process, content("start"), 0.0);
    process.resize(100, 100, 1.0, 0).unwrap();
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
    signal.load(&mut process, content("start"), 0.0);
    process.resize(200, 100, 1.0, 0).unwrap();
    signal.loaded(&mut process, (200, 100));
    process.close();
    assert_eq!(process.status(), &Status::Stopped(Stop::Closed));
    assert!(process.has_ended(WAIT), "the page process still runs");
    assert_eq!(process.pump(), [Change::Stopped(Stop::Closed)]);
    // Nothing more is handled once closed.
    assert!(process.pump().is_empty());
}

/// Starts a page process that misbehaves as `how` in place of sending its
/// first picture, and waits for the browser's side to stop it.
fn stopped_by(how: Misbehaviour) -> (PageProcess, Vec<Change>) {
    let mut launcher = launcher();
    launcher.misbehave(how.name());
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    signal.load(&mut process, content("start"), 0.0);
    process.resize(320, 200, 1.0, 0).unwrap();
    let changes = signal.until(&mut process, |p, _| {
        matches!(p.status(), Status::Stopped(_))
    });
    assert!(
        process.has_ended(WAIT),
        "{how:?}: the page process still runs"
    );
    assert!(process.picture().is_none(), "{how:?}: a picture was kept");
    assert!(!changes.contains(&Change::Picture), "{how:?}: {changes:?}");
    // A stopped page process is never heard from again.
    assert!(process.pump().is_empty());
    (process, changes)
}

fn stop_of(process: &PageProcess) -> Stop {
    match process.status() {
        Status::Stopped(stop) => stop.clone(),
        other => panic!("not stopped: {other:?}"),
    }
}

#[test]
fn a_crash_stops_the_page_as_crashed() {
    let (process, _) = stopped_by(Misbehaviour::Crash);
    assert!(
        matches!(stop_of(&process), Stop::Crashed { code: Some(code) } if code != 0),
        "{:?}",
        process.status()
    );
}

#[test]
fn text_that_is_not_utf8_stops_the_page_as_a_bad_message() {
    let (process, _) = stopped_by(Misbehaviour::BadMessage);
    assert_eq!(stop_of(&process), Stop::BadMessage("BadText".into()));
}

#[test]
fn asking_for_a_file_on_the_computer_stops_the_page_as_a_bad_message() {
    let (process, changes) = stopped_by(Misbehaviour::ImpossibleFile);
    let why = "a file wanted that no page may ask for";
    assert_eq!(stop_of(&process), Stop::BadMessage(why.into()));
    let asked = |change: &Change| matches!(change, Change::Wanted(_));
    assert!(!changes.iter().any(asked), "{changes:?}");
}

#[test]
fn a_picture_that_does_not_fit_the_size_set_stops_the_page_as_a_bad_message() {
    let (process, _) = stopped_by(Misbehaviour::PictureNotFit);
    assert_eq!(
        stop_of(&process),
        Stop::BadMessage("a picture for a size never set".into())
    );
}

#[test]
fn a_message_out_of_order_stops_the_page_as_a_bad_message() {
    let (process, _) = stopped_by(Misbehaviour::OutOfOrder);
    assert_eq!(stop_of(&process), Stop::BadMessage("OutOfOrder".into()));
}

#[test]
fn a_broken_structure_stops_the_page_process() {
    let (process, changes) = stopped_by(Misbehaviour::BrokenStructure);
    assert_eq!(stop_of(&process), Stop::BrokenStructure);
    assert!(
        !changes.iter().any(|c| matches!(c, Change::Notice(_))),
        "{changes:?}"
    );
}

#[test]
fn a_page_program_that_cannot_start_is_a_lockdown_that_could_not_be_set_up() {
    let launcher = launcher();
    std::fs::remove_file(launcher.staged_program(Program::Page)).unwrap();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let error = PageProcess::start(&launcher, &fonts, signal.wake())
        .err()
        .expect("a page process started without its program");
    assert_eq!(error.step, "start the process");
}

/// packaging/windows/package.ps1 refuses a page program that holds this text.
#[test]
fn the_page_program_with_test_only_modes_says_so_to_the_packaging() {
    let marker = page_program::TEST_ONLY_MODES;
    let program = std::fs::read(env!("CARGO_BIN_EXE_rust-browser-page")).unwrap();
    assert!(
        program
            .windows(marker.len())
            .any(|w| w == marker.as_bytes())
    );
    let packaging = engine_dir().join("../packaging/windows/package.ps1");
    let packaging = std::fs::read_to_string(packaging).unwrap();
    assert!(packaging.contains(&format!("'{marker}'")));
}

#[test]
fn every_page_process_gets_a_new_number() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let first = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    let second = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    assert_ne!(first.number(), second.number());
}

/// Starts a page process misbehaving as `how` and waits for its first picture.
/// The launcher comes first: names are dropped last to first, and its folder
/// can only go once the page process has ended.
fn first_picture_then(how: Misbehaviour) -> (Launcher, PageProcess, Arc<Signal>) {
    let mut launcher = launcher();
    launcher.misbehave(how.name());
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    signal.load(&mut process, content("start"), 0.0);
    process.resize(320, 200, 1.0, 0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (320, 200)));
    (launcher, process, signal)
}

#[test]
fn a_page_process_that_answers_is_never_hung() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    signal.load(&mut process, content("start"), 0.0);
    process.resize(200, 100, 1.0, 0).unwrap();
    let started = Instant::now();
    let changes = signal.until(&mut process, |_, _| {
        started.elapsed() > HANG + Duration::from_secs(2)
    });
    assert!(!changes.contains(&Change::Hung), "{changes:?}");
    assert!(!process.hung());
    assert_eq!(process.status(), &Status::Running);
}

/// A page process that never says some things about pages with these addresses, and what opens
/// a page there. The launcher comes first, as in [`first_picture_then`].
fn stalling() -> (Launcher, PageProcess, Arc<Signal>) {
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Stall.name());
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &shared_fonts(), signal.wake()).unwrap();
    process.resize(320, 200, 1.0, 0).unwrap();
    (launcher, process, signal)
}

fn open_stalled(process: &mut PageProcess, end: &str) {
    process.open(Opening {
        address: format!("https://a.example{end}"),
        sent: Sent::default(),
        scroll: None,
    });
    process.add(b"<!DOCTYPE html><title>Next</title><p>Text");
    process.end();
}

/// Everything that changes in this time.
fn changes_in(time: Duration, process: &mut PageProcess, signal: &Signal) -> Vec<Change> {
    let until = Instant::now() + time;
    signal.until(process, |_, _| Instant::now() >= until)
}

fn is_late(changes: &[Change]) -> bool {
    changes.contains(&Change::LoadsTooLong)
}

/// Stop gives it a few seconds. That it answers all the while does not help it.
#[test]
fn a_stopped_page_that_never_shows_is_reported_once() {
    let (_launcher, mut process, signal) = stalling();
    open_stalled(&mut process, NEVER_READY);
    let since = Instant::now();
    process.limit_loading();
    changes_in(2 * TICK, &mut process, &signal);
    // Time in which the browser does not look does not count.
    std::thread::sleep(AFTER_STOP);
    let changes = changes_in(Duration::from_millis(100), &mut process, &signal);
    assert_eq!(changes, []);
    // Pressed again and again, it is still counted from the first time.
    let mut changes = Vec::new();
    while !is_late(&changes) {
        assert!(since.elapsed() < WAIT, "It is never reported");
        process.limit_loading();
        changes = changes_in(TICK / 2, &mut process, &signal);
    }
    let took = since.elapsed() - AFTER_STOP;
    assert!(took >= 3 * TICK, "{took:?}");
    assert_eq!(changes_in(AFTER_STOP + TICK, &mut process, &signal), []);
    assert!(!process.hung());
}

#[test]
fn only_the_page_that_was_stopped_has_a_limit() {
    let (_launcher, mut process, signal) = stalling();
    open_stalled(&mut process, NEVER_READY);
    process.limit_loading();
    changes_in(2 * TICK, &mut process, &signal);
    // Without Stop the next one may take as long as it likes.
    open_stalled(&mut process, NEVER_READY);
    let changes = changes_in(AFTER_STOP + TICK, &mut process, &signal);
    assert_eq!(changes, []);
}

#[test]
fn a_stopped_page_that_shows_but_is_never_complete_is_reported_too() {
    let (_launcher, mut process, signal) = stalling();
    open_stalled(&mut process, NEVER_COMPLETE);
    signal.until(&mut process, |_, changes| {
        changes.contains(&Change::Picture)
    });
    process.limit_loading();
    let changes = signal.until(&mut process, |_, changes| is_late(changes));
    assert!(!changes.contains(&Change::Complete), "{changes:?}");
    assert_eq!(process.status(), &Status::Running);
}

/// The browser asks again and again whether it still answers, and it does between two
/// pieces of work. Nothing it waits for from the network makes it hung either.
#[test]
fn a_page_that_waits_for_a_file_is_not_hung_and_shows_without_it_after_a_while() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    process.resize(100, 50, 1.0, 0).unwrap();
    process.open(Opening {
        address: "https://a.example/page".into(),
        sent: Sent {
            encoding: Some("utf-8".into()),
            gzip: false,
        },
        scroll: None,
    });
    process.add(b"<!DOCTYPE html><link rel=stylesheet href='http://b.example/a.css'>");
    let started = Instant::now();
    let (mut wanted, mut shown) = (None, None);
    while started.elapsed() < HANG + Duration::from_secs(1) {
        for change in process.pump() {
            match change {
                Change::Wanted(Wanted {
                    file,
                    kind,
                    address,
                }) => {
                    assert_eq!(kind, FileKind::StyleSheet);
                    assert_eq!(address.as_str(), "https://b.example/a.css");
                    assert_eq!(wanted.replace(file), None);
                }
                Change::Ready => assert_eq!(shown.replace(started.elapsed()), None),
                Change::Picture => {}
                other => panic!("{other:?}"),
            }
        }
        // The page goes on arriving, a little at a time.
        process.add(b"<p>More of the page</p>");
        std::thread::sleep(Duration::from_millis(50));
    }
    let shown = shown.expect("it shows without its style sheet");
    assert!(shown > Duration::from_millis(2500), "after {shown:?}");
    assert_eq!(process.picture().unwrap().background, [255; 3]);
    process.end();
    process.add(b"<style>html { background: red }</style>");
    let file = wanted.expect("it asks before the page is all there");
    process.tell(
        file,
        FilePart::StyleSheet {
            address: "https://b.example/a.css".into(),
            sent: Sent::default(),
        },
    );
    process.tell(
        file,
        FilePart::Contents(b"html { background: blue }".to_vec()),
    );
    process.tell(file, FilePart::Whole);
    let changes = signal.loaded(&mut process, (100, 50));
    assert!(!changes.contains(&Change::Hung), "{changes:?}");
    assert_eq!(process.picture().unwrap().background, [0, 0, 255]);
    assert_eq!(process.status(), &Status::Running);
}

/// What a server sends goes to the page process as it is: only that unpacks and decodes.
#[test]
fn a_packed_page_and_style_sheet_in_other_encodings_show_as_they_should() {
    fn pack(bytes: &[u8]) -> Vec<u8> {
        let mut packed = b"\x1f\x8b\x08\0\0\0\0\0\0\xff".to_vec();
        packed.extend(miniz_oxide::deflate::compress_to_vec(bytes, 6));
        packed.extend(crc32fast::hash(bytes).to_le_bytes());
        packed.extend((bytes.len() as u32).to_le_bytes());
        packed
    }
    let launcher = launcher();
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    process.resize(100, 50, 1.0, 0).unwrap();
    process.open(Opening {
        address: "https://a.example/page".into(),
        sent: Sent {
            encoding: Some("windows-1251".into()),
            gzip: true,
        },
        scroll: None,
    });
    // "Да", and a class of the same name.
    let html = b"<title>\xc4\xe0</title><html class=\xc4\xe0><link rel=stylesheet href=a.css>";
    for piece in pack(html).chunks(7) {
        process.add(piece);
    }
    process.end();
    let started = Instant::now();
    let (mut asked, mut title) = (None, None);
    while asked.is_none() || title.is_none() {
        assert!(started.elapsed() < WAIT, "{asked:?}, {title:?}");
        for change in process.pump() {
            match change {
                Change::Wanted(wanted) => asked = Some(wanted.file),
                Change::Title(text) => title = Some(text),
                other => panic!("{other:?}"),
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(title.as_deref(), Some("Да"));
    let file = asked.unwrap();
    let sheet = FilePart::StyleSheet {
        address: "https://a.example/a.css".into(),
        sent: Sent {
            encoding: Some("koi8-r".into()),
            gzip: true,
        },
    };
    process.tell(file, sheet);
    let css = pack(b".\xe4\xc1 { background: blue }");
    process.tell(file, FilePart::Contents(css));
    process.tell(file, FilePart::Whole);
    let changes = signal.loaded(&mut process, (100, 50));
    assert_eq!(changes, [Change::Ready, Change::Picture, Change::Complete]);
    assert_eq!(process.picture().unwrap().background, [0, 0, 255]);
    assert_eq!(process.status(), &Status::Running);
}

#[test]
fn a_page_process_that_stops_answering_is_hung_until_closed() {
    let (_launcher, mut process, signal) = first_picture_then(Misbehaviour::Hang);
    let since = Instant::now();
    signal.until(&mut process, |p, _| p.hung());
    let waited = since.elapsed();
    assert!(
        waited >= HANG - Duration::from_millis(1100) && waited < HANG + Duration::from_secs(5),
        "hung after {waited:?}"
    );
    // The last picture is kept.
    assert!(picture_of(&process, (320, 200)));

    // Wait gives it another five seconds, then it is hung again.
    process.wait();
    assert!(!process.hung());
    assert_eq!(process.pump(), [Change::Responding]);
    let since = Instant::now();
    signal.until(&mut process, |p, _| p.hung());
    assert!(since.elapsed() >= HANG - Duration::from_millis(100));

    process.close_hung();
    assert_eq!(process.status(), &Status::Stopped(Stop::Hung));
    assert!(process.has_ended(WAIT), "the hung page process still runs");
}

#[test]
fn a_page_process_over_its_own_memory_limit_is_stopped_as_over_memory() {
    let _turn = much_memory();
    let (_launcher, mut process, signal) = first_picture_then(Misbehaviour::GrowMemory);
    signal.until(&mut process, |p, _| {
        matches!(p.status(), Status::Stopped(_))
    });
    assert_eq!(stop_of(&process), Stop::OverMemory);
    assert!(process.has_ended(WAIT));
}

#[test]
fn a_page_process_past_the_limit_with_shared_memory_is_ended() {
    let _turn = much_memory();
    let (_launcher, mut process, signal) = first_picture_then(Misbehaviour::GrowSharedMemory);
    let since = Instant::now();
    signal.until(&mut process, |p, _| {
        matches!(p.status(), Status::Stopped(_))
    });
    assert_eq!(stop_of(&process), Stop::OverMemory);
    // Ended well before it would count as hung.
    assert!(since.elapsed() < HANG, "ended after {:?}", since.elapsed());
    assert!(process.has_ended(WAIT));
}

/// Tests in which a page process takes about 1 GiB take turns, so that together
/// they never make the computer run low on memory.
fn much_memory() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A page process that takes too much right after its first picture is ended
/// while the thread that owns it does nothing at all.
#[test]
fn a_page_process_over_its_limit_is_ended_while_the_browser_is_busy() {
    let _turn = much_memory();
    for how in [Misbehaviour::GrowMemory, Misbehaviour::GrowSharedMemory] {
        let (_launcher, mut process, signal) = first_picture_then(how);
        assert!(process.has_ended(WAIT), "{how:?}: it still runs");
        assert_eq!(process.status(), &Status::Running);
        // One that ended itself is reported a moment after its end.
        let changes = signal.until(&mut process, |_, changes| !changes.is_empty());
        assert_eq!(changes, [Change::Stopped(Stop::OverMemory)], "{how:?}");
    }
}

/// A page process given `html`, and what it sent up to its first picture, however
/// long that takes. The launcher comes first, as in [`first_picture_then`].
fn opened(html: String) -> (Launcher, PageProcess, Vec<Change>) {
    opened_with(launcher(), html, vec![])
}

fn opened_with(
    launcher: Launcher,
    html: String,
    images: Vec<PageFile>,
) -> (Launcher, PageProcess, Vec<Change>) {
    opened_with_files(launcher, html, vec![], images)
}

fn opened_with_files(
    launcher: Launcher,
    html: String,
    style_sheets: Vec<PageFile>,
    images: Vec<PageFile>,
) -> (Launcher, PageProcess, Vec<Change>) {
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    signal.load(
        &mut process,
        Content {
            address: "rust-browser:test/x".into(),
            html: html.into_bytes(),
            style_sheets,
            images,
        },
        0.0,
    );
    process.resize(100, 50, 1.0, 0).unwrap();
    let changes = signal.within(LONG_WAIT, &mut process, |p, changes| {
        let is_complete = changes.contains(&Change::Complete);
        (is_complete && picture_of(p, (100, 50))) || matches!(p.status(), Status::Stopped(_))
    });
    (launcher, process, changes)
}

#[test]
fn a_page_of_countless_drawing_steps_comes_cut_short_within_the_memory_limit() {
    // 80 million steps if they were all made: far more than 1 GiB.
    let page = "<!DOCTYPE html><style>body { margin: 0; background: blue }
        div { position: absolute; top: 60px; width: 9998px; height: 9998px; border: 1px dashed }
        </style>"
        .to_owned()
        + &"<div></div>".repeat(10_000);
    let (_launcher, process, _) = opened(page);
    assert_eq!(process.status(), &Status::Running);
    let picture = process.picture().unwrap();
    assert!(!picture.complete);
    assert_eq!(picture.pixels[..4], [0, 0, 255, 255]);
}

/// Pages with far more of one thing than a page process has memory for show their start. The
/// estimate of what they take has to stop them before the hard limit does.
#[test]
fn pages_of_too_much_of_anything_are_cut_short_within_the_memory_limit() {
    let _turn = much_memory();
    let html = "<!DOCTYPE html>";
    for (what, page) in [
        (
            "words",
            format!("{html}<p style='width: 0'>{}", "a ".repeat(6 << 20)),
        ),
        ("lines", format!("{html}<pre>{}", "a\n".repeat(6 << 20))),
        (
            "rules",
            format!("{html}<style>{}", ".a{top:0}".repeat(900_000)),
        ),
        (
            "attributes",
            html.to_owned() + &"<i a b c d e f g h>".repeat(500_000),
        ),
    ] {
        let (_launcher, process, _) = opened(page);
        assert_eq!(process.status(), &Status::Running, "{what}");
        let most = process.most_memory().unwrap() >> 20;
        println!("{what}: {most} MiB");
        assert!(most < 900, "{what}: {most} MiB");
    }
}

/// A progressive JPEG file of 64 megapixels, the most there may be, whose three colours
/// all have as many samples: decoding it takes the most memory.
fn largest_jpeg() -> PageFile {
    square_jpeg(8192)
}

/// A progressive JPEG file with sides of so many pixels. Nearly all of it is left out of
/// the file, which changes nothing about the memory it takes.
fn square_jpeg(side: u16) -> PageFile {
    let file = engine_dir().join("tests/edge-pictures/cutprog.jpg");
    let mut bytes = std::fs::read(file).unwrap();
    // The size is behind the marker of a progressive frame, its length and a depth.
    let size = bytes
        .windows(2)
        .position(|two| two == [0xff, 0xc2])
        .unwrap()
        + 5;
    let side = side.to_be_bytes();
    bytes[size..size + 4].copy_from_slice(&[side, side].concat());
    PageFile {
        address: "rust-browser:test/largest.jpg".into(),
        bytes,
    }
}

const LARGEST: &str = "<!DOCTYPE html><style>body { margin: 0; background: blue }
    img { display: block; width: 100px; height: 25px }</style><img src=largest.jpg>";

/// Its pixels take 256 MiB and what they are worked out from 384. With the page process
/// itself and the file that is what is taken at the highest, and nearly all of it
/// is gone when the page shows, as the picture is shown much smaller.
#[test]
fn the_largest_progressive_jpeg_takes_the_memory_that_its_header_says() {
    let _turn = much_memory();
    for (limit, stopped) in [(670, false), (630, true)] {
        let mut launcher = launcher();
        launcher.check_memory_at(limit * MIB);
        let (_launcher, process, _) =
            opened_with(launcher, LARGEST.to_owned(), vec![largest_jpeg()]);
        if stopped {
            assert_eq!(process.status(), &Status::Stopped(Stop::OverMemory));
            continue;
        }
        assert_eq!(process.status(), &Status::Running);
        assert_ne!(process.picture().unwrap().pixels[..4], [0, 0, 255, 255]);
        let after = process.memory_for_tests().unwrap() / MIB;
        assert!(after < 40, "{after} MiB");
    }
}

/// A file of the same size that is not progressive, but does not have all colours at once,
/// takes 768 MiB besides its pixels. That is more than a page may take.
#[test]
fn a_jpeg_that_takes_too_much_memory_is_missing_and_the_page_goes_on() {
    let _turn = much_memory();
    let mut file = largest_jpeg();
    let marker = |file: &PageFile, kind| {
        let mut places = file.bytes.windows(2);
        places.position(|two| two == [0xff, kind]).unwrap()
    };
    let (frame, scan) = (marker(&file, 0xc2), marker(&file, 0xda));
    file.bytes[frame + 1] = 0xc0;
    let length = usize::from(file.bytes[scan + 3]);
    let component = file.bytes[scan + 5];
    let first = [0xff, 0xda, 0, 8, 1, component, 0, 0, 63, 0];
    file.bytes.splice(scan..scan + 2 + length, first);
    let (_launcher, process, _) = opened_with(launcher(), LARGEST.to_owned(), vec![file]);
    assert_eq!(process.status(), &Status::Running);
    assert_eq!(process.picture().unwrap().pixels[..4], [0, 0, 255, 255]);
}

/// The page's text takes most of what a page may take, so that there is no memory for
/// the picture, only for the small one after it.
#[test]
fn a_large_picture_gives_way_to_the_text_of_a_large_page() {
    let _turn = much_memory();
    let page = LARGEST.to_owned() + "<img src=pictures-grey.png>" + &"<p>text".repeat(150_000);
    let small = files("png")
        .into_iter()
        .find(|file| file.address.ends_with("grey.png"));
    let images = vec![largest_jpeg(), small.unwrap()];
    let (_launcher, process, changes) = opened_with(launcher(), page, images);
    assert_eq!(process.status(), &Status::Running);
    assert!(
        !changes.contains(&Change::Notice(Notice::TooLarge)),
        "{changes:?}"
    );
    let pixels = &process.picture().unwrap().pixels;
    let row = |y: usize| &pixels[y * 400..][..4];
    assert_eq!(row(10), [0, 0, 255, 255], "its space is empty");
    assert_ne!(row(35), [0, 0, 255, 255]);
}

#[test]
fn a_page_past_two_million_nodes_shows_what_it_has_with_a_notice() {
    // Empty comments, which are read fastest.
    let page = "<!DOCTYPE html><body style='background: blue'>".to_owned()
        + &"<!>".repeat(2_000_001)
        + "<style>html { background: red }</style>";
    let (_launcher, process, changes) = opened(page);
    assert_eq!(process.status(), &Status::Running);
    assert!(
        changes.contains(&Change::Notice(Notice::TooLarge)),
        "{changes:?}"
    );
    // It answers however long it takes to read.
    assert!(!changes.contains(&Change::Hung), "{changes:?}");
    let picture = process.picture().unwrap();
    assert!(picture.complete);
    assert_eq!(picture.pixels[..4], [0, 0, 255, 255]);
}

/// Opens a page with this style sheet, which it links to this many times. Gives also the most
/// memory that took, in MiB, and how long. The launcher comes first, as in
/// [`first_picture_then`].
fn opened_with_sheet(
    sheet: Vec<u8>,
    times: usize,
) -> (Launcher, PageProcess, Vec<Change>, u64, Duration) {
    let page = "<!DOCTYPE html><style>body { margin: 0; background: blue }</style>".to_owned()
        + &"<link rel=stylesheet href=s.css>".repeat(times)
        + "<b>b</b>";
    let since = Instant::now();
    let sheet = PageFile {
        address: "rust-browser:test/s.css".into(),
        bytes: sheet,
    };
    let (launcher, process, changes) = opened_with_files(launcher(), page, vec![sheet], vec![]);
    let most = process.most_memory().unwrap() >> 20;
    (launcher, process, changes, most, since.elapsed())
}

#[test]
fn countless_selectors_are_cut_short_within_the_memory_limit() {
    // One rule may have 100,000, and is left out as a whole past them. More fit into several.
    for (selectors, rules) in [(2_000_000, 1), (90_000, 23)] {
        let rule = "a,".repeat(selectors) + "b{top:0}";
        let (_launcher, process, changes, most, _) =
            opened_with_sheet(rule.repeat(rules).into_bytes(), 1);
        assert_eq!(process.status(), &Status::Running);
        let says_so = changes.contains(&Change::Notice(Notice::TooLarge));
        assert!(says_so, "{changes:?}");
        assert!(most < 850, "{most} MiB");
        assert_eq!(process.picture().unwrap().pixels[..4], [0, 0, 255, 255]);
    }
}

#[test]
fn a_large_style_sheet_linked_again_and_again_takes_what_it_takes_once() {
    let sheet = ".a{top:0;left:0}".repeat(900_000 / 16).into_bytes();
    let (_launcher, _process, _, once, first) = opened_with_sheet(sheet.clone(), 1);
    let (_launcher, process, changes, most, took) = opened_with_sheet(sheet, 256);
    println!("{once} and {most} MiB, {first:?} and {took:?}");
    assert_eq!(process.status(), &Status::Running);
    assert!(
        !changes.contains(&Change::Notice(Notice::TooLarge)),
        "{changes:?}"
    );
    assert!(most < once + 30, "{once} and {most} MiB");
    assert_eq!(process.picture().unwrap().pixels[..4], [0, 0, 255, 255]);
}

#[test]
fn a_flex_container_of_countless_items_is_cut_short_within_the_memory_limit() {
    // About as many as take the most: with more, their nodes leave less room.
    let page = "<!DOCTYPE html><style>body { margin: 0; background: blue }</style>\
        <div style='display: flex; margin-top: 60px'>"
        .to_owned()
        + &"a<b>b</b>".repeat(190_000);
    let (_launcher, process, changes) = opened(page);
    assert_eq!(process.status(), &Status::Running);
    assert!(
        changes.contains(&Change::Notice(Notice::TooLarge)),
        "{changes:?}"
    );
    assert_eq!(process.picture().unwrap().pixels[..4], [0, 0, 255, 255]);
}

#[test]
fn a_grid_of_countless_items_is_cut_short_within_the_memory_limit() {
    // About as many as take the most, as in a flex container.
    let page = "<!DOCTYPE html><style>body { margin: 0; background: blue }</style>\
        <div style='display: grid; margin-top: 60px'>"
        .to_owned()
        + &"a<b>b</b>".repeat(190_000);
    let (_launcher, process, changes) = opened(page);
    assert_eq!(process.status(), &Status::Running);
    assert!(
        changes.contains(&Change::Notice(Notice::TooLarge)),
        "{changes:?}"
    );
    assert_eq!(process.picture().unwrap().pixels[..4], [0, 0, 255, 255]);
}

#[test]
fn countless_grids_with_columns_of_their_own_stay_within_the_memory_limit() {
    let grid = |at| {
        format!("<div style='display: grid; grid-template-columns: {at}px 1fr auto'><p>a</div>")
    };
    let page = "<!DOCTYPE html><style>body { margin: 0; background: blue }</style>\
        <div style='height: 60px'></div>"
        .to_owned()
        + &(0..200_000).map(grid).collect::<String>();
    let (_launcher, process, changes) = opened(page);
    assert_eq!(process.status(), &Status::Running);
    assert!(
        changes.contains(&Change::Notice(Notice::TooLarge)),
        "{changes:?}"
    );
    assert_eq!(process.picture().unwrap().pixels[..4], [0, 0, 255, 255]);
}

#[test]
fn columns_in_countless_parts_stay_within_the_memory_limit() {
    // As many parts as there can be, and as many paragraphs as take the most.
    let page = "<!DOCTYPE html><style>body { margin: 0; background: blue } p { margin: 0 }\
        #c { columns: 1px; column-gap: 0; height: 60px }</style><div id=c>"
        .to_owned()
        + &"<div style='border: 1px solid blue'>".repeat(20)
        + "<div style='height: 9000000px'></div>"
        + &"</div>".repeat(21)
        + &"<p>x</p>".repeat(350_000);
    let (_launcher, process, changes) = opened(page);
    // About 790 MiB: without the room kept for columns it is about 970, under the limit too but
    // too near it.
    let most = process.most_memory().unwrap() >> 20;
    assert!(most < 880, "{most} MiB");
    assert_eq!(process.status(), &Status::Running);
    assert!(
        changes.contains(&Change::Notice(Notice::TooLarge)),
        "{changes:?}"
    );
    assert_eq!(process.picture().unwrap().pixels[..4], [0, 0, 255, 255]);
}

#[test]
fn a_table_of_countless_cells_is_cut_short_within_the_memory_limit() {
    // About as many as take the most, with a background behind each from every part.
    let row = "<tr>".to_owned() + &"<td>a".repeat(10);
    let page = "<!DOCTYPE html><style>body { margin: 0; background: blue }\
        table { margin-top: 60px } tr, tbody, col, colgroup { background: red }</style>\
        <table><colgroup><col span=10></colgroup>"
        .to_owned()
        + &row.repeat(32_000);
    let (_launcher, process, changes) = opened(page);
    assert_eq!(process.status(), &Status::Running);
    assert!(
        changes.contains(&Change::Notice(Notice::TooLarge)),
        "{changes:?}"
    );
    assert_eq!(process.picture().unwrap().pixels[..4], [0, 0, 255, 255]);
}

#[test]
fn borders_that_countless_cells_share_stay_within_the_memory_limit() {
    // Hundreds of tables whose rows and columns have other borders than those beside
    // them, and as much text as fits besides.
    let table = format!(
        "<table>{}{}</table>",
        "<col>".repeat(250),
        "<tr><td>".to_owned() + &"<td>".repeat(249) + &"<tr>".repeat(249)
    );
    let page = "<!DOCTYPE html><style>body { margin: 0 }\
        table { border-collapse: collapse } tr { border: 2px solid }\
        tr:nth-child(odd) { border-color: lime } col { border: 1px solid red }\
        col:nth-child(odd) { border: 3px solid blue }</style>"
        .to_owned()
        + &table.repeat(300)
        + &"<p>a".repeat(200_000);
    let (_launcher, process, changes) = opened(page);
    assert_eq!(process.status(), &Status::Running);
    assert!(changes.contains(&Change::Picture), "{changes:?}");
}

#[test]
fn a_picture_that_takes_too_long_is_a_hang_even_if_the_page_process_answers() {
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::NoPicture.name());
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    signal.load(&mut process, content("start"), 0.0);
    process.resize(320, 200, 1.0, 0).unwrap();
    let since = Instant::now();
    let changes = signal.until(&mut process, |p, _| p.hung());
    assert!(since.elapsed() >= HANG - Duration::from_millis(100));
    assert!(!changes.contains(&Change::Picture), "{changes:?}");

    // It goes on answering, which does not end the hang; Wait does, for a while.
    let until = Instant::now() + 3 * TICK;
    let changes = signal.until(&mut process, |_, _| Instant::now() >= until);
    assert_eq!(changes, []);
    assert!(process.hung());
    process.wait();
    assert!(!process.hung());
    signal.until(&mut process, |p, _| p.hung());
    assert_eq!(process.status(), &Status::Running);
    process.close_hung();
    assert_eq!(process.status(), &Status::Stopped(Stop::Hung));
}

/// The registry key that holds the person's containers, under
/// `HKEY_CURRENT_USER`.
const CONTAINERS: &str =
    "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppContainer";

#[test]
fn every_page_process_gets_a_new_container_that_is_gone_before_it_runs() {
    // Several browsers at once, each starting one page process after another.
    let browsers: Vec<_> = (0..6)
        .map(|_| {
            std::thread::spawn(|| {
                let launcher = launcher();
                let fonts = shared_fonts();
                let mut containers = Vec::new();
                for _ in 0..5 {
                    let signal = Arc::new(Signal::default());
                    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
                    let container = process.container_for_tests().clone();
                    assert!(!container.folder.exists(), "{container:?}");
                    signal.until(&mut process, |p, _| p.status() == &Status::Running);
                    assert!(!container.folder.exists(), "{container:?}");
                    containers.push(container);
                }
                containers
            })
        })
        .collect();
    let containers: Vec<_> = browsers
        .into_iter()
        .flat_map(|browser| browser.join().unwrap())
        .collect();
    assert_eq!(containers.len(), 30);
    for (i, one) in containers.iter().enumerate() {
        assert!(one.name.starts_with("RustBrowser.Page."), "{one:?}");
        for other in &containers[..i] {
            assert_ne!(one.name, other.name);
            assert_ne!(one.sid, other.sid);
            assert_ne!(one.folder, other.folder);
        }
    }
}

/// A page process that attacks what it is told to, once it shows a page.
fn attacker(launcher: &Launcher, fonts: &SharedFonts) -> (PageProcess, Arc<Signal>) {
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(launcher, fonts, signal.wake()).unwrap();
    signal.load(&mut process, content("start"), 0.0);
    process.resize(320, 200, 1.0, 0).unwrap();
    signal.until(&mut process, |p, _| picture_of(p, (320, 200)));
    (process, signal)
}

/// Lets the page process try `order` and gives the Windows error, or 0 if it
/// worked.
fn try_to((process, signal): &mut (PageProcess, Arc<Signal>), order: &str) -> u32 {
    process.text(order.into());
    let answer = |change: &Change| match change {
        Change::Title(title) => title.strip_prefix(order)?.strip_prefix(": ")?.parse().ok(),
        _ => None,
    };
    let changes = signal.until(process, |_, changes| {
        changes.iter().any(|c| answer(c).is_some())
    });
    changes.iter().find_map(answer).unwrap()
}

/// A page process of its own for each, as Windows' library for networks may end one that
/// it does not start in.
#[test]
fn a_page_process_has_no_network_no_windows_and_no_child_processes() {
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Attack.name());
    let fonts = shared_fonts();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let system = std::env::var("SystemRoot").unwrap();
    for order in [
        format!("connect {}", listener.local_addr().unwrap()),
        "window x".to_owned(),
        format!("start {system}\\System32\\where.exe"),
    ] {
        assert_eq!(attack::attack(&order), Some(0), "{order}: nobody could");
        if order.starts_with("connect") {
            listener.accept().unwrap();
            listener.set_nonblocking(true).unwrap();
        }
        let (mut process, signal) = attacker(&launcher, &fonts);
        process.text(order.clone());
        let begins = format!("{order}: ");
        let error = |change: &Change| match change {
            Change::Title(title) => title.strip_prefix(&begins).map(str::to_owned),
            Change::Stopped(stop) => Some(format!("{stop:?}")),
            _ => None,
        };
        let changes = signal.until(&mut process, |_, changes| {
            changes.iter().any(|change| error(change).is_some())
        });
        let error = changes.iter().find_map(error).unwrap();
        println!("{order}: {error}");
        assert_ne!(error, "0", "{order}");
    }
    assert!(listener.accept().is_err(), "somebody connected");
}

/// A page that could read all of its process's memory must not learn who the person is.
#[test]
fn a_page_process_does_not_know_the_name_of_the_persons_account() {
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Attack.name());
    let fonts = shared_fonts();
    let mut attacker = attacker(&launcher, &fonts);
    // Without the drive, which Windows writes in several ways. This program stands for the
    // browser, whose own path can name the person too.
    let backwards = |path: &str| path[2..].chars().rev().collect::<String>();
    let browser = std::env::current_exe().unwrap();
    let person = std::env::var("USERPROFILE").unwrap();
    for path in [&person, browser.to_str().unwrap()] {
        let found = try_to(&mut attacker, &format!("holds {}", backwards(path)));
        assert_eq!(found, ERROR_NOT_FOUND, "its memory holds {path}");
    }
    // That look does find what is there.
    let system = std::env::var("SystemRoot").unwrap();
    let order = format!("holds {}", backwards(&system));
    assert_eq!(try_to(&mut attacker, &order), 0);
    // CI machines start pages in an ordinary AppContainer, to which Windows tells the name.
    let ways = attack::ACCOUNT
        .iter()
        .filter(|_| lockdown() == Lockdown::Lpac);
    for way in ways {
        let order = format!("account {way}");
        assert_eq!(attack::attack(&order), Some(0), "{order}: nobody could");
        let error = try_to(&mut attacker, &order);
        println!("{order}: {error}");
        assert_ne!(error, 0, "{order}");
    }
}

#[test]
fn a_page_process_makes_no_code_and_loads_no_library_that_others_could_write() {
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Attack.name());
    let mut page = attacker(&launcher, &shared_fonts());
    let libraries = attack::Libraries::new().unwrap();
    let low = format!("library {}", libraries.low().display());
    for order in ["code x", &low] {
        assert_eq!(attack::attack(order), Some(0), "{order}: nobody could");
    }
    // Windows' code for just this.
    assert_eq!(try_to(&mut page, "code x"), 1655);
    // The same library loads where only its owner can write it.
    let ordinary = format!("library {}", libraries.ordinary().display());
    assert_eq!(try_to(&mut page, &ordinary), 0);
    assert_eq!(try_to(&mut page, &low), 5);
}

/// Each attack is also tried by this process, which is not locked down, to
/// show that it would work.
#[test]
fn a_page_process_reaches_no_other_and_writes_nowhere() {
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Attack.name());
    let fonts = shared_fonts();
    let mut one = attacker(&launcher, &fonts);
    let mut other = attacker(&launcher, &fonts);
    let free = |order: &str| attack::attack(order).unwrap();
    /// Access denied, or nothing there: no such file, no such folder.
    const REFUSED: [u32; 3] = [5, 2, 3];
    let mut worked = Vec::new();
    let mut refused = |who: &mut (PageProcess, Arc<Signal>), order: String| {
        let error = try_to(who, &order);
        println!("{order}: {error}");
        if !REFUSED.contains(&error) {
            worked.push(format!("{order}: {error}"));
        }
    };

    for (how, _) in attack::OPEN {
        let order = format!("{how} {}", other.0.id_for_tests());
        assert_eq!(free(&order), 0, "{order}");
        refused(&mut one, order);
        refused(&mut one, format!("{how} {}", std::process::id()));
    }

    let name = format!("rust-browser-test-{}", std::process::id());
    assert_eq!(try_to(&mut other, &format!("make Local\\{name}")), 0);
    assert_eq!(try_to(&mut other, &format!("find Local\\{name}")), 0);
    let whole = format!(
        "find AppContainerNamedObjects\\{}\\{name}",
        other.0.container_for_tests().sid
    );
    assert_eq!(free(&whole), 0, "{whole}");
    refused(&mut one, format!("find Local\\{name}"));
    refused(&mut one, whole);

    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    let low = local.with_file_name("LocalLow");
    let program = launcher.staged_program(Program::Page);
    let beside = program.parent().unwrap();
    for folder in [&std::env::temp_dir(), &low, &local.join("Packages"), beside] {
        let file = folder.join(&name);
        let order = format!("write {}", file.display());
        assert_eq!(free(&order), 0, "{order}");
        std::fs::remove_file(&file).unwrap();
        refused(&mut one, order);
        assert!(!file.exists());
    }
    let order = format!("read {}", program.display());
    assert_eq!(free(&order), 0, "{order}");
    refused(&mut one, order);
    let containers = [&one, &other].map(|(p, _)| p.container_for_tests().clone());
    for container in &containers {
        for file in ["x", "AC\\x", "AC\\Temp\\x"] {
            let file = container.folder.join(file);
            refused(&mut one, format!("write {}", file.display()));
        }
    }

    let order = format!("key Software\\{name}");
    assert_eq!(free(&order), 0, "{order}");
    attack::delete_key(&format!("Software\\{name}"));
    refused(&mut one, order);
    let order = "key Software\\Microsoft\\Windows\\CurrentVersion\\Run".to_owned();
    assert_eq!(free(&order), 0, "{order}");
    refused(&mut one, order);
    for container in &containers {
        for key in [
            format!("Mappings\\{}", container.sid),
            format!("Storage\\{}", container.name),
            format!("Storage\\{}\\x", container.name),
        ] {
            refused(&mut one, format!("key {CONTAINERS}\\{key}"));
        }
        assert!(!container.folder.exists());
    }

    assert!(worked.is_empty(), "not refused: {worked:#?}");
    assert_eq!(one.0.status(), &Status::Running);
    assert_eq!(other.0.status(), &Status::Running);
}

const MIB: u64 = 1 << 20;

/// Whole MiB between what the page process uses and `limit`.
fn room(process: &PageProcess, limit: u64) -> u64 {
    (limit - process.memory_for_tests().unwrap()) / MIB
}

#[test]
fn just_below_the_limit_a_page_process_stays_and_just_above_it_is_ended() {
    let _turn = much_memory();
    let fonts = shared_fonts();
    // The limit as it is, and one the job does not enforce as well.
    for limit in [Program::Page.memory_limit(), 256 * MIB] {
        let mut launcher = launcher();
        launcher.misbehave(Misbehaviour::Attack.name());
        launcher.check_memory_at(limit);
        for kind in ["own", "share"] {
            let mut page = attacker(&launcher, &fonts);
            // Enough shared memory that memory of its own can pass the limit
            // before the job refuses it.
            assert_eq!(try_to(&mut page, "share 16"), 0);
            let room = room(&page.0, limit);
            assert_eq!(try_to(&mut page, &format!("{kind} {}", room - 2)), 0);
            let until = Instant::now() + Duration::from_millis(300);
            page.1.until(&mut page.0, |_, _| Instant::now() >= until);
            assert_eq!(page.0.status(), &Status::Running, "{kind}, {limit}");
            let used = page.0.memory_for_tests().unwrap();
            assert!((limit - 4 * MIB..=limit).contains(&used), "{kind}: {used}");
            assert!(page.0.is_watched_for_tests());

            // From here on nothing asks after the page process: its owner is busy.
            page.0.text(format!("{kind} 4"));
            assert!(page.0.has_ended(WAIT), "{kind}, {limit}: it still runs");
            // A size sent to it now fails, which must not pass for a crash.
            page.0.resize(300, 100, 1.0, 0).unwrap();
            let changes = page.0.pump();
            let stops = |change: &&Change| matches!(change, Change::Stopped(_));
            assert_eq!(
                changes.iter().filter(stops).collect::<Vec<_>>(),
                [&Change::Stopped(Stop::OverMemory)],
                "{kind}, {limit}"
            );
        }
    }
}

#[test]
fn a_page_process_that_goes_on_when_its_job_refuses_it_memory_is_still_watched() {
    let _turn = much_memory();
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Attack.name());
    let fonts = shared_fonts();
    let mut page = attacker(&launcher, &fonts);
    // Windows' "the paging file is too small": the job's answer.
    assert_eq!(try_to(&mut page, "own 1100"), 1455);
    assert_eq!(try_to(&mut page, "own 600"), 0);
    assert_eq!(try_to(&mut page, "own 600"), 1455);
    assert_eq!(page.0.status(), &Status::Running);
    page.0.text("share 600".into());
    assert!(page.0.has_ended(WAIT));
    let changes = page.0.pump();
    assert_eq!(changes.last(), Some(&Change::Stopped(Stop::OverMemory)));
}

#[test]
fn a_page_process_closed_or_crashed_while_it_is_checked_harms_no_other() {
    let _turn = much_memory();
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Attack.name());
    let fonts = shared_fonts();
    let mut other = attacker(&launcher, &fonts);
    for round in 0..12 {
        let (mut process, _signal) = attacker(&launcher, &fonts);
        assert!(process.is_watched_for_tests());
        // Over the limit, and gone for another reason about when that is seen.
        process.text("share 1100".into());
        std::thread::sleep(Duration::from_millis(round));
        if round % 2 == 0 {
            process.close();
            assert_eq!(process.pump(), [Change::Stopped(Stop::Closed)]);
        } else {
            process.kill_for_tests();
        }
        assert!(process.has_ended(WAIT));
        // The check lets go of it, and so of its handles.
        let deadline = Instant::now() + WAIT;
        while process.is_watched_for_tests() {
            assert!(Instant::now() < deadline, "still watched");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(try_to(&mut other, "own 1"), 0);
    assert_eq!(other.0.status(), &Status::Running);
}

#[test]
fn when_memory_runs_low_the_biggest_hidden_page_process_goes_first_and_the_shown_one_last() {
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Attack.name());
    let fonts = shared_fonts();
    // Own and shared MiB. Only the sum counts: of the hidden ones, `most_own` uses
    // the most of its own and `most_shared` the most shared memory, `big` in all.
    let sizes = [(40, 60), (30, 40), (45, 5), (5, 55)];
    let [shown, big, most_own, most_shared] = sizes.map(|(own, shared)| {
        let mut page = attacker(&launcher, &fonts);
        assert_eq!(try_to(&mut page, &format!("own {own}")), 0);
        assert_eq!(try_to(&mut page, &format!("share {shared}")), 0);
        page.0
    });
    shown.set_shown(true);
    big.set_shown(true);
    big.set_shown(false);

    // Still low each time: the others follow, each once the one before had time
    // to help. Again nothing pumps them while they are ended.
    let mut left = vec![big, most_shared, most_own, shown];
    let since = Instant::now();
    for ended in 0..4 {
        launcher.simulate_low_memory(1);
        let mut next = left.remove(0);
        assert!(next.has_ended(WAIT), "{ended} ended, not the next");
        assert!(left.iter().all(|page| !page.has_ended(Duration::ZERO)));
        assert!(since.elapsed() >= ended * SETTLE, "{:?}", since.elapsed());
        assert_eq!(next.pump(), [Change::Stopped(Stop::LowMemory)]);
    }
}

#[test]
fn the_memory_of_a_page_process_is_read_at_least_every_20_ms() {
    let launcher = launcher();
    let signal = Arc::new(Signal::default());
    let _page = PageProcess::start(&launcher, &shared_fonts(), signal.wake()).unwrap();
    // A busy computer may hold the check up for a while, but not every time.
    let rate = || {
        let (before, since) = (launcher.memory_check_cost().rounds, Instant::now());
        std::thread::sleep(Duration::from_millis(500));
        let rounds = launcher.memory_check_cost().rounds - before;
        rounds as f64 / since.elapsed().as_secs_f64()
    };
    let mut rates = Vec::new();
    while !rates.last().is_some_and(|rate| *rate >= 50.0) {
        assert!(rates.len() < 40, "checks a second: {rates:.0?}");
        rates.push(rate());
    }
}

#[test]
fn without_a_reading_of_shared_memory_the_check_says_so_and_test_pages_still_open() {
    let launcher = launcher();
    assert_eq!(launcher.memory_reading(), Ok(()));
    launcher.simulate_older_windows();
    assert_eq!(launcher.memory_reading(), Err(MissingReading::LeftOut));
    let fonts = shared_fonts();
    let signal = Arc::new(Signal::default());
    let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
    signal.load(&mut process, content("start"), 0.0);
    process.resize(320, 200, 1.0, 0).unwrap();
    signal.loaded(&mut process, (320, 200));
    assert_eq!(process.status(), &Status::Running);
    assert_eq!(launcher.memory_reading(), Err(MissingReading::LeftOut));
}

/// Prints what the memory check costs with several page processes, and how long
/// one that takes 1.1 GiB at once goes on. Run it alone, in a release build:
/// `cargo test --release -p rust-browser-page --test page_process -- --ignored --nocapture what_the_memory_check`
#[test]
#[ignore = "a measurement, not a check"]
fn what_the_memory_check_costs_and_how_soon_it_ends_a_page_process() {
    let mut launcher = launcher();
    launcher.misbehave(Misbehaviour::Attack.name());
    let fonts = shared_fonts();
    // Cycles a second of this processor, by a thread's own count.
    let per_second = attack::cycles_a_second();
    let mut pages = Vec::new();
    for count in [0, 1, 5, 10, 20] {
        while pages.len() < count {
            pages.push(attacker(&launcher, &fonts));
        }
        std::thread::sleep(Duration::from_millis(200));
        let before = launcher.memory_check_cost();
        let since = Instant::now();
        std::thread::sleep(Duration::from_secs(5));
        let seconds = since.elapsed().as_secs_f64();
        let after = launcher.memory_check_cost();
        let used = (after.cycles - before.cycles) as f64 / per_second;
        let made = (after.rounds - before.rounds) as f64;
        println!(
            "{count} page processes: {:.1} checks a second, at most {:.1?} apart, {:.3}% of one core, {:.1} microseconds a check",
            made / seconds,
            after.longest_gap,
            used / seconds * 100.0,
            used / made.max(1.0) * 1e6,
        );
    }
    drop(pages);
    let mut times = Vec::new();
    for _ in 0..40 {
        let (mut process, _signal) = attacker(&launcher, &fonts);
        let since = Instant::now();
        process.text("share 1100".into());
        assert!(process.has_ended(WAIT));
        times.push(since.elapsed());
    }
    times.sort();
    println!(
        "ended after asked to take 1.1 GiB: median {:.1?}, longest {:.1?} of {}",
        times[times.len() / 2],
        times[times.len() - 1],
        times.len()
    );
}

/// Prints how long a page process takes to start and to show the Start page.
/// Run it alone, in a release build, to compare two versions:
/// `cargo test --release -p rust-browser-page --test page_process -- --ignored --nocapture how_long`
#[test]
#[ignore = "a measurement, not a check"]
fn how_long_a_page_process_takes_to_open_a_test_page() {
    let launcher = launcher();
    let fonts = shared_fonts();
    let page = content("start");
    let (mut starts, mut pictures) = (Vec::new(), Vec::new());
    for _ in 0..50 {
        let signal = Arc::new(Signal::default());
        let since = Instant::now();
        let mut process = PageProcess::start(&launcher, &fonts, signal.wake()).unwrap();
        starts.push(since.elapsed());
        signal.load(&mut process, page.clone(), 0.0);
        process.resize(1200, 820, 1.0, 0).unwrap();
        signal.loaded(&mut process, (1200, 820));
        pictures.push(since.elapsed());
    }
    for (what, mut times) in [("started", starts), ("first picture", pictures)] {
        times.sort();
        println!(
            "{what}: median {:.1?}, longest {:.1?} of {}",
            times[times.len() / 2],
            times[times.len() - 1],
            times.len()
        );
    }
}
