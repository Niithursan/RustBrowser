//! Pictures and background pictures through the engine's public calls:
//! where they are drawn, and what a page gets that brings broken or huge ones.

use own_engine::{
    Drawn, Event, Fonts, Input, Page, PageFile, Picture, Resources, Sent, SheetProblem, Viewport,
};
use std::path::Path;
use std::time::{Duration, Instant};

const WHITE: [u8; 3] = [255; 3];
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 128, 0];
const BLUE: [u8; 3] = [0, 0, 255];
/// The frame around a picture that is not there.
const FRAME: [u8; 3] = [0xC0; 3];

/// The text in `<b>` takes room and shows nothing; each letter is 6 wide.
const STYLE: &str = "<!DOCTYPE html><style>body { margin: 0; font: 10px/10px 'Liberation Mono' }\
    b { color: transparent; font-weight: normal }</style>";

/// A PNG file of this size with the colour `pixel` gives each place.
fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let places = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let pixels: Vec<u8> = places.flat_map(|(x, y)| pixel(x, y)).collect();
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    file
}

fn opaque([red, green, blue]: [u8; 3]) -> [u8; 4] {
    [red, green, blue, 255]
}

/// `solid.png`, 20 by 12 and green; `tile.png`, 10 by 6 and red with a blue
/// corner of 2 by 2 at the top left; `clear.png`, 20 by 12, its left half
/// without any colour and its right half blue at half strength.
fn images() -> Vec<PageFile> {
    let corner = |x, y| opaque(if x < 2 && y < 2 { BLUE } else { RED });
    let clear = |x, _| [0, 0, 255, if x < 10 { 0 } else { 128 }];
    [
        ("solid", png(20, 12, |_, _| opaque(GREEN))),
        ("tile", png(10, 6, corner)),
        ("clear", png(20, 12, clear)),
    ]
    .map(|(name, bytes)| PageFile {
        address: format!("rust-browser:test/{name}.png"),
        bytes,
    })
    .into()
}

const AREA: Viewport = Viewport {
    width: 200,
    height: 100,
    scale: 1.0,
    scrollbar: 0,
};

fn fonts() -> Fonts {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    Fonts::new(Fonts::NAMES.map(|name| std::fs::read(dir.join(name)).unwrap()))
}

fn load_with(contents: &str, images: Vec<PageFile>) -> Page {
    let resources = Resources {
        fonts: fonts(),
        style_sheets: vec![],
        images,
    };
    let html = format!("{STYLE}{contents}");
    let mut page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
    assert!(page.set_viewport(AREA));
    page
}

fn load(contents: &str) -> Page {
    let page = load_with(contents, images());
    assert_eq!(page.ignored(), [""; 0], "{contents}");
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

/// The left, top, right and bottom edges of what has this colour, and how many
/// pixels do.
fn found(picture: &Picture, colour: [u8; 3]) -> Option<([usize; 4], usize)> {
    let points = (0..200).flat_map(|x| (0..100).map(move |y| (x, y)));
    points
        .filter(|&(x, y)| pixel(picture, x, y) == colour)
        .fold(None, |found, (x, y)| {
            let ([left, top, right, bottom], count) = found.unwrap_or(([x, y, x, y], 0));
            let edges = [left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)];
            Some((edges, count + 1))
        })
}

type Case<'a> = (&'a str, [u8; 3], [usize; 4], usize);

