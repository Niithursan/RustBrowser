//! Styles that go by the page area: `@media` by its size, viewport units, and what
//! happens to them when it is resized or zoomed, also while the page loads. And the other
//! questions a style sheet can ask: `@supports` and the states of elements.

use own_engine::{
    Delivery, Event, FileId, Fonts, Input, MOST_FILES, Notice, Page, PageFile, Picture, Resources,
    Sent, Viewport, Wanted,
};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 128, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];
const NARROW: Viewport = size(300, 200, 1.0);
const WIDE: Viewport = size(500, 200, 1.0);

const fn size(width: u32, height: u32, scale: f32) -> Viewport {
    Viewport {
        width,
        height,
        scale,
        scrollbar: 0,
    }
}

fn fonts() -> Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name| std::fs::read(folder.join(name)).unwrap();
    FONTS
        .get_or_init(|| Fonts::new(Fonts::NAMES.map(read)))
        .clone()
}

fn load_with(html: &str, style_sheets: &[(&str, &str)], images: Vec<PageFile>) -> Page {
    let sheet = |(name, text): &(&str, &str)| PageFile {
        address: format!("https://a.example/{name}"),
        bytes: text.as_bytes().to_vec(),
    };
    let resources = Resources {
        fonts: fonts(),
        style_sheets: style_sheets.iter().map(sheet).collect(),
        images,
    };
    let html = format!("<!DOCTYPE html><style>body {{ margin: 0 }}</style>{html}");
    Page::load(html.as_bytes(), "https://a.example/", resources)
}

fn load(html: &str) -> Page {
    load_with(html, &[], vec![])
}

fn draw(page: &mut Page, size: Viewport) -> Picture {
    assert!(page.set_viewport(size));
    let mut picture = Picture::new(size.width, size.height).unwrap();
    page.draw(&mut picture).unwrap();
    picture
}

/// The colour at a point of a picture.
fn at(picture: &Picture, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * picture.width() + x) * 4) as usize;
    picture.pixels()[at..at + 3].try_into().unwrap()
}

/// How many pixels in the top row and the leftmost column are green.
fn green(picture: &Picture) -> [usize; 2] {
    let across = (0..picture.width()).filter(|x| at(picture, *x, 0) == GREEN);
    let down = (0..picture.height()).filter(|y| at(picture, 0, *y) == GREEN);
    [across.count(), down.count()]
}

/// The green box that `css` makes of `.box`, in screen pixels.
fn green_at(css: &str, size: Viewport) -> [usize; 2] {
    let mut page = load(&format!(
        "<style>.box {{ background: green; {css} }}</style><div class=box></div>"
    ));
    let drawn = green(&draw(&mut page, size));
    assert_eq!(page.ignored(), Vec::<String>::new(), "{css}");
    drawn
}

#[test]
fn viewport_units_are_parts_of_the_page_area() {
    let area = size(400, 200, 1.0);
    for (css, expected) in [
        ("width: 50vw; height: 10vh", [200, 20]),
        ("width: 50svw; height: 10lvh", [200, 20]),
        ("width: 50dvw; height: 10dvh", [200, 20]),
        ("width: 25vi; height: 10vb", [100, 20]),
        ("width: 10vmin; height: 10vmax", [20, 40]),
        ("width: 10dvmin; height: 10svmax", [20, 40]),
        (
            "width: calc(100vw - 30px); height: min(5vh, 90px)",
            [370, 10],
        ),
        ("--w: 5vw; width: var(--w); height: var(--h, 5vh)", [20, 10]),
        ("font-size: 5vw; width: 2em; height: 1em", [40, 20]),
        ("width: 100vw; margin-left: -50vw; height: 1px", [200, 1]),
        ("display: grid; grid: 5vh / 5vw; width: 5vw", [20, 10]),
    ] {
        assert_eq!(green_at(css, area), expected, "{css}");
    }
    // Zoomed in, the page area has fewer CSS pixels and each is larger.
    let zoomed = size(400, 200, 2.0);
    assert_eq!(green_at("width: 50vw; height: 10vh", zoomed), [200, 20]);
}

const BY_WIDTH: &str = "<style>
    body { margin: 0 } div { height: 20px; background: red }
    @media (min-width: 400px) { div { background: green } }
    @media (width < 400px) and (resolution >= 2dppx) { div { background: blue } }
    </style><div></div>";

