//! Going to a section of a page that is there already. The positions were measured in
//! Edge with the same pages, in an area of 800 by 600 pixels with scrollbars of 15.

use own_engine::{Event, Fonts, Input, Page, Picture, Resources, Viewport};
use std::path::Path;

const AREA: Viewport = Viewport {
    width: 800,
    height: 600,
    scale: 1.0,
    scrollbar: 15,
};
/// Where a page is scrolled to before it goes to a section that Edge was asked for there.
const ELSEWHERE: [f32; 2] = [700.0, 500.0];

fn load(html: &str) -> Page {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name| std::fs::read(folder.join(name)).unwrap();
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(read)),
        style_sheets: vec![],
        images: vec![],
    };
    let html = format!(
        "<!DOCTYPE html><meta charset=utf-8>
        <style>body {{ margin: 0; font: 16px/20px Arial }}</style><body>{html}"
    );
    let mut page = Page::load(html.as_bytes(), "https://a.example/page", resources);
    assert!(page.set_viewport(AREA));
    let mut picture = Picture::new(AREA.width, AREA.height).unwrap();
    page.draw(&mut picture).unwrap();
    while page.next_event().is_some() {}
    page
}

/// Where a page of this, with room above and below, is after it went to `fragment`.
fn went(html: &str, fragment: &str, from: [f32; 2]) -> [f32; 2] {
    let mut page = load(&format!(
        "<div style='height: 1000px'></div>{html}<div style='height: 3000px; width: 3000px'></div>"
    ));
    let [x, y] = from;
    page.input(Input::Wheel { x, y });
    page.go_to(&format!("https://a.example/page{fragment}"), None)
        .unwrap()
}

