//! Finding text in a page. How often words are found is Edge's number, read from
//! `window.find()` in Edge 159 on Windows on the same pieces of page
//! (`edge-find/README.md`), but for text that cannot be marked, which we find too.

use own_engine::{
    Event, Fonts, Found, Input, MOST_FOUND, Page, Picture, Resources, Sent, Viewport,
};
use std::path::Path;
use std::time::Duration;

/// Letters are 6 pixels wide and lines 12 pixels high.
const LOOK: &str = "<!DOCTYPE html><meta charset=utf-8><style>body{margin:0;font:10px/12px monospace}\
     .up{text-transform:uppercase}.before::before{content:'generated '}</style>";

/// A piece of page, the words looked for, and how often Edge finds them.
#[rustfmt::skip]
const EDGE: &[(&str, &str, usize)] = &[
    ("<p>aaaa</p>", "aa", 2),
    ("<p>aaaaa</p>", "aa", 2),
    ("<p>abababa</p>", "aba", 2),
    ("<p>café cafe CAFÉ cafe\u{301}</p>", "cafe", 4),
    ("<p>café cafe CAFÉ cafe\u{301}</p>", "café", 4),
    ("<p>straße strasse STRASSE STRAẞE</p>", "strasse", 4),
    ("<p>straße strasse</p>", "straße", 2),
    ("<p>ß</p>", "s", 0),
    ("<p>ß</p>", "ss", 1),
    ("<p>aß</p>", "as", 0),
    ("<p>ßb</p>", "sb", 0),
    ("<p>don't don\u{2019}t don\u{2018}t don`t donʼt</p>", "don't", 3),
    ("<p>don't don\u{2019}t</p>", "don\u{2019}t", 2),
    ("<p>\"a\" \u{201c}a\u{201d} \u{201e}a\u{201c} \u{ab}a\u{bb}</p>", "\"a\"", 3),
    ("<p>ex\u{ad}ample example</p>", "example", 2),
    ("<p>example</p>", "ex\u{ad}ample", 1),
    ("<p>ex\u{200b}ample</p>", "example", 1),
    ("<p>ex\u{200d}ample</p>", "example", 1),
    ("<p>ex\u{200c}ample</p>", "example", 1),
    ("<p>ex\u{2060}ample</p>", "example", 1),
    ("<p>a\u{a0}b a b</p>", "a b", 2),
    ("<p>a b</p>", "a\u{a0}b", 1),
    ("<p>a   \n b</p>", "a b", 1),
    ("<p>a b</p>", "a  b", 0),
    ("<pre>a  b</pre>", "a b", 0),
    ("<pre>a  b</pre>", "a  b", 1),
    ("<pre>a\tb</pre>", "a b", 0),
    ("<p>one<br>two</p>", "one two", 0),
    ("<p>one<br>two</p>", "onetwo", 0),
    ("<pre>one\ntwo</pre>", "one two", 0),
    ("<pre>one\ntwo</pre>", "onetwo", 0),
    ("<p>one<wbr>two</p>", "onetwo", 1),
    ("<p>one</p><p>two</p>", "one two", 0),
    ("<p>one</p><p>two</p>", "onetwo", 0),
    ("<p>o<b>n</b>e <a href=x>tw</a>o</p>", "one two", 1),
    ("<table><tr><td>one<td>two</table>", "one two", 0),
    ("<table><tr><td>one<td>two</table>", "onetwo", 0),
    ("<p>aa <span style='visibility:hidden'>aa</span> <span style='display:none'>aa</span> aa</p>", "aa", 2),
    ("<p>on<span style='visibility:hidden'>X</span>e</p>", "one", 1),
    ("<p>on<span style='display:none'>X</span>e</p>", "one", 1),
    ("<p style='opacity:0'>aa</p>", "aa", 1),
    ("<p style='overflow:hidden;height:0'>aa</p>", "aa", 1),
    ("<p style='overflow:hidden;width:10px;white-space:nowrap'>xxxxxxxxxx aa</p>", "aa", 1),
    ("<p style='position:absolute;left:-9999px'>aa</p>", "aa", 1),
    ("<p style='font-size:0'>aa</p>", "aa", 1),
    ("<input value='aa bb'> <p>aa</p>", "aa", 2),
    ("<textarea>aa aa</textarea>", "aa", 2),
    ("<button>aa</button>", "aa", 1),
    ("<input type=submit value=aa>", "aa", 1),
    ("<select><option>aa<option>aa</select>", "aa", 0),
    ("<select size=3><option>aa<option>aa</select>", "aa", 2),
    ("<input placeholder=aa>", "aa", 1),
    ("<input type=password value=aa>", "aa", 0),
    ("<img alt=aa src=nothing.png>", "aa", 0),
    ("<p class=before>aa</p>", "generated", 0),
    ("<p class=before>aa</p>", "aa", 1),
    ("<ol><li>aa</ol>", "1", 0),
    ("<p class=up>aß</p>", "ass", 1),
    ("<p class=up>straße</p>", "STRASSE", 1),
    ("<p>one<span style='display:inline-block'>two</span>three</p>", "onetwo", 0),
    ("<p>one<span style='display:inline-block'>two</span>three</p>", "twothree", 0),
    ("<p>one <span style='display:inline-block'>two</span> three</p>", "one two", 0),
    ("<p>one<span style='float:left'>two</span>three</p>", "onethree", 0),
    ("<p>one<span style='float:left'>two</span>three</p>", "onetwo", 0),
    ("<p>one<span style='position:absolute'>two</span>three</p>", "onethree", 0),
    ("<p>one<span style='position:absolute'>two</span>three</p>", "onetwo", 0),
    ("<p>one<img src='data:image/gif;base64,R0lGODlhAQABAAAAACw=' width=5>two</p>", "onetwo", 0),
    ("<p>one<img src='data:image/gif;base64,R0lGODlhAQABAAAAACw=' width=5>two</p>", "one two", 0),
    ("<p>one<input>two</p>", "onetwo", 0),
    ("<p>one<button>x</button>two</p>", "onetwo", 0),
    ("<p>one <button>two</button> three</p>", "one two", 0),
    ("<div>one<p>two</p>three</div>", "onetwo", 0),
    ("<div>one<p>two</p>three</div>", "onethree", 0),
    ("<p><b>one<div>two</div>three</b></p>", "onetwo", 0),
    ("<p>one </p>", "one ", 0),
    ("<p> one</p>", " one", 0),
    ("<p>x one y</p>", " one ", 1),
    ("<p>a b c</p>", " ", 2),
    ("<p>of\u{fb01}ce office</p>", "office", 2),
    ("<p>æ ae</p>", "ae", 2),
    ("<p>ø o ö</p>", "o", 3),
    ("<p>ł l</p>", "l", 2),
    ("<p>đ d ð</p>", "d", 3),
    ("<p>İ I ı i</p>", "i", 3),
    ("<p>σ ς Σ</p>", "σ", 3),
    ("<p>\u{ff41} a</p>", "a", 2),
    ("<p>\u{b2} 2 \u{2460}</p>", "2", 2),
    ("<p>각 가</p>", "가", 1),
    ("<p>\u{1100}\u{1161}\u{11a8}</p>", "각", 1),
    ("<p>か が カ \u{ff76}</p>", "か", 3),
    ("<p>か が カ</p>", "が", 1),
    ("<p>つ っ</p>", "つ", 1),
    ("<p>a-b a\u{2013}b a\u{2014}b a\u{2010}b a\u{2212}b a\u{2011}b</p>", "a-b", 1),
    ("<p>a\u{2026} a...</p>", "a...", 2),
    ("<p>\u{643}\u{64e}\u{62a}\u{64e}\u{628}\u{64e} \u{643}\u{62a}\u{628}</p>", "\u{643}\u{62a}\u{628}", 2),
    ("<p>\u{5e9}\u{5b8}\u{5c1}\u{5dc}\u{5d5}\u{5b9}\u{5dd} \u{5e9}\u{5dc}\u{5d5}\u{5dd}</p>", "\u{5e9}\u{5dc}\u{5d5}\u{5dd}", 2),
    ("<p>\u{623}\u{62d}\u{645}\u{62f} \u{627}\u{62d}\u{645}\u{62f}</p>", "\u{627}\u{62d}\u{645}\u{62f}", 2),
    ("<p>й и ё е</p>", "и", 1),
    ("<p>ё е</p>", "е", 2),
    ("<p>\u{915}\u{93f} \u{915}</p>", "\u{915}", 2),
    ("<p>\u{e01}\u{e33} \u{e01}</p>", "\u{e01}", 2),
    ("<p>Việt Viet</p>", "viet", 2),
    ("<p>a,b a.b ab</p>", "ab", 1),
    ("<p>a,b a.b</p>", "a,b", 1),
    ("<p>\u{1f44d}\u{1f3fd} \u{1f44d}</p>", "\u{1f44d}", 2),
    ("<p>\u{2764}\u{fe0f} \u{2764}</p>", "\u{2764}", 2),
    ("<p>e é</p>", "\u{301}", 0),
    ("<p>œ oe</p>", "oe", 2),
    ("<p>K k</p>", "k", 2),
    ("<p>Å a</p>", "å", 2),
    ("<p>\u{20ac}</p>", "\u{20ac}", 1),
    ("<p>\u{2122} tm</p>", "tm", 2),
    ("<p>\u{bd} 1/2 1\u{2044}2</p>", "1/2", 1),
    ("<p>5\u{2032} 5'</p>", "5'", 1),
    ("<p>a\u{200e}b</p>", "ab", 1),
    ("<p>a\u{feff}b</p>", "ab", 1),
    ("<p>a\u{1}b</p>", "ab", 1),
    ("<p>þ th</p>", "th", 1),
    ("<p>a\u{bf}b ab</p>", "ab", 1),
    ("<p>ĳ ij</p>", "ij", 2),
    ("<p>ſ s</p>", "s", 2),
    ("<p>ħ h</p>", "h", 2),
    ("<style>i::after{content:'X'}</style><p>on<i></i>e</p>", "one", 1),
    ("<style>i::after{content:'X'}</style><p>on<i></i>e</p>", "onxe", 0),
    ("<p class=up>ß</p>", "s", 0),
    ("<input type=file>", "choose", 1),
    ("<input type=reset>", "reset", 1),
    ("<input type=submit>", "submit", 1),
    ("<input type=date value=2026-01-02>", "2026", 1),
    ("<input type=number value=42>", "42", 1),
    ("<textarea>one\ntwo</textarea>", "one two", 0),
    ("<textarea>one two</textarea>", "one two", 1),
    ("<textarea placeholder=aa></textarea>", "aa", 1),
    ("<input placeholder=aa value=bb>", "aa", 0),
    ("<input type=hidden value=aa>", "aa", 0),
    ("<select><option>aa</select>", "aa", 0),
    ("<select size=4><optgroup label=aa><option>bb</select>", "aa", 1),
    ("<select size=3><option>one<option>two</select>", "onetwo", 0),
    ("<input type=button value=aa>", "aa", 1),
    ("<p>one<input value=two>three</p>", "twothree", 0),
    ("<p>x<sup>2</sup></p>", "x2", 1),
    ("<p>one<nobr>two</nobr></p>", "onetwo", 1),
    ("<p>one <br>two</p>", "one", 1),
    ("<p>one <br> two</p>", "one ", 0),
    ("<pre>one \ntwo</pre>", "one ", 1),
    ("<p style='white-space:pre-line'>one  two\nthree</p>", "one two", 1),
    ("<fieldset><legend>aa</legend>aa</fieldset>", "aa", 2),
    ("<details open><summary>aa</summary>aa</details>", "aa", 2),
    ("<iframe srcdoc='aa'></iframe>", "aa", 0),
    ("<p title=aa>b</p>", "aa", 0),
    ("<div style='display:flex'><i style='order:2'>aa</i><i>aa</i></div>", "aa", 2),
    ("<div style='display:flex'><i>one</i><i>two</i></div>", "onetwo", 0),
    ("<table><caption>aa<tr><td>aa</table>", "aa", 2),
    ("<p>aa<span style='float:left'>aa</span>aa</p>", "aa", 3),
    ("<p>one<span style='position:relative'>two</span></p>", "onetwo", 1),
    ("<p>one<span style='display:inline-flex'>two</span></p>", "onetwo", 0),
    ("<p>straßen</p>", "strassen", 1),
    ("<p>x ß y</p>", "x s", 0),
    ("<p>Ǆ ǆ dž</p>", "dž", 3),
    ("<p>ß</p>", "ß", 1),
    ("<p>a  b</p>", "a b", 1),
    ("<p>日本語 日本</p>", "日本", 2),
    ("<p>한국어 한국</p>", "한국", 2),
    ("<p>한국</p>", "한", 1),
    ("<p>한</p>", "ㅎ", 0),
    ("<p>\u{e2a}\u{e27}\u{e31}\u{e2a}\u{e14}\u{e35}</p>", "\u{e2a}", 2),
    ("<p>\u{e2a}\u{e27}\u{e31}\u{e2a}\u{e14}\u{e35}</p>", "\u{e2a}\u{e27}", 1),
    ("<p>\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}</p>", "\u{928}\u{92e}\u{938}", 1),
    ("<p>\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}</p>", "\u{928}\u{92e}", 1),
    ("<p>Å Å</p>", "a", 2),
    ("<p>a&#13;b</p>", "ab", 0),
    ("<p>a&#xfffc;b</p>", "ab", 0),
    ("<p>a<bdi>b</bdi></p>", "ab", 1),
    ("<ruby>aa<rt>bb</rt></ruby>", "aabb", 1),
    ("<ruby>aa<rt>bb</rt></ruby>", "bb", 1),
    ("<p>one<span style='display:contents'>two</span></p>", "onetwo", 1),
    ("<p>i\u{307} i</p>", "i", 2),
    ("<p>и\u{306}</p>", "и", 0),
    ("<p>й</p>", "и\u{306}", 1),
];

