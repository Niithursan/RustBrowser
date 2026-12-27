//! What a page without scripts shows for the parts that need one, or that the
//! engine does not support: form controls as plain boxes, `<details>`, embedded
//! pages, `<noscript>` and the contents of video and audio. Through the engine's
//! public calls.

use own_engine::{Drawn, Event, Fonts, Input, Page, PageFile, Picture, Resources, Viewport};
use std::path::Path;

const WIDTH: usize = 400;
const HEIGHT: usize = 300;
const WHITE: [u8; 3] = [255; 3];

fn load(contents: &str) -> Page {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(|name| std::fs::read(dir.join(name)).unwrap())),
        style_sheets: vec![],
        images: Vec::<PageFile>::new(),
    };
    let html = format!("<!DOCTYPE html><style>body {{ margin: 0 }}</style>{contents}");
    let mut page = Page::load(html.as_bytes(), "https://a.example/folder/page", resources);
    assert!(page.set_viewport(Viewport {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        scale: 1.0,
        scrollbar: 0
    }));
    page
}

fn draw(page: &mut Page) -> Picture {
    let mut picture = Picture::new(WIDTH as u32, HEIGHT as u32).unwrap();
    assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
    picture
}

fn drawn(contents: &str) -> Picture {
    draw(&mut load(contents))
}

fn pixel(picture: &Picture, x: usize, y: usize) -> [u8; 3] {
    let at = (y * WIDTH + x) * 4;
    picture.pixels()[at..at + 3].try_into().unwrap()
}

/// The left, top, right and bottom edges of the pixels that `counts` accepts.
fn edges(picture: &Picture, counts: impl Fn([u8; 3]) -> bool) -> Option<[usize; 4]> {
    let points = (0..WIDTH).flat_map(|x| (0..HEIGHT).map(move |y| (x, y)));
    points
        .filter(|&(x, y)| counts(pixel(picture, x, y)))
        .fold(None, |found, (x, y)| {
            let [left, top, right, bottom] = found.unwrap_or([x, y, x, y]);
            Some([left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)])
        })
}

/// The edges of everything that is not white.
fn shown(contents: &str) -> Option<[usize; 4]> {
    edges(&drawn(contents), |colour| colour != WHITE)
}

/// Each page's edges, which are Edge's for the same page.
fn check_edges(cases: &[(&str, [usize; 4])]) {
    for &(contents, expected) in cases {
        assert_eq!(shown(contents), Some(expected), "{contents}");
    }
}

#[test]
fn text_fields_have_edges_size() {
    check_edges(&[
        ("<input>", [0, 0, 177, 21]),
        ("<input type=password>", [0, 0, 177, 21]),
        ("<input type=nonsense>", [0, 0, 177, 21]),
        ("<input size=5>", [0, 0, 72, 21]),
        ("<input size=0>", [0, 0, 177, 21]),
        ("<input style='font-size: 20px'>", [0, 0, 251, 29]),
        ("<input style='height: 60px'>", [0, 0, 177, 66]),
        (
            "<input style='padding: 8px; border: 1px solid red'>",
            [0, 0, 187, 33],
        ),
        (
            "<input style='width: 100%; box-sizing: border-box'>",
            [0, 0, 400, 21],
        ),
        ("<input type=date>", [0, 0, 116, 21]),
        ("<input type=time>", [0, 0, 98, 21]),
        ("<input type=datetime-local>", [0, 0, 188, 21]),
        ("<input type=month>", [0, 0, 151, 21]),
        (
            "<input style='display: block; margin: 0 auto'>",
            [112, 0, 289, 21],
        ),
    ]);
}

/// A letter that takes 8 pixels and shows nothing.
const X: &str = "<b style='color: transparent; font-weight: normal'>x</b>";

