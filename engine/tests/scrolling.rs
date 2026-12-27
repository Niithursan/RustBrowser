//! Scrolling a page through the engine's public calls. What a scrolled page
//! shows is checked against a taller picture of the same page that was never
//! scrolled.

use own_engine::{Event, Fonts, Input, Key, Modifiers, Page, Picture, Resources, Viewport};
use std::path::Path;

fn load(html: &[u8]) -> Page {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(read)),
        style_sheets: vec![],
        images: vec![],
    };
    Page::load(html, "rust-browser:test/x", resources)
}

fn boxes() -> Page {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("pages/boxes.html");
    let mut page = load(&std::fs::read(path).unwrap());
    while page.next_event().is_some() {}
    page
}

/// A page exactly 3000 CSS pixels tall.
fn tall() -> Page {
    load(b"<!DOCTYPE html><style>body { margin: 0 } div { height: 3000px }</style><div></div>")
}

fn draw(page: &mut Page, width: u32, height: u32, scale: f32) -> Picture {
    assert!(page.set_viewport(Viewport {
        width,
        height,
        scale,
        scrollbar: 0
    }));
    let mut picture = Picture::new(width, height).unwrap();
    page.draw(&mut picture).unwrap();
    picture
}

fn press(page: &mut Page, key: Key) -> Vec<Event> {
    page.input(Input::Key {
        key,
        modifiers: Modifiers::default(),
    })
}

fn scrolled(y: f32) -> Vec<Event> {
    vec![Event::Scrolled { x: 0.0, y }]
}

#[test]
fn a_scrolled_page_shows_what_a_taller_picture_shows_lower_down() {
    for scale in [1u32, 2] {
        let (width, row) = (600 * scale, (600 * scale * 4) as usize);
        let whole = draw(&mut boxes(), width, 2200 * scale, scale as f32);
        let mut page = boxes();
        let top = draw(&mut page, width, 400 * scale, scale as f32);
        assert!(top.pixels() == &whole.pixels()[..top.pixels().len()]);
        assert_eq!(
            page.input(Input::Wheel { x: 0.0, y: 301.0 }),
            scrolled(301.0)
        );
        let lower = draw(&mut page, width, 400 * scale, scale as f32);
        let from = (301 * scale) as usize * row;
        assert!(
            lower.pixels() == &whole.pixels()[from..from + lower.pixels().len()],
            "scale {scale}"
        );
    }
}

#[test]
fn scroll_positions_are_css_pixels_and_stop_at_the_ends_of_the_page() {
    let mut page = tall();
    draw(&mut page, 200, 800, 2.0);
    // 800 screen pixels at scale 2 show 400 CSS pixels.
    assert_eq!(page.input(Input::Wheel { x: 0.0, y: -10.0 }), []);
    assert_eq!(
        page.input(Input::Wheel { x: 0.0, y: 100.0 }),
        scrolled(100.0)
    );
    assert_eq!(
        page.input(Input::Wheel { x: 0.0, y: 1e9 }),
        scrolled(2600.0)
    );
    assert_eq!(page.input(Input::Wheel { x: 0.0, y: 10.0 }), []);
    assert_eq!(
        page.input(Input::Wheel {
            x: 0.0,
            y: f32::NAN
        }),
        []
    );
    assert_eq!(
        page.input(Input::Wheel { x: 0.0, y: -600.0 }),
        scrolled(2000.0)
    );
}