fn check(cases: &[Case<'_>]) {
    for &(contents, colour, edges, count) in cases {
        let picture = draw(&mut load(contents));
        assert_eq!(found(&picture, colour), Some((edges, count)), "{contents}");
    }
}

// The edges and counts in the next tests are Edge's.

#[test]
fn a_picture_has_the_size_it_is_given_and_keeps_its_shape() {
    check(&[
        ("<img src=solid.png>", GREEN, [0, 0, 20, 12], 240),
        ("<img src=solid.png width=40>", GREEN, [0, 0, 40, 24], 960),
        (
            "<img src=solid.png width=x height='24'>",
            GREEN,
            [0, 0, 40, 24],
            960,
        ),
        (
            "<img src=solid.png width=40 height=10 style='height: 6px'>",
            GREEN,
            [0, 1, 40, 7],
            240,
        ),
        (
            "<div style='width: 100px'><img src=solid.png width=50%></div>",
            GREEN,
            [0, 0, 50, 30],
            1500,
        ),
        (
            "<img src=solid.png style='max-width: 10px'>",
            GREEN,
            [0, 1, 10, 7],
            60,
        ),
        (
            "<img src=solid.png style='max-width: 10px; min-height: 10px'>",
            GREEN,
            [0, 0, 10, 10],
            100,
        ),
        (
            "<img src=solid.png style='width: 40px; max-height: 12px'>",
            GREEN,
            [0, 0, 40, 12],
            480,
        ),
        (
            "<img src=solid.png style='min-width: 60px; max-height: 24px'>",
            GREEN,
            [0, 0, 60, 24],
            1440,
        ),
        (
            "<img src=solid.png style='padding: 2px 5px; border: 1px solid white'>",
            GREEN,
            [6, 3, 26, 15],
            240,
        ),
        (
            "<img src=solid.png style='box-sizing: border-box; width: 20px; padding: 0 5px'>",
            GREEN,
            [5, 1, 15, 7],
            60,
        ),
        (
            "<img src=solid.png style='display: block; margin: 5px auto'>",
            GREEN,
            [90, 5, 110, 17],
            240,
        ),
        (
            "<img src=solid.png style='float: right'>",
            GREEN,
            [180, 0, 200, 12],
            240,
        ),
        (
            "<img src=solid.png style='position: absolute; left: 10px; right: 10px; bottom: 5px'>",
            GREEN,
            [10, 83, 30, 95],
            240,
        ),
        (
            "<img src=solid.png style='position: absolute; left: 0; right: 0; margin: auto'>",
            GREEN,
            [90, 0, 110, 12],
            240,
        ),
        ("<b>x</b><img src=solid.png>", GREEN, [6, 0, 26, 12], 240),
        (
            "<b>x</b><img src=solid.png style='vertical-align: middle'>",
            GREEN,
            [6, 0, 26, 12],
            240,
        ),
        (
            "<b>x</b><img src=solid.png style='vertical-align: top; margin-top: 3px'>",
            GREEN,
            [6, 3, 26, 15],
            240,
        ),
        (
            "<div style='display: inline-block; border-left: 4px solid white'><img src=solid.png style='width: 50%'></div>",
            GREEN,
            [4, 1, 14, 7],
            60,
        ),
    ]);
}

#[test]
fn a_picture_shows_the_first_source_that_suits() {
    // 40 by 24 or 20 by 12 in green is the source, 10 by 6 in red its own file.
    let picture = |sources: &str, img: &str| format!("<picture>{sources}{img}</picture>");
    let own = "<img src=tile.png>";
    for sources in [
        "<source srcset=solid.png>",
        "<source srcset=tile.png media='(min-width: 5000px)'><source srcset=solid.png>",
        "<source srcset=solid.png media='(min-width: 50px)'><source srcset=tile.png>",
        "<source srcset=tile.png type=image/webp><source srcset=solid.png type=image/png>",
        "<source srcset=solid.png type='IMAGE/PNG; a=b'>",
        "<source srcset=solid.png type=''>",
        "<source srcset='solid.png 1x, tile.png 2x'>",
        "<source srcset='tile.png 2x, solid.png'>",
        "<source srcset=',solid.png,'>",
        "<source srcset=''><source srcset=solid.png>",
        "<source src=tile.png><source srcset=solid.png>",
        "<source srcset=tile.png media=print><source srcset=solid.png>",
    ] {
        for img in [own, "<img>"] {
            let page = picture(sources, img);
            check(&[(&page, GREEN, [0, 0, 20, 12], 240)]);
        }
    }
    for page in [
        picture("", "<img src=solid.png><source srcset=tile.png>"),
        picture(
            "<source srcset=tile.png>",
            "<span><img src=solid.png></span>",
        ),
        picture(
            "<p style='margin: 0'><source srcset=tile.png></p>",
            "<img src=solid.png>",
        ),
        "<source srcset=tile.png><img src=solid.png>".to_owned(),
    ] {
        check(&[(&page, GREEN, [0, 0, 20, 12], 240)]);
    }
}

#[test]
fn a_source_that_states_a_size_gives_the_picture_that_size() {
    let source = "<source srcset=solid.png";
    check(&[
        (
            &format!("<picture>{source} width=40 height=6><img src=tile.png width=9 height=9>"),
            GREEN,
            [0, 1, 40, 7],
            240,
        ),
        (
            &format!("<picture>{source} width=40><img src=tile.png width=9 height=9>"),
            GREEN,
            [0, 0, 40, 24],
            960,
        ),
        (
            &format!("<picture>{source}><img src=tile.png width=40 height=24>"),
            GREEN,
            [0, 0, 40, 24],
            960,
        ),
        (
            &format!("<picture>{source} width=9 height=24><img src=tile.png style='width: 40px'>"),
            GREEN,
            [0, 0, 40, 24],
            960,
        ),
    ]);
}

/// Edge's numbers, for this picture's shape.
#[test]
fn a_picture_keeps_its_shape_in_a_flex_container() {
    let flex = |style: &str, picture: &str| {
        format!("<div style='display: flex; {style}'><img src=solid.png {picture}></div>")
    };
    let pages = [
        (flex("width: 100px", ""), [0, 0, 20, 12]),
        // It stretches to the height of the line, or the width of the column.
        (flex("width: 100px; height: 24px", ""), [0, 0, 40, 24]),
        (
            flex("width: 50px; flex-direction: column", ""),
            [0, 0, 50, 30],
        ),
        (
            flex("width: 100px; height: 24px; align-items: center", ""),
            [0, 6, 20, 18],
        ),
        (
            flex("width: 50px; align-items: flex-start", "style='flex: 1'"),
            [0, 0, 50, 30],
        ),
        // It does not shrink below its own size by itself.
        (flex("width: 10px", ""), [0, 0, 20, 12]),
        (
            flex("width: 10px; align-items: center", "style='min-width: 0'"),
            [0, 0, 10, 6],
        ),
    ];
    let case = |(page, edges): &'_ (String, [usize; 4])| {
        let count = (edges[2] - edges[0]) * (edges[3] - edges[1]);
        (page.clone(), *edges, count)
    };
    for (page, edges, count) in pages.iter().map(case) {
        check(&[(&page, GREEN, edges, count)]);
    }
}