#[test]
fn buttons_are_as_wide_as_their_labels() {
    check_edges(&[
        ("<button>Send</button>", [0, 0, 47, 21]),
        (
            "<button style='display: block'>Send</button>",
            [0, 0, 47, 21],
        ),
        (
            "<button style='display: block; margin: auto'>Send</button>",
            [176, 0, 224, 21],
        ),
        ("<button style='float: left'>Send</button>", [0, 0, 47, 21]),
        ("<button style='width: 50%'>Send</button>", [0, 0, 200, 21]),
        (
            "<button style='width: 100px; height: 60px'>Send</button>",
            [0, 0, 100, 60],
        ),
        ("<button><b>Send</b><br>it</button>", [0, 0, 49, 36]),
        ("<input type=RESET>", [0, 0, 51, 21]),
        ("<input type=button>", [0, 0, 16, 21]),
        ("<input type=submit value='Google Search'>", [0, 0, 105, 21]),
        ("<input type=button value='a  b'>", [0, 0, 38, 21]),
    ]);
    assert_eq!(
        shown(&format!("{X}<button></button>")),
        Some([8, 11, 24, 17])
    );
    // 57.5 pixels, which can end on either side.
    let [.., right, bottom] = shown("<input type=submit>").unwrap();
    assert!(
        matches!(right, 57 | 58) && bottom == 21,
        "{right} by {bottom}"
    );
}

#[test]
fn boxes_to_tick_stand_on_the_line() {
    for (contents, expected) in [
        ("<input type=checkbox>", [12, 3, 25, 16]),
        ("<input type=checkbox checked>", [12, 3, 25, 16]),
        ("<input type=radio>", [13, 3, 26, 16]),
        ("<input type=radio checked>", [13, 3, 26, 16]),
        (
            "<input type=checkbox style='width: 30px; height: 30px'>",
            [12, 3, 42, 33],
        ),
        ("<input type=range>", [10, 2, 139, 18]),
    ] {
        assert_eq!(
            shown(&format!("{X}{contents}")),
            Some(expected),
            "{contents}"
        );
    }
    let blue = |[red, _, blue]: [u8; 3]| red < 100 && blue > 200;
    for kind in ["checkbox", "radio"] {
        let off = drawn(&format!("<input type={kind}>"));
        let on = drawn(&format!("<input type={kind} checked>"));
        assert_eq!(edges(&off, blue), None);
        assert!(edges(&on, blue).is_some(), "{kind}");
    }
}

#[test]
fn lists_show_the_chosen_option_or_as_many_as_they_ask_for() {
    check_edges(&[
        (
            "<select><option>One<option>Two and more</select>",
            [0, 0, 107, 19],
        ),
        ("<select></select>", [0, 0, 22, 19]),
        (
            "<select><optgroup label=Group><option>One</select>",
            [0, 0, 63, 19],
        ),
        (
            "<select style='width: 200px; height: 40px'><option>One</select>",
            [0, 0, 200, 40],
        ),
        (
            "<select style='padding: 5px 10px'><option>One</select>",
            [0, 0, 68, 29],
        ),
        (
            "<select><option label='Labelled option'>One</select>",
            [0, 0, 113, 19],
        ),
        (
            "<select size=3><option>One<option>Two and more<option>3<option>4</select>",
            [0, 0, 105, 53],
        ),
        (
            "<select multiple><option>One<option>Two and more</select>",
            [0, 0, 105, 70],
        ),
        (
            "<select size=5><optgroup label=Group><option>One<option>Two</select>",
            [0, 0, 64, 87],
        ),
    ]);
    // The last option with `selected`, or else the first that is not disabled.
    let same = |a: &str, b: &str| {
        let list = |options: &str| format!("<select style='width: 90px'>{options}</select>");
        assert!(drawn(&list(a)) == drawn(&list(b)), "{a} is not {b}");
    };
    same("<option>A<option selected>B<option>C", "<option>B");
    same("<option selected>A<option selected>B", "<option>B");
    same("<option disabled>A<option>B", "<option>B");
    same(
        "<optgroup disabled label=G><option>A</optgroup><option>B",
        "<option>B",
    );
    same("<option> A\n <b>word</b> ", "<option>A word");
    same("<option label=L>A", "<option>L");
    assert!(drawn("<select><option>A</select>") != drawn("<select><option>B</select>"));
}