#[test]
fn scroll_keys_move_by_lines_screens_and_to_the_ends() {
    let mut page = tall();
    draw(&mut page, 200, 400, 1.0);
    assert_eq!(press(&mut page, Key::Down), scrolled(40.0));
    assert_eq!(press(&mut page, Key::Up), scrolled(0.0));
    assert_eq!(press(&mut page, Key::Up), []);
    // A screen less an eighth, so the last lines stay in sight.
    assert_eq!(press(&mut page, Key::PageDown), scrolled(350.0));
    assert_eq!(press(&mut page, Key::Character(' ')), scrolled(700.0));
    assert_eq!(press(&mut page, Key::PageUp), scrolled(350.0));
    assert_eq!(press(&mut page, Key::End), scrolled(2600.0));
    assert_eq!(press(&mut page, Key::Home), scrolled(0.0));
    let with = |modifiers| Input::Key {
        key: Key::Character(' '),
        modifiers,
    };
    assert_eq!(press(&mut page, Key::End), scrolled(2600.0));
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    assert_eq!(page.input(with(shift)), scrolled(2250.0));
    let control = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    assert_eq!(page.input(with(control)), []);
    let home = Input::Key {
        key: Key::Home,
        modifiers: control,
    };
    assert_eq!(page.input(home), scrolled(0.0));
}

#[test]
fn input_that_scrolls_nothing_changes_nothing() {
    let mut page = tall();
    // No page area yet.
    assert_eq!(page.input(Input::Wheel { x: 0.0, y: 50.0 }), []);
    draw(&mut page, 200, 400, 1.0);
    assert_eq!(press(&mut page, Key::Character('a')), []);
    assert_eq!(press(&mut page, Key::Enter), []);
    assert_eq!(page.input(Input::Text("a".into())), []);
    assert_eq!(
        page.input(Input::PointerMoved {
            x: 5.0,
            y: 5.0,
            held: false
        }),
        []
    );
    assert_eq!(page.input(Input::Focus(true)), []);

    // A page that fits does not scroll.
    let mut page = load(b"<p>short</p>");
    draw(&mut page, 200, 400, 1.0);
    assert_eq!(press(&mut page, Key::End), []);
}

#[test]
fn a_page_scrolls_to_contents_that_stick_out_of_their_box() {
    let mut page = load(
        b"<!DOCTYPE html><style>body { margin: 0; height: 10px } div { height: 900px }</style><div></div>",
    );
    draw(&mut page, 200, 400, 1.0);
    assert_eq!(press(&mut page, Key::End), scrolled(500.0));
}

#[test]
fn a_new_size_keeps_the_scroll_position_while_the_page_is_long_enough() {
    let mut page = tall();
    draw(&mut page, 200, 400, 1.0);
    page.input(Input::Wheel { x: 0.0, y: 2000.0 });
    draw(&mut page, 300, 500, 1.0);
    assert_eq!(page.next_event(), None);
    // The same area at twice the scale shows half as much of the page.
    draw(&mut page, 300, 500, 2.0);
    assert_eq!(page.next_event(), None);
    draw(&mut page, 300, 1800, 1.0);
    assert_eq!(
        page.next_event(),
        Some(Event::Scrolled { x: 0.0, y: 1200.0 })
    );
    assert_eq!(page.next_event(), None);
}

#[test]
fn scrolling_right_after_a_new_size_starts_from_where_the_page_then_is() {
    let mut page = tall();
    draw(&mut page, 200, 400, 1.0);
    press(&mut page, Key::End);
    // Not drawn yet at the new size, which reaches only to 1200.
    assert!(page.set_viewport(Viewport {
        width: 200,
        height: 1800,
        scale: 1.0,
        scrollbar: 0
    }));
    assert_eq!(press(&mut page, Key::Up), scrolled(1160.0));
    // Nothing older is reported after it.
    assert_eq!(page.next_event(), None);
}

#[test]
fn the_background_is_the_canvas_colour() {
    let colour = |html: &[u8]| {
        let mut page = load(html);
        assert_eq!(page.background(), [255; 3]);
        draw(&mut page, 20, 20, 1.0);
        page.background()
    };
    assert_eq!(
        colour(b"<body style='background: #123456'>x"),
        [0x12, 0x34, 0x56]
    );
    assert_eq!(colour(b"<p>x"), [255; 3]);
}
