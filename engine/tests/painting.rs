//! Painting order, clipping, opacity and positioned boxes through the engine's
//! public calls: the colour of single pixels, and what a click finds.

use own_engine::{Drawn, Event, Fonts, Input, Page, Picture, Resources, Viewport};
use std::path::Path;
use std::time::Instant;

const WHITE: [u8; 3] = [255, 255, 255];
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 128, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// Boxes `r`, `g` and `b` are 40 pixels square, red, green and blue.
const STYLE: &str = "<!DOCTYPE html><style>body { margin: 0; font: 10px/10px Arial }\
    .r, .g, .b { width: 40px; height: 40px }\
    .r { background: red } .g { background: green } .b { background: blue }\
    .up { margin-top: -30px; margin-left: 10px }\
    .p { position: relative } .a { position: absolute; top: 0; left: 0 }</style>";

fn load(contents: &str) -> Page {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(|name| std::fs::read(dir.join(name)).unwrap())),
        style_sheets: vec![],
    };
    let html = format!("{STYLE}{contents}");
    let mut page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
    assert!(page.set_viewport(Viewport {
        width: 200,
        height: 100,
        scale: 1.0
    }));
    page
}

fn draw(page: &mut Page) -> Picture {
    let mut picture = Picture::new(200, 100).unwrap();
    assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
    picture
}

fn pixel(picture: &Picture, x: usize, y: usize) -> [u8; 3] {
    let at = (y * 200 + x) * 4;
    picture.pixels()[at..at + 3].try_into().unwrap()
}

/// The colours at some points of a page.
fn colours<const N: usize>(contents: &str, points: [(usize, usize); N]) -> [[u8; 3]; N] {
    let mut page = load(contents);
    assert_eq!(page.ignored(), [""; 0], "{contents}");
    let picture = draw(&mut page);
    points.map(|(x, y)| pixel(&picture, x, y))
}

/// The colour where a box overlaps the one after it, which starts 10 pixels
/// further in.
fn overlap(contents: &str) -> [u8; 3] {
    colours(contents, [(30, 30)])[0]
}

#[test]
fn positioned_boxes_are_over_the_others_and_z_index_orders_them() {
    assert_eq!(
        overlap("<div class=r></div><div class='g up'></div>"),
        GREEN
    );
    assert_eq!(
        overlap("<div class='r p'></div><div class='g up'></div>"),
        RED
    );
    assert_eq!(
        overlap("<div class='r p'></div><div class='g up p'></div>"),
        GREEN
    );
    assert_eq!(
        overlap("<div class='r p' style='z-index: 1'></div><div class='g up p'></div>"),
        RED
    );
    // Without a position it has no effect.
    assert_eq!(
        overlap("<div class=r style='z-index: 1'></div><div class='g up'></div>"),
        GREEN
    );
    // A negative one goes behind what is not positioned.
    assert_eq!(
        overlap("<div class=r></div><div class='g up p' style='z-index: -1'></div>"),
        RED
    );
}

#[test]
fn nothing_leaves_the_stacking_context_it_is_in() {
    let page = |z: &str| {
        format!(
            "<div class=p style='z-index: {z}'><div class='r p' style='z-index: 9'></div></div>\
             <div class='g up p' style='z-index: 2'></div>"
        )
    };
    assert_eq!(overlap(&page("1")), GREEN);
    // `auto` makes none, so 9 is compared with 2.
    assert_eq!(overlap(&page("auto")), RED);
    // Opacity makes one too, at 0.
    let faded = "<div style='opacity: 0.99'><div class='r p' style='z-index: 9'></div></div>\
        <div class='g up p' style='z-index: 2'></div>";
    assert_eq!(overlap(faded), GREEN);
    // Behind everything in its context, but never behind the context's own box.
    let behind = |style: &str| {
        format!("<div class=b style='{style}'><div class='r p' style='z-index: -1'></div></div>")
    };
    assert_eq!(overlap(&behind("")), BLUE);
    assert_eq!(overlap(&behind("position: relative; z-index: 0")), RED);
    // The root element's border is behind everything.
    let root = "<style>html { border: 20px solid blue }</style>\
        <div class='r a' style='z-index: -1'></div>";
    assert_eq!(colours(root, [(5, 5), (50, 5)]), [RED, BLUE]);
}

