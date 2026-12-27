//! The `speed` command as CI runs it, on pages of our own in real page processes. Goals
//! are far away here or out of reach, so that no test goes by how fast this computer is.
//!
//! It starts the page program that lies beside it: `cargo build -p rust-browser-page` first,
//! if only this package is tested.
#![cfg(windows)]

mod place;

use own_engine_saved_pages::recording::{MEASURES, Measures, Steps, Times};
use own_engine_saved_pages::speed::IS_OPTIMISED;
use place::{ADDRESS, Place, SECRET, got};
use std::fs;

const SMALL: &str = "<!DOCTYPE html><title>Zebrafish</title><p>Zebrafish";
/// The page fits into its window, but what is in it does not.
const BOX: &str = "<!DOCTYPE html><style>body { margin: 0 } div { height: 900px; overflow: auto }\
                   p { height: 9000px }</style><div><p>Zebrafish</div>";
/// So long that every page is faster, on any computer.
const FOR_EVER: f64 = 60_000.0;

/// Saves a page for which the system engine took this long for everything.
fn save(place: &Place, name: &str, html: &str, took: f64) -> String {
    let steps = Steps::of(vec![took]);
    let measures = Measures {
        engine: SECRET.into(),
        measured: SECRET.into(),
        memory: Vec::new(),
        times: Times {
            first_show: took,
            complete: took,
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

fn speed(place: &Place, arguments: &[&str]) -> (bool, String) {
    let (is_content, said) = place.run("speed", arguments, &[("CI", "true")]);
    assert!(!said.contains(SECRET), "{said}");
    (is_content, said)
}

/// The cells of this page's line in the report: first show, complete, scroll, resize and
/// zoom steps, the longest wait, and the result.
fn cells(said: &str, page: &str) -> Vec<String> {
    let start = format!("| {page} | ");
    let line = said.lines().find_map(|line| line.strip_prefix(&start));
    let line = line.unwrap_or_else(|| panic!("{page} is not in {said}"));
    let cells = line.trim_end_matches(" |").split(" | ");
    cells.map(str::to_owned).collect()
}

/// The time in a cell, without its goal.
fn time(cell: &str) -> f64 {
    let number = cell.trim_start_matches('*');
    let end = number.find(|c: char| c != '.' && !c.is_ascii_digit());
    number[..end.unwrap_or(number.len())].parse().unwrap()
}

#[test]
fn every_moment_of_a_page_is_timed_and_has_its_goal() {
    let place = Place::new("speed");
    let long = format!("{SMALL}<img src={SECRET}.png><div style='height: 9000px'></div>End");
    let pages = save(&place, "short", SMALL, 1.0) + &save(&place, "long", &long, FOR_EVER);
    place.lists(&pages, "");
    let (_, said) = speed(&place, &["--report-only"]);

    // The fixed goals hold where the system engine was faster, and never for a scroll step
    // or a wait, which it has no part in.
    let goals = |page| {
        let cells = cells(&said, page);
        let goal = |cell: &String| cell.split_once(" / ").unwrap().1.to_owned();
        cells[..6].iter().map(goal).collect::<Vec<_>>()
    };
    assert_eq!(goals("short"), ["100", "100", "7", "16.7", "16.7", "100"]);
    let own = "60000";
    assert_eq!(goals("long"), [own, own, "7", own, own, "100"]);

    let long = cells(&said, "long");
    for cell in &long[..5] {
        assert!(time(cell) > 0.0, "{said}");
    }
    assert!(time(&long[0]) <= time(&long[1]), "{said}");
    // A page that fits into its window has no scroll step.
    assert!(cells(&said, "short")[2].starts_with("none / "), "{said}");
}

#[test]
fn a_missed_goal_fails_unless_goals_are_only_reported() {
    let place = Place::new("missed");
    // The fixed goals hold however fast the system engine was, so the page has to be one that
    // no computer lays out and draws within 16.7 ms at each new zoom.
    let paragraphs = if IS_OPTIMISED { 50_000 } else { 1_000 };
    let slow = format!(
        "{SMALL}{}",
        "<p>Some words <b>to</b> read".repeat(paragraphs)
    );
    place.lists(&save(&place, "slow", &slow, 1.0), "");
    let (is_content, said) = speed(&place, &[]);
    assert!(!is_content, "{said}");
    assert!(said.contains("0 of 1 meet every goal"), "{said}");
    assert!(said.contains("a page misses a goal"), "{said}");
    assert!(speed(&place, &["--report-only"]).0);
}

#[test]
fn the_times_are_kept_and_shown_beside_the_next() {
    let place = Place::new("before");
    place.lists(&save(&place, "page", SMALL, FOR_EVER), "");
    let kept = place.path().join("kept.json");
    let [save, before] = ["save", "before"].map(|option| format!("--{option}={}", kept.display()));
    // As with a program from before that knows no such command.
    let (is_content, said) = speed(&place, &["--report-only", &before, &save]);
    assert!(is_content, "{said}");
    assert!(said.contains("no figures from before the change"), "{said}");
    let first = time(&cells(&said, "page")[0]);
    assert!(!fs::read_to_string(&kept).unwrap().contains(SECRET));

    let (is_content, said) = speed(&place, &["--report-only", &before]);
    assert!(is_content, "{said}");
    let was = format!("(was {first:.1})");
    assert!(cells(&said, "page")[0].contains(&was), "{said}");
}

#[test]
fn a_page_that_cannot_be_timed_fails_even_when_goals_are_only_reported() {
    let place = Place::new("untimed");
    let pages = save(&place, "lacks", "<p>Zebrafish<img src=other.png>", 1.0)
        + &save(&place, "boxed", BOX, 1.0)
        + &save(&place, "other", SMALL, 1.0)
        + &save(&place, "unmeasured", SMALL, 1.0)
        + &save(&place, "good", SMALL, 1.0);
    fs::remove_file(place.folder("unmeasured").path().join(MEASURES)).unwrap();
    let pages = pages.replace(&place_line(&pages, "unmeasured"), &place.line("unmeasured"));
    place.lists(&pages, "");
    fs::write(place.folder("other").path().join("files/000.html"), "x").unwrap();
    let (is_content, said) = speed(&place, &["--report-only"]);
    assert!(!is_content, "{said}");
    for why in [
        "lacks asks for a file that was not saved",
        "boxed has a box under the pointer that scrolls",
        "other is not the page in the list",
        "unmeasured was not measured in the system engine",
    ] {
        assert!(said.contains(why), "{said}");
    }
    // The others are timed all the same.
    cells(&said, "good");
}

fn place_line(pages: &str, name: &str) -> String {
    let start = format!("{name} ");
    let line = pages.lines().find(|line| line.starts_with(&start));
    line.unwrap().to_owned() + "\n"
}
