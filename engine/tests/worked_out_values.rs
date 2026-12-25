//! Values that a style sheet has the browser work out: `calc()`, `min()`, `max()` and
//! `clamp()`, and variables. What a page makes of them is read from its picture.

use own_engine::{Fonts, Page, Picture, Resources, Viewport};
use std::path::Path;

const WIDTH: u32 = 500;
const HEIGHT: u32 = 300;
const GREEN: [u8; 3] = [0, 128, 0];

fn load(html: &str) -> Page {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(read)),
        ..Resources::default()
    };
    let mut page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
    assert!(page.set_viewport(Viewport {
        width: WIDTH,
        height: HEIGHT,
        scale: 1.0,
    }));
    page
}

fn draw(page: &mut Page) -> Picture {
    let mut picture = Picture::new(WIDTH, HEIGHT).unwrap();
    page.draw(&mut picture).unwrap();
    picture
}

/// Where the green box is, as left, top, width and height, and what the page ignored.
/// Around it is a box of 400 by 200 pixels at the corner of the page.
fn green(css: &str, inside: &str) -> ([u32; 4], Vec<String>) {
    let mut page = load(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }}
         .around {{ position: relative; width: 400px; height: 200px }}
         {css}</style><div class=around>{inside}</div>"
    ));
    let picture = draw(&mut page);
    let is_green = |x: u32, y: u32| {
        let at = ((y * WIDTH + x) * 4) as usize;
        picture.pixels()[at..at + 3] == GREEN
    };
    let points = (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y)));
    let points: Vec<(u32, u32)> = points.filter(|&(x, y)| is_green(x, y)).collect();
    let across = points.iter().map(|point| point.0);
    let down = points.iter().map(|point| point.1);
    let Some((left, top)) = across.clone().min().zip(down.clone().min()) else {
        return ([0; 4], page.ignored());
    };
    let (right, bottom) = (across.max().unwrap() + 1, down.max().unwrap() + 1);
    ([left, top, right - left, bottom - top], page.ignored())
}

/// The green box that `declarations` make of a block 10 pixels tall.
fn block(declarations: &str) -> [u32; 4] {
    let css = format!(".box {{ height: 10px; background: green; {declarations} }}");
    let (place, ignored) = green(&css, "<div class=box></div>");
    assert!(ignored.is_empty(), "{declarations}: {ignored:?}");
    place
}

#[test]
fn sums_of_lengths_and_percentages_size_boxes() {
    // 400 pixels of room: half of it less 20, and so on.
    assert_eq!(block("width: calc(50% - 20px)"), [0, 0, 180, 10]);
    assert_eq!(block("width: calc(100% / 4 + 2 * 1em)"), [0, 0, 132, 10]);
    assert_eq!(block("width: min(100%, 300px)"), [0, 0, 300, 10]);
    assert_eq!(block("width: max(25%, 30px, 5em)"), [0, 0, 100, 10]);
    assert_eq!(block("width: clamp(50px, 10%, 90px)"), [0, 0, 50, 10]);
    assert_eq!(block("width: clamp(50px, 20%, 90px)"), [0, 0, 80, 10]);
    assert_eq!(block("width: clamp(50px, 80%, 90px)"), [0, 0, 90, 10]);
    assert_eq!(block("width: calc(min(50%, 10em) + 1px)"), [0, 0, 161, 10]);
}

/// A picture of one red pixel.
const RED: &str = "data:image/gif;base64,\
    R0lGODlhAQABAIAAAP8AAP///yH5BAAAAAAALAAAAAABAAEAAAICRAEAOw==";