#[test]
fn floats_are_over_blocks_and_under_text() {
    let float = "<div class=r style='float: left'></div><div class=g></div>";
    assert_eq!(overlap(float), RED);
    // An inline block is painted with the text.
    let text = "<div class=r style='float: left; margin-right: -30px'></div>\
        <div class=g style='display: inline-block'></div>";
    assert_eq!(overlap(text), GREEN);
}

#[test]
fn overflow_hidden_cuts_to_the_padding_box() {
    let page = "<div class=p style='width: 20px; height: 20px; border: 5px solid green; overflow: hidden'>\
        <div class=r></div><div class=a style='left: 10px; top: 10px'><div class=b></div></div></div>";
    assert_eq!(
        colours(page, [(2, 2), (6, 6), (24, 24), (26, 26), (32, 32)]),
        [GREEN, RED, BLUE, GREEN, WHITE]
    );
    // It does not cut what another box contains.
    let page =
        "<div style='width: 20px; height: 20px; overflow: hidden'><div class='a r'></div></div>";
    assert_eq!(colours(page, [(30, 30)]), [RED]);
}

#[test]
fn opacity_mixes_a_box_and_its_contents_as_one() {
    let half = "<div class=r style='opacity: 0.5'><div class=b style='width: 20px'></div></div>";
    // The blue part lets the white show, never the red it is on.
    assert_eq!(
        colours(half, [(10, 10), (30, 10), (50, 10)]),
        [[127, 127, 255], [255, 127, 127], WHITE]
    );
    let nested = "<div style='opacity: 0.5'><div class=r style='opacity: 0.5'></div></div>";
    let [[red, green, blue]] = colours(nested, [(10, 10)]);
    assert_eq!((red, green), (255, blue));
    assert!(green.abs_diff(191) <= 1, "{green}");
    assert_eq!(
        colours("<div class=r style='opacity: 0'></div>", [(10, 10)]),
        [WHITE]
    );
}

#[test]
fn opacity_without_room_for_copies_fades_each_thing_instead() {
    // Each level would keep a copy of 64 MB.
    let deep = "<div style='opacity: 0.9; height: 4000px'>".repeat(8);
    let mut page = load(&format!(
        "{deep}<div class=r style='width: 4000px; height: 4000px'>"
    ));
    assert!(page.set_viewport(Viewport {
        width: 4000,
        height: 4000,
        scale: 1.0
    }));
    let mut picture = Picture::new(4000, 4000).unwrap();
    assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
    // 0.9 eight times over leaves 0.43 of the red.
    let [red, green, blue] = pixel(&picture, 10, 10);
    assert_eq!((red, green), (255, blue));
    assert!(green.abs_diff(145) <= 4, "{green}");
}

#[test]
fn hidden_boxes_take_room_and_their_contents_can_show() {
    let page = "<div class=r style='visibility: hidden'>\
        <div class=g style='visibility: visible; width: 20px'></div></div><div class=b></div>";
    assert_eq!(
        colours(page, [(10, 10), (30, 10), (10, 50)]),
        [GREEN, WHITE, BLUE]
    );
}

#[test]
fn a_fixed_box_stays_in_place_and_over_the_page_when_it_scrolls() {
    let mut page = load(
        "<div class=g style='position: fixed; top: 5px; left: 0'></div>\
         <div class=r></div><div class=b style='height: 900px'></div>",
    );
    let before = draw(&mut page);
    assert_eq!(pixel(&before, 10, 2), RED);
    assert_eq!(pixel(&before, 10, 20), GREEN);
    assert_eq!(
        page.input(Input::Wheel { y: 60.0 }),
        [Event::Scrolled { y: 60.0 }]
    );
    let after = draw(&mut page);
    assert_eq!(pixel(&after, 10, 2), BLUE);
    assert_eq!(pixel(&after, 10, 20), GREEN);
    assert_eq!(pixel(&after, 10, 50), BLUE);
}

