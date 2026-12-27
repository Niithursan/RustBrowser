//! The page's scrollbars and sideways scrolling through the engine's public calls. Where
//! a page scrolls to and how much room its bars take is what Edge 143 does on Windows 11
//! with the same pages in an area of 400x300.

mod shipped;

use own_engine::{Event, Fonts, Input, Key, Modifiers, Opens, Page, Picture, Resources, Viewport};
use std::path::Path;
use std::time::Duration;

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;
/// How wide Edge's scrollbars are at a display scale of 100%.
const BAR: u32 = 15;

fn load(html: &str) -> Page {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(read)),
        ..Resources::default()
    };
    let html = format!("<!DOCTYPE html><style>body {{ margin: 0 }}</style>{html}");
    let mut page = Page::load(html.as_bytes(), "https://a.example/", resources);
    while page.next_event().is_some() {}
    page
}

fn draw_in(page: &mut Page, area: Viewport) -> Picture {
    assert!(page.set_viewport(area));
    let mut picture = Picture::new(area.width, area.height).unwrap();
    page.draw(&mut picture).unwrap();
    picture
}

const AREA: Viewport = Viewport {
    width: WIDTH,
    height: HEIGHT,
    scale: 1.0,
    scrollbar: BAR,
};

fn draw(page: &mut Page) -> Picture {
    draw_in(page, AREA)
}

fn wheel(page: &mut Page, x: f32, y: f32) -> Vec<Event> {
    page.input(Input::Wheel { x, y })
}

fn scrolled(x: f32, y: f32) -> Vec<Event> {
    vec![Event::Scrolled { x, y }]
}

fn press(page: &mut Page, key: Key) -> Vec<Event> {
    page.input(Input::Key {
        key,
        modifiers: Modifiers::default(),
    })
}

/// Things of every kind that is drawn, in a box of a fixed width.
const WIDE: &str = "<style>
    main { position: relative; width: 900px; height: 600px; font-size: 20px }
    main * { position: absolute }
    </style><main><p style='left: 10px; width: 880px; background: #cde'>Some words that
    go on and on, so that there are letters in every part of the whole width of this wide
    page, up to its very end and then on another line.</p>
    <b style='left: 280px; top: 100px; width: 200px; height: 90px; border: 5px dashed;
        border-radius: 30px; background: orange'></b>
    <b style='left: 300px; top: 210px; width: 390px; height: 60px; overflow: hidden;
        border-radius: 20px; opacity: 0.5; background: teal'>
        <i style='left: 5px; width: 500px'>Cut by round corners</i></b>
    <b style='left: 320px; top: 130px; width: 300px; font-size: 600px; opacity: 0.2'>M</b>
    </main>";

#[test]
fn a_page_scrolled_sideways_shows_what_a_wider_picture_shows_further_right() {
    for scale in [1u32, 2] {
        let whole = Viewport {
            width: 900 * scale,
            height: HEIGHT * scale,
            scale: scale as f32,
            scrollbar: 0,
        };
        let whole = draw_in(&mut load(WIDE), whole);
        let mut page = load(WIDE);
        let area = Viewport {
            width: WIDTH * scale,
            height: HEIGHT * scale,
            scale: scale as f32,
            scrollbar: 0,
        };
        draw_in(&mut page, area);
        assert_eq!(wheel(&mut page, 301.0, 0.0), scrolled(301.0, 0.0));
        let right = draw_in(&mut page, area);
        let row = |picture: &Picture, y: u32, from: u32| {
            let at = ((y * picture.width() + from) * 4) as usize;
            picture.pixels()[at..at + (WIDTH * scale * 4) as usize].to_vec()
        };
        for y in 0..HEIGHT * scale {
            let same = row(&right, y, 0) == row(&whole, y, 301 * scale);
            assert!(same, "row {y} at scale {scale}");
        }
    }
}

