//! What counts as a changed layout when a live page is compared with its saved copy, and
//! what as new contents only, with small pages of our own. And that only a person visits.

use own_engine_saved_pages::folder::Got;
use own_engine_saved_pages::live::{Drift, Found, NotCompared, Report, Row, Verdict};
use own_engine_saved_pages::own;
use own_engine_saved_pages::recording::{Layout, Recording, View};

const ADDRESS: &str = "https://ours.example/news";

fn layout(html: &str) -> Layout {
    let html = format!(
        "<!DOCTYPE html><meta charset=utf-8><style>body {{ margin: 0; font: 16px/24px monospace }}
         .side {{ float: left; width: 300px }} .main {{ margin-left: 400px; width: 800px }}
         h2 {{ font-size: 24px }}</style>{html}"
    );
    let file = Got {
        address: ADDRESS.into(),
        moved_to: None,
        status: 200,
        headers: vec![("content-type".into(), "text/html".into())],
        bytes: html.into_bytes(),
    };
    let opened = own::open(&[file], View::WIDE, own::fonts().unwrap()).unwrap();
    assert!(opened.is_whole);
    opened.layout
}

fn drift(saved: &str, live: &str) -> Drift {
    let drift = Drift::between(&layout(saved), &layout(live));
    println!("{drift:?}");
    drift
}

fn verdict(saved: &str, live: &str) -> Verdict {
    drift(saved, live).verdict()
}

const SIDE: &str = "<div class=side><p>Archive of all years</p><p>Write to the editors</p></div>";

/// A page of news: what every day has, and stories that only this day has.
fn news(day: &str) -> String {
    stories(day, 9)
}

fn stories(day: &str, count: usize) -> String {
    let story = |number: usize| {
        format!(
            "<h2><a href=/{day}/{number}>{day} headline {number}</a></h2>
             <p>What happened on {day}, told in story {number} with <a href=/{day}>a link</a>.</p>"
        )
    };
    let stories: String = (1..=count).map(story).collect();
    format!("{SIDE}<div class=main>{stories}</div>")
}

#[test]
fn a_page_that_is_as_it_was_is_the_same() {
    assert_eq!(verdict(&news("monday"), &news("monday")), Verdict::Same);
}

#[test]
fn new_stories_are_new_contents_only() {
    let (monday, friday) = (news("monday"), news("friday"));
    assert_eq!(verdict(&monday, &friday), Verdict::NewContents);
    // Also if there are fewer, or one more thing beside them.
    let few = stories("friday", 6).replace("class=main>", "class=main><ul><li>A list</ul>");
    assert_eq!(verdict(&monday, &few), Verdict::NewContents);
}

#[test]
fn a_link_or_a_picture_that_is_another_is_new_contents() {
    let old = "<p>Read <a href=/one>more</a></p><img src=/a.png alt=A width=90 height=60>";
    for (from, to) in [("/one", "/two"), ("/a.png", "/b.png")] {
        assert_eq!(verdict(old, &old.replace(from, to)), Verdict::NewContents);
    }
}

#[test]
fn text_that_moved_sideways_or_has_another_size_is_a_changed_layout() {
    let old = news("monday");
    for (what, new) in [
        (
            "the column stands elsewhere",
            ".main { margin-left: 480px }",
        ),
        ("the column is narrower", ".main { width: 300px }"),
        ("larger letters", "body { font-size: 18px }"),
        (
            "the sides are changed",
            ".side { float: right } .main { margin-left: 0 }",
        ),
    ] {
        let new = format!("{old}<style>{new}</style>");
        assert_eq!(verdict(&old, &new), Verdict::ChangedLayout, "{what}");
    }
}

#[test]
fn a_column_that_moved_is_a_changed_layout_with_new_stories_too() {
    let friday = news("friday") + "<style>.main { margin-left: 480px }</style>";
    assert_eq!(verdict(&news("monday"), &friday), Verdict::ChangedLayout);
}

/// With new contents above it everything moves down, which says nothing. Without any, only a
/// style can have done it.
#[test]
fn text_that_moved_down_counts_only_if_the_contents_are_the_same() {
    let old = news("monday");
    let lower = format!("{old}<style>body {{ margin-top: 60px }}</style>");
    assert_eq!(verdict(&old, &lower), Verdict::ChangedLayout);
    let below_a_notice = format!("<p>A notice<br>of today</p>{old}");
    assert_eq!(verdict(&old, &below_a_notice), Verdict::NewContents);
}

