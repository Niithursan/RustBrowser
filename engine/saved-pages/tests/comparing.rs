//! Each rule that a saved page fails by, and each accepted exception, with a small page of
//! our own. Drawn as it should be, it stands for the system engine's recording.

use own_engine_saved_pages::compare::{Excepted, Numbers, compare};
use own_engine_saved_pages::folder::Got;
use own_engine_saved_pages::own::{self, Opened};
use own_engine_saved_pages::recording::{Layout, View};

const ADDRESS: &str = "https://ours.example/page";

/// Ten lines of ten words with nine letters: a page of 1,000 letters with the last line.
const LINES: &str = "<p>wordsaway wordsaway wordsaway wordsaway wordsaway \
     wordsaway wordsaway wordsaway wordsaway wordsaway</p>";

fn file(address: &str, kind: &str, bytes: &[u8]) -> Got {
    Got {
        address: address.into(),
        moved_to: None,
        status: 200,
        headers: vec![("content-type".into(), kind.into())],
        bytes: bytes.to_vec(),
    }
}

fn open(html: &str) -> Opened {
    let html = format!(
        "<!DOCTYPE html><meta charset=utf-8><style>body {{ font: 16px/24px monospace }}</style>{html}"
    );
    let picture = include_bytes!("../../pages/pictures-scene.png");
    let files = [
        file(ADDRESS, "text/html", html.as_bytes()),
        file("https://ours.example/a.png", "image/png", picture),
        file("https://ours.example/b.svg", "image/svg+xml", b"<svg/>"),
    ];
    let opened = own::open(&files, View::WIDE, own::fonts().unwrap()).unwrap();
    assert!(opened.is_whole);
    opened
}

fn compared_at(address: &str, system: &Layout, own: &Opened) -> Numbers {
    compare(address, system, own, &mut |line| println!("{line}"))
}

/// What is counted when the page should look like the first and looks like the second.
fn compared(good: &str, own: &str) -> Numbers {
    compared_at(ADDRESS, &open(good).layout, &open(own))
}

/// The same with ten lines above, so that a word is a small part of the page.
fn below_lines(good: &str, own: &str) -> Numbers {
    let lines = LINES.repeat(10);
    compared(&format!("{lines}{good}"), &format!("{lines}{own}"))
}

#[test]
fn a_page_that_looks_the_same_passes() {
    let page = "<h1>One</h1><p>Two <a href=/x>three</a></p><img src=a.png width=90 height=60>";
    let numbers = compared(page, page);
    assert!(numbers.passes(), "{numbers:?}");
    assert_eq!((numbers.letters, numbers.pictures), (11, 1));
    assert_eq!(numbers.excepted, Excepted::default());
}

#[test]
fn a_page_without_text_does_not_pass() {
    assert!(!compared("", "").passes());
}

#[test]
fn more_than_a_tenth_of_the_text_out_of_place_fails() {
    let page = |moved: usize| {
        let away = "<div style='margin-left: 300px'>".to_owned() + LINES + "</div>";
        away.repeat(moved) + &LINES.repeat(10 - moved)
    };
    let numbers = compared(&page(0), &page(1));
    assert_eq!((numbers.out_of_place, numbers.letters), (90, 900));
    assert!(numbers.passes(), "a tenth: {numbers:?}");
    let numbers = compared(&page(0), &page(2));
    assert_eq!(numbers.out_of_place, 180);
    assert!(!numbers.passes(), "{numbers:?}");
}

#[test]
fn text_only_one_engine_has_room_for_is_not_out_of_place() {
    // Another font breaks lines elsewhere and makes centred text wider.
    let page = |spacing: &str| {
        let words = "some words that fill a few lines <b>and more</b> of them <i>to the end</i> ";
        let words = words.repeat(4);
        format!(
            "<div style='width: 600px; letter-spacing: {spacing}'><p>{words}</p></div>\
             <p style='text-align: center; letter-spacing: {spacing}'>In the middle</p>"
        )
    };
    let numbers = compared(&page("0"), &page("1px"));
    assert_eq!(numbers.out_of_place, 0, "{numbers:?}");
    assert!(numbers.passes(), "{numbers:?}");
}

#[test]
fn a_text_much_wider_than_it_should_be_is_out_of_place() {
    let page = |width: u32| format!("<div style='width: {width}px'>{LINES}</div>");
    assert_eq!(compared(&page(300), &page(900)).out_of_place, 90);
}

