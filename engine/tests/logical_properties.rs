//! Logical properties through the engine's public calls. Text goes from left to right
//! and down in every page, so each of them is another name for a side.

use own_engine::{Drawn, Fonts, Page, Picture, Resources, Viewport};
use std::path::Path;

const SIZE: u32 = 200;

/// Draws a box in `style` inside another one, with nothing on the ignored list.
fn drawn(style: &str) -> Vec<u8> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(|name| std::fs::read(dir.join(name)).unwrap())),
        style_sheets: vec![],
        images: vec![],
    };
    let html = format!(
        "<!DOCTYPE html><style>body {{ margin: 20px }}\
         #around {{ display: flow-root; position: relative; width: 150px; height: 120px; background: silver }}\
         #it {{ background: green; {style} }}</style>\
         <div id=around><div id=it><div style='background: yellow'>words in it</div></div>after"
    );
    let mut page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
    assert!(page.set_viewport(Viewport {
        width: SIZE,
        height: SIZE,
        scale: 1.0,
        scrollbar: 0
    }));
    let mut picture = Picture::new(SIZE, SIZE).unwrap();
    assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
    assert_eq!(page.ignored(), [""; 0], "{style}");
    picture.pixels().to_vec()
}

/// Checks that each pair shows the same, and something else than without it.
fn same(pairs: &[(&str, &str)]) {
    let plain = drawn("");
    for (logical, physical) in pairs {
        let expected = drawn(physical);
        assert!(expected != plain, "{physical} shows nothing");
        assert!(drawn(logical) == expected, "{logical} is not {physical}");
    }
}

#[test]
fn each_is_the_side_or_size_it_stands_for() {
    same(&[
        ("inline-size: 70px", "width: 70px"),
        ("block-size: 70px", "height: 70px"),
        ("min-block-size: 70px", "min-height: 70px"),
        ("max-inline-size: 70px", "max-width: 70px"),
        (
            "inline-size: 9px; min-inline-size: 50%",
            "width: 9px; min-width: 50%",
        ),
        (
            "block-size: 90px; max-block-size: 50px",
            "height: 90px; max-height: 50px",
        ),
        ("margin-block-start: 7px", "margin-top: 7px"),
        ("margin-block-end: 7px", "margin-bottom: 7px"),
        ("margin-inline-start: 10%", "margin-left: 10%"),
        ("margin-inline-end: 7px", "margin-right: 7px"),
        ("margin-block: 7px 3px", "margin: 7px 0 3px"),
        (
            "width: 50px; margin-inline: auto",
            "width: 50px; margin: 0 auto",
        ),
        ("margin-inline: 7px 3px", "margin: 0 3px 0 7px"),
        ("padding-block-start: 7px", "padding-top: 7px"),
        ("padding-block-end: 7px", "padding-bottom: 7px"),
        ("padding-inline-start: 7px", "padding-left: 7px"),
        ("padding-inline-end: 7px", "padding-right: 7px"),
        ("padding-block: 7px", "padding: 7px 0"),
        (
            "padding-inline: 1px calc(5% + 2px)",
            "padding: 0 calc(5% + 2px) 0 1px",
        ),
        ("-webkit-margin-before: 7px", "margin-top: 7px"),
        ("-webkit-padding-start: 7px", "padding-left: 7px"),
    ]);
}

#[test]
fn borders_have_logical_sides_too() {
    same(&[
        (
            "border-block-start: 3px solid red",
            "border-top: 3px solid red",
        ),
        (
            "border-block-end: 3px solid red",
            "border-bottom: 3px solid red",
        ),
        (
            "border-inline-start: 3px solid red",
            "border-left: 3px solid red",
        ),
        (
            "border-inline-end: 3px solid red",
            "border-right: 3px solid red",
        ),
        (
            "border-block: 3px solid red",
            "border: solid red; border-width: 3px 0",
        ),
        (
            "border-inline: 3px solid red",
            "border: solid red; border-width: 0 3px",
        ),
        (
            "border: solid red; border-block-width: 1px 4px; border-inline-width: 6px",
            "border: solid red; border-width: 1px 6px 4px",
        ),
        (
            "border: 4px solid; border-block-color: red; border-inline-color: blue lime",
            "border: 4px solid; border-color: red lime red blue",
        ),
        (
            "border: 4px red; border-inline-style: solid double; border-block-end-style: solid",
            "border: 4px red; border-style: none double solid solid",
        ),
        (
            "border: 4px solid; border-inline-start-color: red; border-block-start-width: 9px",
            "border: 4px solid; border-left-color: red; border-top-width: 9px",
        ),
    ]);
}