#[test]
fn text_areas_have_room_for_their_rows_and_columns() {
    check_edges(&[
        ("<textarea></textarea>", [0, 0, 181, 36]),
        ("<textarea rows=0 cols=0>text</textarea>", [0, 0, 181, 36]),
        ("<textarea rows=4 cols=30></textarea>", [0, 0, 261, 66]),
        (
            "<textarea style='width: 200px; height: 80px'>text</textarea>",
            [0, 0, 206, 86],
        ),
        // More text than fits is cut.
        ("<textarea>1\n2\n3\n4\n5\n6</textarea>", [0, 0, 181, 36]),
    ]);
}

#[test]
fn hidden_controls_stay_hidden() {
    for contents in [
        "<input type=hidden value=secret>",
        "<input type=HIDDEN value=secret style='display: block'>",
        "<input hidden value=secret>",
        "<input value=secret style='display: none'>",
        "<input value=secret style='visibility: hidden'>",
        "<input type=checkbox checked style='visibility: hidden'>",
        "<div style='display: none'><select><option>One</select><textarea>a</textarea></div>",
        "<input type=radio style='opacity: 0'>",
    ] {
        assert_eq!(shown(contents), None, "{contents}");
    }
}

#[test]
fn fields_show_their_value_or_else_what_to_type() {
    let empty = drawn("<input>");
    let black = |colour: [u8; 3]| colour == [0; 3];
    let value = drawn("<input value=HHH>");
    assert_eq!(edges(&empty, black), None);
    // Three letters of 9.6 pixels after the border and the padding.
    let [left, _, right, _] = edges(&value, black).unwrap();
    assert!(left >= 3 && right <= 34, "{left} to {right}");
    assert!(drawn("<input placeholder=HHH value=HHH>") == value);
    assert!(drawn("<input value='H\nHH'>") == value);

    for hint in [
        "<input placeholder=HHH>",
        "<textarea placeholder=HHH></textarea>",
    ] {
        let hint = drawn(hint);
        assert!(hint != empty);
        assert_eq!(edges(&hint, black), None);
    }
    // In the middle of a taller field.
    let tall = drawn("<input value=HHH style='height: 60px'>");
    let (low, high) = (edges(&value, black).unwrap(), edges(&tall, black).unwrap());
    assert!((22..=23).contains(&(high[1] - low[1])), "{low:?} {high:?}");
    // Nothing shows outside the field.
    let long = "H".repeat(100);
    assert_eq!(
        shown(&format!("<input value={long}>")),
        Some([0, 0, 177, 21])
    );
}

#[test]
fn a_password_never_shows() {
    let password = drawn("<input type=password value=secret>");
    assert!(password == drawn("<input type=password value=abcdef>"));
    assert!(password == drawn("<input value='••••••'>"));
}

#[test]
fn the_pages_own_styles_win() {
    let red = |colour| colour == [255, 0, 0];
    for contents in [
        "<input style='background: red; border: 0'>",
        "<button style='background: red; border: 0'>Send</button>",
        "<select style='background: red; border: 0'><option>One</select>",
        "<textarea style='background: red; border: 0'></textarea>",
    ] {
        assert!(edges(&drawn(contents), red).is_some(), "{contents}");
    }
    // Where the page draws the box, its border is as wide as in Edge.
    let sized = "<input style='border-color: red'>";
    assert_eq!(shown(sized), Some([0, 0, 177, 21]));
    assert_eq!(
        pixel(&drawn("<input style='border: 2px solid red'>"), 1, 1),
        [255, 0, 0]
    );
}