const YELLOW: [u8; 3] = [255, 255, 0];
const ORANGE: [u8; 3] = [255, 150, 50];

fn fonts() -> Fonts {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    Fonts::new(Fonts::NAMES.map(|name| std::fs::read(folder.join(name)).unwrap()))
}

const SCREEN: Viewport = Viewport {
    width: 300,
    height: 120,
    scale: 1.0,
    scrollbar: 0,
};

fn page(html: &str) -> Page {
    let resources = Resources {
        fonts: fonts(),
        ..Resources::default()
    };
    let mut page = Page::load(format!("{LOOK}{html}").as_bytes(), "", resources);
    assert!(page.set_viewport(SCREEN));
    page
}

fn found(page: &Page) -> Found {
    page.found().expect("something is looked for")
}

fn draw(page: &mut Page) -> Picture {
    let mut picture = Picture::new(SCREEN.width, SCREEN.height).unwrap();
    page.draw(&mut picture).unwrap();
    picture
}

/// The left, top, right and bottom of the pixels in a colour.
fn area(picture: &Picture, colour: [u8; 3]) -> Option<[usize; 4]> {
    let width = picture.width() as usize;
    let pixels = picture.pixels().chunks(4).enumerate();
    let there = pixels.filter(|(_, pixel)| pixel[..3] == colour);
    there.fold(None, |area, (at, _)| {
        let (x, y) = (at % width, at / width);
        let [left, top, right, bottom] = area.unwrap_or([x, y, x + 1, y + 1]);
        Some([left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)])
    })
}