#[test]
fn arrow_keys_scroll_sideways_and_stop_at_the_ends() {
    let mut page = load("<div style='width: 470px; height: 20px'></div>");
    draw(&mut page);
    assert_eq!(press(&mut page, Key::Left), []);
    assert_eq!(press(&mut page, Key::Right), scrolled(40.0, 0.0));
    assert_eq!(press(&mut page, Key::Right), scrolled(70.0, 0.0));
    assert_eq!(press(&mut page, Key::Right), []);
    assert_eq!(press(&mut page, Key::Left), scrolled(30.0, 0.0));
    // With Alt they are the browser's Back and Forward.
    let modifiers = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let key = Key::Left;
    assert_eq!(page.input(Input::Key { key, modifiers }), []);
    assert_eq!(wheel(&mut page, f32::NAN, 0.0), []);
}

#[test]
fn what_is_at_a_point_follows_sideways_scrolling() {
    let mut page = load(
        "<div style='width: 900px'><a href=/x style='margin-left: 600px'>link</a></div>
        <a href=/fixed style='position: fixed; top: 100px; left: 10px'>fixed</a>",
    );
    draw(&mut page);
    let mut click = |x: f32, y: f32| {
        let at = Input::PointerPressed {
            x,
            y,
            clicks: 1,
            shift: false,
        };
        page.input(at);
        let events = page.input(Input::PointerReleased {
            x,
            y,
            control: false,
        });
        wheel(&mut page, 500.0, 0.0);
        draw(&mut page);
        events
    };
    let to = |address: &str| {
        let address = address.to_owned();
        vec![Event::LinkFollowed {
            address,
            opens: Opens::Here,
        }]
    };
    assert_eq!(click(110.0, 10.0), []);
    assert_eq!(click(110.0, 10.0), to("https://a.example/x"));
    // What is fixed does not scroll sideways either.
    assert_eq!(click(15.0, 108.0), to("https://a.example/fixed"));
}

#[test]
fn a_page_opens_where_it_was_left_sideways_too() {
    let html = "<div style='width: 900px; height: 900px'></div>";
    let mut page = Page::load(html.as_bytes(), "", Resources::default());
    page.start_at(120.0, 300.0);
    draw(&mut page);
    assert_eq!(wheel(&mut page, 1.0, 1.0), scrolled(121.0, 301.0));
}

fn pixel(picture: &Picture, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * picture.width() + x) * 4) as usize;
    picture.pixels()[at..at + 3].try_into().unwrap()
}

/// How much room the page has beside its bars, and whether it has one at its right and one
/// at its bottom. The page's own pixels there are white.
fn room(html: &str, area: Viewport) -> ([u32; 2], [bool; 2]) {
    // In the last corner of the room.
    let corner = "<b style='position: fixed; right: 0; bottom: 0; width: 1px; height: 1px;
        background: #0f0'></b>";
    let picture = draw_in(&mut load(&format!("{html}{corner}")), area);
    let (width, height) = (picture.width(), picture.height());
    let mut points = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let last = points.rfind(|&(x, y)| pixel(&picture, x, y) == [0, 255, 0]);
    let (x, y) = last.expect("no corner");
    let is_bar = |x, y| pixel(&picture, x, y) != [255; 3];
    let bars = [is_bar(width - 1, 0), is_bar(0, height - 1)];
    ([x + 1, y + 1], bars)
}

const TALL: &str = "<div style='height: 900px'></div>";
const WIDE_AND_LOW: &str = "<div style='width: 900px; height: 20px'></div>";

