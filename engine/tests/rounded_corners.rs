//! `border-radius` through the engine's public calls: the colour of single pixels, and
//! what a click finds. The expected colours are Edge's for the same pages.

use own_engine::{Drawn, Event, Fonts, Input, Page, PageFile, Picture, Resources, Viewport};
use std::path::Path;

const WHITE: [u8; 3] = [255, 255, 255];
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 128, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const YELLOW: [u8; 3] = [255, 255, 0];

/// `.b` is a box of 80 by 50 pixels with its corner at (10, 10).
const STYLE: &str = "<!DOCTYPE html><style>body { margin: 0; font: 10px/10px Arial }\
    .b { position: absolute; left: 10px; top: 10px; width: 80px; height: 50px;\
    box-sizing: border-box }</style>";

fn load(contents: &str) -> Page {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let font = |name| std::fs::read(dir.join("fonts").join(name)).unwrap();
    let ball = std::fs::read(dir.join("pages/pictures-balloon.png")).unwrap();
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(font)),
        style_sheets: vec![],
        images: vec![PageFile {
            address: "rust-browser:test/blue.png".into(),
            bytes: ball,
        }],
    };
    let html = format!("{STYLE}{contents}");
    let mut page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
    assert!(page.set_viewport(Viewport {
        width: 200,
        height: 100,
        scale: 1.0,
        scrollbar: 0
    }));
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

/// The colours at some points of `.b`, from its corner, when it has this style and
/// these contents.
fn in_box<const N: usize>(
    style: &str,
    contents: &str,
    points: [(usize, usize); N],
) -> [[u8; 3]; N] {
    let html = format!("<div class=b style='{style}'>{contents}</div>");
    let picture = draw(&mut load(&html));
    points.map(|(x, y)| pixel(&picture, 10 + x, 10 + y))
}

#[test]
fn a_background_has_round_corners() {
    let round = |radius: &str| {
        let style = format!("background: blue; border-radius: {radius}");
        in_box(&style, "", [(3, 3), (76, 3), (76, 46), (3, 46), (40, 25)])
    };
    assert_eq!(round("0"), [BLUE; 5]);
    assert_eq!(round("20px"), [WHITE, WHITE, WHITE, WHITE, BLUE]);
    assert_eq!(round("20px 0"), [WHITE, BLUE, WHITE, BLUE, BLUE]);
    assert_eq!(round("0 20px 0 0"), [BLUE, WHITE, BLUE, BLUE, BLUE]);
    // One that is round only one way is square.
    assert_eq!(round("20px / 0"), [BLUE; 5]);
}

#[test]
fn corners_can_be_longer_one_way_and_go_by_the_size_of_the_box() {
    let points = [(14, 3), (2, 8), (30, 3)];
    let round = |radius: &str| {
        let style = format!("background: blue; border-radius: {radius}");
        in_box(&style, "", points)
    };
    assert_eq!(round("40px / 10px"), [BLUE, BLUE, BLUE]);
    assert_eq!(round("50%"), [WHITE, WHITE, BLUE]);
    assert_eq!(round("40px / 25px"), [WHITE, WHITE, BLUE]);
    // Those that are too large for a side are all made smaller by the same factor.
    assert_eq!(round("200px / 125px"), [WHITE, WHITE, BLUE]);
    assert_eq!(round("1000px"), [BLUE, WHITE, BLUE]);
}

#[test]
fn a_border_goes_round_the_corners_with_the_inside_less_round() {
    let style = "border: 10px solid red; background: blue; border-radius: 20px";
    let points = [
        (3, 3),
        (8, 8),
        (40, 5),
        (5, 25),
        (11, 11),
        (15, 15),
        (40, 25),
    ];
    let colours = [WHITE, RED, RED, RED, RED, BLUE, BLUE];
    assert_eq!(in_box(style, "", points), colours);
    // Where the border is as wide as the corner, the inside is square.
    let style = "border: 20px solid red; background: blue; border-radius: 15px";
    assert_eq!(
        in_box(style, "", [(2, 2), (21, 21), (18, 18)]),
        [WHITE, BLUE, RED]
    );
}

#[test]
fn sides_that_differ_meet_between_the_outer_and_inner_corner() {
    let style = "border: 10px solid; border-color: red green blue yellow; border-radius: 20px";
    let points = [
        (12, 5),
        (5, 12),
        (67, 5),
        (74, 12),
        (67, 44),
        (74, 37),
        (12, 44),
        (5, 37),
    ];
    let colours = [RED, YELLOW, RED, GREEN, BLUE, GREEN, BLUE, YELLOW];
    assert_eq!(in_box(style, "", points), colours);
    // One side alone thins out along the corners.
    let points = [(40, 3), (7, 16), (3, 25), (76, 25)];
    let style = "border-top: 8px solid red; border-radius: 20px";
    assert_eq!(in_box(style, "", points), [RED, WHITE, WHITE, WHITE]);
}

#[test]
fn what_overflow_hides_is_cut_along_the_corners() {
    let tall = "<div style='background: blue; height: 90px'>";
    let points = [(2, 2), (40, 2), (40, 25), (77, 47), (40, 55)];
    let style = "overflow: hidden; border-radius: 20px";
    assert_eq!(
        in_box(style, tall, points),
        [WHITE, BLUE, BLUE, WHITE, WHITE]
    );
    // Inside its border, whose own inner corners are smaller.
    let style = "overflow: hidden; border: 5px solid red; border-radius: 20px";
    let points = [(2, 2), (7, 7), (11, 11), (40, 7)];
    assert_eq!(in_box(style, tall, points), [WHITE, RED, BLUE, BLUE]);
    // Without `overflow` the contents reach over the corners.
    assert_eq!(in_box("border-radius: 20px", tall, [(2, 2)]), [BLUE]);
    // A box in another is cut by both.
    let inner = "<div style='margin-left: 40px; height: 50px; overflow: hidden;\
        border-radius: 20px 0 0'><div style='background: blue; height: 90px'>";
    let points = [(42, 2), (60, 25), (77, 47), (42, 47)];
    let style = "overflow: hidden; border-radius: 20px";
    assert_eq!(in_box(style, inner, points), [WHITE, BLUE, WHITE, BLUE]);
}

