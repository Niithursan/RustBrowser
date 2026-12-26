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
        images: vec![],
    };
    let html = format!("{STYLE}{contents}");
    let mut page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
    assert!(page.set_viewport(Viewport {
        width: 200,
        height: 100,
        scale: 1.0,
        scrollbar: 0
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

/// It stays where it is in the page, so its offsets say nothing, but the rest of what a
/// position does it does, as in Edge.
#[test]
fn a_sticky_box_does_not_move_but_holds_and_orders_what_is_in_it() {
    for sticky in ["sticky", "-webkit-sticky"] {
        let style = format!("position: {sticky}; top: 20px; left: 20px");
        let red = |more: &str| format!("<div class=r style='{style}; {more}'></div>");
        let below = "<div class='g up'></div>";
        // It is over what has no position, and `z-index` holds.
        assert_eq!(overlap(&format!("{}{below}", red(""))), RED);
        let below = "<div class='g up' style='position: relative; z-index: 1'></div>";
        assert_eq!(overlap(&format!("{}{below}", red(""))), GREEN);
        assert_eq!(overlap(&format!("{}{below}", red("z-index: 2"))), RED);
        // What is in it never gets over something above it.
        let within = "<div class=r style='position: relative; z-index: 9'></div>";
        let around = format!("<div style='height: 40px; {style}'>{within}</div>");
        assert_eq!(overlap(&format!("{around}{below}")), GREEN);
        // Its own place is what `absolute` counts from.
        let around = format!("<div class=r style='margin: 20px; {style}'><div class='b a'>");
        assert_eq!(colours(&around, [(5, 5), (25, 25)]), [WHITE, BLUE]);
    }
}

#[test]
fn flex_items_are_painted_in_their_order_and_by_z_index() {
    let flex = |first: &str, second: &str| {
        overlap(&format!(
            "<div style='display: flex'><div class=r style='flex: none; {first}'></div>\
             <div class=g style='flex: none; margin: 10px 0 0 -40px; {second}'></div></div>"
        ))
    };
    assert_eq!(flex("", ""), GREEN);
    // No position is needed for that.
    assert_eq!(flex("z-index: 1", ""), RED);
    assert_eq!(flex("z-index: 1", "z-index: 1"), GREEN);
    assert_eq!(flex("position: relative", ""), RED);
    // The one that comes last in `order` is on top, also of one with a position.
    let ordered = "<div style='display: flex; width: 90px'>\
        <div class=r style='flex: none; order: 1; margin: 10px 0 0 -40px'></div>\
        <div class=g style='flex: none'></div></div>";
    assert_eq!(overlap(ordered), RED);
    let positioned = ordered.replace("flex: none", "position: relative; flex: none");
    assert_eq!(overlap(&positioned), RED);
}

#[test]
fn grid_items_are_painted_in_their_order_and_by_z_index() {
    let grid = |first: &str, second: &str| {
        overlap(&format!(
            "<div style='display: grid'><div class=r style='grid-area: 1 / 1; {first}'></div>\
             <div class=g style='grid-area: 1 / 1; margin: 10px 0 0 10px; {second}'></div></div>"
        ))
    };
    assert_eq!(grid("", ""), GREEN);
    assert_eq!(grid("z-index: 1", ""), RED);
    assert_eq!(grid("z-index: 1", "z-index: 1"), GREEN);
    assert_eq!(grid("order: 1", ""), RED);
    assert_eq!(grid("order: 1", "position: relative"), GREEN);
}

/// A table of two cells of 40 by 40 pixels without gaps, the first at the corner.
fn table(style: &str, inside: &str) -> String {
    format!(
        "<style>table {{ border-spacing: 0 }} td {{ width: 40px; height: 40px; padding: 0 }}\
         {style}</style><table>{inside}<td id=c><td></table>"
    )
}

#[test]
fn backgrounds_of_a_table_are_behind_each_other_in_the_order_of_its_parts() {
    // Behind a cell, from the back: table, column group, column, row group, row.
    let parts = "<colgroup id=g><col id=o></colgroup><tbody id=b><tr id=r>";
    let order = ["table", "#g", "#o", "#b", "#r", "#c"];
    for pair in order.windows(2) {
        let style = format!(
            "{} {{ background: red }} {} {{ background: green }}",
            pair[0], pair[1]
        );
        assert_eq!(overlap(&table(&style, parts)), GREEN, "{pair:?}");
    }
    // What is behind a column shows only in its cells, a row's in all of them.
    let inside = [(20, 20), (60, 20)];
    let column = table("#o { background: green }", parts);
    assert_eq!(colours(&column, inside), [GREEN, WHITE]);
    let row = table("#r { background: green }", parts);
    assert_eq!(colours(&row, inside), [GREEN, GREEN]);
    // Not in the gaps between them.
    let apart = table(
        "table { border-spacing: 20px } #r { background: green }",
        parts,
    );
    assert_eq!(colours(&apart, [(30, 30), (70, 30)]), [GREEN, WHITE]);
}

#[test]
fn what_is_behind_a_cell_is_painted_with_its_row() {
    // It moves with the cell, but has no part in where that is painted or how opaque
    // it is.
    let inside = [(20, 20), (60, 20)];
    let layered = |style: &str| {
        let style = format!("tr {{ background: green }} #c {{ {style} }}");
        colours(&table(&style, "<tr>"), inside)
    };
    let under = "position: relative; z-index: -1; background: red";
    assert_eq!(layered(under), [GREEN, GREEN]);
    assert_eq!(layered("opacity: 0; background: red"), [GREEN, GREEN]);
    assert_eq!(layered("position: relative; top: 60px"), [WHITE, GREEN]);
    assert_eq!(layered("visibility: hidden"), [WHITE, GREEN]);
}

#[test]
fn a_table_cuts_its_contents_at_its_borders_unless_it_has_a_caption() {
    let page = |caption: &str| {
        format!(
            "<style>table {{ overflow: hidden; border: 10px solid green; border-spacing: 0 }}\
             td, caption {{ padding: 0; height: 40px }}\
             div {{ width: 80px; height: 40px; margin: 0 -20px; background: red }}</style>\
             <table>{caption}<tr><td><div></div></table>"
        )
    };
    assert_eq!(colours(&page(""), [(5, 30), (15, 30)]), [GREEN, RED]);
    let around = colours(&page("<caption></caption>"), [(5, 70), (15, 70)]);
    assert_eq!(around, [RED, RED]);
}

#[test]
fn shared_borders_are_over_the_backgrounds_on_both_sides() {
    let style = "table { border-collapse: collapse } td { background: red }\
        #c { border-right: 10px solid green }";
    let points = [(20, 20), (43, 20), (48, 20), (60, 20)];
    assert_eq!(
        colours(&table(style, "<tr>"), points),
        [RED, GREEN, GREEN, RED]
    );
}

#[test]
fn an_empty_cell_can_leave_its_background_out() {
    let style = "td { background: red; empty-cells: hide }";
    assert_eq!(overlap(&table(style, "<tr>")), WHITE);
    let shared = format!("{style} table {{ border-collapse: collapse }}");
    assert_eq!(overlap(&table(&shared, "<tr>")), RED);
}

#[test]
fn a_click_finds_what_is_in_a_cell() {
    let mut page = load(
        "<table style='border-spacing: 0; height: 60px'><tr><td style='padding: 0 0 0 50px'>\
         <a href='rust-browser:test/y'>link</a></table>",
    );
    let at = (55.0, 30.0);
    page.input(Input::PointerPressed {
        x: at.0,
        y: at.1,
        clicks: 1,
        shift: false,
    });
    let events = page.input(Input::PointerReleased {
        x: at.0,
        y: at.1,
        control: false,
    });
    let followed = Event::LinkFollowed {
        address: "rust-browser:test/y".to_owned(),
        opens: own_engine::Opens::Here,
    };
    assert_eq!(events, [followed]);
}

#[test]
fn order_moves_nothing_outside_its_flex_container() {
    // The layer of an inline element that holds only a block.
    let page =
        "<span style='position: relative'><div class=r></div></span><div class='g up p'></div>";
    let ordered = "<div style='display: flex'><p style='order: 1'></p><p></p></div>";
    assert_eq!(overlap(page), GREEN);
    assert_eq!(overlap(&format!("{page}{ordered}")), GREEN);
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
        scale: 1.0,
        scrollbar: 0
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
        page.input(Input::Wheel { x: 0.0, y: 60.0 }),
        [Event::Scrolled { x: 0.0, y: 60.0 }]
    );
    let after = draw(&mut page);
    assert_eq!(pixel(&after, 10, 2), BLUE);
    assert_eq!(pixel(&after, 10, 20), GREEN);
    assert_eq!(pixel(&after, 10, 50), BLUE);
}

#[test]
fn clicks_find_what_shows_where_it_shows() {
    let click = |page: &mut Page, x: f32, y: f32| {
        page.input(Input::PointerPressed {
            x,
            y,
            clicks: 1,
            shift: false,
        });
        page.input(Input::PointerReleased {
            x,
            y,
            control: false,
        })
    };
    let followed = |address: &str| {
        [Event::LinkFollowed {
            address: format!("rust-browser:test/{address}"),
            opens: own_engine::Opens::Here,
        }]
    };
    let link = |href: &str, style: &str| {
        format!("<a href={href} style='display: block; width: 40px; height: 40px; {style}'></a>")
    };
    // A fixed link is where it shows however far the page is scrolled.
    let mut page = load(&format!(
        "{}<div style='height: 900px'></div>",
        link("bar", "position: fixed; top: 5px")
    ));
    assert_eq!(click(&mut page, 10.0, 10.0), followed("bar"));
    page.input(Input::Wheel { x: 0.0, y: 300.0 });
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

/// The left, top, right and bottom edges of everything that has this colour.
fn bounds(picture: &Picture, colour: [u8; 3]) -> Option<[usize; 4]> {
    let (width, height) = (200, 100);
    let points = (0..width).flat_map(|x| (0..height).map(move |y| (x, y)));
    points
        .filter(|&(x, y)| pixel(picture, x, y) == colour)
        .fold(None, |bounds, (x, y)| {
            let [left, top, right, bottom] = bounds.unwrap_or([x, y, x, y]);
            Some([left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)])
        })
}

#[test]
fn an_inline_element_has_its_left_edge_once_when_a_block_splits_it() {
    let split = "<style>body { font: 10px/10px 'Liberation Mono' }\
        span { padding: 0 5px; margin-left: 4px; border-left: 3px solid blue }\
        div { height: 10px } b { background: green; color: green }</style>\
        <span><div></div><b>x</b></span>";
    let picture = draw(&mut load(split));
    // The edges are Edge's.
    assert_eq!(bounds(&picture, BLUE), Some([4, 0, 7, 10]));
    assert_eq!(bounds(&picture, GREEN), Some([0, 19, 6, 30]));
}

/// List items with red square markers, 40 pixels in; the text in `<b>` is white.
const LIST: &str = "<style>ul { margin: 0; padding: 0 0 0 40px; list-style: square; color: red }\
    li { font-size: 20px; line-height: 30px } b { color: white; font-weight: normal }</style>";

#[test]
fn markers_stand_beside_their_item_on_its_first_line() {
    // The edges are Edge's.
    for (contents, marker) in [
        ("<ul><li><b>x</b></ul>", [21, 13, 27, 19]),
        // Beside the border edge, whatever is inside it.
        (
            "<ul><li style='border-left: 5px solid blue; padding-left: 9px'><b>x</b></ul>",
            [21, 13, 27, 19],
        ),
        (
            "<ul style='list-style-position: inside'><li><b>x</b></ul>",
            [40, 13, 46, 19],
        ),
        // A float beside the item moves it, one in the item does not.
        (
            "<div style='float: left; width: 60px; height: 50px'></div><ul><li><b>x</b></ul>",
            [41, 13, 47, 19],
        ),
        (
            "<ul><li><div style='float: left; width: 30px; height: 9px'></div><b>x</b></ul>",
            [21, 13, 27, 19],
        ),
        // Nor does one that only starts further down beside the marker.
        (
            "<div style='height: 0'><div style='height: 20px'></div>\
             <div style='float: left; width: 60px; height: 50px'></div></div><ul><li></ul>",
            [21, 13, 27, 19],
        ),
        // The first line can be in another box.
        (
            "<ul><li><div><p style='margin: 0; padding-top: 25px'><b>x</b></div></ul>",
            [21, 38, 27, 44],
        ),
        (
            "<ul><li><div style='overflow: hidden; padding-top: 12px'><b>x</b></div></ul>",
            [21, 25, 27, 31],
        ),
        (
            "<ul><li><p style='margin: 20px 0'><b>x</b></ul>",
            [21, 33, 27, 39],
        ),
        // Without a line it has one of its own.
        ("<ul><li></ul>", [21, 13, 27, 19]),
        ("<ul><li style='height: 60px'></ul>", [21, 13, 27, 19]),
        // A smaller line moves down to it, and it moves down to a larger one.
        (
            "<ul><li><b style='font-size: 10px; display: block; line-height: 10px'>x</b></ul>",
            [21, 13, 27, 19],
        ),
        (
            "<ul><li><b style='font-size: 40px; display: block; line-height: 50px'>x</b></ul>",
            [21, 30, 27, 36],
        ),
        (
            "<ul><li style='text-align: center'><b>x</b></ul>",
            [21, 13, 27, 19],
        ),
    ] {
        let picture = draw(&mut load(&format!("{LIST}{contents}")));
        assert_eq!(bounds(&picture, RED), Some(marker), "{contents}");
    }
}

#[test]
fn an_item_has_room_for_its_marker() {
    let style = "<style>body { width: 150px; font: 10px/12px 'Liberation Mono' }\
        ul { margin: 0; padding: 0 0 0 26px; list-style: square } p { margin: 0 }\
        li { color: red } b { color: white; font-weight: normal } .in { background: blue }\
        .small { font-size: 5px; line-height: 4px }</style>";
    // The edges of the marker, of what is blue in the item, and the top of what
    // follows the item. They are Edge's.
    for (contents, marker, inside, next) in [
        // Boxes without a line: it stands at the item's top, whatever the
        // item's height is meant to be.
        (
            "<ul><li style='padding: 2px'><div class=in style='height: 3px'></div></ul>",
            [14, 4, 17, 7],
            [28, 2, 148, 5],
            12,
        ),
        (
            "<ul><li style='height: 0'><div class=in style='height: 3px'></div></ul>",
            [14, 4, 17, 7],
            [26, 0, 150, 3],
            12,
        ),
        (
            "<ul><li style='max-height: 5px'><div class=in style='height: 3px'></div></ul>",
            [14, 4, 17, 7],
            [26, 0, 150, 3],
            12,
        ),
        (
            "<ul><li><div class=in style='height: 3px; margin-bottom: 4px'></div></ul>",
            [14, 4, 17, 7],
            [26, 0, 150, 3],
            16,
        ),
        // Margins that would collapse through the item count on both sides.
        (
            "<div class=in style='height: 5px'></div>\
             <ul><li style='margin: 5px 0 3px'><p style='margin: 7px 0 4px'></p></ul>",
            [14, 16, 17, 19],
            [0, 0, 150, 5],
            31,
        ),
        // The item around one without a line waits for the next line.
        (
            "<ul><li><ul><li><div class=in style='height: 3px'></div></ul><p><b>x</b></p></ul>",
            [14, 4, 43, 19],
            [52, 0, 150, 3],
            24,
        ),
        // It moves what the line is in down, with everything in that.
        (
            "<ul><li><div class=in><div style='height: 2px'></div><p class=small><b>x</b></p></div></ul>",
            [14, 4, 17, 7],
            [26, 3, 150, 9],
            9,
        ),
        (
            "<ul><li><div class=small><div class=in \
             style='float: right; width: 20px; height: 10px'></div><b>x</b></div></ul>",
            [14, 4, 17, 7],
            [130, 5, 150, 15],
            9,
        ),
        (
            "<ul><li><div class='in small' style='display: flow-root'><b>x</b></div></ul>",
            [14, 4, 17, 7],
            [26, 5, 150, 9],
            9,
        ),
        // A line that is cut off is no lower than what cuts it.
        (
            "<ul><li><p class=in style='overflow: hidden; height: 3px'><b>x</b></p></ul>",
            [14, 4, 17, 7],
            [26, 5, 150, 8],
            8,
        ),
        // An item with only a float has a line, which goes where one fits.
        (
            "<div style='float: right; width: 45px; height: 4px'></div><ul \
             style='margin-left: 52px'><li><div class=in \
             style='float: left; width: 45px; height: 6px'></div></ul>",
            [66, 8, 69, 11],
            [78, 4, 123, 10],
            16,
        ),
        // Text that does not fit beside a float takes the marker with it.
        (
            "<div class=in style='float: left; width: 140px; height: 8px'></div>\
             <ul><li><b>xxxxx</b></ul>",
            [14, 12, 17, 15],
            [0, 0, 140, 8],
            20,
        ),
    ] {
        let next_box = "<div style='background: green; height: 5px'></div>";
        let mut page = load(&format!("{style}{contents}{next_box}"));
        assert_eq!(page.ignored(), [""; 0], "{contents}");
        let picture = draw(&mut page);
        assert_eq!(bounds(&picture, RED), Some(marker), "{contents}");
        assert_eq!(bounds(&picture, BLUE), Some(inside), "{contents}");
        let top = bounds(&picture, GREEN).map(|edges| edges[1]);
        assert_eq!(top, Some(next), "{contents}");
    }
}

#[test]
fn some_boxes_show_no_marker() {
    for contents in [
        "<ul><li style='display: block'><b>x</b></ul>",
        "<ul style='list-style: none'><li><b>x</b></ul>",
        "<ul style='visibility: hidden'><li><b>x</b></ul>",
        // Outside the item, so cut off.
        "<ul><li style='overflow: hidden'><b>x</b></ul>",
    ] {
        let picture = draw(&mut load(&format!("{LIST}{contents}")));
        assert_eq!(bounds(&picture, RED), None, "{contents}");
    }
}

#[test]
fn a_marker_belongs_to_its_list_item() {
    let mut page = load(&format!("{LIST}<ul><li id=i><b>x</b></ul>"));
    let marker = page.lookup(24.0, 16.0).unwrap();
    // To the right of the text is the list item's own box.
    assert_eq!(marker, page.lookup(150.0, 16.0).unwrap());
    assert_eq!(marker.offset, None);
    assert_ne!(marker.node, page.lookup(5.0, 16.0).unwrap().node);
}

#[test]
fn many_and_deep_lists_are_numbered_in_reasonable_time() {
    let pages = [
        format!("<ol>{}</ol>", "<li>x".repeat(10_000)),
        format!("<ol reversed>{}</ol>", "<li>".repeat(10_000)),
        "<ol><li>".repeat(2_000),
        // Each marker waits for the one line at the end.
        format!("{}x", "<ul><li>".repeat(2_000)),
        format!(
            "<style>p {{ counter-reset: a }} p::before {{ content: counters(a, '.') }}</style>{}",
            "<p>".repeat(10_000)
        ),
        "<q>".repeat(5_000),
        // Text a style sheet multiplies, and lists it repeats on every element.
        format!(
            "<style>div {{ counter-reset: a }} p::before {{ content: counters(a, '{}') }}</style>{}<p>",
            "long ".repeat(4_000),
            "<div>".repeat(400)
        ),
        format!(
            "<style>p::before {{ content: attr(title) attr(title) }}</style>{}",
            format!("<p title='{}'>", "x".repeat(500)).repeat(5_000)
        ),
        format!(
            "<style>p::before {{ content: {} }}</style>{}",
            "counter(a, none)".repeat(2_000),
            "<p>".repeat(5_000)
        ),
        format!(
            "<style>p {{ counter-reset: {} }}</style>{}",
            (0..2_000).map(|n| format!("a{n} ")).collect::<String>(),
            "<p>".repeat(5_000)
        ),
        format!(
            "<style>p {{ counter-reset: {} }}</style>{}",
            "a".repeat(100_000),
            "<p>".repeat(5_000)
        ),
        format!(
            "<style>body {{ quotes: {} }}</style>{}",
            "'<' '>' ".repeat(20_000),
            "<p>".repeat(5_000)
        ),
    ];
    for contents in pages {
        let start = Instant::now();
        draw(&mut load(&contents));
        let took = start.elapsed();
        assert!(took.as_secs() < 5, "{took:?}: {}", &contents[..40]);
    }
}
