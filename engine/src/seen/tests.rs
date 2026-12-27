use super::{EmptyBoxes, SeenPage, SeenText, Sight};
use crate::{Page, PageFile, Resources, Viewport};

/// Liberation Mono is 0.6 of its size wide: 6 pixels a letter here. Its letters reach 8
/// above the baseline and 3 below.
const PLAIN: &str = "<!DOCTYPE html><style>body { margin: 0; font: 10px/20px monospace } \
                     p, div { margin: 0 }</style>";

fn seen(html: &str) -> SeenPage {
    let dot = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/pages/pictures-scene.png"
    ));
    let resources = Resources {
        fonts: crate::font::shipped(),
        style_sheets: vec![],
        images: dot
            .map(|bytes| PageFile {
                address: "https://ours.example/a.png".into(),
                bytes,
            })
            .into_iter()
            .collect(),
    };
    let html = format!("{PLAIN}{html}");
    let mut page = Page::load(html.as_bytes(), "https://ours.example/", resources);
    page.set_viewport(Viewport {
        width: 600,
        height: 400,
        scale: 1.0,
        scrollbar: 15,
    });
    page.seen().unwrap()
}

/// The text that has this word.
fn text<'a>(page: &'a SeenPage, word: &str) -> &'a SeenText {
    let has = |text: &&SeenText| text.words.iter().any(|w| w.text == word);
    page.texts
        .iter()
        .find(has)
        .unwrap_or_else(|| panic!("no {word} in {page:#?}"))
}

fn sight(page: &SeenPage, word: &str) -> Option<Sight> {
    let words = &text(page, word).words;
    words
        .iter()
        .find(|w| w.text == word)
        .unwrap()
        .place
        .map(|place| place.sight)
}

fn at(page: &SeenPage, word: &str) -> [f32; 4] {
    let words = &text(page, word).words;
    words
        .iter()
        .find(|w| w.text == word)
        .unwrap()
        .place
        .unwrap()
        .at
}

#[test]
fn every_word_has_its_place_on_the_page() {
    let page = seen("<p>ab <b>cde</b></p><p style='padding-left: 30px'>f</p>");
    let [left, top, width, height] = at(&page, "ab");
    assert_eq!((left, width), (0.0, 12.0));
    assert!(top >= 0.0 && top + height <= 20.0, "{top} {height}");
    assert_eq!(at(&page, "cde")[0], 18.0);
    assert_eq!(at(&page, "cde")[2], 18.0);
    assert_eq!(at(&page, "f")[0], 30.0);
    assert_eq!(at(&page, "f")[1], top + 20.0);
    let elements: Vec<&str> = page.texts.iter().map(|t| t.element.as_str()).collect();
    assert_eq!(elements, ["p", "b", "p"]);
    assert_eq!((page.area, page.page), ([600.0, 400.0], [600.0, 400.0]));
}

#[test]
fn a_word_broken_over_lines_has_an_entry_for_each_piece() {
    let page = seen("<p style='width: 18px; overflow-wrap: anywhere'>abcde</p>");
    let words = &page.texts[0].words;
    let letters: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(letters, ["abcde", ""]);
    let places: Vec<[f32; 4]> = words.iter().map(|w| w.place.unwrap().at).collect();
    assert_eq!((places[0][2], places[1][2]), (18.0, 12.0));
    assert_eq!(places[1][1], places[0][1] + 20.0);
}

#[test]
fn a_word_says_why_nobody_sees_it() {
    let page = seen(
        "<p>Shown</p><p style='visibility: hidden'>Hidden</p>\
         <p style='opacity: 0'><i>Clear</i></p><p style='display: none'>Gone</p>\
         <div style='height: 0; overflow: hidden'>Cut</div>\
         <p style='position: absolute; left: -999px'>Beside</p>\
         <p>Under</p><div style='height: 20px; margin-top: -20px; position: relative; \
         background: white'></div>\
         <p>Behind</p><div style='height: 20px; margin-top: -20px; position: relative'></div>\
         <p style='margin-top: 900px'>Below</p>",
    );
    for (word, expected) in [
        ("Shown", Some(Sight::Shown)),
        ("Hidden", Some(Sight::Invisible)),
        ("Clear", Some(Sight::Invisible)),
        ("Gone", None),
        ("Cut", Some(Sight::Cut)),
        ("Beside", Some(Sight::Outside)),
        ("Under", Some(Sight::Covered)),
        ("Behind", Some(Sight::Shown)),
        ("Below", Some(Sight::Shown)),
    ] {
        assert_eq!(sight(&page, word), expected, "{word}");
    }
    assert!(page.page[1] > 900.0);
    assert_eq!(page.area, [585.0, 400.0], "beside a scrollbar");
}