#[test]
fn text_and_pictures_are_cut_too() {
    // Ink all over the box, but for the corner.
    let text = "<div style='font: 60px/50px Arial; margin: -4px 0 0 -20px'>&#9608;&#9608;&#9608;";
    let picture = draw(&mut load(&format!(
        "<div class=b style='overflow: hidden; border-radius: 25px; color: blue'>{text}"
    )));
    assert_eq!(pixel(&picture, 12, 12), WHITE);
    // A picture is cut to its own corners, inside its border and padding.
    let image = |style: &str| {
        let html = format!("<img class=b src=blue.png style='background: green; {style}'>");
        let picture = draw(&mut load(&html));
        [(2, 2), (7, 7), (40, 25)].map(|(x, y)| pixel(&picture, 10 + x, 10 + y))
    };
    let square = image("");
    let round = image("border-radius: 25px");
    assert_eq!((round[0], round[2]), (WHITE, square[2]));
    assert_eq!(image("border-radius: 18px; padding: 5px")[1], GREEN);
}

#[test]
fn a_background_picture_is_cut_to_the_corners() {
    let colours = |radius: &str| {
        let style = format!("background: url(blue.png) center; border-radius: {radius}");
        in_box(&style, "", [(2, 2), (40, 25), (77, 47)])
    };
    let (square, round) = (colours("0"), colours("25px"));
    assert_eq!(round, [WHITE, square[1], WHITE]);
}

/// A picture of one blue pixel.
const BLUE_PIXEL: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR42mNgYPgPAAEDAQA2dBFAAAAAAElFTkSuQmCC";

#[test]
fn a_background_picture_does_not_show_at_the_outer_edge_of_a_border() {
    // The border covers all of the picture, so it looks the same without one.
    let points: [(usize, usize); 100] = std::array::from_fn(|at| (at % 10, at / 10));
    let corner = |background: &str| {
        let style = format!("border: 10px solid red; border-radius: 10px{background}");
        in_box(&style, "", points)
    };
    assert_eq!(
        corner(&format!("; background: url({BLUE_PIXEL})")),
        corner("")
    );
}

#[test]
fn shared_borders_are_cut_only_to_corners_that_are_round() {
    // The corner, and the middle of the border the cells share with the table's edge.
    let table = |style: &str| {
        let html = format!(
            "<table style='border-collapse: collapse; margin: 10px; {style}'>\
             <tr><td style='width: 60px; height: 40px; border: 8px solid blue'></table>"
        );
        let picture = draw(&mut load(&html));
        [(1, 1), (40, 2)].map(|(x, y)| pixel(&picture, 10 + x, 10 + y))
    };
    assert_eq!(table("overflow: hidden"), [BLUE, BLUE]);
    assert_eq!(table("border-radius: 16px"), [BLUE, BLUE]);
    assert_eq!(
        table("border-radius: 16px; overflow: hidden"),
        [WHITE, BLUE]
    );
    // They are cut inside the table's own border, though the shared one stands for it.
    let own = "border-radius: 16px; overflow: hidden; border: 6px solid red";
    assert_eq!(table(own), [WHITE, WHITE]);
}

#[test]
fn an_element_over_two_lines_is_round_only_where_it_starts_and_ends() {
    let html = "<p style='margin: 0; width: 60px; font: 20px/40px Arial'>\
        <span style='background: blue; color: blue; border-radius: 10px; padding: 8px 0'>aaaa bbbb";
    let picture = draw(&mut load(html));
    // The left edge of the first line, and of the second.
    assert_eq!(pixel(&picture, 1, 2), WHITE);
    assert_eq!(pixel(&picture, 1, 42), BLUE);
    assert_eq!(pixel(&picture, 1, 74), BLUE);
}

#[test]
fn a_click_finds_what_shows_there() {
    let found = |contents: &str, x: f32, y: f32| {
        let mut page = load(contents);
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
        events
            .iter()
            .filter(|event| matches!(event, Event::LinkFollowed { .. }))
            .count()
    };
    let button = "<a href=x><div class=b style='background: blue; border-radius: 25px'></div></a>";
    assert_eq!(
        (found(button, 13.0, 13.0), found(button, 50.0, 35.0)),
        (0, 1)
    );
    let cut = "<div class=b style='overflow: hidden; border-radius: 25px'>\
        <a href=x><div style='height: 90px'></div></a></div>";
    assert_eq!((found(cut, 13.0, 13.0), found(cut, 50.0, 35.0)), (0, 1));
}

#[test]
fn dashes_and_dots_go_round_the_corners() {
    let count = |style: &str| {
        // Along the middle of the top side, between the corners.
        let points: [(usize, usize); 40] = std::array::from_fn(|x| (20 + x, 3));
        let colours = in_box(
            &format!("border: {style} blue; border-radius: 20px"),
            "",
            points,
        );
        colours
            .windows(2)
            .filter(|w| w[0] != BLUE && w[1] == BLUE)
            .count()
    };
    // As many as in Edge: there is one at the start of the side too.
    assert_eq!((count("6px dashed"), count("6px dotted")), (2, 3));
    assert_eq!(count("6px solid"), 0);
}