#[test]
fn a_positioned_box_has_logical_offsets() {
    same(&[
        (
            "position: absolute; inset: 9px",
            "position: absolute; top: 9px; right: 9px; bottom: 9px; left: 9px",
        ),
        (
            "position: absolute; inset: 1px 2px 30% 4px",
            "position: absolute; top: 1px; right: 2px; bottom: 30%; left: 4px",
        ),
        (
            "position: absolute; inset: auto 0 0 auto",
            "position: absolute; right: 0; bottom: 0",
        ),
        (
            "position: relative; inset-block-start: 9px",
            "position: relative; top: 9px",
        ),
        (
            "position: relative; inset-inline-start: 9px",
            "position: relative; left: 9px",
        ),
        (
            "position: absolute; inset-block: 9px 5px; inset-inline-end: 3px",
            "position: absolute; top: 9px; bottom: 5px; right: 3px",
        ),
        (
            "position: absolute; inset-block-end: 9px; inset-inline: 3px",
            "position: absolute; bottom: 9px; left: 3px; right: 3px",
        ),
    ]);
}

#[test]
fn floats_can_go_to_logical_sides() {
    same(&[
        ("float: inline-start", "float: left"),
        ("float: inline-end", "float: right"),
    ]);
    // The words after the box go below it.
    let beside = "float: left; height: 40px } #around::after { content: 'below'; display: block; ";
    same(&[
        (
            &format!("{beside} clear: inline-start"),
            &format!("{beside} clear: left"),
        ),
        (
            &format!("{beside} clear: inline-end"),
            &format!("{beside} clear: right"),
        ),
    ]);
}

/// Whichever is written last or in the rule that counts more wins, under either name.
#[test]
fn logical_and_physical_names_take_turns_in_the_cascade() {
    same(&[
        (
            "margin-left: 9px; margin-inline-start: 30px",
            "margin-left: 30px",
        ),
        (
            "margin-inline-start: 30px; margin-left: 9px",
            "margin-left: 9px",
        ),
        ("margin: 9px; margin-block: 30px", "margin: 30px 9px"),
        ("margin-block: 30px; margin: 9px", "margin: 9px"),
        ("inline-size: 50px; width: 90px", "width: 90px"),
        ("inline-size: 50px !important; width: 90px", "width: 50px"),
        (
            "width: 50px } div#it { inline-size: 90px } #it { width: 60px",
            "width: 90px",
        ),
        (
            "--by: 12px; padding-inline: var(--by) 0",
            "padding-left: 12px",
        ),
        ("padding: 9px; padding-inline: initial", "padding: 9px 0"),
        (
            "border: 5px solid red; border-block: none",
            "border: 5px solid red; border-width: 0 5px",
        ),
    ]);
}

#[test]
fn what_is_not_valid_is_on_the_ignored_list() {
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(|_| Vec::new())),
        style_sheets: vec![],
        images: vec![],
    };
    let html = "<style>p { margin-block: 1px 2px 3px; padding-inline: auto; inset: 1px solid;\
        border-inline-width: 5%; margin-block-top: 1px; inline-size: none }</style><p>";
    let page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
    assert_eq!(
        page.ignored(),
        [
            "property margin-block-top",
            "value border-inline-width: 5%",
            "value inline-size: none",
            "value inset: 1px solid",
            "value margin-block: 1px 2px 3px",
            "value padding-inline: auto",
        ]
    );
}
