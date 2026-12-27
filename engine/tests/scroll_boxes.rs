//! Boxes that scroll on their own, through the engine's public calls: what they show, what
//! scrolls them, and that they stay where they are. How large they are and how far they
//! scroll is tested beside the code (`engine/src/layout/scroll_boxes.rs`).

use own_engine::{
    Delivery, Event, Fonts, Input, Key, Modifiers, NodeId, Opens, Page, Picture, Resources, Sent,
    Viewport,
};
use std::path::Path;
use std::time::{Duration, Instant};

/// Letters are 6 pixels wide and lines 20 pixels high.
const LOOK: &str = "<!DOCTYPE html><style>body { margin: 0; font: 10px/20px monospace }
    p { margin: 0 } .box { overflow: auto }</style>";
const SIZE: Viewport = Viewport {
    width: 300,
    height: 200,
    scale: 1.0,
    scrollbar: 15,
};
const TRACK: [u8; 3] = [0xf0; 3];
const THUMB: [u8; 3] = [0x80; 3];
const HELD: [u8; 3] = [0x60; 3];
/// Behind marked text.
const BLUE: [u8; 3] = [180, 213, 254];

fn fonts() -> Fonts {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    Fonts::new(Fonts::NAMES.map(|name| std::fs::read(dir.join(name)).unwrap()))
}

fn load_at(html: &str, address: &str, size: Viewport) -> Page {
    let resources = Resources {
        fonts: fonts(),
        style_sheets: vec![],
        images: vec![],
    };
    let mut page = Page::load(format!("{LOOK}{html}").as_bytes(), address, resources);
    assert!(page.set_viewport(size));
    page.input(Input::Focus(true));
    page
}

fn load(html: &str) -> Page {
    load_at(html, "rust-browser:test/x", SIZE)
}

fn draw(page: &mut Page, size: Viewport) -> Picture {
    let mut picture = Picture::new(size.width, size.height).unwrap();
    page.draw(&mut picture).unwrap();
    picture
}

fn pixel(picture: &Picture, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * picture.width() + x) * 4) as usize;
    picture.pixels()[at..at + 3].try_into().unwrap()
}

fn lines(name: &str) -> String {
    (0..30).map(|n| format!("<p>{name} {n}</p>")).collect()
}

/// Turns the wheel where the pointer is.
fn wheel(page: &mut Page, (x, y): (f32, f32), [right, down]: [f32; 2]) -> Vec<Event> {
    page.input(Input::PointerMoved { x, y, held: false });
    page.input(Input::Wheel { x: right, y: down })
}

fn press(page: &mut Page, x: f32, y: f32) -> Vec<Event> {
    page.input(Input::PointerPressed {
        x,
        y,
        clicks: 1,
        shift: false,
    })
}

fn go(page: &mut Page, x: f32, y: f32) -> Vec<Event> {
    page.input(Input::PointerMoved { x, y, held: true })
}

fn release(page: &mut Page, x: f32, y: f32) -> Vec<Event> {
    page.input(Input::PointerReleased {
        x,
        y,
        control: false,
    })
}

fn node_at(page: &mut Page, x: f32, y: f32) -> NodeId {
    page.lookup(x, y).unwrap().node
}

/// Which line of a box is at its top, where every line is 20 pixels high and the box is at
/// the top left of the page area.
fn first_line(page: &mut Page, nodes: &[NodeId]) -> usize {
    let mut rows = (1..20).map(|y| node_at(page, 2.0, y as f32));
    rows.find_map(|there| nodes.iter().position(|&node| node == there))
        .unwrap()
}

/// The text nodes of the lines of a box at the top left that shows five of them.
fn line_nodes(html: &str) -> Vec<NodeId> {
    let tall = html.replace("height: 100px", "height: 600px");
    let size = Viewport {
        height: 700,
        ..SIZE
    };
    let mut page = load_at(&tall, "rust-browser:test/x", size);
    (0..30)
        .map(|line| node_at(&mut page, 2.0, 10.0 + 20.0 * line as f32))
        .collect()
}