#[test]
fn a_missing_picture_shows_an_icon_its_words_or_a_frame() {
    check(&[
        (
            "<img src=none.png width=40 height=30>",
            FRAME,
            [0, 0, 40, 30],
            136,
        ),
        (
            "<img src=none.png alt='' width=40 height=30 style='border: 2px solid white; padding: 3px'>",
            FRAME,
            [5, 5, 45, 35],
            136,
        ),
        ("<img width=40 height=30>", FRAME, [0, 0, 40, 30], 136),
        (
            "<img src=none.png width=40 height=30><img src=solid.png>",
            GREEN,
            [40, 18, 60, 30],
            240,
        ),
        (
            "<img src=none.png><img src=solid.png>",
            GREEN,
            [16, 4, 36, 16],
            240,
        ),
        (
            "<img src=none.png alt=''><img src=solid.png>",
            GREEN,
            [0, 0, 20, 12],
            240,
        ),
        (
            "<img src=none.png alt='' width=30><img src=solid.png>",
            GREEN,
            [0, 0, 20, 12],
            240,
        ),
        (
            "<img src=none.png alt=xx><img src=solid.png>",
            GREEN,
            [28, 0, 48, 12],
            240,
        ),
        (
            "<img src=none.png title=xx><img src=solid.png>",
            GREEN,
            [28, 0, 48, 12],
            240,
        ),
        (
            "<img src=none.png alt=xx width=90 height=40><img src=solid.png>",
            GREEN,
            [28, 0, 48, 12],
            240,
        ),
        (
            "<img src=none.png alt=' ' width=90 height=40><img src=solid.png>",
            GREEN,
            [16, 4, 36, 16],
            240,
        ),
        (
            "<img src=none.png alt=xx style='display: inline-block; width: 90px; height: 40px'><img src=solid.png>",
            GREEN,
            [90, 0, 110, 12],
            240,
        ),
        (
            "<img src=none.png alt=xx style='float: left; width: 90px; height: 40px'><img src=solid.png>",
            GREEN,
            [90, 0, 110, 12],
            240,
        ),
        (
            "<img src=none.png alt=xx style='display: block'><img src=solid.png>",
            GREEN,
            [0, 16, 20, 28],
            240,
        ),
        (
            "<img alt=xx><img src=solid.png>",
            GREEN,
            [28, 0, 48, 12],
            240,
        ),
        ("<img><img src=solid.png>", GREEN, [0, 0, 20, 12], 240),
    ]);
    for contents in [
        // Too small for the icon, so nothing is drawn.
        "<img src=none.png width=16 height=30>",
        // It has words, so its size in the text is theirs.
        "<img src=none.png alt=x width=40 height=30>",
    ] {
        assert_eq!(found(&draw(&mut load(contents)), FRAME), None, "{contents}");
    }
}

