//! How long each shipped test page takes and how much memory it needs at most, and in an
//! optimised build the same for a book with many large pictures.
//!
//! The memory limit is enforced; the times are only reported, because they
//! depend on the machine. Each page is measured in a process of its own, with
//! nothing else in it. An optimised run on GitHub Actions also adds the report to the
//! job summary: `cargo test --release -p own-engine --test measure`.

mod book;
mod shipped;

use own_engine::{
    Delivery, Drawn, Event, FileKind, Fonts, Input, Page, Picture, Resources, Sent, Viewport,
};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

/// The most memory a process that shows one shipped page may ever have used, in
/// MiB, two pictures of the screen below included. Far under the page process's
/// own limit of 1 GiB, so that a page that suddenly needs much more is noticed.
fn most_memory(name: &str) -> f64 {
    if name == "long" { 96.0 } else { 48.0 }
}

/// One full screen.
const SCREEN: Viewport = Viewport {
    width: 1920,
    height: 1080,
    scale: 1.0,
    scrollbar: 15,
};

/// How many scroll, resize, zoom and marking steps are measured.
/// Without optimisation the times say nothing: enough to see the memory.
const STEPS: usize = if cfg!(debug_assertions) { 5 } else { 100 };

fn pages() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("pages")
}

fn fonts() -> Fonts {
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    Fonts::new(Fonts::NAMES.map(|name| std::fs::read(fonts.join(name)).unwrap()))
}

/// The most memory this process ever had in use, in MiB, where the system says.
fn peak_memory() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
    let kib: f64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kib / 1024.0)
}

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

/// The time that half and that 95 of 100 steps stayed within.
fn half_and_95(mut steps: Vec<f64>) -> [f64; 2] {
    steps.sort_by(f64::total_cmp);
    [steps[steps.len() / 2], steps[steps.len() * 95 / 100 - 1]]
}

/// What is measured of one page, in the order the child process writes it:
/// opening it, its first picture, scrolling (two numbers), resizing (two), zooming (two),
/// marking text (two) and its memory (zero where the system does not say).
const NUMBERS: usize = 11;

/// Measures the page named by `MEASURE_PAGE`; started by the test below.
#[test]
#[ignore = "Started by every_page_stays_within_its_memory_limit"]
fn measured_page() {
    let name = std::env::var("MEASURE_PAGE").expect("started by the test below");
    let html = std::fs::read(pages().join(format!("{name}.html"))).unwrap();
    let resources = Resources {
        fonts: fonts(),
        style_sheets: shipped::files("css"),
        images: shipped::pictures(),
    };
    let start = Instant::now();
    let mut page = Page::load(&html, &format!("rust-browser:test/{name}"), resources);
    let open = milliseconds(start.elapsed());
    let draw = |page: &mut Page, size: Viewport| {
        let mut picture = Picture::new(size.width, size.height).unwrap();
        let start = Instant::now();
        assert!(page.set_viewport(size));
        assert_eq!(page.draw(&mut picture), Some(Drawn::Complete), "{name}");
        milliseconds(start.elapsed())
    };
    let first = draw(&mut page, SCREEN);
    let mut picture = Picture::new(SCREEN.width, SCREEN.height).unwrap();
    let scroll = (0..STEPS)
        .map(|_| {
            let start = Instant::now();
            page.input(Input::Wheel { x: 0.0, y: 100.0 });
            page.draw(&mut picture).unwrap();
            milliseconds(start.elapsed())
        })
        .collect();
    let resize = (0..STEPS)
        .map(|step| {
            let width = SCREEN.width - 8 * (step as u32 + 1);
            draw(&mut page, Viewport { width, ..SCREEN })
        })
        .collect();
    // In and out between 100% and 500%, from where a person has read some of the page.
    let zooms = [
        1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0, 4.0, 3.0, 2.5, 2.0, 1.75, 1.5, 1.25,
        1.1,
    ];
    draw(&mut page, SCREEN);
    let zoom = (0..STEPS)
        .map(|step| {
            let scale = zooms[(step + 1) % zooms.len()];
            draw(&mut page, Viewport { scale, ..SCREEN })
        })
        .collect();
    // Dragging over the text by words, down the screen and then past its edge, which
    // scrolls the page as well.
    draw(&mut page, SCREEN);
    for clicks in [1, 2] {
        page.input(Input::PointerPressed {
            x: 300.0,
            y: 40.0,
            clicks,
            shift: false,
        });
    }
    let mark = (0..STEPS)
        .map(|step| {
            let start = Instant::now();
            page.input(Input::PointerMoved {
                x: 300.0 + (step * 37 % 900) as f32,
                y: 40.0 + (step * 20) as f32,
                held: true,
            });
            page.draw(&mut picture).unwrap();
            milliseconds(start.elapsed())
        })
        .collect();
    let [mark_half, mark_most] = half_and_95(mark);
    let ([half, most], [resize_half, resize_most]) = (half_and_95(scroll), half_and_95(resize));
    let [zoom_half, zoom_most] = half_and_95(zoom);
    let memory = peak_memory().unwrap_or(0.0);
    println!(
        "measured: {open} {first} {half} {most} {resize_half} {resize_most} {zoom_half} {zoom_most} {mark_half} {mark_most} {memory}"
    );
}