#[test]
fn text_that_only_the_own_engine_shows_is_out_of_place() {
    let numbers = below_lines("<p hidden>Menu</p>", "<p>Menu</p>");
    assert_eq!((numbers.out_of_place, numbers.letters), (4, 904));
}

#[test]
fn more_than_a_twentieth_of_the_text_hard_to_see_fails() {
    let page = |faint: usize| {
        let there = LINES.repeat(20 - faint);
        there + "<div style='color: #ddd'>" + &LINES.repeat(faint) + "</div>"
    };
    let numbers = compared(&page(0), &page(1));
    assert_eq!((numbers.hard_to_see, numbers.letters), (90, 1800));
    assert!(numbers.passes(), "a twentieth: {numbers:?}");
    let numbers = compared(&page(0), &page(2));
    assert_eq!(numbers.hard_to_see, 180);
    assert!(!numbers.passes(), "{numbers:?}");
    // The site wants it so.
    assert_eq!(compared(&page(2), &page(2)).hard_to_see, 0);
}

#[test]
fn a_missing_word_fails() {
    let good = "<p>One <span>word</span></p>";
    for gone in ["visibility: hidden", "display: none", "opacity: 0"] {
        let own = format!("<p>One <span style='{gone}'>word</span></p>");
        let numbers = below_lines(good, &own);
        assert_eq!(numbers.missing, 1, "{gone}");
        assert!(!numbers.passes(), "{gone}: {numbers:?}");
    }
    let numbers = below_lines(good, "<p>One</p>");
    assert_eq!(numbers.missing, 1, "not on the page at all");
    let cover = "<div style='position: relative; margin-top: -24px; height: 24px; \
                 background: #eee'></div>";
    let numbers = below_lines(
        "<p>Word</p>",
        &format!("<p style='margin: 0'>Word</p>{cover}"),
    );
    assert_eq!(numbers.missing, 1, "covered");
}

#[test]
fn a_word_that_is_cut_off_fails() {
    let own = [
        "<div style='height: 1px; overflow: hidden'>Word</div>",
        "<div style='position: absolute; left: -500px'>Word</div>",
    ];
    for own in own {
        let numbers = below_lines("<div>Word</div>", own);
        assert_eq!((numbers.cut_off, numbers.missing), (1, 0), "{own}");
        assert!(!numbers.passes(), "{own}: {numbers:?}");
    }
}

#[test]
fn overlapping_words_fail() {
    let good = "<div>First</div><div>Other</div>";
    let own = "<div>First</div><div style='margin-top: -20px'>Other</div>";
    let numbers = below_lines(good, own);
    assert_eq!(numbers.overlapping, 2);
    assert!(!numbers.passes(), "{numbers:?}");
    assert_eq!(below_lines(own, own).overlapping, 0, "the site wants it so");
    // Lines that touch are not over each other.
    let tight = "<div style='line-height: 0.95'><div>First</div><div>Other</div></div>";
    assert_eq!(below_lines(good, tight).overlapping, 0);
}

#[test]
fn text_in_another_order_fails() {
    let page = |direction: &str| {
        format!(
            "<div style='display: flex; flex-direction: {direction}'><p>One</p><p>Two</p></div>"
        )
    };
    for (good, own) in [("row", "row-reverse"), ("column", "column-reverse")] {
        let numbers = below_lines(&page(good), &page(own));
        assert_eq!(numbers.out_of_order, 1, "{own}");
        assert!(!numbers.passes(), "{own}: {numbers:?}");
    }
}

#[test]
fn a_missing_or_misplaced_picture_fails() {
    let picture = "<p>Above</p><img src=a.png alt=A width=90 height=60><p>Below</p>";
    let numbers = below_lines(picture, &picture.replace("a.png", "gone.png"));
    assert_eq!((numbers.pictures, numbers.pictures_missing), (1, 1));
    assert!(!numbers.passes(), "{numbers:?}");
    let numbers = below_lines(
        picture,
        &picture.replace("<img", "<img style='display: none'"),
    );
    assert_eq!(numbers.pictures_missing, 1);
    for style in [
        "margin-left: 60px",
        "width: 200px",
        "height: 20px",
        "position: relative; top: 90px",
    ] {
        let own = picture.replace("<img", &format!("<img style='{style}'"));
        let numbers = below_lines(picture, &own);
        assert_eq!(numbers.pictures_misplaced, 1, "{style}");
        assert!(!numbers.passes(), "{style}: {numbers:?}");
    }
}

