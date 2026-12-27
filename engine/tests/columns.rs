//! What goes by where text is, in a box with columns (`engine/src/layout/columns.rs`):
//! painting, lookups, links, marking, copying, finding and going to a section. Edge's
//! numbers were measured with the same pages; those for the layout itself are in
//! `edge-columns`.

use own_engine::{Event, Fonts, Input, Page, Picture, Resources, Viewport};
use std::path::Path;

const AREA: Viewport = Viewport {
    width: 800,
    height: 600,
    scale: 1.0,
    scrollbar: 0,
};

/// Letters are 6 pixels wide and lines 20 pixels high, and three columns of 93.3 pixels
/// stand 20 apart.
const LOOK: &str = "<!DOCTYPE html><style>body { margin: 0; font: 10px/20px 'Liberation Mono' }
    p { margin: 0 } #c { width: 320px; columns: 3; column-gap: 20px }</style>";

fn load(html: &str) -> Page {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name| std::fs::read(folder.join(name)).unwrap();
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(read)),
        style_sheets: vec![],
        images: vec![],
    };
    let html = format!("{LOOK}{html}");
    let mut page = Page::load(html.as_bytes(), "https://a.example/page", resources);
    assert!(page.set_viewport(AREA));
    draw(&mut page);
    while page.next_event().is_some() {}
    page
}

fn draw(page: &mut Page) -> Picture {
    let mut picture = Picture::new(AREA.width, AREA.height).unwrap();
    page.draw(&mut picture).unwrap();
    picture
}

/// The colour of a pixel, as red, green and blue.
fn pixel(picture: &Picture, x: usize, y: usize) -> [u8; 3] {
    let at = (y * AREA.width as usize + x) * 4;
    let [red, green, blue, _] = picture.pixels()[at..at + 4] else {
        unreachable!()
    };
    [red, green, blue]
}

/// A box with columns that is made taller by what is beside it.
#[test]
fn lines_between_columns_are_as_tall_as_the_box_in_the_end() {
    const COLUMNS: &str = "width: 210px; columns: 2; column-gap: 10px; column-rule: 4px solid red";
    let filling = "<b style='display: block; height: 20px; background: #0f0'></b>".repeat(4);
    let beside = "<div style='height: 70px'></div>";
    let cell = |style: &str| {
        format!(
            "<table cellspacing=0 style='width: 220px; table-layout: fixed'><tr>
             <td style='padding: 0; {COLUMNS}; {style}'>{filling}
             <td style='padding: 0; width: 10px; height: 70px'></table>"
        )
    };
    let item = |display: &str| {
        format!("<div style='{display}'><div style='{COLUMNS}'>{filling}</div>{beside}</div>")
    };
    // Where Edge has the contents beside the line, which covers all 70 rows.
    for (html, contents) in [
        (item("display: flex"), 0..40),
        (
            item("display: grid; grid-template-columns: 210px 9px"),
            0..40,
        ),
        (cell("vertical-align: top"), 0..40),
        (cell(""), 15..55),
    ] {
        let picture = draw(&mut load(&html));
        for y in 0..80 {
            let is = |x, color| pixel(&picture, x, y) == color;
            assert_eq!(is(105, [255, 0, 0]), y < 70, "{html} row {y}");
            assert_eq!(is(10, [0, 255, 0]), contents.contains(&y), "{html} row {y}");
        }
    }
}

#[test]
fn a_box_that_clips_shows_what_is_in_its_later_columns() {
    let one = |color: &str| {
        format!("<b style='display: block; height: 20px; width: 130px; background: {color}'></b>")
    };
    let mut page = load(&format!(
        "<div style='width: 210px; columns: 2; column-gap: 10px'>
         <div style='overflow: clip'>{}{}</div></div>",
        one("#00f"),
        one("#0f0")
    ));
    let picture = draw(&mut page);
    assert_eq!(pixel(&picture, 50, 10), [0, 0, 255]);
    assert_eq!(pixel(&picture, 150, 10), [0, 255, 0]);
    assert_eq!(pixel(&picture, 215, 10), [255; 3]);
    let blue = page.lookup(50.0, 10.0).unwrap().node;
    assert_ne!(page.lookup(150.0, 10.0).unwrap().node, blue);
}