#[test]
fn words_are_found_as_often_as_in_edge() {
    let mut wrong = Vec::new();
    for &(html, words, times) in EDGE {
        let mut page = page(html);
        page.find_text(words);
        let count = found(&page).count;
        if count != times {
            wrong.push(format!("{words:?} in {html:?}: {count}, Edge {times}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn text_that_cannot_be_marked_is_found_too() {
    let mut page = page("<p>aa <span style='user-select:none'>aa</span></p>");
    page.find_text("aa");
    assert_eq!(found(&page).count, 2);
    assert!(area(&draw(&mut page), YELLOW).is_some());
}

#[test]
fn matches_are_yellow_and_the_current_one_is_orange() {
    let mut page = page("<div>one two one</div><div>x <b>o</b>ne</div>");
    page.find_text("one");
    let first = Found {
        current: Some(0),
        count: 3,
        more: false,
    };
    assert_eq!(found(&page), first);
    let picture = draw(&mut page);
    assert_eq!(area(&picture, ORANGE), Some([0, 0, 18, 12]));
    assert_eq!(area(&picture, YELLOW), Some([12, 0, 66, 24]));
    page.find_next(false);
    assert_eq!(found(&page).current, Some(2));
    // Across two elements.
    assert_eq!(area(&draw(&mut page), ORANGE), Some([12, 12, 30, 24]));
    page.find_next(true);
    assert_eq!(found(&page), first);
}

#[test]
fn a_match_can_go_on_in_the_next_line() {
    let mut page = page("<div style='width:30px'>one two</div>");
    page.find_text("one two");
    assert_eq!(found(&page).count, 1);
    assert_eq!(area(&draw(&mut page), ORANGE), Some([0, 0, 18, 24]));
}

#[test]
fn the_search_starts_at_the_top_of_the_screen_and_scrolls_only_as_needed() {
    let mut page = page(&"<div>word</div>".repeat(100));
    page.input(Input::Wheel { x: 0.0, y: 600.0 });
    assert_eq!(page.find_text("word"), [Event::Changed]);
    assert_eq!(found(&page).current, Some(50));
    // Fewer letters stay where they are, and other words go on from there.
    page.find_text("wor");
    assert_eq!(found(&page).current, Some(50));
    for _ in 0..9 {
        assert_eq!(page.find_next(true), [Event::Changed]);
    }
    let events = page.find_next(true);
    // In the middle of the page area, which is 120 pixels high.
    assert!(
        events.contains(&Event::Scrolled { x: 0.0, y: 666.0 }),
        "{events:?}"
    );
    assert_eq!(area(&draw(&mut page), ORANGE), Some([0, 54, 18, 66]));
    page.input(Input::Wheel { x: 0.0, y: 1e6 });
    page.close_find();
    page.find_text("word");
    assert_eq!(found(&page).current, Some(90));

    // Once the match before is out of view, other words start at the top of the screen.
    page.input(Input::Wheel { x: 0.0, y: -1e6 });
    page.input(Input::Wheel { x: 0.0, y: 600.0 });
    page.find_text("ord");
    assert_eq!(found(&page).current, Some(50));
    // The same place keeps the match, wherever the page is.
    page.input(Input::Wheel { x: 0.0, y: -1e6 });
    page.find_text("or");
    assert_eq!(found(&page).current, Some(50));
}

#[test]
fn a_match_in_a_box_that_scrolls_comes_into_view() {
    let lines = "<div>x</div>".repeat(50);
    let mut page = page(&format!(
        "{lines}<div style='height:60px;overflow:auto'>{lines}<div>{}word</div></div>{lines}",
        "&nbsp;".repeat(80)
    ));
    page.find_text("word");
    let [left, top, right, bottom] = area(&draw(&mut page), ORANGE).expect("it is in view");
    assert_eq!((right - left, bottom - top), (24, 12));
}

#[test]
fn no_more_than_a_thousand_are_counted_but_all_are_reached() {
    let mut page = page(&"<div>word</div>".repeat(MOST_FOUND + 5));
    page.find_text("word");
    let count = |current| Found {
        current,
        count: MOST_FOUND,
        more: true,
    };
    assert_eq!(found(&page), count(Some(0)));
    page.find_next(false);
    assert_eq!(found(&page), count(None));
    assert!(page.input(Input::Wheel { x: 0.0, y: 1e6 }).is_empty());
    assert_eq!(area(&draw(&mut page), ORANGE), Some([0, 108, 24, 120]));
    // Those past the thousandth are not marked, only the current one is.
    assert_eq!(area(&draw(&mut page), YELLOW), Some([0, 0, 24, 60]));
    for _ in 0..4 {
        page.find_next(false);
    }
    assert_eq!(found(&page), count(None));
    page.find_next(false);
    assert_eq!(found(&page), count(Some(MOST_FOUND - 1)));
    for _ in 0..5 {
        page.find_next(true);
        assert_eq!(found(&page), count(None));
    }
    page.find_next(true);
    assert_eq!(found(&page), count(Some(0)));
}

#[test]
fn closing_marks_the_current_match_as_a_selection() {
    let mut page = page("<p>one <b>tw</b>o one</p>");
    page.find_text("two");
    assert_eq!(page.close_find(), [Event::Changed]);
    assert_eq!(page.found(), None);
    assert_eq!(page.selected_text().unwrap(), "two");
    let picture = draw(&mut page);
    assert_eq!([area(&picture, ORANGE), area(&picture, YELLOW)], [None; 2]);
    assert_eq!(page.close_find(), []);
    // Nothing found leaves what is marked.
    page.find_text("three");
    page.close_find();
    assert_eq!(page.selected_text().unwrap(), "two");
}

#[test]
fn a_short_marked_line_is_what_to_look_for() {
    let mut page = page("<p>one <b>two</b></p><p>three</p>");
    assert_eq!(page.marked_line(), None);
    page.find_text("one two");
    page.close_find();
    assert_eq!(page.marked_line().as_deref(), Some("one two"));
    page.select_all();
    assert_eq!(page.marked_line(), None);
}

#[test]
fn nothing_to_look_for_finds_nothing() {
    let mut page = page("<p>one e\u{301} two</p>");
    for words in ["", "\u{301}", "\u{ad}", "\u{fffc}", "\n"] {
        page.find_text(words);
        assert_eq!(found(&page), Found::default(), "{words:?}");
        assert!(page.find_next(true).is_empty());
    }
}

/// Until the page is there, what has arrived is searched.
#[test]
fn more_is_found_while_the_page_loads_and_the_current_match_stays() {
    let mut page = Page::open("", Sent::default(), fonts());
    page.set_viewport(SCREEN);
    let work = |page: &mut Page| {
        // As long at a time as the page process works.
        loop {
            if !page.work(Duration::from_millis(8)) {
                match page.resumes_in() {
                    Some(wait) => std::thread::sleep(wait),
                    None => break,
                }
            }
        }
        std::iter::from_fn(|| page.next_event()).collect::<Vec<_>>()
    };
    page.find_text("word");
    assert_eq!(found(&page), Found::default());
    page.add(format!("{LOOK}{}", "<div>x</div>".repeat(20)).as_bytes());
    work(&mut page);
    assert_eq!(found(&page).count, 0);
    page.add("<div>word one</div>".repeat(20).as_bytes());
    page.add("<p>x</p>".repeat(20).as_bytes());
    let events = work(&mut page);
    assert!(events.contains(&Event::Found), "{events:?}");
    let current = found(&page).current;
    assert_eq!(current, Some(0));
    // It went to the first there was, as the person has not scrolled.
    assert!(area(&draw(&mut page), ORANGE).is_some());
    page.find_next(true);
    page.add("<div>word two</div>".repeat(5).as_bytes());
    page.end();
    let events = work(&mut page);
    assert!(events.contains(&Event::Complete), "{events:?}");
    let all = Found {
        current: Some(1),
        count: 25,
        more: false,
    };
    assert_eq!(found(&page), all);
}

#[test]
fn a_new_size_and_zoom_keep_the_current_match() {
    let mut page = page(&"<div>one word and another word</div>".repeat(30));
    page.find_text("word");
    for _ in 0..20 {
        page.find_next(true);
    }
    let before = found(&page);
    for (width, scale) in [(100, 1.0), (300, 2.0), (80, 1.5)] {
        assert!(page.set_viewport(Viewport {
            width,
            scale,
            ..SCREEN
        }));
        let mut picture = Picture::new(width, SCREEN.height).unwrap();
        page.draw(&mut picture).unwrap();
        assert_eq!(found(&page), before);
    }
}

/// The page says how much there is to search, so nothing may take longer than going
/// through it a few times.
#[test]
fn hostile_text_is_searched_in_one_pass() {
    let words = format!("{}b", "a".repeat(999));
    let mut page = page(&format!("<div>{}</div>", "a".repeat(400_000)));
    let start = std::time::Instant::now();
    page.find_text(&words);
    assert_eq!(found(&page).count, 0);
    // Going back for every letter would take 400 million steps.
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}