#[test]
fn background_pictures_are_placed_repeated_and_cut() {
    check(&[
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png)'></div>",
            BLUE,
            [0, 0, 32, 20],
            64,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png)'></div>",
            RED,
            [0, 0, 35, 20],
            636,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) no-repeat'></div>",
            BLUE,
            [0, 0, 2, 2],
            4,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) repeat-x'></div>",
            BLUE,
            [0, 0, 32, 2],
            16,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) repeat-y'></div>",
            BLUE,
            [0, 0, 2, 20],
            16,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) 3px 4px'></div>",
            BLUE,
            [3, 4, 35, 18],
            48,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) -13px -7px'></div>",
            BLUE,
            [7, 0, 29, 19],
            42,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) no-repeat 3px 4px'></div>",
            BLUE,
            [3, 4, 5, 6],
            4,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) no-repeat center'></div>",
            BLUE,
            [13, 7, 15, 9],
            4,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) no-repeat right bottom'></div>",
            BLUE,
            [25, 14, 27, 16],
            4,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) no-repeat 20% 75%'></div>",
            BLUE,
            [5, 11, 7, 13],
            4,
        ),
        (
            "<div style='width: 35px; height: 20px; background: url(tile.png) repeat-x 100% 100%'></div>",
            BLUE,
            [5, 14, 27, 16],
            12,
        ),
        (
            "<div style='width: 5px; height: 4px; background: url(tile.png) center'></div>",
            RED,
            [0, 0, 5, 4],
            20,
        ),
        (
            "<div style='width: 20px; height: 12px; padding: 3px; border: 4px solid transparent; background: url(tile.png) no-repeat'></div>",
            BLUE,
            [4, 4, 6, 6],
            4,
        ),
        (
            "<div style='width: 20px; height: 12px; padding: 3px; border: 4px solid transparent; background: url(tile.png)'></div>",
            BLUE,
            [4, 4, 26, 24],
            48,
        ),
        (
            "<div style='width: 30px; height: 20px; background: green url(tile.png) no-repeat 5px 5px'></div>",
            GREEN,
            [0, 0, 30, 20],
            540,
        ),
        (
            "<div style='width: 30px; height: 20px; background: green url(none.png)'></div>",
            GREEN,
            [0, 0, 30, 20],
            600,
        ),
        (
            "<div style='width: 30px; height: 20px; overflow: hidden'><div style='width: 99px; height: 99px; background: url(tile.png)'></div></div>",
            BLUE,
            [0, 0, 22, 20],
            48,
        ),
        (
            "<div style='margin: 7px; width: 30px; height: 20px; background: url(tile.png) fixed'></div>",
            BLUE,
            [10, 7, 32, 26],
            42,
        ),
        (
            "<div style='margin: 7px; width: 99px; height: 60px; background: url(tile.png) no-repeat fixed 50% 50%'></div>",
            BLUE,
            [95, 47, 97, 49],
            4,
        ),
        (
            "<img src=solid.png style='background: url(tile.png); padding: 4px'>",
            RED,
            [0, 0, 28, 20],
            288,
        ),
        (
            "<img src=solid.png style='background: red; padding: 4px'>",
            RED,
            [0, 0, 28, 20],
            320,
        ),
    ]);
}

#[test]
fn the_background_of_the_page_covers_the_page_area() {
    check(&[
        (
            "<style>html { margin: 5px; background: url(tile.png) no-repeat }</style>",
            BLUE,
            [5, 5, 7, 7],
            4,
        ),
        (
            "<style>body { margin: 5px; background: url(tile.png) no-repeat }</style>",
            BLUE,
            [0, 0, 2, 2],
            4,
        ),
        (
            "<style>body { margin: 5px; background: url(tile.png) }</style>",
            BLUE,
            [0, 0, 192, 98],
            1360,
        ),
        (
            "<style>body { margin: 5px; background: url(tile.png) no-repeat right bottom }</style><div style='height: 40px'></div>",
            BLUE,
            [190, 44, 192, 46],
            4,
        ),
        (
            "<style>html { margin: 5px; border: 3px solid white; background: url(tile.png) repeat-y right }</style>",
            BLUE,
            [182, 0, 184, 97],
            62,
        ),
    ]);
}

#[test]
fn a_background_picture_in_text_goes_on_from_line_to_line() {
    check(&[
        (
            "<b style='background: url(tile.png) no-repeat'>xxxx</b>",
            BLUE,
            [0, 0, 2, 1],
            2,
        ),
        (
            "<b style='padding: 3px; background: url(tile.png) no-repeat right bottom'>xxxx</b>",
            BLUE,
            [20, 7, 22, 9],
            4,
        ),
        (
            "<div style='width: 24px'><b style='background: url(tile.png) no-repeat right'>xxxx xxxx</b></div>",
            BLUE,
            [14, 12, 16, 14],
            4,
        ),
        (
            "<div style='width: 24px'><b style='background: url(tile.png) repeat-x'>xxxx xxxx</b></div>",
            BLUE,
            [0, 0, 22, 11],
            14,
        ),
    ]);
}