#[test]
fn what_shows_only_once_a_box_is_scrolled_is_cut_off() {
    let page = seen(
        "<div style='width: 100px; height: 45px; overflow: auto'><p>First</p><p>Second</p>\
         <p>Third</p><div style='height: 20px; overflow: hidden scroll'>Inner</div>\
         <img src=a.png width=9 height=9></div>\
         <div style='width: 60px; height: 40px; overflow: scroll hidden; white-space: nowrap'>\
         <img src=a.png width=9 height=4> Near <span>Aside</span></div><p>After</p>",
    );
    for (word, expected) in [
        ("First", Sight::Shown),
        ("Second", Sight::Shown),
        ("Third", Sight::Cut),
        ("Inner", Sight::Cut),
        ("Aside", Sight::Cut),
        ("After", Sight::Shown),
    ] {
        assert_eq!(sight(&page, word), Some(expected), "{word}");
    }
    let pictures: Vec<Sight> = page.pictures.iter().map(|p| p.place.sight).collect();
    assert_eq!(pictures, [Sight::Cut, Sight::Shown]);
}

#[test]
fn text_stands_out_from_the_colours_behind_it() {
    let page = seen(
        "<style>#dark { background: #000; color: #fff } #dark p { background: none }</style>\
         <p>Black</p><div id=dark><p>White</p></div><p style='color: #fff'>Lost</p>\
         <p style='color: #767676'>Grey</p><p style='opacity: 0.5'>Half</p>\
         <p style='background: url(a.png)'>Photo</p>",
    );
    let contrast = |word: &str| text(&page, word).contrast.unwrap();
    assert_eq!((contrast("Black"), contrast("White")), (21.0, 21.0));
    assert_eq!(contrast("Lost"), 1.0);
    // The grey that WCAG's documents name as just enough on white.
    assert!(
        (contrast("Grey") - 4.54).abs() < 0.01,
        "{}",
        contrast("Grey")
    );
    // Black at half its opacity on white is #7f7f7f or #808080.
    assert!(
        (contrast("Half") - 3.95).abs() < 0.1,
        "{}",
        contrast("Half")
    );
    assert!(text(&page, "Photo").over_picture && !text(&page, "Black").over_picture);
}

#[test]
fn text_in_a_table_is_on_the_colour_of_its_row() {
    let page = seen(
        "<table><tr style='background: #000; color: #fff'><td>Row</td>\
         <td style='background: #fff'>Cell</td></table>",
    );
    assert_eq!(text(&page, "Row").contrast, Some(21.0));
    assert_eq!(text(&page, "Cell").contrast, Some(1.0));
}

#[test]
fn only_letters_no_font_has_are_empty_boxes_for_good() {
    let page = seen("<p>plain na\u{ef}ve so\u{ad}ft \u{65e5}\u{672c}</p>");
    let boxes: Vec<EmptyBoxes> = page.texts[0].words.iter().map(|w| w.boxes).collect();
    use EmptyBoxes::{NoFontHasIt, None};
    assert_eq!(boxes, [None, None, None, NoFontHasIt]);
}

#[test]
fn links_footers_and_what_is_no_text_are_told_apart() {
    let page = seen(
        "<title>Title</title><p><a href=/next><b>Link</b></a></p><footer><p>Foot</p></footer>\
         <script>Code</script><textarea>Field</textarea><noscript>Without</noscript> ",
    );
    let texts: Vec<&str> = page
        .texts
        .iter()
        .map(|t| t.words[0].text.as_str())
        .collect();
    assert_eq!(texts, ["Link", "Foot", "Without"]);
    let link = text(&page, "Link");
    assert_eq!(link.link.as_deref(), Some("https://ours.example/next"));
    assert!(text(&page, "Foot").in_footer && !link.in_footer);
}

#[test]
fn every_picture_has_its_place_and_its_own_size_if_it_is_there() {
    let page = seen(
        "<p><img src=a.png width=40 height=30 alt=Photo></p>\
         <p><img src=gone.png width=50 height=20></p>\
         <p><img src=a.png width=40 height=30 style='visibility: hidden'></p>\
         <p style='display: none'><img src=a.png></p>",
    );
    let [photo, gone, hidden] = &page.pictures[..] else {
        panic!("{:#?}", page.pictures)
    };
    assert_eq!(photo.address, "https://ours.example/a.png");
    assert_eq!(photo.alt.as_deref(), Some("Photo"));
    assert!(photo.own.is_some());
    assert_eq!(photo.place.sight, Sight::Shown);
    assert_eq!(
        (photo.place.at[0], &photo.place.at[2..]),
        (0.0, &[40.0, 30.0][..])
    );
    assert_eq!((gone.own, &gone.place.at[2..]), (None, &[50.0, 20.0][..]));
    assert_eq!(hidden.place.sight, Sight::Invisible);
}

#[test]
fn a_place_says_how_much_of_it_is_cut_off() {
    let page = seen(
        "<p>Whole</p><div style='width: 18px; overflow: hidden'>Halved</div>\
         <div style='width: 30px; overflow: hidden'><img src=a.png width=40 height=30></div>",
    );
    let cut = |word: &str| text(&page, word).words[0].place.unwrap().cut;
    assert_eq!((cut("Whole"), cut("Halved")), (0.0, 0.5));
    assert_eq!(page.pictures[0].place.cut, 0.25);
}
