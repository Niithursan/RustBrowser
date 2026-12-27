//! The system engine on pages of our own: what is saved, what is recorded, and that two
//! recordings agree. One test, because a process can have only one window with it.
#![cfg(all(windows, feature = "system-engine"))]

use own_engine_saved_pages::answers::{Answers, Landing, Word};
use own_engine_saved_pages::client::{Client, Network};
use own_engine_saved_pages::compare::compare;
use own_engine_saved_pages::folder::{Folder, Wanted};
use own_engine_saved_pages::own;
use own_engine_saved_pages::recording::{PictureKind, Recording, Shown, Text, View, differences};
use own_engine_saved_pages::windows::{Browser, Use, answer_in, record_in, save_in};
use request_rules::{Answer, Request};
use std::time::Duration;

const PAGE: &str = "<!doctype html><title>Ours</title><link rel=stylesheet href=/a.css>
<body><script>document.title = 'Scripts ran'</script><noscript><p>No scripts</p></noscript>
<p id=first>Some <a href=/next#part>linked words</a> here</p>
<p class=faint>Faint</p><p class=under>Under</p><div class=lid></div>
<p class=cut>Cut</p><p class=beside>Beside</p><p style='visibility: hidden'>Hidden</p>
<details><summary>More</summary>Closed<p class=code>Code</p></details>
<img src=/dot.gif width=40 height=30 alt=Dot><img src=/gone.png alt=Gone>
<p class=edge>Edge</p><p class=icon>Icon</p><p class=lies><span>Contents</span></p>
<svg width=9 height=9></svg><img src=/plain.gif width=8 height=8
srcset='/sharp.gif 2x, /sharp.gif 3x, /between.gif 3.45x, /sharp.gif 4x'>
<div class=wide-only>Only wide</div><p class=low>Low</p>";
const SHEET: &str = "body { margin: 0; font: 16px/20px sans-serif } p { margin: 0 }
.faint { color: #ccc } .under { height: 20px } .lid { height: 20px; margin-top: -20px;
background: #fff; position: relative } .cut { height: 0; overflow: hidden }
/* Its middle is in the last half pixel of the window. */
.edge { position: absolute; top: 1070.2px } .lies span { display: contents }
/* Asked for only once its part is opened. */
.code { background: url(/code.gif) }
.icon { background: url(/dot.gif) no-repeat right }
.beside { position: absolute; left: -999px } .low { margin-top: 3000px }
@media (max-width: 1000px) { .wide-only { display: none } #first { background: url(/narrow.gif) } }";
const DOT: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

/// Without a doctype, as Hacker News is.
const OLD: &str =
    "<title>Old</title><body bgcolor=white><p>High</p><p style='margin-top: 3000px'>Low</p>";

/// For the reading tasks. The texts are numbered from 0, that in the closed part included.
const TASKS: &str =
    "<!doctype html><title>Tasks</title><style>body { margin: 0; font: 16px/20px sans-serif }
p { margin: 0 } .high { height: 3000px } .not { user-select: none }</style>
<p><a href=#part>To the part</a></p><p><a href=#in>To the closed</a></p><p><a href=#top>Up</a></p>
<p><a href=#none>To nothing</a></p><p class=not>Word unmarked</p>
<p>Word one two three four five&nbsp;six se&shy;ven eight</p><div class=high></div><p id=part>Part here</p>
<details><summary>Word one two three four five six seven eight</summary><p>Inside</p>
<p id=in>Word closed</p></details><div class=high></div><p>Word end</p>";

/// A site of our own, which nobody else can reach.
struct Site;

impl Network for Site {
    fn fetch(&mut self, request: &Request) -> Result<(Answer, Vec<u8>), String> {
        assert_eq!(request.host, "ours.example");
        let (status, kind, contents) = match request.target.as_str() {
            "/" => (200, "text/html; charset=utf-8", PAGE.as_bytes()),
            "/broken" => (200, "text/html", &b"<img src=/fails.gif>"[..]),
            "/fails.gif" => return Err("no answer".to_owned()),
            "/tasks" => (200, "text/html", TASKS.as_bytes()),
            "/old" => (200, "text/html", OLD.as_bytes()),
            "/a.css" => (200, "text/css", SHEET.as_bytes()),
            "/dot.gif" | "/narrow.gif" | "/plain.gif" | "/sharp.gif" | "/between.gif" => {
                (200, "image/gif", DOT)
            }
            _ => (404, "text/plain", &b""[..]),
        };
        let headers = vec![("content-type".to_owned(), kind.as_bytes().to_vec())];
        Ok((Answer { status, headers }, contents.to_vec()))
    }

    fn pause(&mut self, _: Duration) {}
}

fn text<'a>(recording: &'a Recording, word: &str) -> &'a Text {
    let has = |text: &&Text| text.words.iter().any(|(other, _)| other == word);
    let found = recording.layout.texts.iter().find(has);
    found.unwrap_or_else(|| panic!("{word} is not in {recording:#?}"))
}

