//! Room for zoom: the browser will multiply the display scale by the zoom and
//! give the engine that one number. A page zoomed while it is open must look
//! exactly like the same page on a display of that scale.

use own_engine::{Event, Fonts, Input, Page, Picture, Resources, StyleSheetFile, Viewport};
use std::path::PathBuf;

const WIDTH: u32 = 1200;
const HEIGHT: u32 = 820;

fn engine_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The shipped test pages' files with this extension, as (name, bytes).
fn shipped(extension: &str) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = std::fs::read_dir(engine_dir().join("pages"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == extension))
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            (name, std::fs::read(&path).unwrap())
        })
        .collect();
    files.sort();
    files
}

fn load(html: &[u8]) -> Page {
    let font = |name: &str| std::fs::read(engine_dir().join("fonts").join(name)).unwrap();
    let resources = Resources {
        fonts: Fonts {
            serif: font("LiberationSerif-Regular.ttf"),
            sans: font("LiberationSans-Regular.ttf"),
            mono: font("LiberationMono-Regular.ttf"),
        },
        style_sheets: shipped("css")
            .into_iter()
            .map(|(name, bytes)| StyleSheetFile {
                address: format!("rust-browser:test/{name}"),
                bytes,
            })
            .collect(),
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
    let pages = shipped("html");
    assert!(!pages.is_empty());
    for (name, html) in pages {
        // Open and scrolled at 100% before it is zoomed.
        let mut zoomed = load(&html);
        let before = draw(&mut zoomed, 1.0, 100.0);
        let events = zoomed.input(Input::Wheel { y: 50.0 });
        let scroll = events.iter().find_map(|event| match event {
            Event::Scrolled { y } => Some(*y),
            _ => None,
        });
        let zoomed = draw(&mut zoomed, 1.0, 200.0);

        let mut dense = load(&html);
        dense.start_at(scroll.unwrap_or(0.0));
        let dense = draw(&mut dense, 2.0, 100.0);

        assert!(
            zoomed.pixels() != before.pixels(),
            "{name}: zoom did nothing"
        );
        assert!(zoomed.pixels() == dense.pixels(), "{name}");
    }
}
