//! Pages past the engine's limits show what they have and say so. These pages
//! are generated here and do not ship.

use own_engine::{Drawn, Event, Fonts, Notice, Page, Picture, Resources, Viewport};
use std::path::Path;
use std::time::Instant;

const WIDTH: u32 = 200;
const HEIGHT: u32 = 100;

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
        scrollbar: 15
    }));
    page
}

fn draw(page: &mut Page) -> (Drawn, Picture) {
    let mut picture = Picture::new(WIDTH, HEIGHT).unwrap();
    let drawn = page.draw(&mut picture).unwrap();
    (drawn, picture)
}

fn pixel(picture: &Picture, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * picture.width() + x) * 4) as usize;
    picture.pixels()[at..at + 3].try_into().unwrap()
}

/// `boxes` boxes whose dashed borders take 8,000 drawing steps each, a blue box
/// painted before them and a red one after them, which `around` may wrap.
fn dashed(boxes: usize, around: (&str, &str)) -> String {
    format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }}
        .d {{ position: absolute; top: 60px; left: 0; width: 9998px; height: 9998px; border: 1px dashed green }}
        .first, .last {{ position: absolute; top: 0; left: 0; width: 50px; height: 50px; background: blue }}
        .last {{ left: 100px; background: red }}</style>
        {}<div class=first></div>{}<div class=last></div>{}",
        around.0,
        "<div class=d></div>".repeat(boxes),
        around.1
    )
}

const BLUE: [u8; 3] = [0, 0, 255];
const RED: [u8; 3] = [255, 0, 0];
const WHITE: [u8; 3] = [255; 3];

#[test]
fn a_picture_under_a_million_steps_is_complete() {
    let (drawn, picture) = draw(&mut load(&dashed(120, ("", ""))));
    assert_eq!(drawn, Drawn::Complete);
    assert_eq!(pixel(&picture, 20, 20), BLUE);
    assert_eq!(pixel(&picture, 120, 20), RED);
}

#[test]
fn a_picture_past_a_million_steps_shows_the_first_million() {
    let (drawn, picture) = draw(&mut load(&dashed(130, ("", ""))));
    assert_eq!(drawn, Drawn::CutShort);
    assert_eq!(pixel(&picture, 20, 20), BLUE);
    assert_eq!(pixel(&picture, 120, 20), WHITE);
}

#[test]
fn what_is_drawn_as_one_still_shows_when_it_is_cut_short() {
    let faded = ("<div style='opacity: 0.5'>", "</div>");
    let (drawn, picture) = draw(&mut load(&dashed(130, faded)));
    assert_eq!(drawn, Drawn::CutShort);
    assert_eq!(pixel(&picture, 20, 20), [127, 127, 255]);
    assert_eq!(pixel(&picture, 120, 20), WHITE);
}

/// Far fewer nodes than may be kept, but with their boxes and text they would
/// take more memory than a page process has.
#[test]
fn a_page_that_does_not_fit_in_memory_says_so_and_shows_its_start() {
    let start = dashed(0, ("", ""));
    let text = "a b ".repeat(1_800_000);
    let mut page = load(&(start.clone() + &text + "<p>Not even this."));
    assert_eq!(page.next_event(), Some(Event::Notice(Notice::TooLarge)));
    assert_eq!(page.next_event(), None);
    let (_, picture) = draw(&mut page);
    assert_eq!(pixel(&picture, 20, 20), BLUE);

    let mut page = load(&(start + &text[..40_000]));
    assert_eq!(page.next_event(), None);

    // A line may end after each of these letters, which takes more.
    let letters = "a".repeat(4 << 20);
    let page = |style: &str| load(&format!("<!DOCTYPE html><p style='{style}'>{letters}"));
    assert_eq!(page("overflow-wrap: anywhere").next_event(), None);
    let too_large = Some(Event::Notice(Notice::TooLarge));
    assert_eq!(page("word-break: break-all").next_event(), too_large);
}

