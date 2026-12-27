//! The `memory` command as CI runs it, on pages of our own in real page processes.
//!
//! It starts the page program that lies beside it: `cargo build -p rust-browser-page` first,
//! if only this package is tested.
#![cfg(windows)]

mod place;

use own_engine_saved_pages::page_process::PageProcesses;
use own_engine_saved_pages::recording::{
    MEASURES, Measures, Memory, MemoryRun, Steps, Times, View,
};
use place::{ADDRESS, Place, SECRET, got};
use std::fs;
use std::path::Path;

/// What no page process stays within, and what a small page always does, in MiB: its fonts
/// and three copies of a picture of the page area take over 20.
const LITTLE: f64 = 15.0;
const PLENTY: f64 = 100.0;
const SMALL: &str = "<!DOCTYPE html><title>Zebrafish</title><p>Zebrafish";

/// Saves a page with what it added in the system engine at 100% and at 150% zoom.
fn save(place: &Place, name: &str, html: &str, budgets: [f64; 2]) -> String {
    let run = MemoryRun {
        empty: 0.0,
        settled: 0.0,
        most: 0.0,
    };
    let memory = [100, 150].into_iter().zip(budgets);
    let steps = Steps::of(vec![1.0]);
    let measures = Measures {
        engine: SECRET.into(),
        measured: "2026-12-26".into(),
        memory: memory
            .map(|(zoom, added)| Memory {
                zoom,
                added,
                // The most it ever added is not the budget.
                most: 1000.0,
                runs: vec![run; 3],
            })
            .collect(),
        times: Times {
            first_show: 1.0,
            complete: 1.0,
            resize: steps,
            zoom: steps,
        },
    };
    let picture = include_bytes!("../../pages/pictures-scene.png");
    let files = [
        got(ADDRESS, "text/html; charset=utf-8", html.as_bytes()),
        got(&format!("{ADDRESS}{SECRET}.png"), "image/png", picture),
    ];
    place.save(name, &files, MEASURES, &measures)
}

fn memory(place: &Place, arguments: &[&str]) -> (bool, String) {
    let (is_content, said) = place.run("memory", arguments, &[("CI", "true")]);
    assert!(!said.contains(SECRET), "{said}");
    (is_content, said)
}

/// The most memory that the program found for this page, from its line in the report.
fn most(said: &str, page: &str) -> f64 {
    let start = format!("| {page} | ");
    let line = said.lines().find_map(|line| line.strip_prefix(&start));
    let line = line.unwrap_or_else(|| panic!("{page} is not in {said}"));
    line.split(" | ").nth(1).unwrap().parse().unwrap()
}

#[test]
fn a_page_that_met_its_budget_may_not_go_over_it_and_others_are_reported() {
    let place = Place::new("budget");
    let pages =
        save(&place, "small", SMALL, [PLENTY; 2]) + &save(&place, "large", SMALL, [LITTLE; 2]);
    place.lists(
        &pages,
        "small@100 counts\nsmall@150 waits\nlarge@100 waits\nlarge@150 waits\n",
    );
    let (is_content, said) = memory(&place, &[]);
    assert!(is_content, "{said}");
    assert!(said.contains("| small | 100% | "), "{said}");
    assert!(said.contains(" | 100.0 | within |"), "{said}");
    assert!(said.contains(" | 15.0 | over |"), "{said}");
    // Only the nightly run looks at the other zoom.
    assert!(!said.contains("150%"), "{said}");

    place.lists(
        &pages,
        "small@100 counts\nsmall@150 waits\nlarge@100 counts\nlarge@150 waits\n",
    );
    let (is_content, said) = memory(&place, &[]);
    assert!(!is_content, "{said}");
    assert!(
        said.contains("large met its budget at 100% before and no longer does"),
        "{said}"
    );
    assert!(memory(&place, &["small"]).0);
}