/// What a person who scrolls while a large page loads waits for.
struct Loading {
    /// The size of the page.
    bytes: usize,
    /// From the answer to the first picture and to the last.
    first: f64,
    whole: f64,
    /// The longest time from a turn of the wheel, whenever it comes, to its picture, and
    /// the longest of that before the turn is even looked at.
    longest: f64,
    unseen: f64,
}

/// Loads a page of about the size of the largest on the reading list, as the page process
/// does: input is looked at between two pieces of work, and what changed is drawn at once.
/// Its pictures come when all else is there.
fn load_while_scrolling() -> Loading {
    let one = std::fs::read(pages().join("long.html")).unwrap();
    let mut html = Vec::new();
    // Unoptimised this only has to work.
    let bytes = if cfg!(debug_assertions) {
        200_000
    } else {
        2_000_000
    };
    for number in 0.. {
        if html.len() >= bytes {
            break;
        }
        html.extend_from_slice(&one);
        let picture = format!("<img src=pictures-house.png?{number}><p>{number}");
        html.extend_from_slice(picture.as_bytes());
    }
    let sent = Sent {
        encoding: Some("utf-8".into()),
        gzip: false,
    };
    let mut pictures = shipped::pictures().into_iter();
    let house = pictures.find(|file| file.address.ends_with("pictures-house.png"));
    let house = house.unwrap().bytes;
    let sheets = shipped::files("css");
    let mut page = Page::open("rust-browser:test/large", sent, fonts());
    assert!(page.set_viewport(SCREEN));
    let mut picture = Picture::new(SCREEN.width, SCREEN.height).unwrap();
    let start = Instant::now();
    let mut contents = html.chunks(64 * 1024);
    let (mut waiting, mut done) = (Vec::new(), false);
    let mut seen = Loading {
        bytes: html.len(),
        first: 0.0,
        whole: 0.0,
        longest: 0.0,
        unseen: 0.0,
    };
    while !done {
        let piece = Instant::now();
        let more = page.work(Duration::from_millis(8));
        let mut changed = false;
        while let Some(event) = page.next_event() {
            match event {
                Event::Ready | Event::Changed => changed = true,
                Event::Complete => done = true,
                Event::Wanted(wanted) if wanted.kind == FileKind::Picture => {
                    waiting.push(wanted.file);
                }
                Event::Wanted(wanted) => {
                    let sheet = sheets.iter().find(|file| file.address == wanted.address);
                    let delivery = sheet.map_or(Delivery::Missing, |file| Delivery::StyleSheet {
                        address: file.address.clone(),
                        sent: Sent::default(),
                        bytes: file.bytes.clone(),
                    });
                    assert!(page.deliver(wanted.file, delivery));
                }
                _ => {}
            }
        }
        if changed && page.draw(&mut picture).is_some() && seen.first == 0.0 {
            seen.first = milliseconds(start.elapsed());
        }
        let unseen = milliseconds(piece.elapsed());
        if seen.first > 0.0 {
            // A turn of the wheel that came just when that piece began.
            page.input(Input::Wheel { x: 0.0, y: 100.0 });
            page.draw(&mut picture);
            seen.unseen = seen.unseen.max(unseen);
            seen.longest = seen.longest.max(milliseconds(piece.elapsed()));
        }
        if !more {
            if let Some(piece) = contents.next() {
                page.add(piece);
                if contents.len() == 0 {
                    page.end();
                }
            } else if let Some(file) = waiting.pop() {
                assert!(page.deliver(file, Delivery::Picture(house.clone())));
            } else {
                assert!(done, "the page waits for nothing");
            }
        }
    }
    seen.whole = milliseconds(start.elapsed());
    seen
}