#[test]
fn a_fixed_background_stays_in_place_when_the_page_scrolls() {
    let tall = "<div style='height: 900px'></div>";
    for (style, before, after) in [
        (
            "height: 300px; background: url(tile.png) no-repeat 5px 50px",
            [5, 50, 7, 52],
            [5, 10, 7, 12],
        ),
        (
            "height: 300px; background: url(tile.png) no-repeat fixed 5px 50px",
            [5, 50, 7, 52],
            [5, 50, 7, 52],
        ),
    ] {
        for place in [
            format!("<div style='{style}'></div>{tall}"),
            format!("<style>body {{ {style} }}</style>{tall}"),
        ] {
            let mut page = load(&place);
            assert_eq!(found(&draw(&mut page), BLUE), Some((before, 4)), "{place}");
            page.input(Input::Wheel { x: 0.0, y: 40.0 });
            assert_eq!(found(&draw(&mut page), BLUE), Some((after, 4)), "{place}");
        }
    }
}

#[test]
fn see_through_pictures_mix_with_what_is_behind_them() {
    let picture = draw(&mut load(
        "<body style='background: white'><img src=clear.png style='display: block'>\
         <img src=clear.png style='display: block; background: red'>\
         <img src=solid.png style='display: block; opacity: 0.5'>",
    ));
    let colours = [(5, 5), (15, 5), (5, 17), (15, 17), (5, 30)];
    assert_eq!(
        colours.map(|(x, y)| pixel(&picture, x, y)),
        [WHITE, [127, 127, 255], RED, [127, 0, 128], [127, 191, 127]]
    );
}

#[test]
fn pictures_are_painted_where_text_is_and_cut_like_it() {
    // Over the background of a block that comes after it.
    check(&[
        (
            "<img src=solid.png style='display: block'><div style='margin-top: -8px; height: 20px; background: red'></div>",
            GREEN,
            [0, 0, 20, 12],
            240,
        ),
        (
            "<div style='height: 12px'><img src=solid.png></div><div style='margin-top: -8px; height: 20px; background: red'></div>",
            GREEN,
            [0, 0, 20, 12],
            240,
        ),
        (
            "<div style='overflow: hidden; width: 15px; height: 5px'><img src=solid.png></div>",
            GREEN,
            [0, 0, 15, 5],
            75,
        ),
    ]);
    let hidden = "<img src=solid.png style='visibility: hidden'>";
    assert_eq!(found(&draw(&mut load(hidden)), GREEN), None);
}

#[test]
fn a_picture_in_a_link_is_part_of_the_link() {
    for image in ["<img src=solid.png>", "<img src=none.png alt=words>"] {
        let mut page = load(&format!("<a href=next>{image}</a>"));
        let (x, y) = (18.0, 6.0);
        page.input(Input::PointerPressed {
            x,
            y,
            clicks: 1,
            shift: false,
        });
        let events = page.input(Input::PointerReleased {
            x,
            y,
            control: false,
        });
        let followed = Event::LinkFollowed {
            address: "rust-browser:test/next".into(),
            opens: own_engine::Opens::Here,
        };
        assert_eq!(events, [followed], "{image}");
    }
}

/// A PNG file of this size without any colour, small however large that is.
fn empty(width: u32, height: u32) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::One);
    encoder.set_palette(vec![0; 3]);
    let mut writer = encoder.write_header().unwrap();
    let pixels = vec![0; (width.div_ceil(8) * height) as usize];
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    file
}

/// `file` with the size in its header set to `width` by `height`.
fn claiming(mut file: Vec<u8>, width: u32, height: u32) -> Vec<u8> {
    file[16..20].copy_from_slice(&width.to_be_bytes());
    file[20..24].copy_from_slice(&height.to_be_bytes());
    let mut sum = !0u32;
    for byte in &file[12..29] {
        sum ^= u32::from(*byte);
        for _ in 0..8 {
            sum = (sum >> 1) ^ (0xEDB8_8320 & (!(sum & 1)).wrapping_add(1));
        }
    }
    file[29..33].copy_from_slice(&(!sum).to_be_bytes());
    file
}