/// What a page has too much of besides boxes and text: rules, selectors, attributes and
/// lines. It keeps the first of them.
#[test]
fn rules_attributes_and_lines_that_do_not_fit_in_memory_say_so() {
    let start = dashed(0, ("", ""));
    let style = |rules: String| format!("{start}<style>{rules}</style><p>a");
    let too_large = Some(Event::Notice(Notice::TooLarge));
    for (what, page) in [
        ("rules", style("b{top:0}".repeat(900_000))),
        ("variables", style("b{--a:0}".repeat(900_000))),
        (
            "attributes",
            start.clone() + &"<i a b c d e f g h>".repeat(500_000),
        ),
        (
            "lines",
            start.clone() + "<p style='width: 0'>" + &"a ".repeat(600_000),
        ),
    ] {
        let mut page = load(&page);
        // How many lines there are is known once it has a page area.
        let (_, picture) = draw(&mut page);
        assert_eq!(page.next_event(), too_large, "{what}");
        assert_eq!(pixel(&picture, 20, 20), BLUE, "{what}");
    }
    // Selectors inside others count too, and so do the parts of inline boxes on each line.
    for (what, page) in [
        (
            "selectors",
            style(format!("b:not({}i){{top:0}}", "i,".repeat(50_000)).repeat(20)),
        ),
        (
            "open boxes",
            format!(
                "{start}<p style='width: 0'>{}{}",
                "<b>".repeat(100),
                "a ".repeat(20_000)
            ),
        ),
    ] {
        let mut page = load(&page);
        draw(&mut page);
        assert_eq!(page.next_event(), too_large, "{what}");
    }
    // As many lines as there may be are not too many.
    let mut page = load(&(start.clone() + "<pre>" + &"a\n".repeat(500_000)));
    draw(&mut page);
    assert_eq!(page.next_event(), None);
    // A rule of very many selectors is left out whole, which the page says, and it has all
    // else.
    let mut page = load(&style("b,".repeat(100_000) + "p { background: red }"));
    assert_eq!(page.next_event(), too_large);
    assert_eq!(pixel(&draw(&mut page).1, 20, 20), BLUE);
    let listed = page
        .ignored()
        .iter()
        .any(|what| what.contains("too many selectors"));
    assert!(listed);
}

/// Each line of a word that is broken goes through its own letters only, also when there is
/// a float far behind them.
#[test]
fn a_very_long_word_is_broken_in_reasonable_time() {
    // How the time grows, not how long it takes, so that a slow or busy machine passes.
    // Eight times the letters take about eight times as long; going through the rest of the
    // word for each line would take 64 times.
    let check = |few: usize, word: &dyn Fn(usize) -> String| {
        let time = |letters: usize| {
            let style = "width: 0; overflow-wrap: anywhere";
            let page = format!("<!DOCTYPE html><p style='{style}'>{}", word(letters));
            let started = Instant::now();
            draw(&mut load(&page));
            started.elapsed()
        };
        let least = (0..3).map(|_| time(few)).min().unwrap_or_default();
        let many = time(few * 8);
        assert!(many < least * 24, "{least:?} became {many:?}");
    };
    check(20_000, &|letters| "a".repeat(letters));
    check(4_000, &|letters| "a<b>b</b>".repeat(letters));
    check(4_000, &|letters| {
        format!(
            "{}<i style='float: left'>c</i>",
            "a<b>b</b>".repeat(letters)
        )
    });
}

/// The parts of tables that a page leaves out take memory like those it has.
#[test]
fn parts_of_tables_that_do_not_fit_in_memory_say_so() {
    let page = |tables: usize| {
        let tables = "<div>a</div>".repeat(tables);
        load(&format!(
            "<!DOCTYPE html><style>div {{ display: table }}</style>{tables}"
        ))
    };
    let too_large = Some(Event::Notice(Notice::TooLarge));
    assert_eq!(page(120_000).next_event(), too_large);
    assert_eq!(page(60_000).next_event(), None);
}

/// What a control says takes memory like any other text, and the width of a list
/// is measured without keeping all of it.
#[test]
fn a_label_that_does_not_fit_in_memory_says_so() {
    let long = "a b ".repeat(1_800_000);
    for page in [
        format!("<!DOCTYPE html><textarea placeholder='{long}'></textarea>"),
        format!("<!DOCTYPE html><select><option>{long}</select>"),
    ] {
        let mut page = load(&page);
        assert_eq!(page.next_event(), Some(Event::Notice(Notice::TooLarge)));
        draw(&mut page);
    }
}
