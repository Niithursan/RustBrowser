//! `saved-pages tasks` as CI runs it, on a page of our own. Each kind of task has to be able
//! to fail, and nothing from the page may be in what the program says.

mod place;

use own_engine_saved_pages::answers::{
    self, Answers, Copied, Found, Landing, Paragraph, Section, Word, paragraphs_to_copy,
    words_to_find,
};
use own_engine_saved_pages::own;
use own_engine_saved_pages::recording::{Layout, Recording, View};
use place::{ADDRESS, Place, SECRET, got};
use std::fs;

/// Has a way to the page `rust-blog-post` (`tasks::WAYS`).
const NAME: &str = "rust-blog-front";
const KINDS: [&str; 7] = [
    "links",
    "sections",
    "back",
    "find",
    "copy-paragraphs",
    "copy-page",
    "zoom",
];

/// With a soft hyphen and a non-breaking space, the two agreed differences.
fn html() -> String {
    let s = SECRET;
    format!(
        "<!DOCTYPE html><title>{s}</title><style>
body {{ margin: 0; font: 16px/20px sans-serif }} p, h2 {{ margin: 0; font-size: 16px }}
.high {{ height: 3000px }}</style>
<p><a href=/next>{s} next</a></p><p><a href=#{s}>{s} below</a></p>
<p>{s} one two three four five&nbsp;six se&shy;ven eight</p><p>Second {s}</p>
<div class=high></div><h2 id={s}>Section {s}</h2><p><a href=/{s}>{s} other</a></p>
<p class=line>Line</p><p>After</p><div class=high></div><p>{s} end</p>"
    )
}

fn layout(html: &str) -> Layout {
    let files = [got(ADDRESS, "text/html; charset=utf-8", html.as_bytes())];
    let opened = own::open(&files, View::WIDE, own::fonts().unwrap());
    opened.unwrap().layout
}

/// What the system engine would answer for [`html`].
fn answers(layout: &Layout) -> Answers {
    let s = SECRET;
    let paragraph = format!("{s} one two three four five\u{a0}six se\u{ad}ven eight\n\n");
    let whole = format!(
        "{s} next\n\n{s} below\n\n{paragraph}Second {s}\n\nSection {s}\n{s} other\n\n\
         Line\n\nAfter\n\n{s} end"
    );
    let count = |words: &String| whole.to_lowercase().matches(&words.to_lowercase()).count();
    let found = words_to_find(layout).into_iter().map(|words| Found {
        count: count(&words),
        words,
    });
    let paragraphs = paragraphs_to_copy(layout).into_iter().map(|at| Paragraph {
        at,
        text: Some(paragraph.clone()),
    });
    Answers {
        engine: "1".into(),
        page: String::new(),
        sections: vec![Section {
            address: format!("{ADDRESS}#{s}"),
            to: Landing::Word {
                at: Word { text: 4, word: 0 },
                below: 1.0,
                at_end: false,
            },
            in_closed: false,
        }],
        found: found.collect(),
        paragraphs: paragraphs.collect(),
        whole: Copied {
            text: whole,
            opened: None,
        },
    }
}

/// Saves a page that is `own` for the own engine and was [`html`] for the system engine,
/// with its answers changed like this.
fn save(place: &Place, own: &str, change: impl Fn(&mut Answers)) {
    let recording = Recording {
        engine: "1".into(),
        view: View::WIDE,
        layout: layout(&html()),
    };
    let files = [got(ADDRESS, "text/html; charset=utf-8", own.as_bytes())];
    let line = place.save(NAME, &files, &View::WIDE.file(), &recording);
    let next = format!(
        "rust-blog-post wide 2026-12-26 {} {ADDRESS}next\n",
        "0".repeat(64)
    );
    place.lists(&(line + &next), "");
    let mut answers = answers(&recording.layout);
    answers.page = place.folder(NAME).checksum().unwrap();
    change(&mut answers);
    let sum = answers.write(&answers::path(place.path(), NAME)).unwrap();
    list_answers(place, &sum);
}

fn list_answers(place: &Place, sum: &str) {
    fs::write(place.path().join("answers.txt"), format!("{NAME} {sum}\n")).unwrap();
}

fn list(place: &Place, standing: &str) {
    let lines = KINDS.map(|kind| format!("{NAME}/{kind} {standing}\n"));
    fs::write(place.path().join("tasks.txt"), lines.concat()).unwrap();
}

fn run(place: &Place, more: &[&str], ci: &str) -> (bool, String) {
    place.run("tasks", &[more, &[NAME]].concat(), &[("CI", ci)])
}

