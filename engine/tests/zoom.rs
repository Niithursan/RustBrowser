//! Room for zoom: the browser will multiply the display scale by the zoom and
//! give the engine that one number. A page zoomed while it is open must look
//! exactly like the same page on a display of that scale.

mod shipped;

use own_engine::{Event, Fonts, Input, Page, Picture, Resources, Viewport};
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
        images: shipped::files("png"),
    };
    Page::load(html, "rust-browser:test/x", resources)
}

/// The page in a page area of always the same screen pixels.
fn draw(page: &mut Page, display_scale: f32, zoom_percent: f32) -> Picture {
    assert!(page.set_viewport(Viewport {
        width: WIDTH,
        height: HEIGHT,
        scale: display_scale * (zoom_percent / 100.0),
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
        let events = zoomed.input(Input::Wheel { y: 50.0 });
        let scroll = events.iter().find_map(|event| match event {
            Event::Scrolled { y } => Some(*y),
            _ => None,
        });
        let zoomed = draw(&mut zoomed, 1.0, 200.0);

        let mut dense = load(html);
        dense.start_at(scroll.unwrap_or(0.0));
        let dense = draw(&mut dense, 2.0, 100.0);

        assert!(
            zoomed.pixels() != before.pixels(),
            "{name}: zoom did nothing"
        );
        assert!(zoomed.pixels() == dense.pixels(), "{name}");
    }
}
