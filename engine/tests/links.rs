//! Following links through the engine's public calls: a press and a release of
//! the pointer's main button on the same link ask for its address.

mod shipped;

use own_engine::{Event, Fonts, Input, MAX_ADDRESS, Opens, Page, Picture, Resources, Viewport};
use std::path::Path;

fn load(html: &[u8], base: &str) -> Page {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(read)),
        style_sheets: vec![],
        images: vec![],
    };
    let mut page = Page::load(html, base, resources);
    assert!(page.set_viewport(Viewport {
        width: 400,
        height: 300,
        scale: 1.0,
        scrollbar: 0
    }));
    while page.next_event().is_some() {}
    page
}

/// A page with one line of 20px text at its top-left corner.
fn line(contents: &str) -> Page {
    let html = format!(
        "<!DOCTYPE html><style>body {{ margin: 0; font: 20px Arial; font-size: 20px }}</style>{contents}"
    );
    load(html.as_bytes(), "rust-browser:test/here")
}

fn click(page: &mut Page, from: (f32, f32), to: (f32, f32)) -> Vec<Event> {
    let mut events = page.input(Input::PointerPressed {
        x: from.0,
        y: from.1,
        clicks: 1,
        shift: false,
    });
    events.extend(page.input(Input::PointerReleased {
        x: to.0,
        y: to.1,
        control: false,
    }));
    events
}

fn followed(address: &str) -> Vec<Event> {
    opened(address, Opens::Here)
}

fn opened(address: &str, opens: Opens) -> Vec<Event> {
    vec![Event::LinkFollowed {
        address: address.into(),
        opens,
    }]
}

const AT: (f32, f32) = (5.0, 12.0);

#[test]
fn the_start_pages_links_lead_to_every_other_test_page() {
    let pages = shipped::files("html");
    let start = pages.iter().find(|page| shipped::name(page) == "start");
    let mut page = load(&start.unwrap().bytes, "rust-browser:test/start");
    assert!(page.set_viewport(Viewport {
        width: 1200,
        height: 1200,
        scale: 1.0,
        scrollbar: 0
    }));
    // Every point of one column through the links' first letters.
    let mut found = Vec::new();
    for y in 0..1200 {
        let at = (75.0, y as f32);
        for event in click(&mut page, at, at) {
            let Event::LinkFollowed { address, .. } = event else {
                panic!("a click gave {event:?}");
            };
            if !found.contains(&address) {
                found.push(address);
            }
        }
    }
    found.sort();
    let mut others: Vec<String> = pages
        .iter()
        .map(shipped::name)
        .filter(|&name| name != "start")
        .map(|name| format!("rust-browser:test/{name}"))
        .collect();
    others.sort();
    assert_eq!(others.len(), 13);
    assert_eq!(found, others);
}

#[test]
fn a_click_inside_a_link_follows_it_and_one_beside_it_does_not() {
    let mut page = line("<a href=boxes>one <b>two</b></a> three");
    assert_eq!(
        click(&mut page, AT, AT),
        followed("rust-browser:test/boxes")
    );
    // "one " is 35.6 pixels wide in Arial at 20px.
    let two = (45.0, 12.0);
    assert_eq!(
        click(&mut page, two, two),
        followed("rust-browser:test/boxes")
    );
    // From one word of the link to the other is still one link.
    assert_eq!(
        click(&mut page, AT, two),
        followed("rust-browser:test/boxes")
    );
    for beside in [(90.0, 12.0), (300.0, 12.0), (5.0, 200.0)] {
        assert_eq!(click(&mut page, beside, beside), []);
        assert_eq!(click(&mut page, AT, beside), []);
        assert_eq!(click(&mut page, beside, AT), []);
    }
}

#[test]
fn a_release_without_a_press_follows_nothing() {
    let mut page = line("<a href=boxes>one</a>");
    assert_eq!(
        page.input(Input::PointerReleased {
            x: AT.0,
            y: AT.1,
            control: false,
        }),
        []
    );
    assert_eq!(
        click(&mut page, AT, AT),
        followed("rust-browser:test/boxes")
    );
    assert_eq!(
        page.input(Input::PointerReleased {
            x: AT.0,
            y: AT.1,
            control: false,
        }),
        []
    );
}

#[test]
fn a_link_that_asks_for_a_window_of_its_own_opens_in_front() {
    let asks = |html: &str| {
        let events = click(&mut line(html), AT, AT);
        let [Event::LinkFollowed { opens, .. }] = events[..] else {
            panic!("{html}: {events:?}");
        };
        opens == Opens::InFront
    };
    for (target, own_window) in [
        ("_blank", true),
        ("_BLANK", true),
        // There is no other window or frame with a name.
        ("story", true),
        ("", false),
        ("_self", false),
        ("_Parent", false),
        ("_top", false),
    ] {
        let link = format!("<a href=boxes target='{target}'>one</a>");
        assert_eq!(asks(&link), own_window, "{target:?}");
        let by_base = format!("<base target='{target}'><a href=boxes>one</a>");
        assert_eq!(asks(&by_base), own_window, "{target:?} of the page");
    }
    // The link's own word counts, and of several bases the first with one.
    assert!(!asks(
        "<base target=_blank><a href=boxes target=_self>one</a>"
    ));
    assert!(!asks(
        "<base href=/><base target=_top><base target=_blank><a href=boxes>one</a>"
    ));
}