#[test]
fn a_section_is_found_where_edge_finds_it() {
    const LINES: &str = "<p style='margin: 0; font: 16px/40px Arial'>";
    let lines = |html: &str| format!("{LINES}{html}</p>");
    let cases: &[(&str, String, f32)] = &[
        (
            "a block",
            "<h2 id=x style='margin: 20px 0'>t</h2>".into(),
            1020.0,
        ),
        (
            "a footnote's mark",
            lines("a<br>b <sup id=x>1</sup>"),
            1052.0,
        ),
        ("a word", lines("a<br>b <span id=x>1</span>"), 1051.0),
        (
            "a word with a border",
            lines("a <span id=x style='padding: 5px; border: 3px solid'>1</span>"),
            1003.0,
        ),
        (
            "a named anchor in a heading",
            "<h2 style='margin: 20px 0; font: 24px/30px Arial'><a name=x></a>t</h2>".into(),
            1021.0,
        ),
        (
            "an empty anchor before a block",
            "<a name=x></a><div style='height: 20px'>t</div>".into(),
            1000.0,
        ),
        (
            "an empty anchor in a paragraph of its own",
            "<p style='margin: 16px 0'><a id=x></a></p><p style='margin: 16px 0'>t</p>".into(),
            1016.0,
        ),
        (
            "an empty block",
            "<div id=x></div><p style='margin: 30px 0'>t</p>".into(),
            1000.0,
        ),
        (
            "a hidden block that keeps its room",
            "<div id=x style='visibility: hidden'>z</div>".into(),
            1000.0,
        ),
        (
            "an anchor around a block",
            "<a id=x><div style='height: 70px'>t</div></a>".into(),
            1000.0,
        ),
        (
            "an anchor with text before a block in it",
            "<span id=x>k<div style='height: 70px'>t</div></span>".into(),
            1001.0,
        ),
        (
            "a picture",
            lines("a <img id=x width=10 height=10>"),
            1015.0,
        ),
        (
            "a row",
            "<table cellspacing=0><tr><td>1<tr id=x><td>2</table>".into(),
            1022.0,
        ),
        (
            "a group of rows",
            "<table cellspacing=0><tr><td>1<tbody id=x><tr><td>2</table>".into(),
            1022.0,
        ),
        (
            "an ID counts more than a name before it",
            "<a name=x>1</a><div style='height: 100px'></div><p id=x>t</p>".into(),
            1136.0,
        ),
        (
            "out of the flow",
            "<p id=x style='position: absolute; top: 444px; margin: 0'>t</p>".into(),
            444.0,
        ),
        (
            "moved",
            "<p id=x style='margin: 0; transform: translateY(-200px)'>t</p>".into(),
            800.0,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, html, edge) in cases {
        let [x, y] = went(html, "#x", [0.0; 2]);
        // Letters are placed a fraction of a pixel differently.
        if x != 0.0 || (y - edge).abs() > 1.0 {
            wrong.push(format!("{what}: {x}, {y} instead of {edge}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Edge goes to 1050 here, below the first margin alone. We go to what comes next, which is
/// below the larger of both.
#[test]
fn an_empty_anchor_between_margins_is_where_the_next_block_is() {
    let html = "<p style='margin: 0 0 30px'>q</p><a name=x></a>
        <h2 style='margin: 50px 0; font: 24px/30px Arial'>t</h2>";
    assert_eq!(went(html, "#x", [0.0; 2]), [0.0, 1070.0]);
}

/// Nothing comes after it.
#[test]
fn an_empty_anchor_at_the_end_is_the_end_of_the_page() {
    let mut page = load("<div style='height: 2000px'></div><a name=x></a>");
    let there = page.go_to("https://a.example/page#x", None).unwrap();
    assert_eq!(there, [0.0, 1400.0]);
}

#[test]
fn names_are_compared_as_the_standard_says() {
    let there = |html: &str, fragment: &str| went(html, fragment, [0.0; 2])[1];
    assert_eq!(
        there("<p id='\u{e9} \u{fc}'>t</p>", "#%C3%A9%20%C3%BC"),
        1016.0
    );
    assert_eq!(
        there("<a name='\u{65e5}'><p>t</p></a>", "#%E6%97%A5"),
        1016.0
    );
    // As it is written counts more than what it stands for.
    let both = "<p id='a b'>t</p><div style='height: 100px'></div><p id='a%20b'>t</p>";
    assert_eq!(there(both, "#a%20b"), 1168.0);
    // What is no text is read with a replacement character.
    assert_eq!(there("<p id='a\u{fffd}b'>t</p>", "#a%FFb"), 1016.0);
    // A section may have the name of the page's top.
    assert_eq!(there("<p id=top>t</p>", "#top"), 1016.0);
}

#[test]
fn the_top_is_gone_to_by_no_name_and_by_its_own() {
    for fragment in ["", "#", "#top", "#TOP", "#%74op"] {
        assert_eq!(went("", fragment, ELSEWHERE), [0.0; 2], "{fragment}");
    }
    assert_eq!(went("<p id=TOP>t</p>", "#top", ELSEWHERE), [0.0; 2]);
}

#[test]
fn a_page_stays_where_it_is_without_the_section() {
    let cases = [
        "",
        "<div id=x style='display: none'>z</div><p>t</p>",
        // The first with the name counts, also if it does not show.
        "<div id=x style='display: none'>z</div><p>t</p><a name=x>k</a>",
        "<div style='display: none'><b id=x>z</b></div><p>t</p>",
        "<select><option id=x>1</select>",
        "<div name=x>1</div>",
        "<a name=X>1</a>",
        "<map name=x><area name=x></map>",
        "<p id=x style='position: fixed; top: 50px; margin: 0'>t</p>",
        "<p id='\u{feff}x'>t</p>",
    ];
    for html in cases {
        assert_eq!(went(html, "#x", ELSEWHERE), ELSEWHERE, "{html}");
    }
}

#[test]
fn sideways_a_page_goes_only_as_far_as_it_takes() {
    let cases = [
        ("margin: 0 0 0 2500px; width: 100px", [0.0; 2], 1815.0),
        ("margin: 0 0 0 1500px; width: 1200px", [0.0; 2], 1500.0),
        ("margin: 0; width: 100px", ELSEWHERE, 0.0),
        ("margin: 0; width: 3000px", ELSEWHERE, 700.0),
        ("margin: 0; width: 900px", ELSEWHERE, 115.0),
    ];
    for (style, from, edge) in cases {
        let html = format!("<p id=x style='{style}'>t</p>");
        assert_eq!(went(&html, "#x", from), [edge, 1000.0], "{style}");
    }
}

#[test]
fn a_page_goes_back_to_a_position_and_says_where_it_is_only_once() {
    let mut page =
        load("<div style='height: 1000px'></div><p id=x>t</p><div style='height: 3000px'></div>");
    let section = "https://a.example/page#x";
    assert_eq!(page.go_to(section, None), Some([0.0, 1016.0]));
    assert_eq!(page.next_event(), None);
    // The position counts more than the section.
    assert_eq!(page.go_to(section, Some([0.0, 300.0])), Some([0.0, 300.0]));
    // As far as the page reaches.
    let [_, end] = page.go_to(section, Some([0.0, 90000.0])).unwrap();
    assert!((3000.0..5000.0).contains(&end), "{end}");
    assert_eq!(page.next_event(), None);
    let up = page.input(Input::Wheel { x: 0.0, y: -10.0 });
    assert_eq!(
        up,
        [Event::Scrolled {
            x: 0.0,
            y: end - 10.0
        }]
    );
}

/// `scroll-margin-top` keeps room above a section, as Wikipedia does for a header that stays
/// at the top. Edge gave these with the block at 1000.
#[test]
fn a_section_says_how_much_room_it_has_above() {
    let cases = [
        ("#x { scroll-margin-top: 75px }", 925.0),
        ("#x { scroll-margin: 75px 9px }", 925.0),
        ("#x { scroll-margin-block: 75px 9px }", 925.0),
        (
            "#x { scroll-margin-block-start: 2em; font-size: 20px }",
            960.0,
        ),
        ("#x { scroll-margin-top: -30px }", 1030.0),
        ("#x { scroll-margin-top: 10% }", 1000.0),
        ("#x { scroll-margin-top: calc(10% + 75px) }", 1000.0),
        ("#x { scroll-margin-top: calc(70px + 5px) }", 925.0),
        ("#x { scroll-margin-top: 1100px }", 0.0),
        ("div { scroll-margin-top: 75px }", 1000.0),
    ];
    for (rules, edge) in cases {
        let html = format!("<style>{rules}</style><h2 id=x style='margin: 0'>t</h2>");
        assert_eq!(went(&html, "#x", [0.0; 2]), [0.0, edge], "{rules}");
    }
}

/// A menu that stays at the top, as lwn.net has after its first anchor.
#[test]
fn an_empty_anchor_is_not_where_a_box_out_of_the_flow_is() {
    for menu in ["fixed; top: 0", "absolute; top: 1900px", "absolute"] {
        let html = format!(
            "<a name=x></a><div style='position: {menu}'><p>menu</div><p style='margin: 0'>t"
        );
        assert_eq!(went(&html, "#x", [0.0, 300.0]), [0.0, 1000.0], "{menu}");
    }
}