#[test]
fn a_picture_that_moves_with_the_text_around_it_is_in_its_place() {
    let picture = "<p>Above</p><img src=a.png width=90 height=60><p>Below</p>";
    let own = format!("<div style='height: 400px'></div>{picture}");
    let numbers = compared(picture, &own);
    assert!(numbers.passes(), "{numbers:?}");
}

#[test]
fn a_picture_that_only_takes_room_is_not_of_the_contents() {
    let numbers = below_lines("<img src=a.png width=1 height=1>", "");
    assert_eq!(numbers.pictures, 0);
}

#[test]
fn a_picture_of_a_kind_we_do_not_have_only_keeps_its_space() {
    let mut system = open("<p>Logo</p><img src=b.svg width=80 height=40>");
    // The system engine has it.
    system.layout.pictures[0].own = Some([80.0, 40.0]);
    let own = open("<p>Logo</p><img src=b.svg width=80 height=40>");
    let numbers = compared_at(ADDRESS, &system.layout, &own);
    assert_eq!(numbers.pictures_missing + numbers.pictures_misplaced, 0);
    let own = open("<p>Logo</p><img src=b.svg width=8 height=4>");
    let numbers = compared_at(ADDRESS, &system.layout, &own);
    assert_eq!(numbers.pictures_misplaced, 1, "{numbers:?}");
}

#[test]
fn only_the_footer_of_gov_uk_may_be_in_one_column() {
    let lines = LINES.repeat(2);
    let links = "<p>Benefits</p><p>Business</p>";
    let good =
        format!("{lines}<footer><div style='display: flex; gap: 300px'>{links}</div></footer>");
    let own = format!("{lines}<footer>{links}</footer>");
    let (system, own) = (open(&good), open(&own));
    let gov_uk = compared_at("https://www.gov.uk/vat-rates", &system.layout, &own);
    assert_eq!((gov_uk.out_of_place, gov_uk.excepted.footer), (0, 1));
    assert!(gov_uk.passes(), "{gov_uk:?}");
    let other = compared_at(ADDRESS, &system.layout, &own);
    assert_eq!((other.out_of_place, other.excepted.footer), (8, 0));

    // Its text must still be there, and the rest of the page in its place.
    let without = open(&format!("{lines}<footer><p>Benefits</p></footer>"));
    let gov_uk = compared_at("https://www.gov.uk/vat-rates", &system.layout, &without);
    assert_eq!(gov_uk.missing, 1);
    let own = open(&format!("{lines}{links}"));
    let gov_uk = compared_at("https://www.gov.uk/vat-rates", &system.layout, &own);
    assert_eq!(gov_uk.excepted.footer, 0, "not in a footer");
}

#[test]
fn letters_that_no_font_has_may_be_empty_boxes() {
    let page = "<p>Japan \u{65e5}\u{672c}\u{56fd}</p>";
    let numbers = below_lines(page, page);
    assert_eq!(numbers.excepted.empty_boxes, 1);
    assert!(numbers.passes(), "{numbers:?}");
}

#[test]
fn hebrew_may_be_in_the_wrong_order() {
    let words = ["\u{5d9}\u{5e8}\u{5d5}", "\u{5e9}\u{5dc}\u{5d9}\u{5dd}"];
    let row = |way: &str| {
        let [one, two] = words;
        format!("<div style='display: flex; flex-direction: {way}'><b>{one}</b><b>{two}</b></div>")
    };
    let numbers = below_lines(&row("row-reverse"), &row("row"));
    assert!(numbers.excepted.hebrew > 0, "{numbers:?}");
    assert!(numbers.passes(), "{numbers:?}");
}

#[test]
fn a_closed_details_may_be_open() {
    let mut system = open("<details><summary>More</summary><p hidden>Inside</p></details>");
    let own = open("<details><summary>More</summary><p>Inside</p></details>");
    let inside = system
        .layout
        .texts
        .iter_mut()
        .find(|t| t.words[0].0 == "Inside");
    // How the system engine's text in a closed one is recorded.
    inside.unwrap().size = None;
    let numbers = compared_at(ADDRESS, &system.layout, &own);
    assert_eq!((numbers.excepted.details, numbers.out_of_place), (1, 0));
    assert!(numbers.passes(), "{numbers:?}");
}