/// The tasks that went well before and no longer do.
fn worse(said: &str) -> Vec<&str> {
    let is_worse = |kind: &&str| said.contains(&format!("{NAME}/{kind} passed before"));
    KINDS.into_iter().filter(is_worse).collect()
}

#[test]
fn every_task_goes_well_as_the_system_engine_answers() {
    let place = Place::new("tasks-good");
    save(&place, &html(), |_| {});
    list(&place, "counts");
    let (_, details) = run(&place, &["--details"], "");
    let (is_content, said) = run(&place, &[], "true");
    assert!(is_content, "{details}");
    assert!(said.contains("7 of 7 tasks pass, 7 count"), "{said}");
    assert!(!said.contains(SECRET), "{said}");
}

/// One fault after the other, each of which only its own check may see. A link to a part
/// that is not there leads nowhere, so there is no way back from it either.
#[test]
fn each_kind_of_task_can_fail_and_says_nothing_of_the_page() {
    let place = Place::new("tasks-bad");
    let s = SECRET;
    type Change = fn(&mut Answers);
    let same: Change = |_| {};
    let other = |from: &str, to: &str| {
        let changed = html().replace(from, to);
        assert_ne!(changed, html(), "{from}");
        changed
    };
    let covered = format!("<a href=/{s}wrong style='position: absolute; inset: 0'></a></p>");
    let cases: Vec<(&str, String, Change)> = vec![
        // The wrong address, at once and because another link lies over it.
        ("links", other("href=/next", "href=/wrong"), same),
        (
            "links",
            other(
                &format!("<p><a href=/{s}>{s} other</a></p>"),
                &format!(
                    "<p style='position: relative'><a href=/{s}>{s} other</a>{}",
                    covered.replace("inset: 0", "top: 0; left: 0; width: 999px; height: 20px")
                ),
            ),
            same,
        ),
        // One that should be none.
        (
            "links",
            other("<p>After</p>", "<p><a href=/x>After</a></p>"),
            same,
        ),
        // The wrong place: another part, one 15 pixels off, and one that is not there.
        (
            "sections",
            other(&format!("<h2 id={s}>"), "<h2>").replace("<p>After", &format!("<p id={s}>After")),
            same,
        ),
        (
            "sections",
            other("<h2 id=", "<h2 style='scroll-margin-top: 15px' id="),
            same,
        ),
        ("sections", other(&format!("<h2 id={s}>"), "<h2>"), same),
        ("sections", html(), |a| a.sections[0].to = Landing::Top),
        ("sections", html(), |a| a.sections[0].to = Landing::Nowhere),
        // In the window, but not as far down as the page goes.
        ("sections", html(), |a| {
            let Landing::Word { at_end, .. } = &mut a.sections[0].to else {
                unreachable!()
            };
            *at_end = true;
        }),
        // The wrong count.
        ("find", html(), |a| a.found[0].count += 1),
        ("find", html(), |a| a.found[1].count -= 1),
        // The wrong text: a letter, a line break, and a space that is no agreed difference.
        ("copy-paragraphs", html(), |a| edit(a, "eight", "eighth")),
        ("copy-paragraphs", html(), |a| edit(a, "\n\n", "\n")),
        ("copy-page", html(), |a| {
            a.whole.text = a.whole.text.replace("Line", "Lime");
        }),
        ("copy-page", html(), |a| a.whole.text += "\n"),
        ("copy-page", html(), |a| {
            a.whole.text = a.whole.text.replace("four five", "four  five");
        }),
        // What was at the top is gone from 125% on.
        (
            "zoom",
            other(
                ".high {",
                "@media (max-width: 1600px) { h2 { visibility: hidden } } .high {",
            ),
            same,
        ),
    ];
    for (number, (kind, own, change)) in cases.into_iter().enumerate() {
        save(&place, &own, change);
        list(&place, "counts");
        let (is_content, said) = run(&place, &[], "true");
        assert!(!is_content, "{number}: {said}");
        let has_no_part = !own.contains(&format!("id={s}"));
        let expected = if has_no_part {
            vec![kind, "back"]
        } else {
            vec![kind]
        };
        assert_eq!(worse(&said), expected, "{number}: {said}");
        assert!(!said.contains(SECRET), "{number}: {said}");

        // One that never went well holds nothing up, and neither does one that left.
        for standing in ["waits", "left the site changed its mind"] {
            list(&place, "counts");
            let tasks = place.path().join("tasks.txt");
            let lines = fs::read_to_string(&tasks).unwrap();
            let line = |kind, standing| format!("{NAME}/{kind} {standing}\n");
            let lines = expected.iter().fold(lines, |lines, kind| {
                lines.replace(&line(kind, "counts"), &line(kind, standing))
            });
            fs::write(&tasks, lines).unwrap();
            let (is_content, said) = run(&place, &[], "true");
            assert!(is_content, "{number}: {said}");
        }
    }
}