#[test]
fn media_rules_change_while_the_page_is_resized_and_zoomed() {
    let mut page = load(BY_WIDTH);
    for (size, expected) in [
        (NARROW, RED),
        (WIDE, GREEN),
        (size(399, 200, 1.0), RED),
        (size(400, 200, 1.0), GREEN),
        // The window stays and the page is zoomed.
        (size(400, 200, 1.25), RED),
        (size(400, 200, 2.0), BLUE),
        (size(800, 200, 2.0), GREEN),
        (WIDE, GREEN),
    ] {
        assert_eq!(at(&draw(&mut page, size), 0, 0), expected, "{size:?}");
    }
}

#[test]
fn units_change_while_the_page_is_resized() {
    let mut page = load(
        "<style>:root { --side: 10vh }
        div { width: 50vw; height: var(--side); background: green }</style><div></div>",
    );
    for (area, expected) in [
        (size(300, 200, 1.0), [150, 20]),
        (size(500, 200, 1.0), [250, 20]),
        (size(500, 300, 1.0), [250, 30]),
        (size(500, 300, 2.0), [250, 30]),
    ] {
        assert_eq!(green(&draw(&mut page, area)), expected, "{area:?}");
    }
}

#[test]
fn every_place_that_names_media_goes_by_the_page_area() {
    let links = "<link rel=stylesheet href=a.css media='(min-width: 400px)'>
        <style media='(min-width: 400px)'>.b { background: green }</style>
        <style>@import 'c.css' (min-width: 400px); @import 'd.css' supports(display: grid);
        @import 'e.css' supports(display: ruby);
        @media screen { @media (min-width: 100px) { @media (min-width: 400px) {
        .f { background: green } } } }</style>";
    let boxes = "<style>p { margin: 0; height: 10px }</style>
        <p class=a></p><p class=b></p><p class=c></p><p class=d></p><p class=e></p><p class=f></p>";
    let sheets = [
        ("a.css", ".a { background: green }"),
        ("c.css", "@import 'cc.css'; .c { background: green }"),
        ("cc.css", ".c { height: 10px }"),
        ("d.css", ".d { background: green }"),
        ("e.css", ".e { background: green }"),
    ];
    let mut page = load_with(&format!("{links}{boxes}"), &sheets, vec![]);
    let colours = |picture: Picture| [5, 15, 25, 35, 45, 55].map(|y| at(&picture, 0, y));
    let wide = [GREEN, GREEN, GREEN, GREEN, WHITE, GREEN];
    let narrow = [WHITE, WHITE, WHITE, GREEN, WHITE, WHITE];
    assert_eq!(colours(draw(&mut page, WIDE)), wide);
    assert_eq!(colours(draw(&mut page, NARROW)), narrow);
    assert_eq!(colours(draw(&mut page, WIDE)), wide);
}

#[test]
fn which_style_sheets_are_asked_for_does_not_go_by_the_page_area() {
    let page = load(
        "<link rel=stylesheet href=wide.css media='(min-width: 5000px)'>
        <link rel=stylesheet href=print.css media=print>
        <link rel=stylesheet href=dark.css media='(prefers-color-scheme: dark)'>
        <style>@import 'tall.css' (min-height: 5000px); @import 'no.css' supports(a: b);</style>",
    );
    let wanted = ["https://a.example/wide.css", "https://a.example/tall.css"];
    assert_eq!(page.missing_files(), wanted);
}

#[test]
fn supports_rules_count_if_the_engine_can_do_it() {
    let mut page = load(
        "<style>p { margin: 0; height: 10px; background: red }
        @supports (display: grid) and (not (display: ruby)) { .a { background: green } }
        @supports selector(p:hover) { @media screen { .b { background: green } } }
        @supports not (width: 1vw) { .c { background: blue } }
        @supports not (colour: red) { .c { background: green } }
        @supports display: grid { .c { background: blue } }</style>
        <p class=a></p><p class=b></p><p class=c></p>",
    );
    assert_eq!(green(&draw(&mut page, NARROW)), [300, 30]);
    assert_eq!(page.ignored(), Vec::<String>::new());
}