/// Started by the test below, so that nothing else runs beside it.
#[test]
#[ignore = "Started by every_page_stays_within_its_memory_limit"]
fn measured_loading() {
    let Loading {
        bytes,
        first,
        whole,
        longest,
        unseen,
    } = load_while_scrolling();
    let size = bytes as f64 / 1e6;
    println!(
        "measured: A page of {size:.1} MB, scrolled all the time while it loads: first picture \
        after {first:.0} ms, whole after {whole:.0} ms. The longest wait from a turn of the wheel \
        to its picture was {longest:.0} ms ({unseen:.0} ms before it was looked at); it should \
        be at most 100 ms."
    );
}

/// The most memory a process that shows the illustrated book may ever have used, in MiB,
/// with its 25 MB of files and one picture of the screen.
const MOST_FOR_BOOK: f64 = 160.0;

/// Reads the illustrated book from its start to its end, as the page process shows it: it
/// decodes the next plates between two turns of the wheel.
#[test]
#[ignore = "Started by every_page_stays_within_its_memory_limit"]
fn measured_book() {
    let scale = std::env::var("MEASURE_PAGE").unwrap().parse().unwrap();
    let size = Viewport { scale, ..SCREEN };
    let mut plates = book::plates();
    let mut page = Page::open(book::ADDRESS, Sent::default(), fonts());
    assert!(page.set_viewport(size));
    let mut picture = Picture::new(size.width, size.height).unwrap();
    let start = Instant::now();
    page.add(book::page().as_bytes());
    page.end();
    let mut done = false;
    while !done {
        page.work(Duration::from_millis(8));
        while let Some(event) = page.next_event() {
            match event {
                Event::Complete => done = true,
                Event::Wanted(wanted) => {
                    // Handed over, as the memory that is measured is this whole process's.
                    let at = plates
                        .iter()
                        .position(|file| file.address == wanted.address);
                    let plate = plates.swap_remove(at.unwrap()).bytes;
                    assert!(page.deliver(wanted.file, Delivery::Picture(plate)));
                }
                Event::Ready | Event::Changed => {
                    page.draw(&mut picture).unwrap();
                }
                _ => {}
            }
        }
    }
    page.draw(&mut picture).unwrap();
    let open = milliseconds(start.elapsed());
    let (mut steps, mut longest, mut most, mut y) = (Vec::new(), 0.0_f64, 0, -1.0);
    loop {
        let start = Instant::now();
        while page.resumes_in().is_some() {
            page.work(Duration::ZERO);
        }
        assert_eq!(page.next_event(), None, "a plate came after it was seen");
        longest = longest.max(milliseconds(start.elapsed()));
        let start = Instant::now();
        let events = page.input(Input::Wheel { x: 0.0, y: 100.0 });
        page.draw(&mut picture).unwrap();
        let Some(Event::Scrolled { y: now, .. }) = events.first() else {
            break;
        };
        steps.push(milliseconds(start.elapsed()));
        most = most.max(page.picture_memory());
        y = *now;
    }
    assert!(y > 100_000.0, "it is as long as the book: {y}");
    let turns = steps.len();
    let [half, within] = half_and_95(steps);
    let most = most as f64 / f64::from(1 << 20);
    let memory = peak_memory().unwrap_or(0.0);
    println!("measured: {memory} {open} {turns} {half} {within} {longest} {most}");
}