fn edit(answers: &mut Answers, from: &str, to: &str) {
    let text = answers.paragraphs[0].text.as_mut().unwrap();
    assert!(text.contains(from));
    *text = text.replace(from, to);
}

#[test]
fn details_are_for_this_computer_only() {
    let place = Place::new("tasks-details");
    save(&place, &html(), |a| a.whole.text += SECRET);
    list(&place, "counts");
    assert!(run(&place, &["--details"], "").1.contains(SECRET));
    let (is_content, said) = run(&place, &["--details"], "true");
    assert!(!is_content && !said.contains(SECRET), "{said}");
}

#[test]
fn answers_that_are_not_those_of_the_list_and_the_page_fail() {
    let place = Place::new("tasks-answers");
    let file = answers::path(place.path(), NAME);
    let refused = |why: &str| {
        let (is_content, said) = run(&place, &[], "true");
        assert!(!is_content && said.contains(why), "{said}");
        assert!(!said.contains(SECRET), "{said}");
    };
    save(&place, &html(), |_| {});
    list(&place, "waits");
    list_answers(&place, &"0".repeat(64));
    refused("has other answers than the list");

    // The reader's own message would have the word it did not expect.
    let text = fs::read_to_string(&file).unwrap();
    let odd = text.replacen("\"at_end\": false", &format!("\"at_end\": \"{SECRET}\""), 1);
    assert_ne!(odd, text);
    fs::write(&file, odd).unwrap();
    refused("has no answers of the system engine that can be read");
    fs::remove_file(&file).unwrap();
    refused("has no answers of the system engine that can be read");

    let changes: [fn(&mut Answers); 4] = [
        |a| a.page = "0".repeat(64),
        // Fewer questions than the page gives.
        |a| a.sections.clear(),
        |a| a.found.truncate(1),
        |a| a.paragraphs.clear(),
    ];
    for change in changes {
        save(&place, &html(), change);
        refused("has answers for another copy of the page");
    }
    save(&place, &html().replace("Line", SECRET), |_| {});
    refused("has other texts in the own engine than in the recording");
}

#[test]
fn a_task_joins_when_it_goes_well() {
    let place = Place::new("tasks-joins");
    save(&place, &html(), |a| a.whole.text += "!");
    let tasks = place.path().join("tasks.txt");
    list(&place, "waits");
    let (is_content, said) = run(&place, &[], "true");
    assert!(!is_content && said.contains("have to count"), "{said}");
    // One that is not in the list is no way out.
    fs::write(&tasks, "# Remark\n").unwrap();
    assert!(!run(&place, &[], "true").0);
    let (is_content, said) = run(&place, &["--update-list"], "");
    assert!(is_content, "{said}");
    let lines = KINDS.map(|kind| {
        let standing = if kind == "copy-page" {
            "waits"
        } else {
            "counts"
        };
        format!("{NAME}/{kind} {standing}\n")
    });
    let updated = fs::read_to_string(&tasks).unwrap();
    assert!(
        updated.starts_with("# Remark\n") && updated.ends_with(&lines.concat()),
        "{updated}"
    );
    assert!(run(&place, &[], "true").0);

    fs::write(&tasks, updated + &format!("{NAME}/dance counts\n")).unwrap();
    assert!(!run(&place, &[], "true").0);
}

/// If the engine gets so much worse that there is nothing to try, that is no way out either.
#[test]
fn a_task_that_can_no_longer_be_tried_fails() {
    let place = Place::new("tasks-gone");
    // Its links are gone from below the first window.
    let own = html().replace("<a href", "<a style='position: absolute; top: 0' href");
    save(&place, &own, |_| {});
    list(&place, "counts");
    let (is_content, said) = run(&place, &[], "true");
    assert!(!is_content && worse(&said).contains(&"back"), "{said}");
}

#[test]
fn a_task_cannot_go_on_to_a_page_that_is_not_there() {
    let place = Place::new("tasks-way");
    save(&place, &html(), |_| {});
    list(&place, "counts");
    fs::write(place.path().join("pages.txt"), place.line(NAME)).unwrap();
    let (is_content, said) = run(&place, &[], "true");
    assert!(
        !is_content && said.contains("which is not in the list"),
        "{said}"
    );
}
