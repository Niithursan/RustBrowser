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
        format!(
            "<p>Name <span style='display: inline-flex; flex-direction: {way}'><b>{one}</b>\
             <b>{two}</b></span></p>"
        )
    };
    let numbers = below_lines(&row("row-reverse"), &row("row"));
    assert_eq!(numbers.excepted.hebrew, 1, "{numbers:?}");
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

// Where a text goes on after another, neither hides what is wrong with the other.

#[test]
fn a_squeezed_column_beside_a_label_is_out_of_place() {
    let page = |width: &str| {
        format!(
            "<div style='display: flex; gap: 10px'><b>Label</b>\
             <div style='width: {width}'>{}</div></div>",
            "wordsaway ".repeat(100)
        )
    };
    let numbers = compared(&page("1500px"), &page("200px"));
    assert!(numbers.out_of_place >= 900, "{numbers:?}");
}

#[test]
fn a_word_that_begins_a_line_somewhere_else_is_out_of_place() {
    let good = "<p>Label <b>value</b></p>";
    for style in [
        "display: block; margin-left: 1200px",
        "position: relative; top: 24px; left: 900px",
    ] {
        let numbers = below_lines(good, &format!("<p>Label <b style='{style}'>value</b></p>"));
        assert!(numbers.out_of_place >= 5, "{style}: {numbers:?}");
    }
}

#[test]
fn one_item_after_another_in_the_other_direction_is_out_of_order() {
    let page = |direction: &str| {
        format!(
            "<div style='display: flex; flex-direction: {direction}'><p>One</p><p>Two</p></div>"
        )
    };
    for (good, own) in [("row", "column-reverse"), ("column", "row-reverse")] {
        assert_eq!(
            below_lines(&page(good), &page(own)).out_of_order,
            1,
            "{own}"
        );
    }
    for (good, own) in [("row", "column"), ("column", "row")] {
        assert_eq!(
            below_lines(&page(good), &page(own)).out_of_order,
            0,
            "{own}"
        );
    }
}

#[test]
fn a_raised_word_on_the_next_line_is_in_order() {
    let page = |spacing: &str| {
        format!(
            "<p style='width: 200px; line-height: 18px; letter-spacing: {spacing}'>\
             Some words here<sup>12</sup> and <sup>3</sup> more</p>"
        )
    };
    for spacing in ["1px", "2px", "3px", "4px", "5px"] {
        let numbers = below_lines(&page("0"), &page(spacing));
        assert_eq!(numbers.out_of_order, 0, "{spacing}: {numbers:?}");
    }
}

#[test]
fn a_word_cut_off_in_part_fails() {
    for style in ["height: 11px", "width: 25px"] {
        let own = format!("<div style='overflow: hidden; {style}'>Words</div>");
        let numbers = below_lines("<div>Words</div>", &own);
        assert_eq!(numbers.cut_off, 1, "{style}");
    }
    let whole = "<div style='overflow: hidden; height: 20px'>Words</div>";
    assert_eq!(below_lines("<div>Words</div>", whole).cut_off, 0);
}

#[test]
fn a_picture_cut_off_in_part_fails() {
    let page = |width: u32| {
        format!(
            "<p>Above</p><div style='overflow: hidden; width: {width}px'>\
             <img src=a.png width=200 height=60></div>"
        )
    };
    assert_eq!(below_lines(&page(200), &page(110)).pictures_misplaced, 1);
}

#[test]
fn text_over_a_picture_overlaps_it() {
    let page = |margin: i32| {
        format!(
            "<img style='display: block' src=a.png width=300 height=100>\
             <p style='position: relative; margin: {margin}px 0 0'>Caption</p>"
        )
    };
    assert_eq!(below_lines(&page(0), &page(-50)).overlapping, 1);
    assert_eq!(
        below_lines(&page(-50), &page(-50)).overlapping,
        0,
        "wanted so"
    );
}

#[test]
fn lines_a_third_over_each_other_overlap() {
    let good = "<div>First</div><div>Other</div>";
    let own = "<div>First</div><div style='margin-top: -12px'>Other</div>";
    assert_eq!(below_lines(good, own).overlapping, 2);
}