#[test]
fn a_bad_picture_is_missing_and_the_page_goes_on() {
    let solid = png(20, 12, |_, _| opaque(GREEN));
    for bad in [
        vec![],
        b"GIF89a".to_vec(),
        solid[..solid.len() / 2].to_vec(),
        claiming(solid.clone(), 0, 12),
        claiming(solid.clone(), u32::MAX, u32::MAX),
        claiming(solid.clone(), 40, 24),
    ] {
        let mut files = images();
        files.push(PageFile {
            address: "rust-browser:test/bad.png".into(),
            bytes: bad,
        });
        let contents = "<img src=bad.png width=40 height=30><img src=solid.png>";
        let picture = draw(&mut load_with(contents, files));
        assert_eq!(found(&picture, FRAME), Some(([0, 0, 40, 30], 136)));
        assert_eq!(found(&picture, GREEN), Some(([40, 18, 60, 30], 240)));
    }
}

/// The page's text and the words for the picture do not fit in memory together. They have
/// to only if the picture is missing, and then the page's own text comes first.
#[test]
fn the_words_for_a_picture_never_cut_the_text_of_the_page() {
    let words = "a b ".repeat(1_000_000);
    let text = "<p>text".repeat(150_000);
    let solid = png(20, 12, |_, _| opaque(GREEN));
    for (file, shown) in [(solid.clone(), 240), (claiming(solid, 40, 24), 0)] {
        let file = PageFile {
            address: "rust-browser:test/large.png".into(),
            bytes: file,
        };
        let contents = format!("<img src=large.png alt='{words}'>{text}");
        let mut page = load_with(&contents, vec![file]);
        while let Some(event) = page.next_event() {
            assert!(!matches!(event, Event::Notice(_)), "{event:?}");
        }
        let green = found(&draw(&mut page), GREEN);
        assert_eq!(green.map_or(0, |(_, pixels)| pixels), shown);
    }
}

#[test]
fn pictures_in_hidden_elements_leave_the_room_to_the_others() {
    // Each takes all the room there is for a page's decoded pictures.
    let huge = |name: &str| PageFile {
        address: format!("rust-browser:test/{name}.png"),
        bytes: empty(8192, 8192),
    };
    let files = || [images(), vec![huge("one"), huge("two")]].concat();
    let found = |contents: &str| found(&draw(&mut load_with(contents, files())), GREEN);
    let solid = Some(([0, 0, 20, 12], 240));
    let hidden = "<div style='display: none'><p><img src=one.png></p>\
        <p style='background: url(two.png)'></p></div><img src=solid.png>";
    assert_eq!(found(hidden), solid);
    let unused = "<style>.none, .none::before { content: ''; background: url(one.png) }</style>\
        <img src=solid.png>";
    assert_eq!(found(unused), solid);
    // So do those that are far from the screen. One on it does take it.
    let after = |top: u32| {
        found(&format!(
            "<img src=one.png style='position: absolute; top: {top}px'>\
             <img src=solid.png style='position: absolute; top: 0; left: 0'>"
        ))
    };
    assert_eq!(after(500), solid);
    assert_eq!(after(50), None);
}

/// How long this page with pictures takes to load and to draw at three places.
fn time_to_show(contents: &str) -> Duration {
    let mut files = images();
    files.push(PageFile {
        address: "rust-browser:test/dot.png".into(),
        bytes: png(1, 1, |_, _| opaque(RED)),
    });
    let start = Instant::now();
    let mut page = load_with(contents, files);
    for _ in 0..3 {
        draw(&mut page);
        page.input(Input::Wheel { x: 0.0, y: 30.0 });
    }
    start.elapsed()
}

/// Checks that a page takes less than this many times as long as another one. How long it
/// takes does not count, so that a slow machine passes, nor does one slow run.
fn takes_less_than(times: u32, other: &str, contents: &str) {
    let least = (0..3).map(|_| time_to_show(other)).min().unwrap();
    let mut took = Vec::new();
    for _ in 0..3 {
        took.push(time_to_show(contents));
        if took.last().is_some_and(|took| *took < least * times) {
            return;
        }
    }
    let page: String = contents.chars().take(80).collect();
    panic!("{least:?} became {took:?}: {page}");
}

