//! Marking text through the engine's public calls: how it looks, and what happens to it
//! when the page is scrolled, resized, zoomed or still loading. Which text a click or a
//! drag marks is tested beside the code (`engine/src/selection/tests.rs`).

use own_engine::{
    Delivery, Event, Fonts, Input, Key, Modifiers, Page, Picture, Resources, Sent, Viewport,
};
use std::path::Path;
use std::time::Duration;

/// Behind marked text on white, and the same without the keyboard.
const BLUE: [u8; 3] = [180, 213, 254];
const GREY: [u8; 3] = [200, 200, 200];
const WHITE: [u8; 3] = [255; 3];

/// Letters are 6 pixels wide and lines 20 pixels high.
const LOOK: &str = "<!DOCTYPE html><style>body{margin:0;font:10px/20px monospace}\
    p{margin:0}</style>";
const SIZE: Viewport = Viewport {
    width: 300,
    height: 200,
    scale: 1.0,
    scrollbar: 0,
};

fn fonts() -> Fonts {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    Fonts::new(Fonts::NAMES.map(|name| std::fs::read(dir.join(name)).unwrap()))
}

fn load(html: &str) -> Page {
    let resources = Resources {
        fonts: fonts(),
        style_sheets: vec![],
        images: vec![],
    };
    let html = format!("{LOOK}{html}");
    let mut page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
    assert!(page.set_viewport(SIZE));
    page.input(Input::Focus(true));
    page
}

/// 100 lines, "line 0" to "line 99".
fn lines() -> String {
    (0..100).map(|n| format!("<p>line {n}</p>")).collect()
}

fn draw(page: &mut Page, size: Viewport) -> Picture {
    assert!(page.set_viewport(size));
    let mut picture = Picture::new(size.width, size.height).unwrap();
    page.draw(&mut picture).unwrap();
    picture
}

fn pixel(picture: &Picture, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * picture.width() + x) * 4) as usize;
    picture.pixels()[at..at + 3].try_into().unwrap()
}

/// The rows of the picture that are marked at `x`, as from and up to.
fn rows(picture: &Picture, x: u32, color: [u8; 3]) -> Option<(u32, u32)> {
    let mut marked = (0..picture.height()).filter(|&y| pixel(picture, x, y) == color);
    let first = marked.next()?;
    Some((first, marked.next_back().unwrap_or(first) + 1))
}

fn press(page: &mut Page, x: f32, y: f32) -> Vec<Event> {
    page.input(Input::PointerPressed {
        x,
        y,
        clicks: 1,
        shift: false,
    })
}

fn go(page: &mut Page, x: f32, y: f32) -> Vec<Event> {
    page.input(Input::PointerMoved { x, y, held: true })
}

fn drag(page: &mut Page, from: (f32, f32), to: (f32, f32)) {
    press(page, from.0, from.1);
    assert_eq!(go(page, to.0, to.1), [Event::Changed]);
    page.input(Input::PointerReleased {
        x: to.0,
        y: to.1,
        control: false,
    });
}

#[test]
fn marked_text_is_light_blue_and_grey_without_the_keyboard() {
    let mut page = load("<p>one two three</p><p>next</p>");
    let before = draw(&mut page, SIZE);
    drag(&mut page, (24.0, 5.0), (42.0, 5.0));
    let marked = draw(&mut page, SIZE);
    // From the edge of one letter to that of another, and as high as the line.
    for (x, expected) in [(23, WHITE), (24, BLUE), (41, BLUE), (42, WHITE)] {
        assert_eq!(pixel(&marked, x, 0), expected, "{x}");
        assert_eq!(pixel(&marked, x, 19), expected, "{x}");
        assert_eq!(pixel(&marked, x, 20), WHITE, "{x}");
    }
    // The letters keep their colour: black is as black as before.
    let darkest = |picture: &Picture| (24..42).map(|x| pixel(picture, x, 11)[0]).min();
    assert!(darkest(&marked).unwrap() <= darkest(&before).unwrap());

    assert_eq!(page.input(Input::Focus(false)), [Event::Changed]);
    assert_eq!(pixel(&draw(&mut page, SIZE), 24, 0), GREY);
    assert_eq!(page.input(Input::Focus(false)), []);
    assert_eq!(page.input(Input::Focus(true)), [Event::Changed]);
    assert_eq!(pixel(&draw(&mut page, SIZE), 24, 0), BLUE);

    // Nothing is left of it after a click elsewhere, and then the keyboard changes nothing.
    assert_eq!(press(&mut page, 200.0, 150.0), [Event::Changed]);
    assert!(draw(&mut page, SIZE).pixels() == before.pixels());
    assert_eq!(page.input(Input::Focus(false)), []);
}