#[test]
fn a_rule_that_names_a_state_beside_other_selectors_is_kept() {
    let mut page = load(
        "<style>p { margin: 0; height: 10px }
        p:hover, p.a, p:focus { background: green } p:active { background: red }
        :checked ~ .b, p:target { background: green } :disabled ~ .c { background: green }
        </style><p class=a></p><p class=b hidden></p>
        <input type=checkbox checked disabled hidden><p class=b></p><p class=c></p>",
    );
    assert_eq!(green(&draw(&mut page, NARROW)), [300, 30]);
    assert_eq!(page.ignored(), Vec::<String>::new());
}

#[test]
fn a_long_page_stays_where_it_was_scrolled_when_it_is_restyled() {
    let lines: String = (0..50).map(|n| format!("<p>{n}</p>")).collect();
    let mut page = load(&format!(
        "<style>p {{ height: 50px; margin: 0; color: red }}
        @media (min-width: 400px) {{ p {{ color: green }} }}</style>{lines}"
    ));
    draw(&mut page, NARROW);
    let scrolled = page.input(Input::Wheel { x: 0.0, y: 400.0 });
    assert_eq!(scrolled, [Event::Scrolled { x: 0.0, y: 400.0 }]);
    draw(&mut page, WIDE);
    assert_eq!(page.next_event(), None);
    let back = page.input(Input::Wheel { x: 0.0, y: -400.0 });
    assert_eq!(back, [Event::Scrolled { x: 0.0, y: 0.0 }]);
}

/// A PNG file of one pixel.
fn pixel(colour: [u8; 3]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&colour).unwrap();
    writer.finish().unwrap();
    bytes
}