#[test]
fn clicks_find_what_shows_where_it_shows() {
    let click = |page: &mut Page, x: f32, y: f32| {
        page.input(Input::PointerPressed { x, y });
        page.input(Input::PointerReleased { x, y })
    };
    let followed = |address: &str| [Event::LinkFollowed(format!("rust-browser:test/{address}"))];
    let link = |href: &str, style: &str| {
        format!("<a href={href} style='display: block; width: 40px; height: 40px; {style}'></a>")
    };
    // A fixed link is where it shows however far the page is scrolled.
    let mut page = load(&format!(
        "{}<div style='height: 900px'></div>",
        link("bar", "position: fixed; top: 5px")
    ));
    assert_eq!(click(&mut page, 10.0, 10.0), followed("bar"));
    page.input(Input::Wheel { y: 300.0 });
    assert_eq!(click(&mut page, 10.0, 10.0), followed("bar"));
    assert_eq!(click(&mut page, 10.0, 60.0), []);
    // What is cut off or hidden is not there.
    let cut = format!(
        "<div style='height: 20px; overflow: hidden'>{}</div>",
        link("cut", "")
    );
    let mut page = load(&cut);
    assert_eq!(click(&mut page, 10.0, 10.0), followed("cut"));
    assert_eq!(click(&mut page, 10.0, 30.0), []);
    let mut page = load(&link("hidden", "visibility: hidden"));
    assert_eq!(click(&mut page, 10.0, 10.0), []);
    // The one on top counts.
    let mut page = load(&format!(
        "{}{}",
        link("over", "position: relative; z-index: 1"),
        link("under", "position: relative; top: -40px")
    ));
    assert_eq!(click(&mut page, 10.0, 10.0), followed("over"));
}

#[test]
fn huge_and_nonsense_sizes_draw_what_shows_in_reasonable_time() {
    let start = Instant::now();
    for (contents, at_corner) in [
        (
            "<div class=r style='width: 900000px; height: 900000px'></div>",
            RED,
        ),
        ("<div class=r style='width: 9999999%'></div>", RED),
        (
            "<div class='a r' style='left: -400000px; top: -400000px; width: 900000px; height: 900000px'></div>",
            RED,
        ),
        // Slopes millions of pixels long.
        (
            "<div style='width: 0; border: 900000px solid red; border-right-color: green'></div>",
            RED,
        ),
        ("<div class='a r' style='left: 900000px'></div>", WHITE),
    ] {
        assert_eq!(colours(contents, [(0, 0)]), [at_corner], "{contents}");
    }
    // Sizes past any sense are as if never written.
    let mut page = load("<div class=r style='width: 1e30px; height: 1e30px'></div>");
    assert_eq!(
        page.ignored(),
        ["value height: 1e30px", "value width: 1e30px"]
    );
    let picture = draw(&mut page);
    assert_eq!(
        [(39, 39), (41, 41)].map(|(x, y)| pixel(&picture, x, y)),
        [RED, WHITE]
    );
    // A letter larger than the page: its stem covers it.
    let letter = "<div style='position: absolute; left: -2000px; top: -9000px; font: 20000px/20000px Arial'>I</div>";
    assert_eq!(colours(letter, [(100, 50)]), [[0, 0, 0]]);
    // Groups in groups, each as large as the page.
    let deep = "<div style='opacity: 0.999; height: 100px'>".repeat(500) + "<div class=r>";
    colours(&deep, [(10, 10)]);
    let took = start.elapsed();
    assert!(took.as_secs() < 20, "{took:?}");
}