/// Lines of two letters each: `aa`, `bb` and so on.
fn lines(which: std::ops::Range<u8>) -> String {
    let line = |at| String::from_utf8(vec![b'a' + at; 2]).unwrap();
    which.map(line).collect::<Vec<_>>().join("<br>")
}

fn press(page: &mut Page, (x, y): (f32, f32), shift: bool) -> Vec<Event> {
    page.input(Input::PointerPressed {
        x,
        y,
        clicks: 1,
        shift,
    });
    page.input(Input::PointerReleased {
        x,
        y,
        control: false,
    })
}

/// What is marked from the start of the page to a point.
fn marked_to(page: &mut Page, at: (f32, f32)) -> String {
    press(page, (0.0, 5.0), false);
    press(page, at, true);
    page.selected_text().unwrap().replace(['\r', '\n'], "")
}

/// Pages, and the letters up to which text is marked at the points `ACROSS` of some
/// heights, as Edge's `caretRangeFromPoint` gives them.
#[test]
fn text_is_marked_up_to_the_place_edge_finds() {
    const ACROSS: [f32; 8] = [50.0, 95.0, 105.0, 160.0, 215.0, 225.0, 235.0, 500.0];
    let blocks = format!(
        "<div id=c><p>{}</p><p style='margin: 10px 0'>{}</p><p>{}</p></div><p>zz</p>",
        lines(0..2),
        lines(2..5),
        lines(5..7)
    );
    let nested = format!(
        "<div id=c><div style='padding: 5px'><p>{}</p><p>{}</p></div></div><p>zz</p>",
        lines(0..4),
        lines(4..7)
    );
    let short = format!(
        "<p>yy</p><div id=c style='height: 100px; column-fill: auto'>{}</div><p>zz</p>",
        lines(0..7)
    );
    let cases: &[(&str, &[(f32, &str)])] = &[
        (
            &format!("<div id=c>{}</div><p>zz</p>", lines(0..8)),
            &[
                (5.0, "aa2 aa2 dd0 dd2 dd2 gg0 gg1 gg2"),
                (25.0, "bb2 bb2 ee0 ee2 ee2 hh0 hh1 hh2"),
                (45.0, "cc2 cc2 ff0 ff2 ff2 hh0 hh1 hh2"),
                (65.0, "zz2 zz2 zz2 zz2 zz2 zz2 zz2 zz2"),
            ],
        ),
        (
            &blocks,
            &[
                (5.0, "aa2 aa2 cc0 cc2 cc2 ff0 ff1 ff2"),
                (45.0, "bb2 bb2 ee0 ee2 ee2 gg0 gg1 gg2"),
            ],
        ),
        (
            &nested,
            &[
                (5.0, "aa2 aa2 cc0 cc2 cc2 ee0 ee1 ee2"),
                (45.0, "bb2 bb2 dd0 dd2 dd2 gg0 gg1 gg2"),
            ],
        ),
        (
            &short,
            &[
                (25.0, "aa2 aa2 ff0 ff2 ff2 ff2 ff2 ff2"),
                (85.0, "dd2 dd2 gg0 gg2 gg2 gg2 gg2 gg2"),
            ],
        ),
    ];
    for (html, rows) in cases {
        let mut page = load(html);
        page.select_all();
        let all = page.selected_text().unwrap().replace(['\r', '\n'], "");
        for (y, wanted) in *rows {
            for (x, wanted) in ACROSS.iter().zip(wanted.split(' ')) {
                let (line, past) = wanted.split_at(2);
                let end = all.find(line).unwrap() + past.parse::<usize>().unwrap();
                assert_eq!(marked_to(&mut page, (*x, *y)), all[..end], "{html} {x} {y}");
            }
        }
    }
}