#[test]
fn bars_take_room_and_show_when_something_scrolls_as_in_edge() {
    let both = format!("{TALL}{WIDE_AND_LOW}");
    let styled = |style: &str, html: &str| format!("<style>{style}</style>{html}");
    let none = [false, false];
    let (right, bottom, two) = ([true, false], [false, true], [true, true]);
    let cases = [
        // The page, the room beside the bars, the bars, and how far it scrolls.
        (
            "<div style='height: 300px'></div>".into(),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
        (TALL.into(), [385, 300], right, [0.0, 600.0]),
        (WIDE_AND_LOW.into(), [400, 285], bottom, [500.0, 0.0]),
        (both.clone(), [385, 285], two, [515.0, 635.0]),
        // One bar takes the room that makes the other one necessary.
        (
            "<div style='width: 900px; height: 300px'></div>".into(),
            [385, 285],
            two,
            [515.0, 15.0],
        ),
        (
            "<div style='width: 400px; height: 900px'></div>".into(),
            [385, 285],
            two,
            [15.0, 615.0],
        ),
        // It fits with the bar's room, so there is no bar, and then it is wide enough.
        (
            "<div style='width: 400px; height: 300px'></div>".into(),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
        // Without the bar both would fit beside each other, but with it they do not.
        (
            "<p style='float: left; margin: 0; width: 200px; height: 200px'></p>".repeat(2),
            [385, 300],
            right,
            [0.0, 100.0],
        ),
        // Units that go by the area count the bars as part of it.
        (
            "<div style='height: 100vh'></div>".into(),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
        (
            "<div style='width: 100vw; height: 900px'></div>".into(),
            [385, 285],
            two,
            [15.0, 615.0],
        ),
        // Less than half a pixel is no reason to scroll.
        (
            "<div style='height: 300.4px'></div>".into(),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
        (
            styled("html { overflow-y: scroll }", ""),
            [385, 300],
            right,
            [0.0, 0.0],
        ),
        (
            styled("html { overflow: scroll }", ""),
            [385, 285],
            two,
            [0.0, 0.0],
        ),
        (
            styled("body { overflow: auto }", &both),
            [385, 285],
            two,
            [515.0, 635.0],
        ),
        (
            styled("body { overflow-x: hidden }", &both),
            [385, 300],
            right,
            [0.0, 620.0],
        ),
        (
            styled("body { overflow-y: hidden }", &both),
            [400, 285],
            bottom,
            [500.0, 0.0],
        ),
        (
            styled("html { overflow: hidden }", &both),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
        (
            styled("html { overflow: clip }", &both),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
        (
            styled("html { overflow-x: clip }", &both),
            [385, 300],
            right,
            [0.0, 620.0],
        ),
        (
            styled("body { overflow: hidden scroll }", &both),
            [385, 300],
            right,
            [0.0, 620.0],
        ),
        // The body keeps what it says when the root element says something too.
        (
            styled(
                "html { overflow-x: hidden } body { overflow: hidden }",
                &both,
            ),
            [385, 300],
            right,
            [0.0, 620.0],
        ),
        (
            styled(
                "html { overflow: auto } body { overflow: hidden; height: 100px }",
                &both,
            ),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
        // The right margin and padding around a wide box are not scrolled to.
        (
            styled("body { margin: 8px; padding: 5px }", WIDE_AND_LOW),
            [400, 285],
            bottom,
            [513.0, 0.0],
        ),
        (
            "<p style='margin: 0; font: 20px monospace; white-space: nowrap'>".to_owned()
                + &"x".repeat(60),
            [400, 285],
            bottom,
            [320.0, 0.0],
        ),
        // Spaces hang over the end of a line.
        (
            "<p style='margin: 0; font: 20px monospace; white-space: pre-wrap'>x".to_owned()
                + &" ".repeat(60),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
        (
            "<p style='position: absolute; left: 500px; width: 100px; height: 10px'></p>".into(),
            [400, 285],
            bottom,
            [200.0, 0.0],
        ),
        // What has no height takes no room beside it.
        (
            "<div style='width: 900px'></div>".into(),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
        // Nobody can go further left than the start, or to what does not scroll.
        (
            "<p style='position: absolute; left: -500px; width: 100px; height: 10px'></p>
             <p style='position: fixed; left: 500px; width: 100px; height: 1000px'></p>"
                .into(),
            [400, 300],
            none,
            [0.0, 0.0],
        ),
    ];
    for (html, beside, bars, furthest) in cases {
        assert_eq!(room(&html, AREA), (beside, bars), "{html}");
        let mut page = load(&html);
        draw(&mut page);
        let events = wheel(&mut page, 9999.0, 9999.0);
        let to = match events[..] {
            [Event::Scrolled { x, y }] => [x, y],
            _ => [0.0; 2],
        };
        let near = |at: usize| (to[at] - furthest[at]).abs() < 0.3;
        assert!(near(0) && near(1), "{to:?}, not {furthest:?}: {html}");
    }
}

#[test]
fn bars_are_as_wide_as_the_display_makes_them_whatever_the_zoom() {
    let both = format!("{TALL}{WIDE_AND_LOW}");
    // The scale, the bar's width for it, and how far Edge scrolls.
    for (scale, scrollbar, right, down) in [
        (1.25, 19, 515.2, 635.2),
        (1.5, 23, 515.333, 635.333),
        (2.0, 30, 515.0, 635.0),
    ] {
        let area = Viewport {
            width: (WIDTH as f32 * scale) as u32,
            height: (HEIGHT as f32 * scale) as u32,
            scale,
            scrollbar,
        };
        let beside = [area.width - scrollbar, area.height - scrollbar];
        assert_eq!(room(&both, area), (beside, [true, true]));
        let mut page = load(&both);
        draw_in(&mut page, area);
        let events = wheel(&mut page, 9999.0, 9999.0);
        let [Event::Scrolled { x, y }] = events[..] else {
            panic!("{events:?}");
        };
        assert!(
            (x - right).abs() < 0.01 && (y - down).abs() < 0.01,
            "{x} {y}"
        );
    }
    let zoomed = Viewport { scale: 3.0, ..AREA };
    assert_eq!(room(&both, zoomed), ([385, 285], [true, true]));
}

#[test]
fn an_area_smaller_than_its_bars_still_draws() {
    for (width, height) in [(1, 1), (10, 200), (200, 10), (15, 15)] {
        let area = Viewport {
            width,
            height,
            ..AREA
        };
        let mut page = load(&format!("{TALL}{WIDE_AND_LOW}"));
        draw_in(&mut page, area);
        wheel(&mut page, 50.0, 50.0);
        draw_in(&mut page, area);
    }
}

fn pointer_down(page: &mut Page, x: f32, y: f32) -> Vec<Event> {
    page.input(Input::PointerPressed {
        x,
        y,
        clicks: 1,
        shift: false,
    })
}

fn pointer_to(page: &mut Page, x: f32, y: f32) -> Vec<Event> {
    page.input(Input::PointerMoved { x, y, held: true })
}

fn pointer_up(page: &mut Page, x: f32, y: f32) -> Vec<Event> {
    page.input(Input::PointerReleased {
        x,
        y,
        control: false,
    })
}

/// Where the page is scrolled to after `events`, if one of them says.
fn position(events: &[Event]) -> Option<[f32; 2]> {
    events.iter().rev().find_map(|event| match event {
        Event::Scrolled { x, y } => Some([*x, *y]),
        _ => None,
    })
}

/// The rows of the picture in which the bar at the right shows its thumb.
fn thumb(picture: &Picture) -> std::ops::Range<u32> {
    let middle = picture.width() - BAR / 2 - 1;
    let track = pixel(picture, picture.width() - 1, 0);
    let mut rows = (0..picture.height()).filter(|&y| pixel(picture, middle, y) != track);
    let first = rows.next().expect("no thumb");
    first..rows.next_back().unwrap() + 1
}

/// Links all over a page of 385 by 3000 pixels, beside the bar at its right.
const LINKS: &str = "<a href=/x style='display: block; height: 3000px; font-size: 40px'>
    Words of a link that goes on and on over the whole of the page</a>";

#[test]
fn the_thumb_shows_how_much_of_the_page_is_seen_and_where() {
    // A tenth of the page is seen, so the thumb takes a tenth of the bar.
    let mut page = load(LINKS);
    assert_eq!(thumb(&draw(&mut page)), 0..30);
    wheel(&mut page, 0.0, 1350.0);
    assert_eq!(thumb(&draw(&mut page)), 135..165);
    press(&mut page, Key::End);
    assert_eq!(thumb(&draw(&mut page)), 270..300);
    // A third.
    let mut page = load(TALL);
    assert_eq!(thumb(&draw(&mut page)), 0..100);
    // On a very long page it stays large enough to be hit.
    let mut page = load("<div style='height: 100000px'></div>");
    assert_eq!(thumb(&draw(&mut page)), 0..30);
}

#[test]
fn dragging_the_thumb_scrolls_and_never_marks_text_or_follows_a_link() {
    let mut page = load(LINKS);
    let before = draw(&mut page);
    // The page scrolls 2700 pixels while the thumb goes 270.
    let events = pointer_down(&mut page, 392.0, 10.0);
    assert_eq!(events, [Event::Changed], "the thumb shows that it is held");
    assert_ne!(draw(&mut page), before);
    assert_eq!(pointer_to(&mut page, 392.0, 20.0), scrolled(0.0, 100.0));
    assert_eq!(thumb(&draw(&mut page)), 10..40);
    // Over the page, and far outside of the area on every side.
    assert_eq!(pointer_to(&mut page, 100.0, 60.0), scrolled(0.0, 500.0));
    assert_eq!(pointer_to(&mut page, -900.0, 61.0), scrolled(0.0, 510.0));
    assert_eq!(pointer_to(&mut page, 5000.0, 9000.0), scrolled(0.0, 2700.0));
    assert_eq!(pointer_to(&mut page, 392.0, 8000.0), []);
    assert_eq!(pointer_to(&mut page, 392.0, -8000.0), scrolled(0.0, 0.0));
    assert_eq!(pointer_to(&mut page, 100.0, 11.0), scrolled(0.0, 10.0));
    // Let go of over a link, which was not clicked.
    assert_eq!(pointer_up(&mut page, 100.0, 11.0), [Event::Changed]);
    assert_eq!(pointer_to(&mut page, 100.0, 200.0), []);
    // Back where it was, nothing is marked.
    assert_eq!(wheel(&mut page, 0.0, -10.0), scrolled(0.0, 0.0));
    assert_eq!(draw(&mut page), before);
}

#[test]
fn marked_text_and_a_link_pressed_before_do_not_mix_with_the_bars() {
    let mut page = load(&format!("<p>Some words</p>{TALL}"));
    draw(&mut page);
    page.input(Input::Key {
        key: Key::Character('a'),
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
    });
    let marked = draw(&mut page);
    pointer_down(&mut page, 392.0, 10.0);
    pointer_up(&mut page, 392.0, 10.0);
    assert_eq!(draw(&mut page), marked, "what is marked stays");
    // Going down on a bar and up on a link is no click, nor the other way around.
    let mut page = load(LINKS);
    draw(&mut page);
    pointer_down(&mut page, 392.0, 150.0);
    let events = pointer_up(&mut page, 100.0, 150.0);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::LinkFollowed { .. }))
    );
    pointer_down(&mut page, 100.0, 150.0);
    assert_eq!(pointer_up(&mut page, 392.0, 150.0), []);
    // The middle button and a menu do nothing there either.
    page.input(Input::MiddlePressed { x: 392.0, y: 150.0 });
    assert_eq!(page.input(Input::MiddleReleased { x: 392.0, y: 150.0 }), []);
    assert_eq!(page.menu_at(392.0, 150.0).link, None);
    assert_eq!(page.lookup(392.0, 150.0), None);
}

#[test]
fn the_bar_at_the_bottom_scrolls_sideways() {
    let mut page = load(&format!("{TALL}{WIDE_AND_LOW}"));
    draw(&mut page);
    // The thumb is as long as the part of the page that is seen: 385 * 385 / 900.
    pointer_down(&mut page, 100.0, 292.0);
    let events = pointer_to(&mut page, 9999.0, 292.0);
    assert_eq!(position(&events), Some([515.0, 0.0]));
    let events = pointer_to(&mut page, 210.0, 0.0);
    let [x, y] = position(&events).unwrap();
    assert!(
        (x - 515.0 * 110.0 / (385.0 - 165.0)).abs() < 0.01 && y == 0.0,
        "{x}"
    );
    pointer_up(&mut page, 210.0, 0.0);
    // Nothing is where the bars meet.
    assert_eq!(pointer_down(&mut page, 392.0, 292.0), []);
    assert_eq!(pointer_to(&mut page, 300.0, 200.0), []);
    assert_eq!(pointer_up(&mut page, 300.0, 200.0), []);
}

#[test]
fn a_press_beside_the_thumb_goes_a_screen_further_and_goes_on_while_it_is_held() {
    let mut page = load(LINKS);
    draw(&mut page);
    // Seven eighths of a screen, as Page Down.
    assert_eq!(press(&mut page, Key::PageDown), scrolled(0.0, 262.5));
    let events = pointer_down(&mut page, 392.0, 200.0);
    assert_eq!(position(&events), Some([0.0, 525.0]));
    // Held there, it goes on until the thumb is at the pointer.
    let held = |page: &mut Page, y: f32| {
        let mut positions = Vec::new();
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(5));
            positions.extend(position(&pointer_to(page, 392.0, y)).map(|[_, y]| y));
        }
        positions
    };
    let expected = [787.5, 1050.0, 1312.5, 1575.0, 1837.5];
    assert_eq!(held(&mut page, 200.0), expected);
    assert!(thumb(&draw(&mut page)).contains(&200));
    // The pointer goes on along the bar, and so does the page.
    assert!(!held(&mut page, 290.0).is_empty());
    pointer_up(&mut page, 392.0, 290.0);
    assert_eq!(held(&mut page, 2.0), []);
}

#[test]
fn a_thumb_that_is_held_still_leaves_the_page_where_it_is() {
    let mut page = load(LINKS);
    draw(&mut page);
    // One pixel of the bar is several of the page: where it is between two of them stays.
    wheel(&mut page, 0.0, 4.0);
    pointer_down(&mut page, 392.0, 5.0);
    for x in [391.0, 200.0, 392.0] {
        assert_eq!(pointer_to(&mut page, x, 5.0), []);
    }
    // The wheel still turns, and the thumb is not brought back.
    wheel(&mut page, 0.0, 100.0);
    assert_eq!(pointer_to(&mut page, 392.0, 5.0), []);
    let [_, y] = position(&pointer_to(&mut page, 392.0, 6.0)).unwrap();
    pointer_to(&mut page, 392.0, 5.0);
    pointer_to(&mut page, 392.0, 6.0);
    pointer_up(&mut page, 392.0, 6.0);
    // A pixel further than where it was held, not a rounded place.
    let pixel = position(&wheel(&mut page, 0.0, 1.0)).unwrap()[1] - 1.0;
    assert_eq!(pixel, y);
    assert!(y > 4.0 && y < 40.0, "{y}");
}

#[test]
fn a_press_at_the_very_edge_scrolls_only_once_the_pointer_moved() {
    let mut page = load(&"<p>words</p>".repeat(100));
    let without_bars = Viewport {
        scrollbar: 0,
        ..AREA
    };
    draw_in(&mut page, without_bars);
    pointer_down(&mut page, 20.0, 299.0);
    for _ in 0..3 {
        assert_eq!(pointer_to(&mut page, 20.0, 299.0), []);
    }
    let moved = position(&pointer_to(&mut page, 21.0, 299.0));
    assert!(moved.is_some_and(|[_, y]| y > 0.0), "{moved:?}");
}

#[test]
fn zooming_out_and_in_again_keeps_the_place_sideways() {
    let zoomed = |scale: f32| Viewport { scale, ..AREA };
    let wide = format!("<div style='width: 700px'>wide</div>{TALL}");
    let mut page = load(&wide);
    draw(&mut page);
    let [there, _] = position(&wheel(&mut page, 200.0, 0.0)).unwrap();
    let before = draw(&mut page);
    // All of it fits.
    draw_in(&mut page, zoomed(0.5));
    let after = draw_in(&mut page, zoomed(1.0));
    assert!(there == 200.0 && before.pixels() == after.pixels());
    // Not any more once the person scrolled meanwhile.
    draw_in(&mut page, zoomed(0.5));
    wheel(&mut page, 0.0, 10.0);
    let after = draw_in(&mut page, zoomed(1.0));
    assert!(before.pixels() != after.pixels());
}

#[test]
fn a_box_that_clips_cuts_its_contents_but_holds_no_floats() {
    let red = [255, 0, 0];
    let inside = "<div style='float: left; width: 50px; height: 200px; background: red'></div>";
    let boxed = |overflow: &str| {
        let style = format!("height: 20px; {overflow}");
        let html = format!("<body style='margin: 0'><div style='{style}'>{inside}</div>");
        pixel(&draw(&mut load(&html)), 10, 100) == red
    };
    assert!(boxed("overflow: visible"));
    // The usual pair for browsers that do not have the second.
    for cuts in [
        "overflow: hidden",
        "overflow: clip",
        "overflow: hidden; overflow: clip",
    ] {
        assert!(!boxed(cuts), "{cuts}");
    }
    let after = |overflow: &str| {
        let html = format!(
            "<body style='margin: 0'><div style='{overflow}'><i style='float: left; width: 9px; height: 60px'></i></div><p style='margin: 0; height: 20px; background: red'>"
        );
        pixel(&draw(&mut load(&html)), 200, 10) == red
    };
    assert!(after("overflow: clip") && !after("overflow: hidden"));
}

#[test]
fn marking_text_past_the_side_of_a_wide_page_scrolls_sideways() {
    let words = "many words on one line ".repeat(20);
    let mut page = load(&format!("<p style='white-space: nowrap'>{words}</p>{TALL}"));
    draw(&mut page);
    pointer_down(&mut page, 50.0, 25.0);
    // The bar at the right is no longer the page, though the pointer is in the area.
    for x in [388.0, 500.0] {
        let before = position(&wheel(&mut page, 0.0, 0.0)).unwrap_or_default();
        let events = pointer_to(&mut page, x, 25.0);
        let [to, y] = position(&events).unwrap();
        assert!(to > before[0] && y == 0.0, "{x}: {events:?}");
    }
    let events = pointer_to(&mut page, -9999.0, 25.0);
    assert_eq!(position(&events), Some([0.0, 0.0]));
}

#[test]
fn the_shipped_pages_scroll_as_far_as_in_edge() {
    // How wide and high each is in Edge, in an area of 1200 by 820 with its bars.
    let edge = [
        ("article", [1185, 1409]),
        ("boxes", [1185, 2557]),
        ("broken", [1185, 1186]),
        ("columns", [1185, 936]),
        // Discussion is left out: some lines of a page in quirks mode are lower in Edge.
        ("flexbox", [1185, 1162]),
        ("forms", [1185, 1108]),
        ("grid", [1185, 1860]),
        ("lists", [1185, 996]),
        // The only one that is a little too wide for its area.
        ("long", [1193, 17081]),
        ("magazine", [1185, 1160]),
        ("pictures", [1185, 1292]),
        ("rules", [1185, 1051]),
        ("scrolling", [1185, 1019]),
        ("sections", [1185, 2080]),
        ("start", [1185, 1445]),
        ("tables", [1185, 1166]),
    ];
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |name: &str| std::fs::read(dir.join("fonts").join(name)).unwrap();
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(read)),
        style_sheets: shipped::files("css"),
        images: shipped::pictures(),
    };
    let area = Viewport {
        width: 1200,
        height: 820,
        ..AREA
    };
    for (name, [width, height]) in edge {
        let html = std::fs::read(dir.join(format!("pages/{name}.html"))).unwrap();
        let address = format!("rust-browser:test/{name}");
        let mut page = Page::load(&html, &address, resources.clone());
        while page.next_event().is_some() {}
        draw_in(&mut page, area);
        let [x, y] = position(&wheel(&mut page, 1e6, 1e6)).unwrap();
        let low = if width > 1185 { 805 } else { 820 };
        let (width, height) = ((width - 1185) as f32, (height - low) as f32);
        assert!((x - width).abs() <= 0.5, "{name}: {x}, not {width}");
        assert!((y - height).abs() <= 0.5, "{name}: {y}, not {height}");
    }
}