/// Has a process of its own measure something, and gives what it says of it.
fn measured(test: &str, name: &str) -> String {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--ignored", "--nocapture"])
        .env("MEASURE_PAGE", name)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{test} {name}: {text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut lines = text.lines();
    let line = lines.find_map(|line| line.split_once("measured: "));
    line.unwrap_or_else(|| panic!("{name}: {text}")).1.into()
}

/// Measures one page.
fn measure(name: &str) -> [f64; NUMBERS] {
    let line = measured("measured_page", name);
    let numbers: Vec<f64> = line.split(' ').map(|n| n.parse().unwrap()).collect();
    numbers.try_into().unwrap()
}

#[test]
fn every_page_stays_within_its_memory_limit() {
    let mut report = format!(
        "### Own engine test pages\n\n\
        Measured at {} x {}, {}. Memory is enforced; times are only reported.\n\n\
        | Page | Open | First picture | Scroll step, half / 95% | Resize step, half / 95% | Zoom step, half / 95% | Marking step, half / 95% | Peak memory | Limit |\n\
        | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n",
        SCREEN.width,
        SCREEN.height,
        if cfg!(debug_assertions) {
            "not optimised"
        } else {
            "optimised"
        },
    );
    let mut over = Vec::new();
    for page in shipped::files("html") {
        let name = shipped::name(&page);
        let [
            open,
            first,
            half,
            most,
            resize_half,
            resize_most,
            zoom_half,
            zoom_most,
            mark_half,
            mark_most,
            memory,
        ] = measure(name);
        let peak = if memory > 0.0 {
            format!("{memory:.1} MiB")
        } else {
            "not known".into()
        };
        let limit = most_memory(name);
        assert!(memory > 0.0 || cfg!(not(target_os = "linux")), "{name}");
        report += &format!(
            "| {name} | {open:.1} ms | {first:.1} ms | {half:.1} / {most:.1} ms | \
            {resize_half:.1} / {resize_most:.1} ms | {zoom_half:.1} / {zoom_most:.1} ms | \
            {mark_half:.1} / {mark_most:.1} ms | {peak} | {limit} MiB |\n"
        );
        if memory > limit {
            over.push(format!("{name}: {peak}, not {limit} MiB"));
        }
    }
    report += &format!("\n{}\n", measured("measured_loading", ""));
    // Without optimisation that takes minutes and says nothing about the times.
    let scales: &[&str] = if cfg!(debug_assertions) {
        &[]
    } else {
        &["1", "1.5"]
    };
    for scale in scales {
        let line = measured("measured_book", scale);
        let numbers: Vec<f64> = line.split(' ').map(|n| n.parse().unwrap()).collect();
        let [memory, open, turns, half, most, longest, pictures] = numbers[..] else {
            panic!("{line}");
        };
        report += &format!(
            "\nThe illustrated book ({} pictures of 439 MiB decoded) at scale {scale}: whole \
            after {open:.0} ms, read to its end in {turns} turns of the wheel of {half:.1} ms \
            (half) and {most:.1} ms (95%; at most 7 ms), with at most {longest:.0} ms of \
            decoding between two. Peak memory {memory:.1} MiB (limit {MOST_FOR_BOOK}), decoded \
            pictures at most {pictures:.1} MiB.\n",
            book::PLATES,
        );
        if memory > MOST_FOR_BOOK {
            over.push(format!(
                "book at {scale}: {memory:.1}, not {MOST_FOR_BOOK} MiB"
            ));
        }
    }
    println!("{report}");
    // Times of a build that is not optimised would only mislead there.
    let summary = std::env::var_os("GITHUB_STEP_SUMMARY").filter(|_| !cfg!(debug_assertions));
    if let Some(summary) = summary {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(summary)
            .unwrap();
        writeln!(file, "{report}").unwrap();
    }
    assert!(over.is_empty(), "over the memory limit: {over:?}");
}