#[test]
fn copied_text_is_as_without_columns() {
    let html = format!(
        "<div id=c><p>{}</p><ul><li>{}<li>zz</ul></div>",
        lines(0..4),
        lines(4..9)
    );
    let copied = |html: &str| {
        let mut page = load(html);
        page.select_all();
        page.selected_text().unwrap()
    };
    let plain = copied(&html.replace("id=c", ""));
    assert!(plain.len() > 20);
    assert_eq!(copied(&html), plain);
}

#[test]
fn a_divided_box_is_painted_and_found_in_each_of_its_columns() {
    let mut page = load(&format!(
        "<div id=c style='background: #ff0; column-rule: 4px solid #00f'>
         <p id=p style='background: #0f0; border: 2px solid #f00'><a href=x>{}</a></p></div>",
        lines(0..7)
    ));
    let picture = draw(&mut page);
    let (red, green, blue) = ([255, 0, 0], [0, 255, 0], [0, 0, 255]);
    // Two lines, three and two, in columns of 60 pixels.
    for (x, y, color) in [
        // Its upper border is only in the first column, and its lower one only in the last.
        (50, 0, red),
        (163, 0, green),
        (270, 0, green),
        (270, 41, red),
        (50, 59, green),
        (163, 59, green),
        // Those at the sides are in each.
        (0, 30, red),
        (92, 30, red),
        (114, 30, red),
        (205, 30, red),
        (228, 10, red),
        // The rules, in the middle of the gaps and over the background.
        (103, 30, blue),
        (216, 30, blue),
        (98, 30, [255, 255, 0]),
    ] {
        assert_eq!(pixel(&picture, x, y), color, "{x} {y}");
    }
    let mut follows = |at| {
        let events = press(&mut page, at, false);
        let is_link = |event: &Event| matches!(event, Event::LinkFollowed { .. });
        events.iter().any(is_link)
    };
    // The letters of a line in each column, and the gap between two.
    assert!(follows((5.0, 12.0)) && follows((120.0, 10.0)) && follows((233.0, 10.0)));
    assert!(!follows((103.0, 10.0)));
    let node = |page: &mut Page, x, y| page.lookup(x, y).unwrap().node;
    let paragraph = node(&mut page, 80.0, 30.0);
    assert_eq!(node(&mut page, 190.0, 30.0), paragraph);
    assert_ne!(node(&mut page, 103.0, 30.0), paragraph);
}

#[test]
fn words_are_found_and_marked_in_every_column() {
    let mut page = load(&format!("<div id=c>{}</div>", lines(0..8)));
    let before = draw(&mut page);
    page.find_text("ee");
    let found = draw(&mut page);
    let changed = |x: usize, y: usize| pixel(&before, x, y) != pixel(&found, x, y);
    // The fifth line is the second of the second column.
    assert!((113..126).any(|x| changed(x, 25)));
    assert!(!(0..20).any(|x| changed(x, 25)) && !(113..126).any(|x| changed(x, 5)));
}

#[test]
fn a_section_is_where_edge_finds_it() {
    let page = |inner: String, style: &str| {
        format!(
            "<div style='height: 1000px'></div><div id=c style='{style}'>{inner}</div>
             <div style='height: 3000px; width: 3000px'></div>"
        )
    };
    let low = "height: 40px; column-fill: auto";
    let l = lines;
    let cases = [
        (
            page(
                format!(
                    "<p>{}</p><p>{}</p><p id=x>{}</p>",
                    l(0..3),
                    l(3..4),
                    l(4..8)
                ),
                "",
            ),
            [[0.0, 1000.0], [113.0, 1000.0]],
        ),
        (
            page(format!("<p>{}</p><p id=x>{}</p>", l(0..1), l(1..8)), ""),
            [[0.0, 1000.0], [0.0, 1000.0]],
        ),
        (
            page(format!("{}<br><b id=x>ee</b><br>{}", l(0..4), l(5..8)), ""),
            [[0.0, 1024.0], [113.0, 1024.0]],
        ),
        (
            page(format!("<p>{}</p><p id=x>{}</p>", l(0..16), l(16..17)), low),
            [[215.0, 1000.0], [700.0, 1000.0]],
        ),
    ];
    for (html, wanted) in cases {
        for (from, wanted) in [[0.0, 0.0], [700.0, 500.0]].into_iter().zip(wanted) {
            let mut page = load(&html);
            page.set_viewport(Viewport {
                scrollbar: 15,
                ..AREA
            });
            let [x, y] = from;
            page.input(Input::Wheel { x, y });
            let went = page.go_to("https://a.example/page#x", None).unwrap();
            // Edge gives whole pixels.
            assert_eq!(went.map(f32::floor), wanted, "{html} from {from:?}");
        }
    }
}