#[test]
fn a_click_with_control_or_the_middle_button_opens_a_link_behind() {
    for link in [
        "<a href=boxes>one</a>",
        "<a href=boxes target=_blank>one</a>",
    ] {
        let mut page = line(&format!("{link} two"));
        let behind = opened("rust-browser:test/boxes", Opens::Behind);
        page.input(Input::PointerPressed {
            x: AT.0,
            y: AT.1,
            clicks: 1,
            shift: false,
        });
        let released = page.input(Input::PointerReleased {
            x: AT.0,
            y: AT.1,
            control: true,
        });
        assert_eq!(released, behind);

        let mut middle = |from: (f32, f32), to: (f32, f32)| {
            let mut events = page.input(Input::MiddlePressed {
                x: from.0,
                y: from.1,
            });
            events.extend(page.input(Input::MiddleReleased { x: to.0, y: to.1 }));
            events
        };
        assert_eq!(middle(AT, AT), behind);
        let beside = (60.0, 12.0);
        assert_eq!(middle(AT, beside), []);
        assert_eq!(middle(beside, AT), []);
        let released = page.input(Input::MiddleReleased { x: AT.0, y: AT.1 });
        assert_eq!(released, []);
    }
}

#[test]
fn the_menu_is_told_the_link_at_its_point() {
    let mut page = line("<a href=boxes target=_blank>one</a> two");
    let link = page.menu_at(AT.0, AT.1).link;
    assert_eq!(link.as_deref(), Some("rust-browser:test/boxes"));
    for (x, y) in [(60.0, 12.0), (5.0, 200.0), (-1.0, 12.0)] {
        assert_eq!(page.menu_at(x, y).link, None);
    }
}

#[test]
fn only_an_a_element_with_an_address_is_a_link() {
    for none in [
        "<a>one</a>",
        "<a name=x>one</a>",
        "<span href=boxes>one</span>",
        "one",
    ] {
        assert_eq!(click(&mut line(none), AT, AT), [], "{none}");
    }
}

#[test]
fn addresses_are_handed_out_whole_for_the_browser_to_check() {
    for (href, address) in [
        ("rust-browser:test/rules", "rust-browser:test/rules"),
        ("https://example.com/?a#b", "https://example.com/?a#b"),
        ("javascript:alert(1)", "javascript:alert(1)"),
        (" rules ", "rust-browser:test/rules"),
        ("#part", "rust-browser:test/here#part"),
        ("?a=b", "rust-browser:test/here?a=b"),
        ("", "rust-browser:test/here"),
        // No address: as it is written.
        ("https://a b/", "https://a b/"),
    ] {
        let mut page = line(&format!("<a href='{href}'>one</a>"));
        assert_eq!(click(&mut page, AT, AT), followed(address), "{href:?}");
    }
}

#[test]
fn a_link_leads_where_the_base_element_says() {
    let mut page = line("<base href='https://example.com/a/b'><a href='../c?d#e'>one</a>");
    assert_eq!(
        click(&mut page, AT, AT),
        followed("https://example.com/c?d#e")
    );
}

#[test]
fn a_link_over_the_longest_address_comes_as_written() {
    let start = "rust-browser:test/";
    let longest = "x".repeat(MAX_ADDRESS - start.len());
    let mut page = line(&format!("<a href='{longest}'>one</a>"));
    let whole = format!("{start}{longest}");
    assert_eq!(click(&mut page, AT, AT), followed(&whole));
    let mut page = line(&format!("<a href='{longest}x'>one</a>"));
    let written = format!("{longest}x");
    assert_eq!(click(&mut page, AT, AT), followed(&written));
}

#[test]
fn a_link_is_found_where_scrolling_left_it() {
    let mut page =
        line("<div style='height: 500px'></div><a href=boxes>one</a><div style='height: 900px'>");
    assert_eq!(click(&mut page, AT, AT), []);
    page.input(Input::Wheel { x: 0.0, y: 500.0 });
    assert_eq!(
        click(&mut page, AT, AT),
        followed("rust-browser:test/boxes")
    );
}

#[test]
fn a_page_opened_part_way_down_starts_there_as_far_as_it_reaches() {
    let tall =
        b"<!DOCTYPE html><style>body { margin: 0 } div { height: 3000px }</style><div></div>";
    let draw = |page: &mut Page| {
        let mut picture = Picture::new(400, 300).unwrap();
        page.draw(&mut picture).unwrap();
    };
    let mut page = load(tall, "");
    page.start_at(0.0, 700.0);
    draw(&mut page);
    // The position asked for is not news.
    assert_eq!(page.next_event(), None);
    assert_eq!(
        page.input(Input::Wheel { x: 0.0, y: 1.0 }),
        [Event::Scrolled { x: 0.0, y: 701.0 }]
    );

    let mut page = load(tall, "");
    page.start_at(0.0, 9000.0);
    draw(&mut page);
    assert_eq!(
        page.next_event(),
        Some(Event::Scrolled { x: 0.0, y: 2700.0 })
    );
}
