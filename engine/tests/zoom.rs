//! Room for zoom: the browser will multiply the display scale by the zoom and
//! give the engine that one number. A page zoomed while it is open must look
//! exactly like the same page on a display of that scale.

mod shipped;

use own_engine::{Event, Fonts, Hit, Input, Page, Picture, Resources, Viewport};
use std::path::PathBuf;

const WIDTH: u32 = 1200;
const HEIGHT: u32 = 820;

fn engine_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load(html: &[u8]) -> Page {
    let font = |name: &str| std::fs::read(engine_dir().join("fonts").join(name)).unwrap();
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(font)),
        style_sheets: shipped::files("css"),
        images: shipped::pictures(),
    };
    Page::load(html, "rust-browser:test/x", resources)
}

/// The page in a page area of always the same screen pixels.
fn draw(page: &mut Page, display_scale: f32, zoom_percent: f32) -> Picture {
    assert!(page.set_viewport(Viewport {
        width: WIDTH,
        height: HEIGHT,
        scale: display_scale * (zoom_percent / 100.0),
        scrollbar: 0
    }));
    let mut picture = Picture::new(WIDTH, HEIGHT).unwrap();
    page.draw(&mut picture).unwrap();
    picture
}

#[test]
fn scale_1_at_zoom_200_and_scale_2_at_zoom_100_give_identical_pictures() {
    let pages = shipped::files("html");
    assert!(!pages.is_empty());
    for page in &pages {
        let (name, html) = (shipped::name(page), &page.bytes);
        // Open and scrolled at 100% before it is zoomed.
        let mut zoomed = load(html);
        let before = draw(&mut zoomed, 1.0, 100.0);
        let events = zoomed.input(Input::Wheel { x: 0.0, y: 50.0 });
        let scroll = events.iter().find_map(|event| match event {
            Event::Scrolled { y, .. } => Some(*y),
            _ => None,
        });
        while zoomed.next_event().is_some() {}
        let mut scroll = scroll.unwrap_or(0.0);
        let picture = draw(&mut zoomed, 1.0, 200.0);
        // The text at the top stays there, which can move the page.
        scroll = scrolled(&mut zoomed, scroll);

        let mut dense = load(html);
        dense.start_at(0.0, scroll);
        let dense = draw(&mut dense, 2.0, 100.0);

        assert!(
            picture.pixels() != before.pixels(),
            "{name}: zoom did nothing"
        );
        assert!(picture.pixels() == dense.pixels(), "{name}");
    }
}

/// `first`, then paragraphs, each with other words.
fn text(first: &str, paragraphs: u32) -> Vec<u8> {
    let mut html = format!("<!DOCTYPE html><style>body {{ margin: 0 }}</style>{first}");
    for paragraph in 0..paragraphs {
        html += "<p>";
        for word in 0..150 {
            html += &format!("w{} ", paragraph * 1000 + word * 7);
        }
    }
    html.into_bytes()
}

/// How far down the page is after what it last reported.
fn scrolled(page: &mut Page, before: f32) -> f32 {
    let mut y = before;
    while let Some(event) = page.next_event() {
        if let Event::Scrolled { x: 0.0, y: to, .. } = event {
            y = to;
        }
    }
    y
}

fn wheel(page: &mut Page, by: f32) -> f32 {
    match page.input(Input::Wheel { x: 0.0, y: by })[..] {
        [Event::Scrolled { y, .. }] => y,
        ref other => panic!("{other:?}"),
    }
}

/// The text at the left edge of the page, the first place from `from` down.
fn first_text(page: &mut Page, from: f32) -> (f32, Hit) {
    (0..200)
        .map(|step| from + step as f32 * 0.5)
        .find_map(|y| Some((y, page.lookup(1.0, y).filter(|hit| hit.offset.is_some())?)))
        .expect("no text at the top")
}

/// Whether the line at `y` shows the place `hit` names.
fn line_has(page: &mut Page, y: f32, hit: &Hit, width: f32) -> bool {
    let ends = [1.0, width - 1.0].map(|x| {
        // A paragraph's last line can end anywhere.
        (0..=x as u32)
            .step_by(8)
            .map(|back| page.lookup((x - back as f32).max(0.5), y))
            .find_map(|found| found.filter(|f| f.node == hit.node)?.offset)
    });
    matches!(ends, [Some(start), Some(end)] if (start..=end).contains(&hit.offset.unwrap()))
}

/// Every step of the browser's zoom, in and out again.
const STEPS: [f32; 17] = [
    25.0, 33.0, 50.0, 67.0, 75.0, 80.0, 90.0, 100.0, 110.0, 125.0, 150.0, 175.0, 200.0, 250.0,
    300.0, 400.0, 500.0,
];