#[test]
fn a_missing_picture_is_missing_even_if_the_system_engine_shows_another_kind() {
    // As with a `<picture>` that has a WebP and a JPEG file.
    let mut system = open("<p>Logo</p><img src=b.svg width=80 height=40>");
    system.layout.pictures[0].own = Some([80.0, 40.0]);
    let own = open("<p>Logo</p><img src=gone.png width=80 height=40>");
    let numbers = compared_at(ADDRESS, &system.layout, &own);
    assert_eq!(numbers.pictures_missing, 1);
}

// An exception is only for what was agreed.

#[test]
fn one_hebrew_word_excuses_nothing_else() {
    let hebrew = "\u{5d9}\u{5e8}\u{5d5}";
    let words = "wordsaway ".repeat(10);
    let text = |left: u32| format!("<div style='margin-left: {left}px'>{words} {hebrew}</div>");
    let numbers = compared(&text(0), &text(900));
    assert!(
        !numbers.passes() && numbers.out_of_place >= 90,
        "{numbers:?}"
    );
    let page = |direction: &str| {
        format!(
            "<div style='display: flex; flex-direction: {direction}'><p>One</p><p>{hebrew}</p></div>"
        )
    };
    let numbers = below_lines(&page("column"), &page("column-reverse"));
    assert_eq!(numbers.out_of_order, 1);
}

#[test]
fn one_empty_box_excuses_only_its_own_width() {
    let text = |left: u32| {
        let words = "wordsaway ".repeat(10);
        format!("<div style='margin-left: {left}px'>{words} \u{65e5}\u{672c}</div>")
    };
    let numbers = compared(&text(0), &text(900));
    assert!(numbers.out_of_place >= 90, "{numbers:?}");

    let word = |spacing: u32| {
        format!("<p><span style='letter-spacing: {spacing}px'>\u{65e5}\u{672c}\u{56fd}</span></p>")
    };
    assert_eq!(below_lines(&word(0), &word(40)).out_of_place, 0);
}

#[test]
fn the_footer_of_gov_uk_may_only_be_in_its_first_column() {
    let lines = LINES.repeat(2);
    let links = "<p>Benefits</p><p>Business</p>";
    let good =
        format!("{lines}<footer><div style='display: flex; gap: 300px'>{links}</div></footer>");
    let away = format!("{lines}<footer style='margin-left: 700px'>{links}</footer>");
    let numbers = compared_at(
        "https://www.gov.uk/vat-rates",
        &open(&good).layout,
        &open(&away),
    );
    assert_eq!((numbers.out_of_place, numbers.excepted.footer), (16, 0));
}

#[test]
fn a_table_cell_is_in_order_when_the_one_before_takes_more_lines() {
    let page = |spacing: &str| {
        format!(
            "<table><tr><td style='width: 150px; letter-spacing: {spacing}'>Some words here</td>\
             <td>Rate</td></tr></table>"
        )
    };
    let numbers = below_lines(&page("0"), &page("5px"));
    assert_eq!(numbers.out_of_order, 0, "{numbers:?}");
}

#[test]
fn a_word_that_scrolling_a_box_shows_is_not_cut_off() {
    let good = "<div>Some words</div>";
    let boxed = |style: &str, inside: &str| {
        let own = format!("<div style='width: 60px; height: 50px; {style}'>{inside}</div>");
        let numbers = below_lines(good, &own);
        assert_eq!(numbers.missing + numbers.out_of_place, 0, "{style}");
        (numbers.cut_off, numbers.excepted.scrolled)
    };
    let line = "<div style='white-space: nowrap'>Some words</div>";
    assert_eq!(boxed("overflow: auto", line), (0, 1));
    // One box in the other: both can be scrolled.
    let nested = format!("<div style='overflow: auto; width: 200px'>{line}</div>");
    assert_eq!(boxed("overflow: auto", &nested), (0, 1));
}