#[test]
fn controls_do_nothing() {
    let mut page = load(
        "<form action=/send><input value=a><input type=submit><button>Go</button>\
         <input type=checkbox><select><option>One<option>Two</select><textarea>b</textarea>\
         <label for=x>Label</label></form>",
    );
    let before = draw(&mut page);
    for x in (2..WIDTH).step_by(5) {
        for y in [8, 28, 48] {
            let (x, y) = (x as f32, y as f32);
            let mut events = page.input(Input::PointerPressed {
                x,
                y,
                clicks: 1,
                shift: false,
            });
            events.extend(page.input(Input::PointerReleased {
                x,
                y,
                control: false,
            }));
            events.extend(page.input(Input::Text("z".into())));
            assert_eq!(events, [], "at {x}, {y}");
        }
    }
    assert_eq!(page.next_event(), None::<Event>);
    assert!(draw(&mut page) == before);
}

/// Clicks every few pixels of the page area and gives where each link was found:
/// its address and the edges of the points that lead there.
fn links(page: &mut Page) -> Vec<(String, [usize; 4])> {
    let mut found: Vec<(String, [usize; 4])> = Vec::new();
    for y in (1..HEIGHT).step_by(4) {
        for x in (1..WIDTH).step_by(4) {
            let (across, down) = (x as f32, y as f32);
            page.input(Input::PointerPressed {
                x: across,
                y: down,
                clicks: 1,
                shift: false,
            });
            for event in page.input(Input::PointerReleased {
                x: across,
                y: down,
                control: false,
            }) {
                let Event::LinkFollowed { address, .. } = event else {
                    panic!("a click gave {event:?}");
                };
                match found.iter_mut().find(|(known, _)| *known == address) {
                    Some((_, edges)) => {
                        let [left, top, right, bottom] = *edges;
                        *edges = [left.min(x), top.min(y), right.max(x), bottom.max(y)];
                    }
                    None => found.push((address, [x, y, x, y])),
                }
            }
        }
    }
    found
}

#[test]
fn an_embedded_page_is_a_link_in_its_place() {
    for (contents, address) in [
        (
            "<iframe src=other></iframe>",
            "https://a.example/folder/other",
        ),
        (
            "<iframe src='https://b.example/v?x=1' title='A film'></iframe>",
            "https://b.example/v?x=1",
        ),
        (
            "<embed src=other.html>",
            "https://a.example/folder/other.html",
        ),
        (
            "<object data=other.html></object>",
            "https://a.example/folder/other.html",
        ),
        (
            "<object data=other type=text/html>instead</object>",
            "https://a.example/folder/other",
        ),
        (
            "<object data=film.swf></object>",
            "https://a.example/folder/film.swf",
        ),
        (
            "<div style='font-size: 0'><iframe src=other></iframe></div>",
            "https://a.example/folder/other",
        ),
    ] {
        let mut page = load(contents);
        assert_eq!(page.missing_files(), [""; 0], "{contents}");
        assert_eq!(page.ignored(), [""; 0], "{contents}");
        let found = links(&mut page);
        assert_eq!(found.len(), 1, "{contents}: {found:?}");
        let (found, [left, top, right, bottom]) = &found[0];
        assert_eq!(found, address, "{contents}");
        // Only the words lead there, not the whole box.
        assert!(*left < 12 && *top < 12 && *right <= 300, "{contents}");
        assert!(*bottom < 60, "{contents}: down to {bottom}");
    }
    assert!(
        drawn("<iframe src=other title=One></iframe>")
            != drawn("<iframe src=other title=Two></iframe>")
    );
}