#[test]
fn the_text_at_the_top_stays_there_at_every_zoom_and_comes_back_exactly() {
    let mut page = load(&text("", 120));
    draw(&mut page, 1.0, 100.0);
    let start = wheel(&mut page, 2010.0);
    // The first line that is not cut by the top edge.
    let cut = page.lookup(1.0, 0.0).filter(|hit| hit.offset.is_some());
    assert!(cut.is_some(), "scroll to where a line is cut");
    let (top, hit) = (0..100)
        .map(|y| first_text(&mut page, y as f32))
        .find(|(_, hit)| Some(hit) != cut.as_ref())
        .unwrap();
    let mut y = start;
    let there_and_back = STEPS[7..]
        .iter()
        .chain(STEPS.iter().rev())
        .chain(&STEPS[..8]);
    for &zoom in there_and_back {
        draw(&mut page, 1.0, zoom);
        y = scrolled(&mut page, y);
        let width = WIDTH as f32 / (zoom / 100.0);
        // Its line is where it was, in CSS pixels, so that what is above it stays too.
        assert!(line_has(&mut page, top + 2.0, &hit, width), "{zoom}%");
    }
    assert!((y - start).abs() < 0.1, "{start} became {y}");
}

#[test]
fn the_top_of_the_page_stays_the_top() {
    // The box is as tall as half the width, so it changes with the zoom.
    let mut page = load(&text("<div style='padding-top: 50%'></div>", 40));
    draw(&mut page, 1.0, 100.0);
    for zoom in [150.0, 50.0, 100.0] {
        draw(&mut page, 1.0, zoom);
        assert_eq!(
            page.next_event()
                .filter(|e| matches!(e, Event::Scrolled { .. })),
            None
        );
    }
}

#[test]
fn scrolling_after_a_zoom_is_what_the_next_zoom_keeps() {
    let mut page = load(&text("", 40));
    draw(&mut page, 1.0, 100.0);
    let start = wheel(&mut page, 2000.0);
    draw(&mut page, 1.0, 150.0);
    let zoomed = scrolled(&mut page, start);
    assert!(zoomed > start, "the text above wraps more often: {zoomed}");
    let further = wheel(&mut page, 1500.0);
    assert_eq!(further, zoomed + 1500.0);
    let (_, hit) = first_text(&mut page, 0.0);
    draw(&mut page, 1.0, 100.0);
    let back = scrolled(&mut page, further);
    assert!(back > start + 500.0, "{back}");
    let near = (0..80).any(|y| line_has(&mut page, y as f32 - 40.0, &hit, WIDTH as f32));
    assert!(near);
}

#[test]
fn text_that_does_not_scroll_or_is_not_shown_keeps_no_place() {
    let start_of = "<div style='position: fixed; top: 0'>Fixed</div>\
        <div style='position: absolute; top: 2100px; left: -9999px'>Skip</div>\
        <div style='position: absolute; top: 2100px; visibility: hidden'>Hidden</div>\
        <div style='position: absolute; top: 2100px; height: 0; overflow: hidden'>Cut</div>";
    let zoomed = |first: &str| {
        let mut page = load(&text(first, 40));
        draw(&mut page, 1.0, 100.0);
        let start = wheel(&mut page, 2095.0);
        draw(&mut page, 1.0, 150.0);
        scrolled(&mut page, start)
    };
    assert_eq!(zoomed(start_of), zoomed(""));
}

#[test]
fn text_beyond_a_picture_does_not_move_the_line_at_the_top() {
    // Fifty lines of 20 pixels, a picture as tall as the window is wide, which is half
    // as tall at 200%, and more lines.
    let lines = "line<br>".repeat(50);
    let html = format!(
        "<!DOCTYPE html><style>body {{ margin: 0; line-height: 20px }}</style>\
         {lines}<div style='padding-top: 100%'></div>{lines}{lines}"
    );
    // The last line is cut, or just gone.
    for at in [985.0, 1005.0] {
        let mut page = load(html.as_bytes());
        draw(&mut page, 1.0, 100.0);
        assert_eq!(wheel(&mut page, at), at);
        draw(&mut page, 1.0, 200.0);
        let y = scrolled(&mut page, at);
        assert!((y - at).abs() < 1.0, "{at} became {y}");
    }
}

#[test]
fn a_page_without_text_keeps_its_position() {
    let mut page = load(b"<!DOCTYPE html><div style='height: 9000px'></div>");
    draw(&mut page, 1.0, 100.0);
    let start = wheel(&mut page, 2000.0);
    draw(&mut page, 1.0, 150.0);
    assert_eq!(scrolled(&mut page, start), start);
}

#[test]
fn the_largest_zoom_works_on_the_densest_display() {
    let mut page = load(&text("", 40));
    // Windows scales up to 500%.
    draw(&mut page, 5.0, 500.0);
}

#[test]
fn a_page_that_fits_the_window_when_zoomed_out_comes_back_to_its_place() {
    let mut page = load(&text("", 40));
    draw(&mut page, 1.0, 100.0);
    let start = wheel(&mut page, 2000.0);
    draw(&mut page, 1.0, 25.0);
    assert_eq!(scrolled(&mut page, start), 0.0);
    draw(&mut page, 1.0, 100.0);
    assert_eq!(scrolled(&mut page, 0.0), start);
}