/// How a line between two columns looks in Edge: its colours across, from the end of the
/// first column on, and the rows in which its middle shows.
#[test]
fn lines_between_columns_are_as_in_edge() {
    const RED: [u8; 3] = [255, 0, 0];
    const DARK: [u8; 3] = [0xab, 0, 0];
    const WHITE: [u8; 3] = [255; 3];
    let across = |runs: &[(usize, [u8; 3])]| -> Vec<[u8; 3]> {
        let runs = runs.iter();
        runs.flat_map(|(count, color)| vec![*color; *count])
            .collect()
    };
    let one =
        |before, width| across(&[(before, WHITE), (width, RED), (10 - before - width, WHITE)]);
    let double = [(2, WHITE), (2, RED), (2, WHITE), (2, RED), (2, WHITE)];
    let inset = [(2, WHITE), (3, RED), (3, DARK), (2, WHITE)];
    let cases = [
        ("4px solid red", 90, "", one(3, 4), vec![(0, 30)], 2),
        ("3px solid red", 90, "", one(4, 3), vec![(0, 30)], 2),
        ("20px solid red", 90, "", one(0, 10), vec![(0, 30)], 2),
        (
            "4px dashed red",
            90,
            "",
            one(3, 4),
            vec![(0, 8), (11, 19), (22, 30)],
            2,
        ),
        ("6px double red", 90, "", across(&double), vec![], 2),
        ("6px inset red", 90, "", across(&inset), vec![(0, 30)], 2),
        // As tall as the box, and only between columns with something in them.
        (
            "4px solid red",
            90,
            "height: 50px",
            one(3, 4),
            vec![(0, 50)],
            2,
        ),
        (
            "4px solid red",
            80,
            "height: 50px; column-fill: auto",
            one(3, 4),
            vec![(0, 50)],
            1,
        ),
        (
            "4px solid red",
            30,
            "height: 50px; column-fill: auto",
            one(0, 0),
            vec![],
            0,
        ),
        (
            "4px solid red",
            90,
            "height: 20px; column-fill: auto",
            one(3, 4),
            vec![(0, 20)],
            4,
        ),
    ];
    for (rule, height, style, wanted, rows, count) in cases {
        let mut page = load(&format!(
            "<div style='width: 320px; columns: 3; column-gap: 10px; column-rule: {rule}; {style}'>
             <div style='height: {height}px'></div></div>"
        ));
        let picture = draw(&mut page);
        for gap in 0..5 {
            let left = 100 + gap * 110;
            let shown: Vec<_> = (left..left + 10).map(|x| pixel(&picture, x, 12)).collect();
            let wanted = if gap < count {
                &wanted
            } else {
                &vec![WHITE; 10]
            };
            // Row 12 is in the second dash.
            assert_eq!(&shown, wanted, "{rule} {style} {gap}");
        }
        let is_shown = |y: usize| pixel(&picture, 105, y) != WHITE;
        let wanted = |y| rows.iter().any(|(from, to)| (*from..*to).contains(&y));
        for y in 0..80 {
            assert_eq!(is_shown(y), wanted(y), "{rule} {style} row {y}");
        }
    }
}