/// A text or two that moved is no redesign: more than a tenth has to.
#[test]
fn a_small_text_that_moved_is_no_changed_layout() {
    let old = format!("{}<p>End</p>", news("monday"));
    let new = old.replace("<p>End", "<p style='margin-left: 90px'>End");
    let drift = drift(&old, &new);
    assert!(drift.moved > 0);
    assert_eq!(drift.verdict(), Verdict::Same);
}

#[test]
fn a_page_without_any_text_left_is_a_changed_layout() {
    assert_eq!(verdict(&news("monday"), "<br>"), Verdict::ChangedLayout);
}

fn recording(view: View, html: &str) -> Recording {
    Recording {
        engine: "1".into(),
        view,
        layout: layout(html),
    }
}

#[test]
fn the_view_that_changed_most_decides_for_a_page() {
    let old = news("monday");
    let narrow = format!("{old}<style>.main {{ margin-left: 0 }}</style>");
    let views = [View::WIDE, View::NARROW];
    let saved = views.map(|view| recording(view, &old));
    let live = [
        recording(View::WIDE, &old),
        recording(View::NARROW, &narrow),
    ];
    let Found::Drifted(view, drift) = Found::between(&saved, &live) else {
        panic!()
    };
    assert_eq!(
        (view, drift.verdict()),
        (View::NARROW, Verdict::ChangedLayout)
    );
    // A view that was not opened on the live site is not passed over.
    let found = Found::between(&saved, &live[..1]);
    assert_eq!(found, Found::NotCompared(NotCompared::NotRecorded));
}

#[test]
fn the_report_has_names_numbers_and_addresses_and_no_text_of_a_page() {
    let row = |name: &str, found| Row {
        name: name.into(),
        address: format!("https://{name}.example/"),
        found,
    };
    let old = news("monday");
    let pair = |new: &str| {
        Found::between(
            &[recording(View::WIDE, &old)],
            &[recording(View::WIDE, new)],
        )
    };
    let mut report = Report(vec![
        row("same", pair(&old)),
        row("news", pair(&news("friday"))),
        row(
            "moved",
            pair(&format!("{old}<style>.main {{ margin-left: 0 }}</style>")),
        ),
        row("lost", Found::Gone(404)),
        row("away", Found::MovedTo("https://new.example/".into())),
        row("books", Found::ByHand),
    ]);
    let text = report.text();
    println!("{text}");
    for (name, said) in [
        ("same", "the same"),
        ("news", "new contents only"),
        ("moved", "CHANGED LAYOUT"),
        ("lost", "GONE: its server answers 404"),
        ("away", "GONE: it has moved to https://new.example/"),
        ("books", "open it by hand: https://books.example/"),
    ] {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("| {name} ")));
        assert!(
            line.is_some_and(|line| line.contains(said)),
            "{name}: {said}"
        );
    }
    assert!(!text.contains("headline") && !text.contains("Archive"));
    assert!(report.is_whole());
    report
        .0
        .push(row("busy", Found::NotCompared(NotCompared::Status(503))));
    assert!(
        report
            .text()
            .contains("not compared: its server answers 503")
    );
    assert!(!report.is_whole(), "nobody knows how that page is");
}

/// Nothing scheduled visits the sites (issue #190).
#[test]
fn ci_refuses_to_visit_and_no_workflow_asks_it_to() {
    let folder = std::env::temp_dir().join(format!("rb-live-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let tried = std::process::Command::new(env!("CARGO_BIN_EXE_saved-pages"))
        .arg("live")
        .env("CI", "true")
        .env("SAVED_PAGES", &folder)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(!tried.status.success());
    let said = String::from_utf8_lossy(&tried.stderr);
    assert!(said.contains("only a person visits the sites"), "{said}");

    let github = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github");
    let mut folders = vec![github];
    let mut looked_at = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|ending| ending == "yml") {
                let text = std::fs::read_to_string(&path).unwrap();
                let mut lines = text.lines();
                let asks = |line: &str| {
                    let runs = line.contains("saved-pages");
                    runs && line.split_whitespace().any(|word| word == "live")
                };
                assert!(!lines.any(asks), "{}", path.display());
                looked_at += 1;
            }
        }
    }
    assert!(looked_at > 3);
}