#[test]
fn neither_the_page_nor_a_picture_changes_how_it_looks() {
    let dark = "<style>p{background:#111;color:#eee}::selection{background:red;color:red}\
        </style><p>dark text</p><img src=x width=50 height=50>";
    let mut page = load(dark);
    let before = draw(&mut page, SIZE);
    assert_eq!(page.select_all(), Some(Event::Changed));
    let marked = draw(&mut page, SIZE);
    let [r, g, b] = pixel(&marked, 0, 0);
    // Dark blue: light letters stay readable on it.
    assert!(r < g && g < b && b < 128, "{r} {g} {b}");
    for (x, y) in (0..60).flat_map(|x| (22..80).map(move |y| (x, y))) {
        assert_eq!(pixel(&marked, x, y), pixel(&before, x, y), "{x} {y}");
    }
}

#[test]
fn control_a_marks_everything_once() {
    let mut page = load("<p>one</p><p>two</p>");
    let control_a = |shift| Input::Key {
        key: Key::Character('a'),
        modifiers: Modifiers {
            control: true,
            shift,
            alt: false,
        },
    };
    assert_eq!(page.input(control_a(true)), []);
    assert_eq!(page.input(control_a(false)), [Event::Changed]);
    assert_eq!(page.input(control_a(false)), []);
    assert_eq!(page.select_all(), None);
    assert_eq!(rows(&draw(&mut page, SIZE), 0, BLUE), Some((0, 40)));
}

#[test]
fn a_selection_stays_on_its_text_when_the_page_is_scrolled_resized_or_zoomed() {
    let words = "word ".repeat(30);
    let mut page = load(&format!("<p>{words}</p><p>here</p>{}", lines()));
    // 150 letters in lines of 50: "here" is the fourth line.
    drag(&mut page, (0.0, 65.0), (24.0, 65.0));
    assert_eq!(rows(&draw(&mut page, SIZE), 0, BLUE), Some((60, 80)));
    assert_eq!(
        page.input(Input::Wheel { x: 0.0, y: 30.0 }),
        [Event::Scrolled { x: 0.0, y: 30.0 }]
    );
    assert_eq!(rows(&draw(&mut page, SIZE), 0, BLUE), Some((30, 50)));
    page.input(Input::Wheel { x: 0.0, y: -30.0 });
    // Lines of 25 letters: "here" is the seventh.
    let narrow = Viewport { width: 150, ..SIZE };
    assert_eq!(rows(&draw(&mut page, narrow), 0, BLUE), Some((120, 140)));
    let large = Viewport {
        width: 600,
        height: 400,
        scale: 2.0,
        scrollbar: 0,
    };
    let zoomed = draw(&mut page, large);
    assert_eq!(rows(&zoomed, 0, BLUE), Some((120, 160)));
    assert_eq!(pixel(&zoomed, 47, 120), BLUE);
    assert_eq!(pixel(&zoomed, 48, 120), WHITE);
}

