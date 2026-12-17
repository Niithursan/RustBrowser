//! A new size takes over what the last layout left unchanged. What it shows is
//! the same as what a page that was never another size shows.

use own_engine::{Event, Fonts, Hit, Input, Key, Modifiers, Page, PageFile, Picture};
use own_engine::{Resources, Viewport};
use std::path::{Path, PathBuf};

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
}

fn files(extension: &str) -> Vec<PageFile> {
    std::fs::read_dir(folder("pages"))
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

fn resources() -> Resources {
    Resources {
        fonts: Fonts::new(
            Fonts::NAMES.map(|name| std::fs::read(folder("fonts").join(name)).unwrap()),
        ),
        style_sheets: files("css"),
        images: files("png"),
    }
}

fn load(html: &[u8], resources: &Resources) -> Page {
    let mut page = Page::load(html, "rust-browser:test/x", resources.clone());
    while page.next_event().is_some() {}
    page
}

/// What a page shows at its top, one step down and at its end, where that is, and
/// what is at some points.
fn shown(page: &mut Page, size: Viewport) -> Vec<(Picture, Vec<Event>, Vec<Option<Hit>>)> {
    assert!(page.set_viewport(size));
    let key = |key| Input::Key {
        key,
        modifiers: Modifiers::default(),
    };
    let mut scrolled = [key(Key::Home), Input::Wheel { y: 333.0 }, key(Key::End)].map(|input| {
        let events = page.input(input);
        let mut picture = Picture::new(size.width, size.height).unwrap();
        page.draw(&mut picture).unwrap();
        let points = (0..12).map(|at| (at as f32 * 23.0, at as f32 * 17.0));
        let hits = points.map(|(x, y)| page.lookup(x, y)).collect();
        (picture, events, hits)
    });
    // Whether Home moved it depends on where the last size left it.
    scrolled[0].1.clear();
    while page.next_event().is_some() {}
    scrolled.into()
}

/// Sizes that come back, that differ by a pixel, in height alone and in scale
/// alone, and one whose halves are rounded.
const SIZES: [(u32, u32, f32); 12] = [
    (1200, 300, 1.0),
    (1192, 300, 1.0),
    (1191, 300, 1.0),
    (1191, 410, 1.0),
    (1191, 410, 1.25),
    (640, 300, 1.25),
    (333, 300, 1.0),
    (334, 300, 1.0),
    (90, 300, 1.0),
    (1200, 300, 2.0),
    (1200, 300, 1.0),
    (1213, 300, 1.0),
];

fn resized_is_fresh(name: &str, html: &[u8], resources: &Resources) {
    let mut page = load(html, resources);
    for (width, height, scale) in SIZES {
        let size = Viewport {
            width,
            height,
            scale,
        };
        let resized = shown(&mut page, size);
        let fresh = shown(&mut load(html, resources), size);
        // Pictures are too long to print.
        assert!(
            resized == fresh,
            "{name} at {size:?}: {}",
            String::from_utf8_lossy(html)
        );
    }
}

#[test]
fn a_resized_test_page_is_the_same_as_a_fresh_one() {
    let resources = resources();
    for entry in std::fs::read_dir(folder("pages")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "html") {
            let name = path.file_stem().unwrap().to_str().unwrap();
            resized_is_fresh(name, &std::fs::read(&path).unwrap(), &resources);
        }
    }
}

/// Numbers that look random and are the same in every run.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn one_of<'a>(&mut self, things: &[&'a str]) -> &'a str {
        things[self.below(things.len())]
    }
}

/// What can make lines depend on the size of the page area, on what is beside
/// them and on what is in them.
const STYLES: [&str; 26] = [
    "width: 200px",
    "width: 50%",
    "width: 33.3%",
    "max-width: 300px; margin: 0 auto",
    "float: left",
    "float: right; width: 80px",
    "float: left; width: 30%",
    "clear: both",
    "display: inline-block",
    "display: inline-block; width: 40%",
    "display: inline-block; vertical-align: top",
    "display: flow-root",
    "overflow: hidden; height: 40px",
    "position: relative; top: 10%; left: 5%",
    "position: absolute; right: 5px",
    "height: 50%",
    "text-align: justify",
    "text-align: center",
    "text-indent: 10%",
    "padding: 0 3%; border: 1px dotted green",
    "border: 4px dashed red; margin: 5px",
    "background: url(pictures-ring.png) 50% 0 #eee",
    "white-space: pre",
    "font-size: 22px; line-height: 1.1",
    "opacity: 0.5",
    "list-style: square inside",
];

fn random_page(seed: u64) -> String {
    let mut random = Random(seed * 7919 + 13);
    let mut html = "<!DOCTYPE html>".to_owned();
    if seed % 2 == 1 {
        // Heights in parts of the page area's, which are unknown otherwise.
        html += "<style>html, body, div { height: 100% }</style>";
    }
    let mut open = Vec::new();
    for _ in 0..40 {
        match random.below(6) {
            0 | 1 => {
                let name = random.one_of(&["div", "p", "span", "b", "ul", "li"]);
                let styles = [&STYLES[..], &[""; 10]].concat();
                let (one, other) = (random.one_of(&styles), random.one_of(&styles));
                html += &format!("<{name} style='{one}; {other}'>");
                open.push(name);
            }
            2 => html.extend(open.pop().map(|name| format!("</{name}>"))),
            3 => {
                html += random.one_of(&[
                    "<br>",
                    "<img src=pictures-house.png width=40>",
                    "<img src=pictures-balloon.png style='width: 10%; float: left'>",
                ]);
            }
            _ => {
                for _ in 0..random.below(30) {
                    html += random.one_of(&["lorem ", "a ", "consecte\u{ad}tur ", "VAT, ", "x-"]);
                }
            }
        }
    }
    html
}

/// How many generated pages are tried: without optimisation, fewer.
const PAGES: u64 = if cfg!(debug_assertions) { 30 } else { 150 };

#[test]
fn a_resized_page_is_the_same_as_a_fresh_one_whatever_is_on_it() {
    let resources = resources();
    for seed in 0..PAGES {
        let html = random_page(seed);
        resized_is_fresh(&format!("page {seed}"), html.as_bytes(), &resources);
    }
}