#[test]
fn an_embedded_page_keeps_its_place() {
    check_edges(&[
        ("<iframe src=other></iframe>", [0, 0, 304, 154]),
        (
            "<iframe src=other width=200 height=50></iframe>",
            [0, 0, 204, 54],
        ),
        (
            "<iframe src=other width='50%' height=80></iframe>",
            [0, 0, 204, 84],
        ),
        (
            "<iframe src=other style='display: block'></iframe>",
            [0, 0, 304, 154],
        ),
        // An empty one is a box without a link.
        ("<iframe>instead</iframe>", [0, 0, 304, 154]),
    ]);
    // What stands below it is where Edge has it: 4 pixels under the box.
    let below = |colour| colour == [255, 0, 0];
    for (contents, top) in [
        (
            "<iframe src=other width=200 height=50 frameborder=0></iframe>",
            54,
        ),
        ("<embed src=other width=100 height=50>", 54),
        (
            "<object data=other.html width=100 height=50>instead</object>",
            54,
        ),
        ("<object data=other.html></object>", 154),
    ] {
        let red = "<div style='height: 5px; background: red'></div>";
        let picture = drawn(&format!("<div>x{contents}</div>{red}"));
        assert_eq!(edges(&picture, below).unwrap()[1], top, "{contents}");
    }
    for contents in [
        "<iframe src=other hidden></iframe>",
        "<iframe src=other style='display: none'></iframe>",
        "<iframe src=other style='visibility: hidden'></iframe>",
        "<iframe src=other width=0 height=0 frameborder=0></iframe>",
        "<embed>",
        "<object></object>",
    ] {
        assert_eq!(shown(contents), None, "{contents}");
        assert_eq!(links(&mut load(contents)), [], "{contents}");
    }
}

#[test]
fn an_embedded_page_without_an_address_to_open_is_no_link() {
    for contents in [
        "<iframe></iframe>",
        "<iframe src=''></iframe>",
        "<iframe src=about:blank></iframe>",
        "<iframe src='javascript:alert(1)'></iframe>",
        "<iframe srcdoc='<p>text' src=other></iframe>",
        "<iframe src='data:text/html,text'></iframe>",
        "<a href=around><iframe></iframe></a>",
    ] {
        assert_eq!(links(&mut load(contents)), [], "{contents}");
    }
    // One written into the page itself says that it is there.
    assert!(drawn("<iframe srcdoc='<p>text'></iframe>") != drawn("<iframe></iframe>"));
}

#[test]
fn what_stands_in_for_an_object_or_media_shows() {
    let same = |contents: &str, plain: &str| {
        assert!(drawn(contents) == drawn(plain), "{contents} is not {plain}");
    };
    same("<object data=film.swf>instead</object>", "instead");
    same(
        "<object data=film.swf><param name=a value=b><p>instead</object>",
        "<p>instead",
    );
    same("<object>instead</object>", "instead");
    // In the box of a film, which is as large as in other browsers.
    let film = "<div style='width: 300px; height: 150px'>";
    same(
        "<video style='display: block' src=film.mp4>instead</video>",
        &format!("{film}instead</div>"),
    );
    same(
        "<video style='display: block'><source src=film.mp4><track src=words.vtt><p>instead</video>",
        &format!("{film}<div style='display: flow-root'><p>instead</div></div>"),
    );
    same("<audio controls src=song.mp3>instead</audio>", "instead");
    same("<audio src=song.mp3>instead</audio>", "instead");
    let mut page = load("<object data=film.swf><embed src=film.swf></object>");
    assert_eq!(links(&mut page).len(), 1);
    // A picture that would stand in for what shows is not asked for.
    let page = load("<object data=other.html><img src=picture.png></object>");
    assert_eq!(page.missing_files(), [""; 0]);
}

#[test]
fn details_are_always_open() {
    let plain = drawn("<div>Summary</div><p>Text</p>");
    for contents in [
        "<details><summary>Summary</summary><p>Text</p></details>",
        "<details open><summary>Summary</summary><p>Text</p></details>",
        "<style>details:not([open]) > p { display: none }</style>\
         <details><summary>Summary</summary><p>Text</p></details>",
    ] {
        assert_eq!(load(contents).ignored(), [""; 0]);
        assert!(drawn(contents) == plain, "{contents}");
    }
}