#[test]
fn a_drag_past_the_edge_scrolls_further_the_further_it_is_and_goes_on_marking() {
    let mut page = load(&lines());
    draw(&mut page, SIZE);
    press(&mut page, 0.0, 105.0);
    let step = |page: &mut Page, y: f32| {
        let events = go(page, 100.0, y);
        events.iter().find_map(|event| match event {
            Event::Scrolled { y, .. } => Some(*y),
            _ => None,
        })
    };
    assert_eq!(step(&mut page, 190.0), None);
    let near = step(&mut page, 199.0).unwrap();
    let far = step(&mut page, 260.0).unwrap() - near;
    assert!(near > 0.0 && far > 5.0 * near, "{near} {far}");
    // The same point again goes on.
    let again = step(&mut page, 260.0).unwrap();
    assert_eq!(again, near + 2.0 * far);
    // All from the line it began in is marked, down to the bottom.
    let picture = draw(&mut page, SIZE);
    let top = (100.0 - again).max(0.0) as u32;
    let (first, last) = rows(&picture, 0, BLUE).unwrap();
    assert_eq!(first, top);
    assert!(last > 180, "{last}");

    // Up again, past the top: what is marked turns around. The pointer is right of all of
    // the first line.
    while step(&mut page, -300.0).is_some() {}
    assert_eq!(rows(&draw(&mut page, SIZE), 0, BLUE), Some((20, 100)));
    page.input(Input::PointerReleased {
        x: 0.0,
        y: -300.0,
        control: false,
    });
    assert_eq!(go(&mut page, 0.0, 300.0), []);
}

#[test]
fn a_drag_on_the_last_row_of_pixels_scrolls_at_every_scale() {
    // On a full screen the pointer comes no further. The browser divides by the scale.
    for scale in [0.25_f32, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.25, 3.0, 7.5] {
        for height in (600..1500).step_by(37).chain([700, 701, 703, 1080, 1440]) {
            let mut page = load("<div style='height:9000px'>text</div>");
            let width = 60;
            assert!(page.set_viewport(Viewport {
                width,
                height,
                scale,
                scrollbar: 0
            }));
            press(&mut page, 0.0, 5.0);
            let scrolls = |page: &mut Page, row: u32| {
                let events = go(page, 5.0, (f64::from(row) / f64::from(scale)) as f32);
                let is_scroll = |event: &Event| matches!(event, Event::Scrolled { .. });
                events.iter().any(is_scroll)
            };
            assert!(!scrolls(&mut page, height - 2), "{scale} {height}");
            assert!(scrolls(&mut page, height - 1), "{scale} {height}");
        }
    }
}

#[test]
fn styles_for_another_size_keep_what_is_marked() {
    let mut page = load(
        "<style>@media (max-width: 150px) { .wide { display: none } p { margin: 10px 0 } }</style>\
        <p class=wide>wide</p><p>first</p><p>second</p>",
    );
    let whole = |page: &mut Page, size: Viewport| {
        assert!(page.set_viewport(size));
        rows(&draw(page, size), 0, BLUE)
    };
    page.select_all();
    let wide = whole(&mut page, SIZE).unwrap();
    let narrow = Viewport { width: 140, ..SIZE };
    // Twenty pixels lower without the first of three lines.
    let small = whole(&mut page, narrow).unwrap();
    assert_eq!((wide.0, small.0), (0, 10));
    assert_eq!(whole(&mut page, SIZE), Some(wide));
}

#[test]
fn a_turn_of_the_wheel_during_a_drag_goes_on_marking() {
    let mut page = load(&lines());
    draw(&mut page, SIZE);
    press(&mut page, 0.0, 5.0);
    go(&mut page, 0.0, 45.0);
    assert_eq!(
        page.input(Input::Wheel { x: 0.0, y: 60.0 }),
        [Event::Scrolled { x: 0.0, y: 60.0 }, Event::Changed]
    );
    assert_eq!(rows(&draw(&mut page, SIZE), 0, BLUE), Some((0, 40)));
    page.input(Input::PointerReleased {
        x: 0.0,
        y: 45.0,
        control: false,
    });
    assert_eq!(
        page.input(Input::Wheel { x: 0.0, y: -60.0 }),
        [Event::Scrolled { x: 0.0, y: 0.0 }]
    );
    assert_eq!(rows(&draw(&mut page, SIZE), 0, BLUE), Some((0, 100)));
}

