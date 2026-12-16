//! How long each shipped test page takes and how much memory it needs at most.
//!
//! The memory limit is enforced; the times are only reported, because they
//! depend on the machine. Each page is measured in a process of its own, with
//! nothing else in it. An optimised run on GitHub Actions also adds the report to the
//! job summary: `cargo test --release -p own-engine --test measure`.

use own_engine::{Drawn, Fonts, Input, Page, PageFile, Picture, Resources, Viewport};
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
};

/// How many scroll steps and how many resize steps are measured.
/// Without optimisation the times say nothing: enough to see the memory.
const STEPS: usize = if cfg!(debug_assertions) { 5 } else { 100 };

fn pages() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("pages")
}

fn names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(pages())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "html"))
        .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

fn files(extension: &str) -> Vec<PageFile> {
    std::fs::read_dir(pages())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == extension))
        .map(|path| PageFile {
            address: format!(
                "rust-browser:test/{}",
                path.file_name().unwrap().to_str().unwrap()
            ),
            bytes: std::fs::read(&path).unwrap(),
        })
        .collect()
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
/// opening it, its first picture, scrolling (two numbers), resizing (two) and
/// its memory (zero where the system does not say).
const NUMBERS: usize = 7;

/// Measures the page named by `MEASURE_PAGE`; started by the test below.
#[test]
#[ignore = "Started by every_page_stays_within_its_memory_limit"]
fn measured_page() {
    let name = std::env::var("MEASURE_PAGE").expect("started by the test below");
    let html = std::fs::read(pages().join(format!("{name}.html"))).unwrap();
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(|name| std::fs::read(fonts.join(name)).unwrap())),
        style_sheets: files("css"),
        images: files("png"),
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
            page.input(Input::Wheel { y: 100.0 });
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
    let ([half, most], [resize_half, resize_most]) = (half_and_95(scroll), half_and_95(resize));
    let memory = peak_memory().unwrap_or(0.0);
    println!("measured: {open} {first} {half} {most} {resize_half} {resize_most} {memory}");
}

/// Measures one page in a process of its own.
fn measure(name: &str) -> [f64; NUMBERS] {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["measured_page", "--exact", "--ignored", "--nocapture"])
        .env("MEASURE_PAGE", name)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{name}: {text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let line = text
        .lines()
        .find_map(|line| line.split_once("measured: "))
        .unwrap_or_else(|| panic!("{name}: {text}"))
        .1;
    let numbers: Vec<f64> = line.split(' ').map(|n| n.parse().unwrap()).collect();
    numbers.try_into().unwrap()
}

#[test]
fn every_page_stays_within_its_memory_limit() {
    let mut report = format!(
        "### Own engine test pages\n\n\
        Measured at {} x {}, {}. Memory is enforced; times are only reported.\n\n\
        | Page | Open | First picture | Scroll step, half / 95% | Resize step, half / 95% | Peak memory | Limit |\n\
        | --- | ---: | ---: | ---: | ---: | ---: | ---: |\n",
        SCREEN.width,
        SCREEN.height,
        if cfg!(debug_assertions) {
            "not optimised"
        } else {
            "optimised"
        },
    );
    let mut over = Vec::new();
    for name in names() {
        let [open, first, half, most, resize_half, resize_most, memory] = measure(&name);
        let peak = if memory > 0.0 {
            format!("{memory:.1} MiB")
        } else {
            "not known".into()
        };
        let limit = most_memory(&name);
        assert!(memory > 0.0 || cfg!(not(target_os = "linux")), "{name}");
        report += &format!(
            "| {name} | {open:.1} ms | {first:.1} ms | {half:.1} / {most:.1} ms | \
            {resize_half:.1} / {resize_most:.1} ms | {peak} | {limit} MiB |\n"
        );
        if memory > limit {
            over.push(format!("{name}: {peak}, not {limit} MiB"));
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