#[test]
fn what_is_for_pages_without_scripts_shows() {
    // In the head, where it can hold styles only, and in the body.
    let page = "<head><noscript><style>p { color: green }</style><link rel=stylesheet href=a.css>\
         </noscript></head><script>document.write('no')</script>\
         <noscript><p>Text <img src=b.png></noscript>";
    let plain = "<style>p { color: green }</style><p>Text <img src=b.png>";
    assert!(drawn(page) == drawn(plain));
    let missing = [
        "https://a.example/folder/a.css",
        "https://a.example/folder/b.png",
    ];
    assert_eq!(load(page).missing_files(), missing);
}

#[test]
fn a_button_that_is_a_picture_shows_it_like_one() {
    let button = "<input type=image src=house.png alt=House>";
    let picture = "<img src=house.png alt=House style='font: 13.3333px Arial'>";
    assert!(drawn(button) == drawn(picture));
    let missing = ["https://a.example/folder/house.png"];
    assert_eq!(load(button).missing_files(), missing);
    check_edges(&[(
        "<input type=image src=house.png width=60 height=40>",
        [0, 0, 60, 40],
    )]);
}

#[test]
fn absurd_sizes_and_nesting_do_no_harm() {
    let deep = |tag: &str| format!("<{tag}>").repeat(400) + "text";
    for contents in [
        "<input size=4294967295><input size=99999999999999999999>".to_owned(),
        "<textarea rows=4294967295 cols=4294967295>text</textarea>".to_owned(),
        "<select size=4294967295><option>One</select>".to_owned(),
        "<iframe src=other width=99999999999 height=99999999999></iframe>".to_owned(),
        format!("<select>{}</select>", "<option>One".repeat(20_000)),
        format!("<select>{}</select>", deep("option")),
        format!("<select size=4>{}</select>", deep("optgroup label=G")),
        format!("{}<option>One", "<select><object data=a.swf>".repeat(200))
            + &"<option>x".repeat(100_000),
        deep("object data=a.swf"),
        deep("button"),
        deep("details"),
    ] {
        let start: String = contents.chars().take(60).collect();
        assert!(shown(&contents).is_some(), "{start}");
    }
}

#[test]
fn a_button_shows_what_the_style_sheet_adds() {
    let sheet = "<style>.a::before { content: 'Se' } .a::after { content: 'nd' }</style>";
    assert!(drawn(&format!("{sheet}<button class=a></button>")) == drawn("<button>Send</button>"));
    // Only a button: a field would give away what is in it.
    let sheet = "<style>input::after { content: attr(value) }</style>";
    let field = "<input type=password value=secret>";
    assert!(drawn(&format!("{sheet}{field}")) == drawn(field));
}

#[test]
fn what_a_closed_list_never_shows_is_not_asked_for() {
    let page = load("<select><option style='background: url(a.png)'>One<img src=b.png></select>");
    assert_eq!(page.missing_files(), [""; 0]);
}

#[test]
fn a_list_is_as_wide_as_its_options_are_drawn() {
    let list = |style: &str, text: &str| {
        drawn(&format!(
            "<select style='text-transform: {style}'><option>{text}</select>"
        ))
    };
    assert!(list("uppercase", "information desk") == list("none", "INFORMATION DESK"));
    assert!(list("lowercase", "INFORMATION DESK") == list("none", "information desk"));
    assert!(list("capitalize", "information desk") == list("none", "Information Desk"));
}

#[test]
fn a_size_that_is_no_number_makes_a_closed_list() {
    let closed = drawn("x<select><option>One</select>");
    for size in ["''", "abc", "01", "-4", "0"] {
        assert!(
            drawn(&format!("x<select size={size}><option>One</select>")) == closed,
            "{size}"
        );
    }
}