#[test]
fn a_word_that_no_scrolling_shows_is_cut_off() {
    let good = "<div>Some words</div>";
    let line = "<div style='white-space: nowrap'>Some words</div>";
    let wide = "<div style='width: 60px; height: 50px; overflow: ";
    for own in [
        // Nobody can scroll it.
        format!("{wide}hidden'>{line}</div>"),
        // It scrolls down, and the word is on its right.
        format!("{wide}hidden auto'>{line}<div style='height: 90px'></div></div>"),
        // Something inside it cuts the word.
        format!("{wide}auto'><div style='overflow: hidden; width: 60px'>{line}</div></div>"),
        // Something around it does.
        format!("<div style='overflow: hidden; width: 20px'>{wide}auto'>{line}</div></div>"),
        // It is too low to show any line.
        format!("<div style='overflow: auto; width: 60px; height: 5px'>{line}</div>"),
    ] {
        let numbers = below_lines(good, &own);
        assert!(numbers.cut_off > 0, "{own}: {numbers:?}");
        assert!(!numbers.passes(), "{own}");
    }
}

/// A logo that the system engine shows at 80 by 40.
fn with_logo(own: &str) -> Numbers {
    let lines = LINES.repeat(10);
    let mut system = open(&format!(
        "{lines}<p>Logo</p><img alt=L src=b.svg width=80 height=40>"
    ));
    system.layout.pictures[0].own = Some([80.0, 40.0]);
    let own = open(&format!("{lines}<p>Logo</p>{own}"));
    compared_at(ADDRESS, &system.layout, &own)
}

#[test]
fn a_picture_of_a_kind_we_do_not_have_may_be_any_size_if_the_page_gives_none() {
    for own in [
        "<img alt=L src=b.svg>",
        "<img alt=L src=b.svg style='width: 200px'>",
        "<img alt=L src=b.svg height=9>",
        "<img alt='' src=b.svg>",
    ] {
        let numbers = with_logo(own);
        assert!(numbers.passes(), "{own}: {numbers:?}");
        assert_eq!(numbers.excepted.unsized_pictures, 1, "{own}");
    }
}

#[test]
fn a_logo_of_another_size_still_has_to_be_in_its_place() {
    for style in [
        "position: relative; left: 200px",
        "position: relative; top: 200px",
    ] {
        let numbers = with_logo(&format!(
            "<img alt=L src=b.svg style='width: 20px; {style}'>"
        ));
        assert_eq!(numbers.excepted.unsized_pictures, 0, "{style}: {numbers:?}");
        assert_eq!(numbers.pictures_misplaced, 1, "{style}");
    }
}

#[test]
fn a_logo_of_the_right_size_is_judged_like_any_picture() {
    let own = "<img alt=L src=b.svg style='width: 80px; max-height: 40px";
    let same = with_logo("<img alt=L src=b.svg width=80 height=40>");
    assert!(same.passes(), "{same:?}");
    assert_eq!(same.excepted.unsized_pictures, 0);
    let moved = with_logo(&format!(
        "{own}; padding: 20px 0; box-sizing: border-box; position: relative; left: 200px'>"
    ));
    assert_eq!(moved.excepted.unsized_pictures, 0, "{moved:?}");
    assert_eq!(moved.pictures_misplaced, 1);
}

/// The system engine was told that a file which is not in the folder failed. It shows the
/// icon and words of a broken picture then, whatever the name of the file.
#[test]
fn a_file_that_was_not_saved_failed_for_the_own_engine_too() {
    let page = |name: &str| {
        let gone = format!("<img src={name} alt='Some words' width=90 height=60>");
        open(&format!("<p>{gone}<img src=a.png width=90 height=60>")).layout
    };
    let left = |layout: &Layout| layout.pictures.last().unwrap().place.at[0];
    assert_eq!(left(&page("gone.svg")), left(&page("gone.png")));
    assert!(left(&page("b.svg")) != left(&page("gone.svg")));
}

#[test]
fn a_logo_without_a_size_excuses_no_other_picture() {
    for own in [
        "<img alt=L src=b.svg width=9 height=9>",
        "<img alt=L src=b.svg style='width: 9px; height: 9px'>",
        // Kinds that we do have.
        "<img alt=L src=a.png>",
        "<img alt=L src=gone.png>",
        // Not in the page at all.
        "",
    ] {
        let numbers = with_logo(own);
        assert!(!numbers.passes(), "{own}: {numbers:?}");
        assert_eq!(numbers.excepted.unsized_pictures, 0, "{own}");
    }
}