/// Eight times as many take about eight times as long. Comparing each with all the others
/// would take 64 times as long, and more than 16 even beside the work that each one needs.
#[test]
fn the_time_for_pictures_grows_with_how_many_there_are() {
    let tiles = |many| "<img src=tile.png>".repeat(many);
    let missing = |many| "<img src=none.png alt=x>".repeat(many);
    // Each in its own size, so none can be used again. Few or many, they are as large on average.
    let sizes = |many: usize| {
        (1..=many)
            .map(|nth| {
                let width = nth * 496 / many;
                format!("<img src=solid.png width={width} height=1000 style='position: absolute; left: 0; top: 0'>")
            })
            .collect::<String>()
    };
    let fixed = |many| {
        "<div style='height: 5px; background: url(dot.png) fixed 33.3% 12.7%'></div>".repeat(many)
    };
    let lines = |many| {
        format!(
            "<b style='background: url(tile.png)'>{}</b>",
            "x ".repeat(many)
        )
    };
    takes_less_than(16, &tiles(2_500), &tiles(20_000));
    takes_less_than(16, &missing(2_500), &missing(20_000));
    takes_less_than(16, &sizes(62), &sizes(496));
    takes_less_than(16, &fixed(625), &fixed(5_000));
    takes_less_than(16, &lines(2_500), &lines(20_000));
}

/// Only what shows of a picture is drawn, so one thousands of times as large as the screen
/// takes about as long as one that fits it.
#[test]
fn huge_pictures_take_as_long_as_what_shows_of_them() {
    for (ordinary, huge) in [
        (
            "<img src=tile.png width=200 height=100>".repeat(50),
            "<img src=tile.png width=900000 height=900000>".repeat(50),
        ),
        (
            "<div style='width: 200px; height: 200px; background: url(dot.png)'>".into(),
            "<div style='width: 900000px; height: 900000px; background: url(dot.png)'>".into(),
        ),
        (
            "<div style='width: 200px; height: 90px; background: url(tile.png) -7.3px 10px'>".into(),
            "<div style='margin-left: -900000px; width: 1800000px; height: 90px; background: url(tile.png) -700000.3px 1e6px'>".into(),
        ),
    ] {
        takes_less_than(10, &ordinary, &huge);
    }
}

/// What stands after a picture of this markup: where `solid.png` is, and how many pixels
/// there are that are neither white nor green.
fn after(img: &str, files: Vec<PageFile>) -> ([usize; 4], usize) {
    let picture = draw(&mut load_with(&format!("{img}<img src=solid.png>"), files));
    let (place, green) = found(&picture, GREEN).unwrap();
    let white = found(&picture, WHITE).unwrap().1;
    (place, 200 * 100 - white - green)
}

#[test]
fn a_picture_of_another_kind_keeps_its_space_and_shows_only_its_words() {
    let webp = "data:image/webp;base64,UklGRg==";
    for source in ["a.webp", "a/b.SVG?c=d.png#e", webp] {
        let after = |rest: &str| after(&format!("<img src='{source}' {rest}>"), images());
        assert_eq!(after("width=40 height=30"), ([40, 18, 60, 30], 0));
        assert_eq!(after("width=40 height=30 alt=''"), ([40, 18, 60, 30], 0));
        // The shape that its attributes give it, as one that is there has its own.
        assert_eq!(
            after("width=40 height=30 style='width: 20px; height: auto'"),
            ([20, 3, 40, 15], 0)
        );
        assert_eq!(after("style='width: 20px; height: 20px'").0[..2], [20, 8]);
        assert_eq!(after(""), ([0, 0, 20, 12], 0));
        // Words are cut to the space.
        let (place, words) = after("width=40 height=30 alt='some words that go on and on'");
        assert_eq!(place, [40, 18, 60, 30]);
        assert!((50..40 * 30).contains(&words), "{words}");
        // Without a size they stand in the text like those of any missing picture.
        let missing = self::after("<img src=a.png alt=words>", images());
        assert_eq!(
            self::after(&format!("<img src='{source}' alt=words>"), images()),
            missing
        );
    }
}