#[test]
fn scrolled_contents_look_as_if_they_had_been_moved_and_cut() {
    // The same boxes twice: scrolled, and with their contents moved and what sticks out
    // hidden. The bars take room in the first only, so the second is smaller by them.
    let inside = "<div style='width: 300px; height: 400px; position: relative;
        background: linen; MOVED'>
        <p style='background: teal; border: 3px dotted red; border-radius: 9px; width: 90px'>aaa
        <p style='opacity: 0.5; background: navy; color: white; width: 200px'>half <b>seen</b>
        <p style='position: absolute; left: 60px; top: 95px; width: 70px; height: 50px;
            background: gold; opacity: 0.7; border-radius: 20px'>over
        <p style='padding: 30px 0 0 50px'>one two three four five six seven</div>";
    let page = |outer: &str, scrolls: bool, moved: &str| {
        let (size, overflow) = match scrolls {
            true => ("width: 135px; height: 115px", "scroll"),
            false => ("width: 120px; height: 100px", "hidden"),
        };
        format!(
            "<div style='height: 30px'></div>
            <div style='margin-left: 20px; {outer}'>
            <div style='{size}; overflow: {overflow}; background: silver'>{}</div></div>
            <div style='height: 900px'></div>",
            inside.replace("MOVED", moved)
        )
    };
    for outer in [
        "",
        "opacity: 0.6",
        "width: 110px; height: 90px; overflow: hidden; border-radius: 30px",
        "position: relative; z-index: 2; top: 8px",
    ] {
        for scale in [1.0, 1.5, 2.0] {
            let size = Viewport {
                width: 450,
                height: 330,
                scale,
                scrollbar: (15.0 * scale) as u32,
            };
            let mut scrolled = load_at(&page(outer, true, ""), "rust-browser:test/x", size);
            assert_eq!(
                wheel(&mut scrolled, (60.0, 60.0), [40.0, 70.0]),
                [Event::Changed]
            );
            let moved = page(outer, false, "left: -40px; top: -70px");
            let mut moved = load_at(&moved, "rust-browser:test/x", size);
            for page_by in [0.0, 20.0] {
                for page in [&mut scrolled, &mut moved] {
                    // Beside the box.
                    wheel(page, (280.0, 5.0), [0.0, page_by]);
                }
                let (a, b) = (draw(&mut scrolled, size), draw(&mut moved, size));
                let [right, bottom] = [140.0, 130.0 - page_by].map(|side| (side * scale) as u32);
                for (x, y) in (0..bottom).flat_map(|y| (0..right).map(move |x| (x, y))) {
                    assert_eq!(
                        pixel(&a, x, y),
                        pixel(&b, x, y),
                        "{outer} at {scale}, page {page_by}: {x}, {y}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_wheel_scrolls_the_innermost_box_that_still_goes_there_and_then_the_page() {
    let html = format!(
        "<div class=box style='width: 200px; height: 100px'>
            <div class=box style='width: 100px; height: 60px'>{}</div>{}</div>
        <div style='height: 1000px'></div>",
        "<p>in".repeat(5),
        "<p>out".repeat(5)
    );
    let mut page = load(&html);
    let inner = (10.0, 10.0);
    // The inner one goes 40 pixels, the outer 60.
    let first = node_at(&mut page, 2.0, 10.0);
    assert_eq!(wheel(&mut page, inner, [0.0, 20.0]), [Event::Changed]);
    assert_ne!(node_at(&mut page, 2.0, 10.0), first);
    // What is left of a turn does not go on to the next box.
    assert_eq!(wheel(&mut page, inner, [0.0, 100.0]), [Event::Changed]);
    assert_eq!(wheel(&mut page, inner, [0.0, 50.0]), [Event::Changed]);
    assert_eq!(wheel(&mut page, inner, [0.0, 50.0]), [Event::Changed]);
    let end = |y| vec![Event::Scrolled { x: 0.0, y }];
    assert_eq!(wheel(&mut page, inner, [0.0, 30.0]), end(30.0));
    // Back up again, first in the box at the pointer.
    assert_eq!(wheel(&mut page, inner, [0.0, -30.0]), [Event::Changed]);
    // Beside the boxes, and with the keyboard, only the page.
    assert_eq!(wheel(&mut page, (250.0, 10.0), [0.0, 10.0]), end(40.0));
    page.input(Input::PointerMoved {
        x: 10.0,
        y: 10.0,
        held: false,
    });
    let down = Input::Key {
        key: Key::Down,
        modifiers: Modifiers::default(),
    };
    assert_eq!(page.input(down), end(80.0));
}

#[test]
fn the_two_directions_scroll_apart_from_each_other() {
    let page = |style: &str| {
        load(&format!(
            "<div style='width: 100px; height: 60px; {style}'>
            <div style='width: 300px; height: 300px'></div></div>
            <div style='height: 900px; width: 900px'></div>"
        ))
    };
    let at = (10.0, 10.0);
    let mut across = page("overflow-x: auto; overflow-y: hidden");
    assert_eq!(wheel(&mut across, at, [20.0, 0.0]), [Event::Changed]);
    // It holds what is further down, but a person cannot scroll there.
    let down = [Event::Scrolled { x: 0.0, y: 20.0 }];
    assert_eq!(wheel(&mut across, at, [0.0, 20.0]), down);
    let mut both = page("overflow-x: hidden; overflow-y: scroll");
    assert_eq!(wheel(&mut both, at, [0.0, 20.0]), [Event::Changed]);
    let right = [Event::Scrolled { x: 20.0, y: 0.0 }];
    assert_eq!(wheel(&mut both, at, [20.0, 0.0]), right);
    // `hidden` alone never scrolls.
    let mut none = page("overflow: hidden");
    assert_eq!(wheel(&mut none, at, [0.0, 20.0]), down);
}

#[test]
fn links_are_where_they_are_seen() {
    let mut page = load(
        "<div class=box style='width: 200px; height: 60px'>
            <div class=box style='width: 100px; height: 40px'><p>a<p>b<p>c
                <p><a href=inner>inner</a></div>
            <p>d<p>e<p><a href=outer>outer</a></div><p><a href=below>below</a>",
    );
    let follow = |page: &mut Page, x: f32, y: f32| {
        press(page, x, y);
        match &release(page, x, y)[..] {
            [Event::LinkFollowed { address, opens }] => {
                assert_eq!(*opens, Opens::Here);
                address.clone()
            }
            [] => String::new(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(follow(&mut page, 5.0, 30.0), "");
    assert_eq!(follow(&mut page, 5.0, 70.0), "rust-browser:test/below");
    wheel(&mut page, (5.0, 10.0), [0.0, 40.0]);
    assert_eq!(follow(&mut page, 5.0, 30.0), "rust-browser:test/inner");
    // Beside the inner box.
    wheel(&mut page, (150.0, 10.0), [0.0, 20.0]);
    assert_eq!(follow(&mut page, 5.0, 10.0), "rust-browser:test/inner");
    wheel(&mut page, (150.0, 10.0), [0.0, 40.0]);
    assert_eq!(follow(&mut page, 5.0, 45.0), "rust-browser:test/outer");
    // What is scrolled out of the box is nowhere on what is below it.
    assert_eq!(follow(&mut page, 5.0, 70.0), "rust-browser:test/below");
}

#[test]
fn what_is_placed_by_something_around_the_box_stays_when_it_scrolls() {
    let mut page = load(
        "<div style='position: relative'><div class=box style='width: 100px; height: 60px'>
            <p style='position: absolute; left: 50px; top: 0; width: 20px; height: 20px;
                background: red'></p><div style='background: lime; height: 30px'></div>
            <div style='height: 300px'></div></div></div>",
    );
    wheel(&mut page, (10.0, 40.0), [0.0, 50.0]);
    let picture = draw(&mut page, SIZE);
    assert_eq!(pixel(&picture, 60, 10), [255, 0, 0]);
    assert_eq!(pixel(&picture, 10, 5), [255; 3]);
    // It is not in the box, so the wheel over it does not scroll that.
    assert_eq!(wheel(&mut page, (60.0, 10.0), [0.0, 50.0]), []);
}

#[test]
fn a_box_is_scrolled_by_its_bars() {
    let html = format!(
        "<div class=box style='width: 100px; height: 100px'>{}</div>",
        lines("line")
    );
    let nodes = line_nodes(&html);
    let mut page = load(&html);
    // 100 pixels of 600: the thumb is as short as it may be, 30 of 100.
    let picture = draw(&mut page, SIZE);
    let bar = |picture: &Picture, y| pixel(picture, 92, y);
    assert_eq!(
        [10, 29, 30, 99].map(|y| bar(&picture, y)),
        [THUMB, THUMB, TRACK, TRACK]
    );
    assert_eq!(pixel(&picture, 92, 101), [255; 3]);
    // Dragged to the end, also beside the bar.
    assert_eq!(press(&mut page, 92.0, 10.0), [Event::Changed]);
    assert_eq!(bar(&draw(&mut page, SIZE), 10), HELD);
    assert_eq!(go(&mut page, 200.0, 45.0), [Event::Changed]);
    assert_eq!(first_line(&mut page, &nodes), 12);
    assert_eq!(go(&mut page, 92.0, 500.0), [Event::Changed]);
    assert_eq!(release(&mut page, 92.0, 500.0), [Event::Changed]);
    assert_eq!(first_line(&mut page, &nodes), 25);
    // Held beside the thumb it goes a screen, less an eighth, and then on by itself.
    assert_eq!(press(&mut page, 92.0, 5.0), [Event::Changed]);
    assert_eq!(first_line(&mut page, &nodes), 20);
    let started = Instant::now();
    while page.resumes_in().is_some() && started.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(page.resumes_in().unwrap());
        page.work(Duration::from_millis(5));
    }
    assert_eq!(page.next_event(), Some(Event::Changed));
    assert_eq!(first_line(&mut page, &nodes), 0);
    release(&mut page, 92.0, 5.0);
    // The wheel turns the box also on its bar.
    assert_eq!(
        wheel(&mut page, (92.0, 50.0), [0.0, 40.0]),
        [Event::Changed]
    );
    // Nothing on a bar is a link or text.
    assert_eq!(page.next_event(), None);
    assert_eq!(page.selected_text().unwrap(), "");
}

#[test]
fn a_box_stays_where_it_is_at_other_sizes_and_with_late_styles() {
    let html = format!(
        "<div id=a class=box style='height: 100px'>{}</div>",
        lines("line")
    );
    let nodes = line_nodes(&html);
    let mut page = load(&html);
    wheel(&mut page, (10.0, 10.0), [0.0, 400.0]);
    assert_eq!(first_line(&mut page, &nodes), 20);
    for (width, height, scale) in [(200, 150, 1.0), (500, 500, 2.0), (300, 200, 1.0)] {
        assert!(page.set_viewport(Viewport {
            width,
            height,
            scale,
            ..SIZE
        }));
        assert_eq!(
            first_line(&mut page, &nodes),
            20,
            "{width}x{height} at {scale}"
        );
    }

    // A page that shows while a style sheet and the rest of it are on their way.
    let sent = Sent {
        encoding: Some("utf-8".to_owned()),
        gzip: false,
    };
    let mut page = Page::open("https://a.example/", sent, fonts());
    assert!(page.set_viewport(SIZE));
    let start = format!(
        "{LOOK}<body><div class=box style='height: 100px'>{}</div>
        <link rel=stylesheet href=late.css>{}",
        lines("line"),
        lines("below")
    );
    page.add(start.as_bytes());
    let mut wanted = None;
    let started = Instant::now();
    let mut shows = false;
    while !shows || wanted.is_none() {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(page.resumes_in().unwrap_or(Duration::from_millis(1)));
        page.work(Duration::from_millis(50));
        while let Some(event) = page.next_event() {
            match event {
                Event::Wanted(file) => wanted = Some(file.file),
                Event::Ready => shows = true,
                _ => {}
            }
        }
    }
    assert_eq!(
        wheel(&mut page, (10.0, 10.0), [0.0, 400.0]),
        [Event::Changed]
    );
    let there = node_at(&mut page, 2.0, 10.0);
    page.add(b"<p>more");
    page.end();
    page.deliver(
        wanted.unwrap(),
        Delivery::StyleSheet {
            address: "https://a.example/late.css".to_owned(),
            bytes: b"p { font-weight: bold }".to_vec(),
            sent: Sent::default(),
        },
    );
    let mut complete = false;
    while !complete {
        assert!(started.elapsed() < Duration::from_secs(20));
        page.work(Duration::from_millis(50));
        while let Some(event) = page.next_event() {
            complete |= event == Event::Complete;
        }
    }
    assert_eq!(node_at(&mut page, 2.0, 10.0), there);
}

#[test]
fn a_box_that_was_too_short_for_a_while_gets_back_to_where_it_was() {
    let mut page = load(
        "<div class=box style='height: 60px'><div style='width: 100%; height: 10px'></div>
        <span style='font-size: 10px'>aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj</span></div>",
    );
    let narrow = Viewport { width: 55, ..SIZE };
    assert!(page.set_viewport(narrow));
    assert_eq!(wheel(&mut page, (5.0, 30.0), [0.0, 60.0]), [Event::Changed]);
    let before = draw(&mut page, narrow);
    // Wide enough for everything.
    assert!(page.set_viewport(SIZE));
    draw(&mut page, SIZE);
    assert!(page.set_viewport(narrow));
    assert!(draw(&mut page, narrow) == before);
}

#[test]
fn a_section_in_a_box_is_gone_to_in_it_and_on_the_page() {
    let html = format!(
        "<div style='height: 500px'></div>
        <div class=box style='width: 100px; height: 100px'>
            <div style='width: 400px'>{}<div style='margin-left: 300px; width: 50px'
                id=there>there</div>{}</div></div>
        <div style='height: 900px'></div>",
        lines("before"),
        lines("after")
    );
    let mut page = load_at(&html, "rust-browser:test/x#there", SIZE);
    draw(&mut page, SIZE);
    // The box is at the top of the page area, and the section at the top of the box.
    assert_eq!(
        std::iter::from_fn(|| page.next_event()).find(|e| matches!(e, Event::Scrolled { .. })),
        Some(Event::Scrolled { x: 0.0, y: 500.0 })
    );
    press(&mut page, 40.0, 10.0);
    page.input(Input::PointerPressed {
        x: 40.0,
        y: 10.0,
        clicks: 3,
        shift: false,
    });
    assert_eq!(page.selected_text().unwrap().trim(), "there");
}

#[test]
fn a_drag_out_of_the_box_scrolls_it_and_goes_on_marking() {
    let html = format!(
        "<div class=box style='width: 100px; height: 100px'>{}</div>
        <div style='height: 1000px'></div>",
        lines("line")
    );
    let nodes = line_nodes(&html);
    let mut page = load(&html);
    press(&mut page, 2.0, 10.0);
    go(&mut page, 50.0, 130.0);
    let started = Instant::now();
    // By the clock, although the pointer rests.
    while first_line(&mut page, &nodes) < 25 {
        assert!(started.elapsed() < Duration::from_secs(20));
        let wait = page.resumes_in().expect("goes on");
        assert!(wait <= Duration::from_millis(16));
        std::thread::sleep(wait);
        page.work(Duration::from_millis(5));
        assert!(
            page.next_event()
                .is_none_or(|event| event == Event::Changed)
        );
    }
    assert!(started.elapsed() > Duration::from_millis(100));
    // Marked down to the end of the box, and it goes no further.
    assert_eq!(page.resumes_in(), None);
    assert_eq!(pixel(&draw(&mut page, SIZE), 40, 41), BLUE);
    let text = page.selected_text().unwrap();
    assert!(
        text.starts_with("line 0") && text.contains("line 28"),
        "{text}"
    );
    // Back inside it only marks.
    go(&mut page, 2.0, 10.0);
    assert_eq!(page.resumes_in(), None);
    release(&mut page, 2.0, 10.0);
    let text = page.selected_text().unwrap();
    assert!(text.trim_end().ends_with("line 24"), "{text}");
}

#[test]
fn a_drag_past_the_page_area_scrolls_the_box_before_the_page() {
    let html = format!(
        "<div class=box style='width: 100px; height: 190px'>{}</div>
        <div style='height: 1000px'></div>",
        "<p>line".repeat(12)
    );
    let mut page = load(&html);
    press(&mut page, 2.0, 10.0);
    // 50 pixels to go in the box, and 54 at a time.
    assert_eq!(go(&mut page, 50.0, 240.0), [Event::Changed]);
    assert_eq!(
        go(&mut page, 50.0, 241.0)[0],
        Event::Scrolled { x: 0.0, y: 46.0 }
    );
}

/// Such a box can be a pixel smaller on the screen than its size says. What fills it does not
/// stick out for that.
#[test]
fn a_box_at_a_fraction_of_a_pixel_needs_no_other_bar() {
    let (across, down) = ([92, 50], [50, 92]);
    for (left, width) in [(0.0, 100.0), (0.25, 100.25), (0.5, 100.5), (0.75, 100.5)] {
        let place = format!("margin-left: {left}px; width: {width}px; height: 100px");
        let shown = |inside: &str| {
            let html = format!("<div class=box style='{place}'><p style='{inside}'></p></div>");
            let picture = draw(&mut load(&html), SIZE);
            [across, down].map(|[x, y]| pixel(&picture, x, y) != [255; 3])
        };
        assert_eq!(shown("height: 300px"), [true, false], "{left} {width}");
        assert_eq!(shown("height: 100px"), [false, false], "{left} {width}");
        assert_eq!(
            shown("height: 9px; width: 300px"),
            [false, true],
            "{left} {width}"
        );
    }
}

#[test]
fn only_what_is_cut_in_one_direction_without_scrolling_is_named_as_ignored() {
    let ignored =
        |overflow: &str| load(&format!("<div style='overflow: {overflow}'>x</div>")).ignored();
    for overflow in [
        "auto",
        "scroll",
        "hidden auto",
        "scroll visible",
        "clip auto",
    ] {
        assert_eq!(ignored(overflow), [""; 0], "{overflow}");
    }
    assert_eq!(ignored("clip visible"), ["box with overflow clip visible"]);
}

/// There is nothing beyond the outermost pixels on a full screen, so for a box that reaches up
/// to them they are past its edge, as they are for the page.
#[test]
fn the_outermost_pixels_are_past_the_edge_of_a_box_that_reaches_them() {
    let lines = "<p>line".repeat(30);
    for (after, scale) in [("", 1.0), ("<div style='height: 900px'></div>", 1.5)] {
        let html = format!("<div class=box style='height: 200px'>{lines}</div>{after}");
        let size = Viewport {
            width: (300.0 * scale) as u32,
            height: (200.0 * scale) as u32,
            scale,
            scrollbar: 15,
        };
        let mut page = load_at(&html, "rust-browser:test/x", size);
        press(&mut page, 20.0, 100.0);
        let last = (200.0 * scale - 1.0) / scale;
        assert_eq!(go(&mut page, 20.0, last - 1.0 / scale), [Event::Changed]);
        assert_eq!(page.resumes_in(), None, "{scale}: not there yet");
        assert_eq!(go(&mut page, 20.0, last), [Event::Changed], "{scale}");
        assert!(page.resumes_in().is_some(), "{scale}");
    }
}

/// Neither its link nor what is marked has to do with a press on a scrollbar.
#[test]
fn a_bar_of_a_box_in_a_link_is_not_the_link() {
    let html = format!(
        "<a href=other><div class=box style='width: 100px; height: 60px'>{}</div></a><p>keep",
        lines("a")
    );
    let mut page = load(&html);
    let (on_link, on_bar) = ((20.0, 10.0), (92.0, 30.0));
    let middle_click = |page: &mut Page, (x, y): (f32, f32)| {
        page.input(Input::MiddlePressed { x, y });
        page.input(Input::MiddleReleased { x, y })
    };
    assert_eq!(middle_click(&mut page, on_link).len(), 1);
    assert_eq!(middle_click(&mut page, on_bar), []);
    assert!(page.menu_at(on_link.0, on_link.1).link.is_some());
    // Marks the word below the box.
    press(&mut page, 1.0, 70.0);
    go(&mut page, 24.0, 70.0);
    release(&mut page, 24.0, 70.0);
    let menu = page.menu_at(on_bar.0, on_bar.1);
    assert_eq!((menu.link, menu.marked), (None, false));
    assert!(menu.changed.is_none(), "what is marked stays");
    assert!(page.menu_at(10.0, 70.0).marked);
}

#[test]
fn the_wheel_over_the_border_of_a_box_scrolls_it() {
    let look = "width: 100px; height: 60px; border: 20px solid";
    let html = format!(
        "<div class=box style='{look}'>{}</div><div style='height: 900px'></div>",
        lines("a")
    );
    let mut page = load(&html);
    assert_eq!(
        wheel(&mut page, (10.0, 50.0), [0.0, 30.0]),
        [Event::Changed]
    );
    let beside = wheel(&mut page, (150.0, 50.0), [0.0, 30.0]);
    assert_eq!(beside, [Event::Scrolled { x: 0.0, y: 30.0 }]);
}

/// A bar that is held where it cannot scroll any further has nothing to wait for.
#[test]
fn a_bar_held_past_its_end_goes_to_sleep_there() {
    let html = format!(
        "<div class=box style='width: 100px; height: 60px'>{}</div>",
        "<p>line".repeat(4)
    );
    let mut page = load(&html);
    press(&mut page, 92.0, 57.0);
    go(&mut page, 92.0, 150.0);
    assert_eq!(page.resumes_in(), None);
}