#[test]
fn a_page_counts_at_each_zoom_once_it_met_its_budget_there() {
    let place = Place::new("zooms");
    let pages = save(&place, "page", SMALL, [PLENTY, LITTLE]);
    place.lists(&pages, "# Remark\npage@100 waits\npage@150 waits\n");
    let (is_content, said) = memory(&place, &["--both-zooms"]);
    assert!(!is_content && said.contains("have to count"), "{said}");
    assert!(memory(&place, &["--both-zooms", "--update-list"]).0);
    let list = fs::read_to_string(place.path().join("memory.txt")).unwrap();
    assert_eq!(list, "# Remark\npage@100 counts\npage@150 waits\n");

    // No pull request can have seen this one, so it holds up neither the night nor a release.
    let other = save(&place, "other", SMALL, [PLENTY; 2]);
    place.lists(&other, "other@100 counts\nother@150 waits\n");
    let (is_content, said) = memory(&place, &["--both-zooms"]);
    assert!(
        is_content && said.contains("--update-list`): other@150."),
        "{said}"
    );

    place.lists(&pages, "page@100 counts\npage@150 counts\n");
    assert!(memory(&place, &[]).0);
    let (is_content, said) = memory(&place, &["--both-zooms"]);
    assert!(!is_content, "{said}");
    assert!(
        said.contains("page met its budget at 150% before"),
        "{said}"
    );
}

/// A long page of pictures needs more than a short one, and more only once it was scrolled:
/// the pictures are far below the first screen.
#[test]
fn the_whole_page_is_opened_with_its_files_and_scrolled_to_its_end() {
    let place = Place::new("whole");
    let at_the_end = |end: &str| {
        format!("<!DOCTYPE html><style>div {{ height: 9000px }}</style><div></div>{end}")
    };
    // Each takes about 7 MiB as it is shown, and several are near the last screen.
    let pictures = [1900, 1890, 1880, 1870]
        .map(|width| format!("<img src={SECRET}.png style='width: {width}px; height: 1000px'>"))
        .concat();
    let pages = save(&place, "without", &at_the_end(""), [PLENTY; 2])
        + &save(&place, "with", &at_the_end(&pictures), [PLENTY; 2]);
    place.lists(
        &pages,
        "without@100 counts\nwithout@150 counts\nwith@100 counts\nwith@150 counts\n",
    );
    let (is_content, said) = memory(&place, &[]);
    assert!(is_content, "{said}");
    let (without, with) = (most(&said, "without"), most(&said, "with"));
    // Runs differ by about 4 MiB.
    assert!(with > without + 10.0, "{with} and {without}");
}

#[test]
fn a_larger_page_area_costs_three_pictures_of_it() {
    let program = Path::new(env!("CARGO_BIN_EXE_saved-pages"));
    let program = program.with_file_name("rust-browser-page.exe");
    let processes = PageProcesses::new(&program).unwrap();
    let files = [got(ADDRESS, "text/html", SMALL.as_bytes())];
    let place = Place::new("area");
    save(&place, "page", SMALL, [PLENTY; 2]);
    let page = place.folder("page").page().unwrap();
    let most = |height| {
        let view = View {
            height,
            ..View::WIDE
        };
        processes.most_memory(&page, &files, view).unwrap() as f64
    };
    let more = most(1080 * 5) - most(1080);
    // The page process's own, the shared one and the browser's.
    let pictures = more / f64::from(1920 * 1080 * 4 * 4);
    assert!((2.8..3.2).contains(&pictures), "{pictures}");
}

#[test]
fn a_page_that_cannot_be_measured_fails_whether_it_counts_or_not() {
    let place = Place::new("trouble");
    let pages = save(&place, "page", SMALL, [PLENTY; 2]);
    place.lists(&pages, "page@100 waits\npage@150 waits\n");
    fs::write(place.folder("page").path().join("files/000.html"), "other").unwrap();
    let (is_content, said) = memory(&place, &[]);
    assert!(!is_content, "{said}");
    assert!(said.contains("page is not the page in the list"), "{said}");

    fs::remove_file(place.folder("page").path().join(MEASURES)).unwrap();
    place.lists(&place.line("page"), "page@100 waits\npage@150 waits\n");
    let (is_content, said) = memory(&place, &[]);
    assert!(!is_content && said.contains("page has no budget"), "{said}");

    // Without its picture a page takes less, which says nothing.
    let pages = save(&place, "lacks", "<p>Zebrafish<img src=other.png>", [PLENTY; 2])
        // This one was left out on purpose.
        + &save(&place, "without", "<p>Zebrafish<img src=Zebrafish>", [PLENTY; 2]);
    place.lists(
        &pages,
        "lacks@100 waits\nlacks@150 waits\nwithout@100 counts\nwithout@150 waits\n",
    );
    let (is_content, said) = memory(&place, &[]);
    assert!(
        !is_content && said.contains("lacks asks for a file"),
        "{said}"
    );
    assert!(memory(&place, &["without"]).0);
}