fn shown(recording: &Recording, word: &str) -> Option<Shown> {
    let words = &text(recording, word).words;
    let (_, place) = words.iter().find(|(other, _)| other == word).unwrap();
    place.map(|place| place.shown)
}

fn check_answers(answers: &Answers) {
    let to = |text, below| Landing::Word {
        at: Word { text, word: 0 },
        below,
        at_end: false,
    };
    let sections: Vec<_> = answers.sections.iter().collect();
    let part = |landing: &Landing| match *landing {
        // Where in its line a word is goes by the fonts of the computer.
        Landing::Word { at, below, at_end } => {
            assert!((-2.0..4.0).contains(&below), "{below}");
            Landing::Word {
                at,
                below: 0.0,
                at_end,
            }
        }
        other => other,
    };
    let landings: Vec<_> = sections
        .iter()
        .map(|s| (part(&s.to), s.in_closed))
        .collect();
    // The part in the closed `<details>` was opened to look, and only for that.
    let expected = [
        (to(6, 0.0), false),
        (to(9, 0.0), true),
        (Landing::Top, false),
        (Landing::Nowhere, false),
    ];
    assert_eq!(landings, expected);
    assert_eq!(answers.closed_details, 1);

    let line = "Word one two three four five six se\u{ad}ven eight\n\n";
    let copied: Vec<_> = answers
        .paragraphs
        .iter()
        .map(|p| p.text.as_deref())
        .collect();
    assert_eq!(
        copied,
        [Some(line), None],
        "a click on a summary would open it"
    );
    // The paragraph that cannot be marked leaves its line break.
    let links = "To the part\n\nTo the closed\n\nUp\n\nTo nothing\n\n\n";
    let summary = "Word one two three four five six seven eight";
    let start = format!("{links}{line}Part here\n\n{summary}\n");
    assert_eq!(answers.whole.text, format!("{start}Word end"));
    let opened = format!("{start}Inside\n\nWord closed\n\nWord end");
    assert_eq!(answers.whole.opened.as_deref(), Some(opened.as_str()));

    // Also in the closed part, and in what cannot be marked.
    let word = answers
        .found
        .iter()
        .find(|found| found.words == "word")
        .unwrap();
    assert_eq!((word.count, word.of_all), (5, 5));
}