#[test]
fn a_field_with_padding_in_percent_has_one_kind_of_border() {
    let picture = drawn("<input style='padding: 1px 5%'>");
    let grey = |x, y| pixel(&picture, x, y) == [118; 3];
    assert!(grey(100, 0) && grey(0, 10));
}

#[test]
fn boxes_out_of_the_flow_go_with_the_middle_of_a_button() {
    let button = |height: &str| {
        let red = "<i style='position: absolute; width: 5px; height: 5px; background: red'></i>";
        let picture = drawn(&format!("<button style='{height}'>{red}Send</button>"));
        edges(&picture, |colour| colour == [255, 0, 0]).unwrap()[1]
    };
    assert_eq!(button("height: 61px"), button("") + 20);
}

#[test]
fn an_embedded_page_says_so_even_without_a_link() {
    let empty = drawn("<iframe></iframe>");
    for contents in [
        "<iframe src='data:text/html,text'></iframe>",
        "<iframe src=' DATA:text/html,text'></iframe>",
    ] {
        assert!(drawn(contents) != empty, "{contents}");
        assert_eq!(links(&mut load(contents)), [], "{contents}");
    }
    for contents in [
        "<embed src='data:text/html,text'>",
        "<object data='data:text/html,text'></object>",
        "<object data='data:text/html,text'>instead</object>",
    ] {
        assert!(shown(contents).is_some(), "{contents}");
        assert!(drawn(contents) != drawn("instead"), "{contents}");
        assert_eq!(links(&mut load(contents)), [], "{contents}");
    }
    assert_eq!(shown("<embed hidden src=music.mid>"), None);
}

#[test]
fn an_object_whose_address_has_no_file_type_is_a_page() {
    for address in [
        "https://v.example/embed/abc",
        "https://v.example/",
        "page.php?a=b.swf",
    ] {
        let page = format!("<object data='{address}'>Your browser is too old</object>");
        assert_eq!(links(&mut load(&page)).len(), 1, "{address}");
    }
    // Nothing in it could stand in for it.
    let page = "<object data=film.swf><script>play()</script><style>p {}</style></object>";
    assert_eq!(links(&mut load(page)).len(), 1);
}

#[test]
fn the_link_to_an_embedded_page_is_readable_on_any_background() {
    let page = drawn("<iframe src=other style='background: black'></iframe>");
    let [left, top, right, bottom] = edges(&page, |colour| colour == [0, 0, 238]).unwrap();
    for (x, y) in [(left - 1, top - 1), (right, bottom)] {
        assert_eq!(pixel(&page, x, y), WHITE);
    }
}

#[test]
fn a_text_area_that_does_not_wrap_stays_on_one_line() {
    let long = "word ".repeat(20);
    let picture = drawn(&format!("<textarea wrap=off>{long}</textarea>"));
    let black = |colour: [u8; 3]| colour == [0; 3];
    assert!(edges(&picture, black).unwrap()[3] < 18);
}

#[test]
fn what_is_in_a_button_stays_in_its_middle_when_it_is_laid_out_again() {
    let red = |contents: &str| {
        let i = "<i style='position: absolute; width: 5px; height: 5px; background: red'></i>";
        let button = format!("<button style='height: 61px'>{i}Send</button>");
        let picture = drawn(&contents.replace("BUTTON", &button));
        edges(&picture, |colour| colour == [255, 0, 0]).unwrap()
    };
    // The block first goes beside the narrow float. As tall as the button, it
    // reaches down to the wide one and has to make room for it.
    let floats = "<div style='float: left; width: 1px; height: 10px'></div>\
        <div style='float: left; clear: left; width: 50px; height: 90px'></div>";
    let block = "<div style='overflow: hidden'>BUTTON<b style='position: absolute'></b></div>";
    let (once, twice) = (red(block), red(&format!("{floats}{block}")));
    assert_eq!(twice, [once[0] + 50, once[1], once[2] + 50, once[3]]);
}
