//! A new size takes over what the last layout left unchanged. What it shows is
//! the same as what a page that was never another size shows.

mod shipped;

use own_engine::{Event, Fonts, Hit, Input, Key, Modifiers, Page, Picture};
use own_engine::{Resources, Viewport};
use std::path::{Path, PathBuf};

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
}

fn resources() -> Resources {
    Resources {
        fonts: Fonts::new(
            Fonts::NAMES.map(|name| std::fs::read(folder("fonts").join(name)).unwrap()),
        ),
        style_sheets: shipped::files("css"),
        images: shipped::pictures(),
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
    let mut scrolled = [
        key(Key::Home),
        Input::Wheel { x: 0.0, y: 333.0 },
        key(Key::End),
    ]
    .map(|input| {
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
            scrollbar: (15.0 * scale).round() as u32,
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
    for page in shipped::files("html") {
        resized_is_fresh(shipped::name(&page), &page.bytes, &resources);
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
const STYLES: [&str; 58] = [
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
    "overflow: auto; height: 60px",
    "overflow: auto; max-height: 70px; width: 40%",
    "overflow: scroll hidden; max-width: 50%",
    "overflow: auto; float: left; height: 90px",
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
    "overflow-wrap: anywhere; font-size: 40px",
    "word-break: break-all",
    "border-radius: 12px / 30%; overflow: hidden",
    "font-size: 22px; line-height: 1.1",
    "opacity: 0.5",
    "display: flex; gap: 2%",
    "display: flex; flex-flow: row wrap; justify-content: space-around",
    "display: flex; flex-direction: column; align-items: center",
    "display: inline-flex; align-items: baseline",
    "flex: 1 1 30%",
    "display: grid; gap: 2%; grid-template-columns: 1fr auto",
    "display: grid; grid-template-columns: repeat(auto-fill, minmax(70px, 1fr))",
    "display: grid; grid-template-rows: 20% 1fr; justify-items: center",
    "display: inline-grid; align-items: baseline",
    "grid-column: span 2; align-self: end",
    "display: table; width: 90%; border-spacing: 2px",
    "display: table; table-layout: fixed; width: 80%; border-collapse: collapse",
    "display: table-cell; width: 30%; padding: 2%; border: 1px solid",
    "display: table-cell; vertical-align: baseline; height: 50px",
    "display: table-row; height: 30px",
    "list-style: square inside",
    "width: 50vw",
    "font-size: 2vmax; min-height: 5vh",
    "margin: 1vmin calc(3vw - 4px)",
    "display: grid; grid-template-columns: 20vw 1fr; gap: 1dvh",
    "padding: var(--space); --space: 1.5svw",
    "columns: 3; column-gap: 2%; column-rule: 2px dashed blue",
    "columns: 90px; padding: 5px; border: 1px solid",
    "columns: 2; height: 70px; column-fill: auto; overflow: auto",
    "columns: 20vw 4; orphans: 1",
    "break-inside: avoid; break-before: column",
];

/// Rules that hold at some of [`SIZES`] only.
const MEDIA: &str = "<style>
    @media (min-width: 600px) { div { border: 2px solid blue } p { float: left; width: 40% } }
    @media (max-width: 1191px) { span { font-size: 1.5em } }
    @media (min-height: 400px) { img { width: 30px } div { background: url(pictures-ring.png) } }
    @media (resolution > 1dppx) { b { display: block; margin: 1vw } }
    @media (orientation: portrait) { ul, li { list-style: none; padding: 0 } }
    </style>";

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
                    "<button style='height: 40px'>a <b>word</b></button>",
                    "<input value=word style='width: 30%'>",
                    "<select style='display: block'><option>One<option>Two</select>",
                    "<textarea cols=9>some words in it</textarea>",
                    "<iframe src=x width='40%' height=50></iframe>",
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
        let mut html = random_page(seed);
        if seed % 2 == 1 {
            html.insert_str(0, MEDIA);
        }
        resized_is_fresh(&format!("page {seed}"), html.as_bytes(), &resources);
    }
}

/// Boxes as wide as their contents in each other, `levels` deep, with blocks between
/// them that are laid out again once they are as tall as their contents, because
/// they then reach down to wider floats.
fn nested_page(seed: u64, levels: usize) -> String {
    let mut random = Random(seed * 104_729 + 1);
    let mut html = "<!DOCTYPE html><style>div { background: #0044ff11 } \
        b { float: left; clear: left; background: #8cf }</style>"
        .to_owned();
    for _ in 0..levels {
        let around = random.one_of(&[
            "display: inline-block",
            "display: inline-block; max-width: 90%",
            "display: inline-block; position: relative; left: 1%",
            "float: left",
            "float: right; padding: 0 1%",
            "position: absolute",
        ]);
        html += &format!("<div style='{around}'>");
        for _ in 0..random.below(4) {
            let (width, height) = (random.below(30) + 1, random.below(30) + 1);
            html += &format!("<b style='width: {width}px; height: {height}px'></b>");
        }
        let beside = random.one_of(&[
            "display: flow-root",
            "display: flow-root; width: 95%",
            "display: flow-root; max-width: 300px",
            "overflow: hidden; margin-top: 4px",
            "overflow: hidden; min-width: 70%",
            "overflow: auto; min-width: 70%; height: 30px",
        ]);
        let text = random.one_of(&[
            "a",
            "words that wrap in here ",
            "<img src=pictures-ring.png>",
            "<button style='height: 40px'>a<i style='position: absolute'>b</i></button>",
        ]);
        html += &format!("<div style='{beside}'>{text}");
    }
    html
}

#[test]
fn a_resized_page_of_nested_boxes_is_the_same_as_a_fresh_one() {
    let resources = resources();
    for seed in 0..PAGES / 3 {
        let html = nested_page(seed, 1 + seed as usize % 12);
        resized_is_fresh(&format!("nested {seed}"), html.as_bytes(), &resources);
    }
    // As deep as a page can be: two elements for each level.
    resized_is_fresh("deepest", nested_page(1, 254).as_bytes(), &resources);
}