/// A page with one of everything that the properties below change, and what it had ignored.
fn sheet(css: &str) -> (Vec<u8>, Vec<String>) {
    let mut page = load(&format!(
        "<!DOCTYPE html><style>
            body {{ margin: 0; font: 16px/20px 'Liberation Sans' }}
            .around {{ position: relative; width: 400px; height: 200px; background: #eee }}
            .x {{ background: #cdf no-repeat url({RED}) }}
            {css}
        </style><div class=around><div class=x>One two three <b class=y>four</b> five six
        <i class=z>seven</i></div><div class=w><p class=v>eight</p><p class=u>nine</p></div></div>"
    ));
    (draw(&mut page).pixels().to_vec(), page.ignored())
}

#[test]
fn every_property_with_a_length_a_percentage_or_a_number_takes_a_function() {
    let (nothing, _) = sheet("");
    let mut wrong = Vec::new();
    // What is worked out, and the same by hand: 400px is the width of what is around it,
    // 200px its height, and a font 16px.
    for (worked_out, by_hand) in [
        (".x { height: calc(50% - 1em) }", ".x { height: 84px }"),
        (
            ".x { min-height: calc(50% - 1em) }",
            ".x { min-height: 84px }",
        ),
        (
            ".x { max-width: calc(25% + 10px) }",
            ".x { max-width: 110px }",
        ),
        (
            ".x { min-width: calc(100% + 10px) }",
            ".x { min-width: 410px }",
        ),
        (
            ".x { max-height: calc(10% - 5px); overflow: hidden }",
            ".x { max-height: 15px; overflow: hidden }",
        ),
        (
            ".x { margin: calc(1% + 1px) max(2%, 3px) calc(2 * 3px) min(1em, 5%) }",
            ".x { margin: 5px 8px 6px 16px }",
        ),
        (
            ".x { margin-left: calc(-1 * (10px + 1%)) }",
            ".x { margin-left: -14px }",
        ),
        (
            ".x { padding: calc(1% + 1px) calc(.5em) }",
            ".x { padding: 5px 8px }",
        ),
        (
            ".x { border: calc(1px + 2px) solid }",
            ".x { border: 3px solid }",
        ),
        (
            ".x { border-style: solid; border-width: calc(1px * 2) max(1px, .25em) }",
            ".x { border-style: solid; border-width: 2px 4px }",
        ),
        (
            ".x { font-size: calc(100% + 4px) }",
            ".x { font-size: 20px }",
        ),
        (
            ".x { font-size: clamp(1rem, 2em, 24px) }",
            ".x { font-size: 24px }",
        ),
        (
            ".x { font: calc(1em + 2px)/calc(1.5 * 2) 'Liberation Sans' }",
            ".x { font: 18px/3 'Liberation Sans' }",
        ),
        (
            ".y { font-weight: calc(200 * 2) }",
            ".y { font-weight: 400 }",
        ),
        (".x { line-height: calc(1 + 1) }", ".x { line-height: 2 }"),
        (
            ".x { line-height: calc(100% + 8px) }",
            ".x { line-height: 24px }",
        ),
        (
            ".x { letter-spacing: calc(1px + .125em) }",
            ".x { letter-spacing: 3px }",
        ),
        (
            ".x { word-spacing: calc(1em - 6px) }",
            ".x { word-spacing: 10px }",
        ),
        (
            ".x { text-indent: calc(10% + 5px) }",
            ".x { text-indent: 45px }",
        ),
        (
            ".y { vertical-align: calc(50% - 4px) }",
            ".y { vertical-align: 6px }",
        ),
        (
            ".x { position: absolute; top: calc(50% - 10px); left: min(30%, 50px) }",
            ".x { position: absolute; top: 90px; left: 50px }",
        ),
        (
            ".x { position: absolute; right: calc(10% + 1px); bottom: calc(1em / 2) }",
            ".x { position: absolute; right: 41px; bottom: 8px }",
        ),
        (
            ".x { background-position: calc(50% + 0.5px) calc(100% - 2px) }",
            ".x { background-position: 200px 17px }",
        ),
        (".x { opacity: calc(1 / 4) }", ".x { opacity: .25 }"),
        (".x { opacity: calc(20% + 5%) }", ".x { opacity: .25 }"),
        (
            ".x { color: rgb(calc(100 + 50), calc(10 * 2), 0) }",
            ".x { color: rgb(150, 20, 0) }",
        ),
        (
            ".x { color: rgb(0 0 200 / calc(1 / 2)) }",
            ".x { color: rgb(0 0 200 / .5) }",
        ),
        (
            ".w { display: flex; gap: calc(1em + 4%) } .v { flex: calc(1 + 1) calc(3 - 2) calc(10% + 5px) }",
            ".w { display: flex; gap: 32px } .v { flex: 2 1 45px }",
        ),
        (
            ".w { display: flex } .v { order: calc(3 - 1); flex-grow: calc(1 / 2) } .u { order: calc(1) }",
            ".w { display: flex } .v { order: 2; flex-grow: .5 } .u { order: 1 }",
        ),
        (
            ".w { display: grid; grid-template-columns: calc(25% - 1em) minmax(calc(1em * 2), calc(10% + 10px)) }",
            ".w { display: grid; grid-template-columns: 84px 50px }",
        ),
        (
            ".w { display: grid; grid-template-columns: repeat(calc(1 + 1), 90px) } .v { grid-column: calc(1 + 1) }",
            ".w { display: grid; grid-template-columns: repeat(2, 90px) } .v { grid-column: 2 }",
        ),
        (
            ".v { position: relative; z-index: calc(1 + 1); margin: -9px 0; background: red } .u { position: relative; z-index: 1; background: blue }",
            ".v { position: relative; z-index: 2; margin: -9px 0; background: red } .u { position: relative; z-index: 1; background: blue }",
        ),
        (
            ".w { display: table; border-spacing: calc(1px + .25em) 0 } .v { display: table-cell }",
            ".w { display: table; border-spacing: 5px 0 } .v { display: table-cell }",
        ),
        (
            ".x { counter-reset: n calc(3 + 4) } .y::before { content: counter(n) }",
            ".x { counter-reset: n 7 } .y::before { content: counter(n) }",
        ),
    ] {
        let (picture, ignored) = sheet(worked_out);
        if !ignored.is_empty() {
            wrong.push(format!("{worked_out}: ignored {ignored:?}"));
        } else if picture != sheet(by_hand).0 {
            wrong.push(format!("{worked_out}: not as {by_hand}"));
        } else if picture == nothing {
            wrong.push(format!("{by_hand}: shows nothing"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Whether the declaration was ignored for its value.
fn is_ignored(declaration: &str) -> bool {
    let css = format!(".x {{ width: 7px; {declaration} }}");
    !sheet(&css).1.is_empty()
}

#[test]
fn what_no_function_can_be_is_ignored() {
    for declaration in [
        // A sum needs white space, and both sides of one kind.
        "width: calc(1px+2px)",
        "width: calc(1px +2px)",
        "width: calc(1px + 2)",
        "width: calc(1px -2px)",
        "width: calc()",
        "width: calc(1px +)",
        "width: calc(1px 2px)",
        "width: calc(1px, 2px)",
        // A product has one length at most, and nothing is divided by one.
        "width: calc(1px * 1px)",
        "width: calc(1 / 1px)",
        "width: calc(1px / 1px * 1px)",
        "width: min(1px, 2)",
        "width: min()",
        "width: min(1px,)",
        "width: clamp(1px, 2px)",
        "width: clamp(1px, none, 2px)",
        // No length, not even one of 0.
        "width: calc(0)",
        "width: calc(1)",
        "width: calc(1px + 1deg)",
        // No percentages where the property takes none.
        "border: calc(1% + 1px) solid",
        "border-spacing: calc(1% + 1px)",
        "letter-spacing: max(1%, 1px)",
        "word-spacing: calc(1px + 0%)",
        "opacity: calc(1% + 1px)",
        "opacity: calc(1px)",
        "z-index: calc(1px)",
        "order: calc(1%)",
        "font-weight: calc(1px * 400)",
        "color: rgb(calc(1px), 0, 0)",
        // Functions that are not supported.
        "width: calc(sin(1) * 1px)",
        "width: round(1.5px, 1px)",
        "width: calc-size(auto, size)",
        "width: env(safe-area-inset-top, 1px)",
        "width: calc(1vw + 1px)",
    ] {
        assert!(is_ignored(declaration), "{declaration}");
    }
}

#[test]
fn what_is_past_what_a_property_takes_is_cut_to_it() {
    for (worked_out, by_hand) in [
        // Known when it is read, and only when the page is laid out.
        ("height: calc(1px - 10px)", "height: 0"),
        ("height: calc(1% - 10px)", "height: 0"),
        ("padding-left: calc(1% - 10px)", "padding-left: 0"),
        ("line-height: calc(0 - 1)", "line-height: 0"),
        ("font-size: calc(1px - 1em)", "font-size: 0"),
        ("opacity: calc(2 * 3)", "opacity: 1"),
        ("font-weight: calc(1000 * 5)", "font-weight: 900"),
        ("font-weight: calc(-5)", "font-weight: 100"),
        // Whole numbers go to the nearest, and up from the middle.
        ("counter-reset: n calc(2.5)", "counter-reset: n 3"),
        ("counter-reset: n calc(-2.5)", "counter-reset: n -2"),
        ("counter-reset: n calc(1e30)", "counter-reset: n 2147483647"),
        ("counter-reset: n calc(NaN)", "counter-reset: n 0"),
        // Nothing at all is 0, and without end is as far as it goes.
        ("height: calc(NaN * 1px)", "height: 0"),
        ("height: calc(1px * (0 / 0) + 5%)", "height: 0"),
        ("height: max(NaN * 1px, 50%)", "height: 0"),
        ("height: calc(1px / 0)", "height: 9999999px"),
        ("height: calc(1% * infinity)", "height: 9999999px"),
        ("height: max(-infinity * 1px, 40px)", "height: 40px"),
        ("height: calc(1px * pi * 10)", "height: 31.4159px"),
        ("height: calc(1px * e * 10)", "height: 27.18281px"),
        // The least wins over the most, and may be missing like the most.
        ("height: clamp(50px, 60px, 40px)", "height: 50px"),
        ("height: clamp(none, 60px, 40px)", "height: 40px"),
        ("height: clamp(50px, 60px, none)", "height: 60px"),
        // Less than nothing turns the choice around.
        ("height: calc(-1 * min(-10%, -30px))", "height: 30px"),
        ("height: calc(100px - max(20%, 30px))", "height: 60px"),
        (
            "height: calc(2 * (3 + 4) * 1px - (1px + (2px)))",
            "height: 11px",
        ),
        ("height: CALC(1PX + MAX(2px, 3px))", "height: 4px"),
        ("height: calc(/**/10px/**/ + /**/ 5px)", "height: 15px"),
    ] {
        let extra = ".y::before { content: counter(n) }";
        let (picture, ignored) = sheet(&format!(".x {{ {worked_out} }} {extra}"));
        assert!(ignored.is_empty(), "{worked_out}: {ignored:?}");
        let (expected, _) = sheet(&format!(".x {{ {by_hand} }} {extra}"));
        assert!(picture == expected, "{worked_out} is not {by_hand}");
    }
}

#[test]
fn functions_may_be_32_deep_and_what_is_left_of_a_value_is_limited() {
    let nested = |depth: usize| {
        let (open, close) = ("(".repeat(depth - 1), ")".repeat(depth - 1));
        format!("width: calc({open}1px{close})")
    };
    assert!(!is_ignored(&nested(32)));
    assert!(is_ignored(&nested(33)));
    assert!(is_ignored(&nested(100_000)));
    // One sum is the function itself, and one more is each of its choices.
    let choices = |count: usize| format!("width: min({}1%)", "1px,".repeat(count - 1));
    assert!(!is_ignored(&choices(255)));
    assert!(is_ignored(&choices(256)));
    // What is known by then does not count.
    assert!(!is_ignored(&choices(256).replace('%', "px")));
}

/// The numbers are Edge's for the same page, measured on 2026-12-25.
#[test]
fn a_percentage_of_nothing_known_is_as_in_edge() {
    let mut wrong = Vec::new();
    for (html, expected) in [
        (
            r#"<div><div style="background: green; min-height: calc(25px + 50%)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 25],
        ),
        (
            r#"<div><div style="background: green; max-height: calc(25px + 50%)"><div style="height: 90px"></div></div></div>"#,
            [0, 0, 400, 90],
        ),
        (
            r#"<div><div style="background: green; height: calc(25px + 50%)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div style="background: green; float: left"><div style="min-width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 25, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="max-width: calc(25px + 50%)"><div style="width: 90px; height: 5px"></div></div></div>"#,
            [0, 0, 90, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="margin-left: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 26, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="padding-left: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 26, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="text-indent: calc(25px + 50%); font-size: 0"><span style="display: inline-block; width: 7px; height: 5px"></span></div></div>"#,
            [0, 0, 32, 5],
        ),
        (
            r#"<div style="display: flex; flex-direction: column"><div style="background: green; flex-basis: calc(25px + 50%)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div style="background: green; float: left; display: grid; grid-template-columns: 90px 90px; gap: calc(25px + 50%)"><div style="height: 9px"></div><div></div></div>"#,
            [0, 0, 205, 9],
        ),
        (
            r#"<div style="float: left; display: grid; grid-template-columns: 90px 90px; gap: calc(25px + 50%)"><div style="height: 9px"></div><div style="background: green; "></div></div>"#,
            [218, 0, 90, 9],
        ),
        (
            r#"<div style="background: green; display: grid; gap: calc(25px + 50%)"><div style="height: 9px"></div><div style="height: 9px"></div></div>"#,
            [0, 0, 400, 43],
        ),
        (
            r#"<div style="background: green; float: left; display: grid; grid-template-columns: calc(25px + 50%) 90px"><div style="width: 9px; height: 9px"></div><div></div></div>"#,
            [0, 0, 99, 9],
        ),
        (
            r#"<div style="background: green; float: left; display: flex; gap: calc(25px + 50%)"><div style="width: 90px; height: 9px"></div><div style="width: 90px"></div></div>"#,
            [0, 0, 205, 9],
        ),
        (
            r#"<div style="background: green; display: flex; flex-direction: column; gap: calc(25px + 50%)"><div style="height: 9px"></div><div style="height: 9px"></div></div>"#,
            [0, 0, 400, 43],
        ),
        (
            r#"<div style="display: table; width: 200px"><div style="background: green; display: table-cell; width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: fixed"><div style="background: green; display: table-cell; width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="background: green; display: table; width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div>"#,
            [0, 0, 225, 5],
        ),
        (
            r#"<div style="display: table; height: 100px"><div style="display: table-row; height: calc(25px + 50%)"><div style="background: green; display: table-cell"><div style="width: 1px; height: 5px"></div></div></div><div style="display: table-row"><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div></div>"#,
            [0, 0, 1, 50],
        ),
        (
            r#"<div><div style="background: green; position: relative; top: calc(25px + 50%); height: 4px"></div></div>"#,
            [0, 0, 400, 4],
        ),
        (
            r#"<div style="display: flex; flex-wrap: wrap; gap: 10px"><div style="width: calc(50% - 5px); height: 9px"></div><div style="background: green; width: calc(50% - 5px)"></div></div>"#,
            [205, 0, 195, 9],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: auto"><div style="background: green; display: table-cell; min-width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: fixed"><div style="background: green; display: table-cell; min-width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="background: green; display: table; min-width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div>"#,
            [0, 0, 225, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-cell; min-width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-cell; max-width: calc(25px + 50%)"><div style="width: 90px; height: 5px"></div></div></div>"#,
            [0, 0, 90, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-column; width: calc(25px + 50%)"></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: grid"><div style="min-height: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 400, 25],
        ),
        (
            r#"<div style="background: green; display: grid; float: left"><div style="min-width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 25, 5],
        ),
        (
            r#"<div style="background: green; display: grid; grid-template-rows: calc(25px + 50%)"><div><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 400, 5],
        ),
        (
            r#"<div style="background: green; display: flex; float: left"><div style="min-width: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 25, 5],
        ),
        (
            r#"<div style="background: green; display: flex; float: left"><div style="flex-basis: calc(25px + 50%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="height: 80px"><div style="background: green; position: absolute; left: calc(25px + 50%); right: calc(25px + 50%); top: calc(25px + 50%); height: 3px"></div></div>"#,
            [0, 0, 0, 0],
        ),
        (
            r#"<div style="background: green; float: left"><div style="display: inline-block; vertical-align: top; width: calc(25px + 50%); height: 6px"></div></div>"#,
            [0, 0, 0, 0],
        ),
        (
            r#"<div style="background: green; float: left; font-size: 0"><input type=text style="padding: 0; border: 0; width: calc(25px + 50%); height: 6px; vertical-align: top; opacity: 0"></div>"#,
            [0, 0, 169, 6],
        ),
        (
            r#"<div><div style="background: green; min-height: calc(75% - 30px)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div><div style="background: green; max-height: calc(75% - 30px)"><div style="height: 90px"></div></div></div>"#,
            [0, 0, 400, 90],
        ),
        (
            r#"<div><div style="background: green; height: calc(75% - 30px)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div style="background: green; float: left"><div style="min-width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="max-width: calc(75% - 30px)"><div style="width: 90px; height: 5px"></div></div></div>"#,
            [0, 0, 90, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="margin-left: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 0, 0],
        ),
        (
            r#"<div style="background: green; float: left"><div style="padding-left: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="text-indent: calc(75% - 30px); font-size: 0"><span style="display: inline-block; width: 7px; height: 5px"></span></div></div>"#,
            [0, 0, 0, 0],
        ),
        (
            r#"<div style="display: flex; flex-direction: column"><div style="background: green; flex-basis: calc(75% - 30px)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div style="background: green; float: left; display: grid; grid-template-columns: 90px 90px; gap: calc(75% - 30px)"><div style="height: 9px"></div><div></div></div>"#,
            [0, 0, 180, 9],
        ),
        (
            r#"<div style="float: left; display: grid; grid-template-columns: 90px 90px; gap: calc(75% - 30px)"><div style="height: 9px"></div><div style="background: green; "></div></div>"#,
            [195, 0, 90, 9],
        ),
        (
            r#"<div style="background: green; display: grid; gap: calc(75% - 30px)"><div style="height: 9px"></div><div style="height: 9px"></div></div>"#,
            [0, 0, 400, 18],
        ),
        (
            r#"<div style="background: green; float: left; display: grid; grid-template-columns: calc(75% - 30px) 90px"><div style="width: 9px; height: 9px"></div><div></div></div>"#,
            [0, 0, 99, 9],
        ),
        (
            r#"<div style="background: green; float: left; display: flex; gap: calc(75% - 30px)"><div style="width: 90px; height: 9px"></div><div style="width: 90px"></div></div>"#,
            [0, 0, 180, 9],
        ),
        (
            r#"<div style="background: green; display: flex; flex-direction: column; gap: calc(75% - 30px)"><div style="height: 9px"></div><div style="height: 9px"></div></div>"#,
            [0, 0, 400, 18],
        ),
        (
            r#"<div style="display: table; width: 200px"><div style="background: green; display: table-cell; width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: fixed"><div style="background: green; display: table-cell; width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="background: green; display: table; width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div>"#,
            [0, 0, 270, 5],
        ),
        (
            r#"<div style="display: table; height: 100px"><div style="display: table-row; height: calc(75% - 30px)"><div style="background: green; display: table-cell"><div style="width: 1px; height: 5px"></div></div></div><div style="display: table-row"><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div></div>"#,
            [0, 0, 1, 50],
        ),
        (
            r#"<div><div style="background: green; position: relative; top: calc(75% - 30px); height: 4px"></div></div>"#,
            [0, 0, 400, 4],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: auto"><div style="background: green; display: table-cell; min-width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: fixed"><div style="background: green; display: table-cell; min-width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="background: green; display: table; min-width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div>"#,
            [0, 0, 270, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-cell; min-width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-cell; max-width: calc(75% - 30px)"><div style="width: 90px; height: 5px"></div></div></div>"#,
            [0, 0, 90, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-column; width: calc(75% - 30px)"></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: grid"><div style="min-height: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 400, 5],
        ),
        (
            r#"<div style="background: green; display: grid; float: left"><div style="min-width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: grid; grid-template-rows: calc(75% - 30px)"><div><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 400, 5],
        ),
        (
            r#"<div style="background: green; display: flex; float: left"><div style="min-width: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: flex; float: left"><div style="flex-basis: calc(75% - 30px)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="height: 80px"><div style="background: green; position: absolute; left: calc(75% - 30px); right: calc(75% - 30px); top: calc(75% - 30px); height: 3px"></div></div>"#,
            [0, 0, 0, 0],
        ),
        (
            r#"<div style="background: green; float: left"><div style="display: inline-block; vertical-align: top; width: calc(75% - 30px); height: 6px"></div></div>"#,
            [0, 0, 0, 0],
        ),
        (
            r#"<div style="background: green; float: left; font-size: 0"><input type=text style="padding: 0; border: 0; width: calc(75% - 30px); height: 6px; vertical-align: top; opacity: 0"></div>"#,
            [0, 0, 169, 6],
        ),
        (
            r#"<div><div style="background: green; min-height: max(40px, 10%)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 40],
        ),
        (
            r#"<div><div style="background: green; max-height: max(40px, 10%)"><div style="height: 90px"></div></div></div>"#,
            [0, 0, 400, 90],
        ),
        (
            r#"<div><div style="background: green; height: max(40px, 10%)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div style="background: green; float: left"><div style="min-width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 40, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="max-width: max(40px, 10%)"><div style="width: 90px; height: 5px"></div></div></div>"#,
            [0, 0, 90, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="margin-left: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 41, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="padding-left: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 41, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="text-indent: max(40px, 10%); font-size: 0"><span style="display: inline-block; width: 7px; height: 5px"></span></div></div>"#,
            [0, 0, 47, 5],
        ),
        (
            r#"<div style="display: flex; flex-direction: column"><div style="background: green; flex-basis: max(40px, 10%)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div style="background: green; float: left; display: grid; grid-template-columns: 90px 90px; gap: max(40px, 10%)"><div style="height: 9px"></div><div></div></div>"#,
            [0, 0, 220, 9],
        ),
        (
            r#"<div style="float: left; display: grid; grid-template-columns: 90px 90px; gap: max(40px, 10%)"><div style="height: 9px"></div><div style="background: green; "></div></div>"#,
            [130, 0, 90, 9],
        ),
        (
            r#"<div style="background: green; display: grid; gap: max(40px, 10%)"><div style="height: 9px"></div><div style="height: 9px"></div></div>"#,
            [0, 0, 400, 58],
        ),
        (
            r#"<div style="background: green; float: left; display: grid; grid-template-columns: max(40px, 10%) 90px"><div style="width: 9px; height: 9px"></div><div></div></div>"#,
            [0, 0, 99, 9],
        ),
        (
            r#"<div style="background: green; float: left; display: flex; gap: max(40px, 10%)"><div style="width: 90px; height: 9px"></div><div style="width: 90px"></div></div>"#,
            [0, 0, 220, 9],
        ),
        (
            r#"<div style="background: green; display: flex; flex-direction: column; gap: max(40px, 10%)"><div style="height: 9px"></div><div style="height: 9px"></div></div>"#,
            [0, 0, 400, 58],
        ),
        (
            r#"<div style="display: table; width: 200px"><div style="background: green; display: table-cell; width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: fixed"><div style="background: green; display: table-cell; width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="background: green; display: table; width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div>"#,
            [0, 0, 40, 5],
        ),
        (
            r#"<div style="display: table; height: 100px"><div style="display: table-row; height: max(40px, 10%)"><div style="background: green; display: table-cell"><div style="width: 1px; height: 5px"></div></div></div><div style="display: table-row"><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div></div>"#,
            [0, 0, 1, 50],
        ),
        (
            r#"<div><div style="background: green; position: relative; top: max(40px, 10%); height: 4px"></div></div>"#,
            [0, 0, 400, 4],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: auto"><div style="background: green; display: table-cell; min-width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: fixed"><div style="background: green; display: table-cell; min-width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="background: green; display: table; min-width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div>"#,
            [0, 0, 40, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-cell; min-width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-cell; max-width: max(40px, 10%)"><div style="width: 90px; height: 5px"></div></div></div>"#,
            [0, 0, 90, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-column; width: max(40px, 10%)"></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: grid"><div style="min-height: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 400, 40],
        ),
        (
            r#"<div style="background: green; display: grid; float: left"><div style="min-width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 40, 5],
        ),
        (
            r#"<div style="background: green; display: grid; grid-template-rows: max(40px, 10%)"><div><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 400, 5],
        ),
        (
            r#"<div style="background: green; display: flex; float: left"><div style="min-width: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 40, 5],
        ),
        (
            r#"<div style="background: green; display: flex; float: left"><div style="flex-basis: max(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="height: 80px"><div style="background: green; position: absolute; left: max(40px, 10%); right: max(40px, 10%); top: max(40px, 10%); height: 3px"></div></div>"#,
            [40, 40, 320, 3],
        ),
        (
            r#"<div style="background: green; float: left"><div style="display: inline-block; vertical-align: top; width: max(40px, 10%); height: 6px"></div></div>"#,
            [0, 0, 0, 0],
        ),
        (
            r#"<div style="background: green; float: left; font-size: 0"><input type=text style="padding: 0; border: 0; width: max(40px, 10%); height: 6px; vertical-align: top; opacity: 0"></div>"#,
            [0, 0, 169, 6],
        ),
        (
            r#"<div><div style="background: green; min-height: min(40px, 10%)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div><div style="background: green; max-height: min(40px, 10%)"><div style="height: 90px"></div></div></div>"#,
            [0, 0, 400, 90],
        ),
        (
            r#"<div><div style="background: green; height: min(40px, 10%)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div style="background: green; float: left"><div style="min-width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="max-width: min(40px, 10%)"><div style="width: 90px; height: 5px"></div></div></div>"#,
            [0, 0, 90, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="margin-left: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="padding-left: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; float: left"><div style="text-indent: min(40px, 10%); font-size: 0"><span style="display: inline-block; width: 7px; height: 5px"></span></div></div>"#,
            [0, 0, 7, 5],
        ),
        (
            r#"<div style="display: flex; flex-direction: column"><div style="background: green; flex-basis: min(40px, 10%)"><div style="height: 10px"></div></div></div>"#,
            [0, 0, 400, 10],
        ),
        (
            r#"<div style="background: green; float: left; display: grid; grid-template-columns: 90px 90px; gap: min(40px, 10%)"><div style="height: 9px"></div><div></div></div>"#,
            [0, 0, 180, 9],
        ),
        (
            r#"<div style="float: left; display: grid; grid-template-columns: 90px 90px; gap: min(40px, 10%)"><div style="height: 9px"></div><div style="background: green; "></div></div>"#,
            [108, 0, 90, 9],
        ),
        (
            r#"<div style="background: green; display: grid; gap: min(40px, 10%)"><div style="height: 9px"></div><div style="height: 9px"></div></div>"#,
            [0, 0, 400, 18],
        ),
        (
            r#"<div style="background: green; float: left; display: grid; grid-template-columns: min(40px, 10%) 90px"><div style="width: 9px; height: 9px"></div><div></div></div>"#,
            [0, 0, 99, 9],
        ),
        (
            r#"<div style="background: green; float: left; display: flex; gap: min(40px, 10%)"><div style="width: 90px; height: 9px"></div><div style="width: 90px"></div></div>"#,
            [0, 0, 180, 9],
        ),
        (
            r#"<div style="background: green; display: flex; flex-direction: column; gap: min(40px, 10%)"><div style="height: 9px"></div><div style="height: 9px"></div></div>"#,
            [0, 0, 400, 18],
        ),
        (
            r#"<div style="display: table; width: 200px"><div style="background: green; display: table-cell; width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: fixed"><div style="background: green; display: table-cell; width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="background: green; display: table; width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div>"#,
            [0, 0, 40, 5],
        ),
        (
            r#"<div style="display: table; height: 100px"><div style="display: table-row; height: min(40px, 10%)"><div style="background: green; display: table-cell"><div style="width: 1px; height: 5px"></div></div></div><div style="display: table-row"><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div></div>"#,
            [0, 0, 1, 50],
        ),
        (
            r#"<div><div style="background: green; position: relative; top: min(40px, 10%); height: 4px"></div></div>"#,
            [0, 0, 400, 4],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: auto"><div style="background: green; display: table-cell; min-width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="display: table; width: 200px; table-layout: fixed"><div style="background: green; display: table-cell; min-width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 100, 5],
        ),
        (
            r#"<div style="background: green; display: table; min-width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div>"#,
            [0, 0, 40, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-cell; min-width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-cell; max-width: min(40px, 10%)"><div style="width: 90px; height: 5px"></div></div></div>"#,
            [0, 0, 90, 5],
        ),
        (
            r#"<div style="background: green; display: table"><div style="display: table-column; width: min(40px, 10%)"></div><div style="display: table-cell"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: grid"><div style="min-height: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 400, 5],
        ),
        (
            r#"<div style="background: green; display: grid; float: left"><div style="min-width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: grid; grid-template-rows: min(40px, 10%)"><div><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 400, 5],
        ),
        (
            r#"<div style="background: green; display: flex; float: left"><div style="min-width: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="background: green; display: flex; float: left"><div style="flex-basis: min(40px, 10%)"><div style="width: 1px; height: 5px"></div></div></div>"#,
            [0, 0, 1, 5],
        ),
        (
            r#"<div style="height: 80px"><div style="background: green; position: absolute; left: min(40px, 10%); right: min(40px, 10%); top: min(40px, 10%); height: 3px"></div></div>"#,
            [40, 20, 320, 3],
        ),
        (
            r#"<div style="background: green; float: left"><div style="display: inline-block; vertical-align: top; width: min(40px, 10%); height: 6px"></div></div>"#,
            [0, 0, 0, 0],
        ),
        (
            r#"<div style="background: green; float: left; font-size: 0"><input type=text style="padding: 0; border: 0; width: min(40px, 10%); height: 6px; vertical-align: top; opacity: 0"></div>"#,
            [0, 0, 169, 6],
        ),
    ] {
        let (found, ignored) = green("", html);
        assert!(ignored.is_empty(), "{html}: {ignored:?}");
        if found != expected {
            wrong.push(format!("{html}: {found:?}, not {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The same page as [`sheet`] with variables, and what it ignored; both rules by hand.
fn assert_same(css: &str, by_hand: &str) {
    let (picture, ignored) = sheet(css);
    assert!(ignored.is_empty(), "{css}: {ignored:?}");
    assert!(picture == sheet(by_hand).0, "{css} is not {by_hand}");
}

#[test]
fn variables_inherit_and_take_fallbacks() {
    for (css, by_hand) in [
        (
            ":root { --a: red } .y { color: var(--a) }",
            ".y { color: red }",
        ),
        // The nearest one around it, whatever the order of the rules.
        (
            ".y { color: var(--a) } .x { --a: blue } .around { --a: red }",
            ".y { color: blue }",
        ),
        // The more specific rule, the later one, the important one.
        (
            ".x.x { --a: blue } .x { --a: red } .y { color: var(--a) }",
            ".y { color: blue }",
        ),
        (
            ".x { --a: blue !important; --a: red } .y { color: var(--a) }",
            ".y { color: blue }",
        ),
        // Names go by their case, and what they are set to by none but its own.
        (
            ".x { --a: blue; --A: red } .y { color: VAR(--A) }",
            ".y { color: red }",
        ),
        // What stands in for one that is missing.
        (".y { color: var(--a, blue) }", ".y { color: blue }"),
        (
            ".y { color: var(--a, var(--b, blue)) }",
            ".y { color: blue }",
        ),
        (
            ".x { --b: red } .y { color: var(--b, var(--a)) }",
            ".y { color: red }",
        ),
        (
            ".y { font-family: var(--a, 'Liberation Mono', serif) }",
            ".y { font-family: 'Liberation Mono', serif }",
        ),
        // One in another is worked out where that is set.
        (
            ".x { --a: red; --b: var(--a) } .y { --a: blue; color: var(--b) }",
            ".y { color: red }",
        ),
        (
            ".x { --b: var(--a) 20px; --a: 10px } .x { margin: var(--b) }",
            ".x { margin: 10px 20px }",
        ),
        // What can be no variable is missing.
        (".x { width: var(a, 50px) }", ".x { width: 50px }"),
        (".x { width: var(--, 50px) }", ".x { width: 50px }"),
        (
            ".x { --a: 9px; width: var(--a 1, 50px) }",
            ".x { width: 50px }",
        ),
        // Others on the same element see what the word means.
        (
            ".y { --a: var(--n, initial); --b: var(--a, green); color: var(--b) }",
            ".y { color: green }",
        ),
        (
            ".x { --a: green } .y { --a: var(--n, inherit); --b: var(--a); color: var(--b) }",
            ".y { color: green }",
        ),
        // Nothing but the page sets variables, so there is only the one around to go
        // back to.
        (
            ".x { --a: green } .y { --a: red; --a: revert; color: var(--a) }",
            ".y { color: green }",
        ),
        (
            ".x { --a: green } .y { --a: red; --a: REVERT-LAYER; color: var(--a) }",
            ".y { color: green }",
        ),
        (
            ".y { --a: 'x\\d y\\c z' } .y::before { content: var(--a) }",
            ".y::before { content: 'x\\d y\\c z' }",
        ),
        // The words that every property takes, also when they stand in.
        (
            ".x { --a: red } .y { --a: var(--b, initial); color: var(--a, blue) }",
            ".y { color: blue }",
        ),
        (
            ".x { --a: red } .y { --a: var(--b, unset); color: var(--a, blue) }",
            ".y { color: red }",
        ),
        (
            ".x { --a: red } .y { --a: initial; color: var(--a, blue) }",
            ".y { color: blue }",
        ),
        (
            ".x { --a: red } .y { --a: inherit; color: var(--a, blue) }",
            ".y { color: red }",
        ),
        (
            ".x { --a: red } .y { --a: unset; color: var(--a, blue) }",
            ".y { color: red }",
        ),
        (
            ".x { color: red } .y { color: blue; color: var(--a, inherit) }",
            ".x { color: red }",
        ),
        // Parts of a value, and nothing at all.
        (
            ".x { --n: 40; --s: 3px; width: calc(var(--n) * var(--s) + 1%) }",
            ".x { width: 124px }",
        ),
        (
            ".x { --e: ; margin: 5px var(--e) 9px var(--f,) }",
            ".x { margin: 5px 9px }",
        ),
        (
            ".x { --c: 0 100 0 } .y { color: rgb(var(--c) / .5) }",
            ".y { color: rgb(0 100 0 / .5) }",
        ),
        // Shorthands, and what a later longhand changes of them.
        (
            ".x { --b: 3px solid; border: var(--b) blue; border-left-width: 9px }",
            ".x { border: 3px solid blue; border-left-width: 9px }",
        ),
        (
            ".x { --f: bold; font: var(--f) 20px/30px 'Liberation Mono' }",
            ".x { font: bold 20px/30px 'Liberation Mono' }",
        ),
        (
            ".x { --b: green; background: var(--b) }",
            ".x { background: green }",
        ),
        // Generated content has its own.
        (
            ".y { --a: '1' } .y::before { --a: '2'; content: var(--a) } .y::after { content: var(--a) }",
            ".y::before { content: '2' } .y::after { content: '1' }",
        ),
    ] {
        assert_same(css, by_hand);
    }
}

#[test]
fn what_refers_to_itself_in_a_circle_is_missing() {
    // Every rule before the last leaves the variables that it shows green if they are
    // missing, and red if they are anything.
    for (variables, missing, there) in [
        ("--a: var(--a)", "a", ""),
        ("--a: var(--a, red)", "a", ""),
        ("--a: var(--b); --b: var(--a)", "a b", ""),
        (
            "--a: var(--b, red); --b: var(--c, red); --c: var(--a, red)",
            "a b c",
            "",
        ),
        // Two circles with one in common, in every order.
        (
            "--a: var(--b) var(--c); --b: var(--a); --c: var(--a)",
            "a b c",
            "",
        ),
        (
            "--b: var(--a); --c: var(--a); --a: var(--c) var(--b)",
            "a b c",
            "",
        ),
        (
            "--a: var(--b); --b: var(--c) var(--a); --c: var(--b)",
            "a b c",
            "",
        ),
        // Only through the first of them is the second in a circle.
        (
            "--a: var(--b) var(--c); --b: var(--a); --c: var(--b)",
            "a b c",
            "",
        ),
        // Something that leads to a circle is not in it.
        ("--a: var(--a); --b: var(--a, green)", "a", "b"),
        (
            "--b: var(--a, green); --a: var(--c); --c: var(--a)",
            "a c",
            "b",
        ),
        ("--b: var(--a); --a: var(--a)", "a b", ""),
        // What stands in for one that is there makes no circle.
        ("--a: var(--b, var(--a)); --b: green", "", "a b"),
        (
            "--a: var(--b, var(--c)); --b: green; --c: var(--a)",
            "",
            "a b c",
        ),
    ] {
        for name in missing.split_whitespace() {
            let css = format!(
                ".x {{ --a: red; --b: red; --c: red }} .y {{ {variables}; color: var(--{name}, green) }}"
            );
            assert_same(&css, ".y { color: green }");
        }
        for name in there.split_whitespace() {
            let css = format!(".y {{ {variables}; color: var(--{name}, red) }}");
            assert_same(&css, ".y { color: green }");
        }
    }
    // The one around it is no way out.
    assert_same(
        ".x { --a: 1px } .y { --a: calc(var(--a) + 1px); border: var(--a, 4px) solid }",
        ".y { border: 4px solid }",
    );
}

#[test]
fn a_declaration_whose_variables_do_not_fit_is_as_if_unset() {
    for (css, by_hand) in [
        // What was said before it is gone then.
        (
            ".x { color: red } .y { color: blue; color: var(--a) }",
            ".x { color: red }",
        ),
        (".x { width: 50px; width: var(--a) }", ".x { width: auto }"),
        (
            ".x { --a: 1px 2px; width: 50px; width: var(--a) }",
            ".x { width: auto }",
        ),
        (
            ".x { --a: calc(1px * 1px); margin: 9px; margin: 5px var(--a) }",
            ".x { margin: 0 }",
        ),
        (
            ".x { --a: sin(1px); width: var(--a) }",
            ".x { width: auto }",
        ),
        (".x { width: 50px; width: var(a) }", ".x { width: auto }"),
        (".x { width: 50px; width: var(--) }", ".x { width: auto }"),
        (
            ".x { --a: 9px; --b: 9px; width: 50px; width: var(--a --b) }",
            ".x { width: auto }",
        ),
        (
            ".x { --e:; width: 50px; width: var(--e, 9px) }",
            ".x { width: auto }",
        ),
        // One number and one unit are no length, and one name in two parts is none.
        (
            ".x { --n: 9; width: 50px; width: var(--n)px }",
            ".x { width: auto }",
        ),
        (
            ".x { --a: gre; color: red; color: var(--a)en }",
            ".x { color: black }",
        ),
        (
            ".x { --a: -; margin: 9px; margin: var(--a)5px }",
            ".x { margin: 0 }",
        ),
    ] {
        let (picture, ignored) = sheet(css);
        assert_eq!(ignored.len(), 1, "{css}: {ignored:?}");
        assert!(picture == sheet(by_hand).0, "{css} is not {by_hand}");
    }
}

#[test]
fn what_can_be_no_variable_changes_nothing() {
    for declaration in [
        "color: var()",
        "color: var(, blue)",
        "color: var(--a, blue;)",
        "color: var(--a, !)",
        "color: var(--a, ])",
        "color: var(--a) !",
        "columns: var(--a)",
        "--a: ]",
        "--a: a ! b",
        "--a: 'b\n'",
        "--a: url(b c)",
        "--a: var()",
    ] {
        let css =
            format!(".x {{ --a: green; color: green; {declaration}\n}} .y {{ color: var(--a) }}");
        let (picture, ignored) = sheet(&css);
        assert_eq!(ignored.len(), 1, "{css}: {ignored:?}");
        assert!(picture == sheet(".x { color: green }").0, "{css}");
    }
    // These are fine.
    for declaration in [
        "--a: (;!)",
        "--a: { b: c; d: e } f",
        "--1: 0",
        "--a\\20 b: 0",
        "--a: 1 !important",
    ] {
        let (_, ignored) = sheet(&format!(".y {{ {declaration} }}"));
        assert!(ignored.is_empty(), "{declaration}: {ignored:?}");
    }
}

#[test]
fn the_list_of_what_was_ignored_says_what_a_variable_became() {
    let ignored = |css: &str| sheet(css).1;
    assert_eq!(
        ignored(".x { --w: 50vw; width: calc(var(--w) - 1px) }"),
        ["value width: calc(50vw - 1px)"]
    );
    assert_eq!(
        ignored(".x { width: calc(var(--w) + var(--v, 1px)) }"),
        ["value width: calc(var(--w) + var(--v, 1px))"]
    );
    assert_eq!(ignored(".x { columns: var(--w) }"), ["property columns"]);
}

/// What the page ignored, without drawing it.
fn ignored_on(css: &str, inside: &str) -> Vec<String> {
    let html = format!("<!DOCTYPE html><style>{css}</style>{inside}");
    load(&html).ignored()
}

/// `7px` written with so many bytes.
fn seven(bytes: usize) -> String {
    format!("{}7px", "0".repeat(bytes - 3))
}

const KIB: usize = 1024;

#[test]
fn one_value_may_become_64_kib_long() {
    let width = |css: String| {
        let (place, ignored) = green(
            &format!(".box {{ height: 9px; background: green; {css} }}"),
            "<div class=box></div>",
        );
        (place[2], ignored.len())
    };
    let most = 64 * KIB;
    let (fits, longer) = (seven(most), seven(most + 1));
    assert_eq!(width(format!("--a: {fits}; width: var(--a)")), (7, 0));
    assert_eq!(width(format!("--a: {longer}; width: var(--a)")), (400, 1));
    // Written out it may be as long as it likes.
    assert_eq!(width(format!("width: {longer}")), (7, 0));
    // The text around counts too, and so does what stands in.
    let sum = |a: &str| format!("--a: {a}; width: calc(var(--a))");
    assert_eq!(width(sum(&seven(most - 6))), (7, 0));
    assert_eq!(width(sum(&seven(most - 5))), (400, 1));
    assert_eq!(width(format!("width: var(--b,{fits})")), (7, 0));
    assert_eq!(width(format!("width: var(--b,{longer})")), (400, 1));
    // A variable in a variable: past the limit it is missing.
    let nested = |a: &str| format!("--a: {a}; --b: var(--a); width: var(--b, 5px)");
    assert_eq!(width(nested(&fits)), (7, 0));
    assert_eq!(width(nested(&longer)), (5, 1));
}

#[test]
fn all_values_of_a_page_may_become_32_mib_long() {
    // Each element has variables of its own, so that nothing is shared.
    let page = |elements: usize, last: usize| {
        let css = format!(
            ".a {{ --a: {} }} .b {{ --a: {} }} p {{ width: var(--a) }}",
            seven(64 * KIB),
            seven(last)
        );
        let each = (0..elements).map(|at| format!("<p style='--n: {at}'></p>"));
        let each: String = each.collect();
        ignored_on(
            &css,
            &format!("<div class=a>{each}</div><div class=b><p></p></div>"),
        )
    };
    assert!(page(511, 64 * KIB).is_empty());
    assert!(page(512, 3).len() == 1);
    assert!(page(511, 64 * KIB - 1).is_empty());
    // What elements share counts once.
    let css = format!(".a {{ --a: {} }} p {{ width: var(--a) }}", seven(64 * KIB));
    let shared = format!("<div class=a>{}</div>", "<p></p>".repeat(2000));
    assert!(ignored_on(&css, &shared).is_empty());
}

#[test]
fn values_that_double_cost_no_more_than_the_limit() {
    let start = std::time::Instant::now();
    // 2 to the power of 60 bytes, over again on 1,000 elements.
    let doubled: String = (1..60)
        .map(|at| format!("--v{at}: var(--v{0}) var(--v{0});", at - 1))
        .collect();
    let css = format!("p {{ --v0: a; {doubled} width: var(--v59, 7px) }}");
    let each: String = (0..1000)
        .map(|at| format!("<p style='--v0: a{at}'></p>"))
        .collect();
    assert!(!ignored_on(&css, &each).is_empty());
    // Names that lead nowhere add no bytes, and still have an end.
    let empty = "var(--e)".repeat(8000);
    let css = format!("p {{ --e:; --a: {empty}; width: var(--a) }}");
    assert!(!ignored_on(&css, &each.replace("--v0", "--n").repeat(10)).is_empty());
    // Neither do those that lead to something on the same element, also past the limit.
    let empty = "var(--e)".repeat(30_000);
    let all: String = (0..10).map(|at| format!("--a{at}:{empty};")).collect();
    let css = format!("p {{ --e:; {all} }}");
    let ignored = ignored_on(&css, &each.replace("--v0", "--n"));
    assert_eq!(ignored, ["variables past the limit"]);
    // One after the other, far too many to go into each other.
    let chain: String = (1..100_000)
        .map(|at| format!("--v{at}: var(--v{});", at - 1))
        .collect();
    let css = format!("p {{ {chain} --v0: 7px; width: var(--v99999) }}");
    assert!(ignored_on(&css, "<p></p>").is_empty());
    let css = format!("p {{ {chain} --v0: var(--v99999); width: var(--v5, 7px) }}");
    assert!(ignored_on(&css, "<p></p>").is_empty());
    let deep = format!("{}7px{}", "var(--x,".repeat(8000), ")".repeat(8000));
    assert!(ignored_on(&format!("p {{ width: {deep} }}"), "<p></p>").is_empty());
    let took = start.elapsed();
    assert!(took.as_secs() < 60, "{took:?}");
}

#[test]
fn elements_in_each_other_may_have_a_million_variables() {
    // Every other element sets all of them to something else.
    let count = 16 * KIB;
    let all =
        |value: &str| -> String { (0..count).map(|at| format!("--v{at}:{value};")).collect() };
    let css = format!(
        ".a {{ {} }} .b {{ {} }} p {{ width: var(--v7) }}",
        all("7px"),
        all("8px")
    );
    let inside = |elements: usize| {
        let each = ["<div class=a>", "<div class=b>"].into_iter().cycle();
        let each: String = each.take(elements).collect();
        ignored_on(&css, &format!("{each}<p></p>"))
    };
    assert!(inside(64).is_empty());
    assert_eq!(inside(65), ["variables past the limit"]);
}

#[test]
fn sizes_to_work_out_have_a_limit_for_the_page() {
    // Each is another style, with 250 sums that the font has a part in.
    let sums: Vec<String> = (0..250).map(|at| format!("{at}% + 1em")).collect();
    let css = format!("p {{ width: min({}) }}", sums.join(","));
    let each = |count: usize| -> String {
        let each =
            (0..count).map(|at| format!("<p style='font-size:{}px'></p>", 10.0 + at as f32 / 64.0));
        each.collect()
    };
    assert!(ignored_on(&css, &each(1000)).is_empty());
    assert_eq!(
        ignored_on(&css, &each(3000)),
        ["sizes to work out past the limit"]
    );
}

#[test]
fn many_variables_on_many_elements_have_an_end() {
    // Each element has one more than the 20,000 of the rule, so none is like another.
    let all: String = (0..20_000).map(|at| format!("--v{at}:7px;")).collect();
    let css = format!("p {{ {all} width: var(--v7) }}");
    let each = |count: usize| -> String {
        let each = (0..count).map(|at| format!("<p style='--n:{at}'></p>"));
        each.collect()
    };
    assert!(ignored_on(&css, &each(200)).is_empty());
    let ignored = ignored_on(&css, &each(500));
    assert!(
        ignored.contains(&"variables past the limit".to_owned()),
        "{ignored:?}"
    );
}

#[test]
fn long_products_and_sums_take_no_longer_than_their_text() {
    let start = std::time::Instant::now();
    let many = format!("min(1em{})", ",1%".repeat(250));
    // About 110 KB, and each factor used to go through all 250.
    let product = format!("calc({many}{})", "*2".repeat(50_000));
    let sum = format!("calc({many}{})", " + 1%".repeat(20_000));
    for value in [&product, &sum] {
        let css = format!("p {{ width: {value} }}");
        assert!(ignored_on(&css, "<p></p>").is_empty());
    }
    // Too many sums are found out before anything is done with them.
    let far_more = format!("min(1em{})", ",1%".repeat(15_000));
    let product = format!("calc({far_more}{})", "*2".repeat(20_000));
    let sum = format!("calc(1px{})", format!(" + {many}").repeat(2000));
    for value in [product, sum] {
        let css = format!("p {{ width: {value} }}");
        assert_eq!(ignored_on(&css, "<p></p>").len(), 1);
    }
    let took = start.elapsed();
    assert!(took.as_secs() < 20, "{took:?}");
    // The factors in one go are the same as one after the other.
    for (value, by_hand) in [
        ("calc(min(1em, 100%) * 2 / 4 * -1 * -3)", "24px"),
        ("calc(2 * max(1em, 1%) / 2 * 3)", "48px"),
        ("calc(8 / 4 / 2 * 1em)", "16px"),
    ] {
        let css = |value: &str| format!(".x {{ width: {value} }}");
        assert_same(&css(value), &css(by_hand));
    }
}

#[test]
fn what_values_become_has_a_limit_for_the_page() {
    // 64 KiB of tracks, read again for each element, as each has its own variables.
    let page = |property: &str, value: &str, elements: usize| {
        let css = format!("body {{ --t: {value} }} p, p::before {{ {property}: var(--t) }}");
        let each = (0..elements).map(|at| format!("<p style='--n:{at}'></p>"));
        ignored_on(&css, &each.collect::<String>())
    };
    let many = |one: &str| one.repeat(64 * KIB / one.len() - 1);
    for (property, value) in [
        ("grid-template-columns", many("0 ")),
        ("grid-auto-rows", many("min(1%,1em) ")),
        ("content", many("'' ")),
        ("quotes", many("'' '' ")),
    ] {
        assert!(page(property, &value, 2).is_empty(), "{property}");
        let ignored = page(property, &value, 200);
        assert_eq!(ignored, [format!("value {property}: var(--t)")]);
    }
}