#[test]
fn a_page_is_saved_and_recorded_the_same_twice() {
    let pages = std::env::temp_dir().join(format!("rb-system-engine-{}", std::process::id()));
    let folder = Folder::new(&pages, "ours");
    let views = [View::WIDE, View::NARROW, View::ZOOMED];
    let mut browser = Browser::open(Use::Program).unwrap();
    // Whatever views are recorded, the page is saved for all that is measured too.
    let wanted = |name: &str, path: &str| Wanted {
        folder: Folder::new(&pages, name),
        address: format!("https://ours.example/{path}"),
        views: vec![View::WIDE],
    };
    save_in(
        &mut browser,
        Client::new(Site),
        &[wanted("ours", "")],
        "2026-12-26",
    )
    .unwrap();

    let page = folder.page().unwrap();
    let mut saved: Vec<_> = page
        .files
        .iter()
        .map(|f| (f.address.as_str(), f.status))
        .collect();
    saved.sort_unstable();
    let at = "https://ours.example";
    let all = [
        ("/", 200),
        ("/a.css", 200),
        ("/between.gif", 200),
        ("/dot.gif", 200),
        ("/gone.png", 404),
        ("/narrow.gif", 200),
        ("/plain.gif", 200),
        ("/sharp.gif", 200),
    ];
    let all = all.map(|(path, status)| (format!("{at}{path}"), status));
    let all: Vec<_> = all
        .iter()
        .map(|(address, status)| (address.as_str(), *status))
        .collect();
    assert_eq!(saved, all, "with what only a narrow or zoomed window needs");
    assert_eq!(folder.files().unwrap()[0].bytes, PAGE.as_bytes());

    let first = record_in(&mut browser, &folder, &views).unwrap();
    let second = record_in(&mut browser, &folder, &views).unwrap();
    for (one, other) in first.iter().zip(&second) {
        assert_eq!(differences(one, other), Vec::<String>::new());
    }
    let [wide, narrow, zoomed] = &first[..] else {
        panic!()
    };
    assert_eq!(wide.layout.title, "Ours", "the page's scripts are off");
    assert_eq!(shown(wide, "scripts"), Some(Shown::Yes));
    let linked = text(wide, "linked");
    assert_eq!(
        linked.link.as_deref(),
        Some("https://ours.example/next#part")
    );
    let place = linked.words[0].1.unwrap();
    assert!(
        place.at[0] > 20.0 && (20.0..40.0).contains(&place.at[1]),
        "{place:?}"
    );
    assert_eq!(
        (text(wide, "here").contrast, text(wide, "here").size),
        (Some(21.0), Some(16.0))
    );
    assert!(text(wide, "Faint").contrast.unwrap() < 2.0);
    for (word, seen) in [
        ("Under", Some(Shown::Covered)),
        ("Cut", Some(Shown::Cut)),
        ("Beside", Some(Shown::Outside)),
        ("Hidden", Some(Shown::Invisible)),
        ("Closed", None),
        ("Code", None),
        ("Low", Some(Shown::Yes)),
        ("Edge", Some(Shown::Yes)),
        ("Contents", Some(Shown::Yes)),
    ] {
        assert_eq!(shown(wide, word), seen, "{word}");
    }
    let icon = text(wide, "Icon");
    assert_eq!((icon.contrast, icon.over_picture), (Some(21.0), true));
    assert!(!text(wide, "here").over_picture);
    let pictures = &wide.layout.pictures;
    use PictureKind::{Background, Drawing, Image};
    let kinds: Vec<_> = pictures.iter().map(|picture| picture.kind).collect();
    assert_eq!(kinds, [Image, Image, Background, Drawing, Image]);
    assert!(pictures[4].address.ends_with("/plain.gif"));
    let sharp = zoomed
        .layout
        .pictures
        .iter()
        .any(|p| p.address.ends_with("/sharp.gif"));
    assert!(sharp, "a zoomed page shows sharper pictures");
    assert_eq!(
        (pictures[0].own, &pictures[0].place.at[2..]),
        (Some([1.0, 1.0]), &[40.0, 30.0][..])
    );
    assert_eq!(pictures[1].own, None);
    assert_eq!(shown(narrow, "Only"), None);
    assert_eq!(narrow.layout.pictures[0].kind, Background);
    // A scrollbar takes its room, and at 150% the page has two thirds of the area.
    assert!(wide.layout.area[0] > 1850.0 && wide.layout.area[0] < 1920.0);
    assert!(
        (zoomed.layout.area[1] - 720.0).abs() < 1.0,
        "{:?}",
        zoomed.layout.area
    );

    // The own engine shows the same, and both sides are measured alike.
    let files = folder.files().unwrap();
    for recording in &first {
        let own = own::open(&files, recording.view, own::fonts().unwrap()).unwrap();
        for (theirs, ours) in recording.layout.texts.iter().zip(&own.layout.texts) {
            // Closed there, and always open here.
            if theirs.size.is_none() {
                continue;
            }
            let sight = |text: &Text| -> Vec<(String, Option<Shown>)> {
                let words = text.words.iter().cloned();
                words
                    .map(|(word, at)| (word, at.map(|at| at.shown)))
                    .collect()
            };
            assert_eq!(sight(theirs), sight(ours));
            assert_eq!(
                (
                    &theirs.element,
                    &theirs.link,
                    theirs.size,
                    theirs.over_picture
                ),
                (&ours.element, &ours.link, ours.size, ours.over_picture)
            );
            let contrasts = [theirs.contrast, ours.contrast].map(Option::unwrap_or_default);
            assert!((contrasts[0] - contrasts[1]).abs() < 0.02, "{contrasts:?}");
        }
        let address = "https://ours.example/";
        let numbers = compare(address, &recording.layout, &own, &mut |line| {
            println!("{line}");
        });
        assert!(numbers.passes() && own.is_whole, "{numbers:?}");
        assert_eq!((numbers.out_of_place, numbers.excepted.details), (0, 2));
        // Zoomed, WebView2 takes the sharper picture of a single pixel, which at that
        // sharpness is less than a pixel wide and so has no size of its own.
        let pictures = if recording.view == View::ZOOMED { 1 } else { 2 };
        assert_eq!(numbers.pictures, pictures, "{:?}", recording.view);
    }

    let old = Folder::new(&pages, "old");
    let few = ["gone", "broken", "old"].map(|name| wanted(name, name));
    let saved = save_in(&mut browser, Client::new(Site), &few, "2026-12-26").unwrap();
    assert_eq!(saved, [2], "a page that is not there holds up no other");
    let recorded = &record_in(&mut browser, &old, &[View::WIDE]).unwrap()[0];
    assert!(recorded.layout.quirks);
    assert_eq!(
        (recorded.layout.area[1], shown(recorded, "Low")),
        (1080.0, Some(Shown::Yes))
    );

    // Saved with nothing left out, so asking about it needs no network either.
    save_in(
        &mut browser,
        Client::new(Site),
        &[wanted("tasks", "tasks")],
        "2026-12-26",
    )
    .unwrap();
    let tasks = Folder::new(&pages, "tasks");
    let recorded = record_in(&mut browser, &tasks, &[View::WIDE]).unwrap();
    tasks.write(&View::WIDE.file(), &recorded[0]).unwrap();
    check_answers(&answer_in(&mut browser, &tasks).unwrap());

    // Nothing is fetched for a recording: what is not in the folder is an error.
    let mut without = folder.page().unwrap();
    without
        .files
        .retain(|file| !file.address.ends_with("dot.gif"));
    folder.write("page.json", &without).unwrap();
    let error = record_in(&mut browser, &folder, &views[..1]).unwrap_err();
    assert!(error.contains("dot.gif"), "{error}");
    drop(browser);
    let _ = std::fs::remove_dir_all(&pages);
}