#[test]
fn nobody_goes_on_marking_in_a_page_that_is_not_seen() {
    let mut page = load(&lines());
    draw(&mut page, SIZE);
    press(&mut page, 0.0, 5.0);
    go(&mut page, 0.0, 45.0);
    page.set_hidden(true);
    page.set_hidden(false);
    assert_eq!(go(&mut page, 0.0, 85.0), []);
    assert_eq!(rows(&draw(&mut page, SIZE), 0, BLUE), Some((0, 40)));
}

/// Works until the page waits for something to arrive.
fn settle(page: &mut Page, events: &mut Vec<Event>) {
    loop {
        let more = page.work(Duration::from_millis(8));
        events.extend(std::iter::from_fn(|| page.next_event()));
        if !more {
            match page.resumes_in() {
                Some(wait) if wait < Duration::from_secs(1) => std::thread::sleep(wait),
                _ => return,
            }
        }
    }
}

#[test]
fn a_selection_stays_on_its_text_while_more_of_the_page_arrives() {
    let sent = Sent {
        encoding: Some("utf-8".into()),
        gzip: false,
    };
    let mut events = Vec::new();
    let mut page = Page::open("https://a.example/", sent, fonts());
    assert!(page.set_viewport(SIZE));
    // The keyboard is there before the page shows.
    page.input(Input::Focus(true));
    let start = format!(
        "{LOOK}<p>first</p><p class=late>gone</p><p>sec</p>\
        <link rel=stylesheet href=late.css><p>third</p>"
    );
    page.add(start.as_bytes());
    page.add(&[b' '; 64]);
    std::thread::sleep(Duration::from_millis(100));
    settle(&mut page, &mut events);
    if !events.contains(&Event::Ready) {
        // It waits a while for the style sheet before it shows without it.
        std::thread::sleep(page.resumes_in().unwrap());
        settle(&mut page, &mut events);
    }
    assert!(events.contains(&Event::Ready));
    assert_eq!(page.select_all(), Some(Event::Changed));
    assert!(rows(&draw(&mut page, SIZE), 0, BLUE).is_some_and(|rows| rows.0 == 0));

    page.add(b"<p>more</p>");
    page.add(&[b' '; 64]);
    page.end();
    let wanted = events.iter().find_map(|event| match event {
        Event::Wanted(wanted) => Some(wanted.file),
        _ => None,
    });
    let late = Delivery::StyleSheet {
        address: "https://a.example/late.css".into(),
        sent: Sent::default(),
        bytes: b".late{visibility:hidden}p{padding-top:10px}".to_vec(),
    };
    assert!(page.deliver(wanted.unwrap(), late));
    settle(&mut page, &mut events);
    assert!(events.contains(&Event::Complete));
    // What was marked is, in its new place and without what is hidden now; what came
    // later is not.
    let picture = draw(&mut page, SIZE);
    let marked: Vec<bool> = (0..5)
        .map(|n| pixel(&picture, 0, 30 * n + 11) == BLUE)
        .collect();
    assert_eq!(marked, [true, false, true, true, false]);
}

#[test]
fn a_mark_goes_on_after_the_place_where_a_long_word_is_broken() {
    let word = "<p style='width: 60px; overflow-wrap: anywhere'>abcdefghijklmnopqrst";
    let mut page = load(word);
    // From the middle of the first line to the middle of the second.
    press(&mut page, 30.0, 10.0);
    go(&mut page, 30.0, 30.0);
    let picture = draw(&mut page, SIZE);
    // Before, after and past the end of the line.
    assert_eq!(rows(&picture, 20, BLUE), Some((20, 40)));
    assert_eq!(rows(&picture, 55, BLUE), Some((0, 20)));
    assert_eq!(rows(&picture, 80, BLUE), None);
}

#[test]
fn a_mark_is_cut_to_round_corners_like_its_text() {
    let mut page = load(
        "<div style='width: 60px; height: 20px; border-radius: 10px; overflow: hidden'>abcdefghij",
    );
    page.input(Input::Key {
        key: Key::Character('a'),
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
    });
    let picture = draw(&mut page, SIZE);
    assert_eq!(rows(&picture, 30, BLUE), Some((0, 20)));
    assert_eq!(pixel(&picture, 0, 0), WHITE);
    assert_eq!(pixel(&picture, 59, 19), WHITE);
}