const BY_PICTURE: &str = "<!DOCTYPE html><style>body { margin: 0 }
    div { height: 100px; background: url(narrow.png) }
    @media (min-width: 400px) { div { background: #00f url(wide.png) } }</style><div></div>";

#[test]
fn a_picture_that_only_another_size_needs_is_shown_there() {
    let image = |name: &str, colour| PageFile {
        address: format!("https://a.example/{name}.png"),
        bytes: pixel(colour),
    };
    let images = vec![image("narrow", RED), image("wide", GREEN)];
    let mut page = load_with(BY_PICTURE, &[], images);
    assert_eq!(at(&draw(&mut page, NARROW), 0, 0), RED);
    assert_eq!(at(&draw(&mut page, WIDE), 0, 0), GREEN);
    assert_eq!(at(&draw(&mut page, NARROW), 0, 0), RED);
    // Without the files, the one that the size needs is missing.
    let mut page = load(BY_PICTURE);
    draw(&mut page, NARROW);
    assert_eq!(page.missing_files(), ["https://a.example/narrow.png"]);
    draw(&mut page, WIDE);
    assert_eq!(page.missing_files(), ["https://a.example/wide.png"]);
}

#[test]
fn a_source_of_a_picture_is_chosen_again_for_another_size() {
    let image = |name: &str, colour| PageFile {
        address: format!("https://a.example/{name}.png"),
        bytes: pixel(colour),
    };
    let html = "<picture><source media='(min-width: 400px)' srcset=wide.png width=30 height=30>\
                <img src=narrow.png width=20 height=20></picture>";
    let mut page = load_with(html, &[], vec![image("narrow", RED), image("wide", GREEN)]);
    for (size, colour, inside) in [(NARROW, RED, 19), (WIDE, GREEN, 29), (NARROW, RED, 19)] {
        let picture = draw(&mut page, size);
        assert_eq!(at(&picture, inside, 5), colour);
        assert_eq!(at(&picture, inside + 1, 5), WHITE);
    }
    let mut page = load(html);
    draw(&mut page, NARROW);
    assert_eq!(page.missing_files(), ["https://a.example/narrow.png"]);
    draw(&mut page, WIDE);
    assert_eq!(page.missing_files(), ["https://a.example/wide.png"]);
}

/// A page that arrives in pieces, with what it reported.
struct Tab {
    page: Page,
    events: Vec<Event>,
}

impl Tab {
    fn open(html: &str, size: Viewport) -> Tab {
        let sent = Sent {
            encoding: Some("utf-8".to_owned()),
            gzip: false,
        };
        let mut page = Page::open("https://a.example/", sent, fonts());
        assert!(page.set_viewport(size));
        page.add(html.as_bytes());
        page.end();
        let mut tab = Tab {
            page,
            events: Vec::new(),
        };
        tab.settle();
        tab
    }

    fn settle(&mut self) {
        loop {
            let more = self.page.work(Duration::from_millis(8));
            self.take_events();
            if !more {
                match self.page.resumes_in() {
                    Some(wait) => std::thread::sleep(wait),
                    None => return,
                }
            }
        }
    }

    fn take_events(&mut self) {
        self.events
            .extend(std::iter::from_fn(|| self.page.next_event()));
    }

    fn wanted(&self) -> Vec<(FileId, &str)> {
        let wanted = self.events.iter().filter_map(|event| match event {
            Event::Wanted(Wanted { file, address, .. }) => Some((*file, address.as_str())),
            _ => None,
        });
        wanted.collect()
    }

    fn count(&self, event: &Event) -> usize {
        self.events.iter().filter(|own| *own == event).count()
    }

    fn deliver(&mut self, file: FileId, colour: [u8; 3]) {
        assert!(self.page.deliver(file, Delivery::Picture(pixel(colour))));
        self.settle();
    }
}

#[test]
fn a_page_asks_for_the_pictures_that_a_new_size_needs_and_shows_the_rest_meanwhile() {
    let mut tab = Tab::open(BY_PICTURE, NARROW);
    let [(narrow, address)] = tab.wanted()[..] else {
        panic!("{:?}", tab.events);
    };
    assert_eq!(address, "https://a.example/narrow.png");
    tab.deliver(narrow, RED);
    assert_eq!(tab.count(&Event::Complete), 1);
    assert_eq!(at(&draw(&mut tab.page, NARROW), 0, 0), RED);

    draw(&mut tab.page, WIDE);
    tab.settle();
    let wide = match tab.wanted()[..] {
        [_, (wide, "https://a.example/wide.png")] => wide,
        _ => panic!("{:?}", tab.events),
    };
    // Its new styles show without the picture that is not here yet.
    assert_eq!(at(&draw(&mut tab.page, WIDE), 0, 0), BLUE);
    tab.deliver(wide, GREEN);
    assert_eq!(at(&draw(&mut tab.page, WIDE), 0, 0), GREEN);

    // Everything is here now, and nothing is asked for twice.
    assert_eq!(at(&draw(&mut tab.page, NARROW), 0, 0), RED);
    assert_eq!(at(&draw(&mut tab.page, WIDE), 0, 0), GREEN);
    tab.settle();
    assert_eq!(tab.wanted().len(), 2);
    // The page was loaded once.
    assert_eq!(tab.count(&Event::Complete), 1);
    assert_eq!(tab.count(&Event::Ready), 1);
}

#[test]
fn a_size_that_came_and_went_leaves_nothing_waiting() {
    let mut tab = Tab::open(BY_PICTURE, NARROW);
    let narrow = tab.wanted()[0].0;
    // Another size before the page is complete.
    assert!(tab.page.set_viewport(WIDE));
    tab.settle();
    assert_eq!(tab.wanted().len(), 2);
    assert!(tab.page.set_viewport(NARROW));
    tab.settle();
    let wide = tab.wanted()[1].0;
    tab.deliver(narrow, RED);
    assert!(tab.page.deliver(wide, Delivery::Missing));
    tab.settle();
    assert_eq!(tab.count(&Event::Complete), 1);
    assert_eq!(at(&draw(&mut tab.page, NARROW), 0, 0), RED);
    assert_eq!(tab.page.missing_files(), Vec::<String>::new());
    assert_eq!(at(&draw(&mut tab.page, WIDE), 0, 0), BLUE);
    assert_eq!(tab.page.missing_files(), ["https://a.example/wide.png"]);
}

#[test]
fn an_ordinary_page_shows_its_new_styles_with_the_new_size_at_once() {
    let mut tab = Tab::open(BY_WIDTH, NARROW);
    // A busy computer can make one of them wait for too long, but not all.
    let at_once = (0..10).any(|_| {
        draw(&mut tab.page, NARROW);
        tab.settle();
        assert_eq!(at(&draw(&mut tab.page, NARROW), 0, 0), RED);
        tab.events.clear();
        let is_green = at(&draw(&mut tab.page, WIDE), 0, 0) == GREEN;
        tab.settle();
        is_green && tab.events.is_empty()
    });
    assert!(at_once);
}

#[test]
fn a_page_without_a_size_yet_is_styled_for_the_one_it_gets() {
    let mut page = Page::open("https://a.example/", Sent::default(), fonts());
    page.add(BY_WIDTH.as_bytes());
    page.end();
    while page.work(Duration::from_millis(8)) {}
    assert_eq!(at(&draw(&mut page, NARROW), 0, 0), RED);
    assert_eq!(at(&draw(&mut page, WIDE), 0, 0), GREEN);
}

/// However large the page is, it can be drawn at its new size soon.
#[test]
fn a_large_page_shows_its_old_styles_until_the_new_ones_are_there() {
    let rows = "<div><b>a</b> <i>word</i></div>".repeat(if cfg!(debug_assertions) {
        5_000
    } else {
        60_000
    });
    let page = BY_WIDTH.replace("<div></div>", &rows);
    let mut tab = Tab::open(&page, NARROW);
    assert_eq!(at(&draw(&mut tab.page, NARROW), 0, 0), RED);
    tab.events.clear();
    // Only the size changes at first.
    assert_eq!(at(&draw(&mut tab.page, WIDE), 499, 0), RED);
    assert_eq!(at(&draw(&mut tab.page, WIDE), 499, 0), RED);
    tab.settle();
    assert_eq!(at(&draw(&mut tab.page, WIDE), 499, 0), GREEN);
    assert_eq!(tab.count(&Event::Changed), 1);
    assert_eq!(tab.count(&Event::Complete), 0);
}

/// Sizes that follow each other faster than a page can be restyled end with the last.
#[test]
fn many_sizes_in_a_row_end_with_the_styles_of_the_last() {
    let mut tab = Tab::open(BY_PICTURE, NARROW);
    let start = Instant::now();
    for width in 0..200 {
        assert!(tab.page.set_viewport(size(300 + width, 200, 1.0)));
        tab.page.work(Duration::ZERO);
    }
    tab.take_events();
    assert_eq!(tab.wanted().len(), 2, "{:?}", tab.events);
    for (file, _) in tab
        .wanted()
        .into_iter()
        .map(|(file, address)| (file, address.to_owned()))
        .collect::<Vec<_>>()
    {
        tab.deliver(file, GREEN);
    }
    assert_eq!(at(&draw(&mut tab.page, WIDE), 0, 0), GREEN);
    assert!(start.elapsed() < Duration::from_secs(20));
}

/// However many sizes it was, a page never asks for more files than the browser allows.
#[test]
fn a_page_of_many_sizes_goes_without_the_pictures_past_the_most_files() {
    for (each, are_left_out) in [(MOST_FILES / 2, false), (MOST_FILES / 2 + 1, true)] {
        let rules = |name: &str| -> String {
            let rule = |n| format!(".p{n} {{ background-image: url({name}{n}.png) }}");
            (0..each).map(rule).collect()
        };
        let boxes: String = (0..each).map(|n| format!("<i class=p{n}></i>")).collect();
        let html = format!(
            "<style>{} @media (min-width: 400px) {{ {} }}</style>{boxes}",
            rules("narrow"),
            rules("wide")
        );
        let mut tab = Tab::open(&html, NARROW);
        let give_all = |tab: &mut Tab, from: usize| {
            let files: Vec<FileId> = tab.wanted()[from..].iter().map(|(file, _)| *file).collect();
            for file in files {
                assert!(tab.page.deliver(file, Delivery::Missing));
            }
            tab.settle();
        };
        give_all(&mut tab, 0);
        assert_eq!(tab.wanted().len(), each);
        let left_out = Event::Notice(Notice::FilesLeftOut);
        assert_eq!((tab.count(&Event::Complete), tab.count(&left_out)), (1, 0));

        draw(&mut tab.page, WIDE);
        tab.settle();
        give_all(&mut tab, each);
        assert_eq!(tab.wanted().len(), MOST_FILES);
        assert_eq!(tab.count(&left_out), usize::from(are_left_out));
        assert_eq!(tab.count(&Event::Complete), 1);
        assert_eq!(tab.page.missing_files().len(), each);
    }
}
