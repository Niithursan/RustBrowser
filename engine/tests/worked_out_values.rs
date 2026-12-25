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