#[test]
fn a_picture_past_the_limits_keeps_its_space() {
    let small = png(1, 1, |_, _| opaque(RED));
    let gif = |width: u16, height: u16| {
        let mut file = b"GIF89a".to_vec();
        file.extend(width.to_le_bytes());
        file.extend(height.to_le_bytes());
        // Two colours, and one pixel in the first of them.
        file.extend([0x80, 0, 0, 255, 0, 0, 0, 0, 255]);
        file.extend(b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0;");
        file
    };
    let jpeg = |width: u16, height: u16| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/edge-pictures/one-pixel.jpg");
        let mut file = std::fs::read(path).unwrap();
        let size = file.windows(2).position(|two| two == [0xff, 0xc0]).unwrap() + 5;
        file[size..size + 2].copy_from_slice(&height.to_be_bytes());
        file[size + 2..size + 4].copy_from_slice(&width.to_be_bytes());
        file
    };
    let after = |file: Vec<u8>, rest: &str| {
        let mut files = images();
        files.push(PageFile {
            address: "rust-browser:test/large.png".into(),
            bytes: file,
        });
        after(&format!("<img src=large.png {rest}>"), files)
    };
    let png = |width, height| claiming(small.clone(), width, height);
    // One whose picture is as far to the right on its area as it is wide.
    let mut beside = gif(1, 1);
    beside[20..28].copy_from_slice(&[255, 255, 0, 0, 255, 255, 1, 0]);
    // Those within the limits show, not the words for them. A JPEG file without most of
    // its pixels is grey there, and a GIF one clear.
    let words = "width=40 height=30 alt=words";
    assert_eq!(after(jpeg(16_384, 8), words).1, 40 * 30);
    assert_eq!(after(jpeg(8, 16_384), words).1, 40 * 30);
    assert_eq!(after(gif(16_384, 4095), words).1, 0);
    assert_ne!(after(gif(16_384, 4097), words).1, 0);
    for file in [
        png(16_385, 1),
        png(1, 16_385),
        png(8192, 8193),
        gif(16_385, 1),
        gif(8192, 8193),
        jpeg(16_385, 1),
        jpeg(1, 16_385),
        jpeg(8192, 8193),
        png(65_536, 1),
        png(1, 1 << 30),
        png(u32::MAX >> 1, u32::MAX >> 1),
        beside,
    ] {
        assert_eq!(after(file, "width=40 height=30"), ([40, 18, 60, 30], 0));
    }
    // What the page leaves open follows from the shape the file says it has.
    assert_eq!(after(png(20_000, 10_000), "width=40"), ([40, 8, 60, 20], 0));
    assert_eq!(after(gif(20_000, 10_000), "width=40"), ([40, 8, 60, 20], 0));
    assert_eq!(
        after(jpeg(20_000, 10_000), "width=40"),
        ([40, 8, 60, 20], 0)
    );
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let groups = bytes.chunks(3).flat_map(|group| {
        let bits = group
            .iter()
            .fold(0u32, |bits, &byte| bits << 8 | u32::from(byte));
        let bits = bits << (8 * (3 - group.len()));
        (0..4).map(move |at| match at <= group.len() {
            true => char::from(DIGITS[(bits >> (18 - 6 * at) & 63) as usize]),
            false => '=',
        })
    });
    groups.collect()
}

#[test]
fn data_addresses_show_as_pictures_and_as_nothing_else() {
    let red = png(20, 12, |_, _| opaque(RED));
    let data = format!("data:image/png;base64,{}", base64(&red));
    let percent: String = red.iter().map(|byte| format!("%{byte:02x}")).collect();
    let whole = Some(([0, 0, 20, 12], 240));
    for contents in [
        format!("<img src='{data}'>"),
        format!("<img src=' {}'>", data.replace(',', ",\n")),
        // What it is counts, not what it says it is.
        format!("<img src='data:text/html,{percent}'>"),
        format!("<img src='DATA:image/gif,{percent}#part'>"),
        format!("<div style='width: 20px; height: 12px; background: url({data})'></div>"),
    ] {
        let mut page = load_with(&contents, vec![]);
        assert_eq!(found(&draw(&mut page), RED), whole, "{contents}");
    }
    // One with nothing usable in it is broken.
    for bad in ["data:", "data:image/png;base64,/", "data:image/png,none"] {
        let picture = draw(&mut load_with(
            &format!("<img src='{bad}' width=40 height=30>"),
            vec![],
        ));
        assert_eq!(found(&picture, FRAME), Some(([0, 0, 40, 30], 136)), "{bad}");
    }

    // None of them is asked for, and a style sheet and a link in one lead nowhere.
    let contents = format!(
        "{STYLE}<style>@import 'data:text/css,p {{ color: red }}';</style>\
         <link rel=stylesheet href='data:text/css,p {{ color: red }}'>\
         <p>text</p><a href='data:text/html,page'>a link</a><img src='{data}'>"
    );
    let mut page = Page::open("rust-browser:test/x", Sent::default(), fonts());
    page.add(contents.as_bytes());
    page.end();
    page.set_viewport(AREA);
    while page.work(Duration::from_secs(1)) {}
    let events: Vec<Event> = std::iter::from_fn(|| page.next_event()).collect();
    let missing = Event::StyleSheetMissing {
        file: None,
        problem: SheetProblem::Missing,
    };
    assert_eq!(events, [missing, Event::Ready, Event::Complete]);
    let text = found(&draw(&mut page), [255, 0, 0]).unwrap();
    assert_eq!(text.1, 240, "only the picture is red");
}
