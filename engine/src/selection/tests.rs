//! What is marked where, as Edge marks it: every expected text was read from Edge on
//! Windows with the same page, points and font, without what only its text for copying
//! has, such as line feeds between paragraphs.

use super::*;
use crate::{Input, Key as Pressed, Modifiers, Resources, Viewport, display::Step};

/// Letters are 6 pixels wide and lines 12 pixels high.
const LOOK: &str = "<!DOCTYPE html><meta charset=utf-8><style>body{margin:0;\
    font:10px/12px monospace}p{margin:0 0 12px}pre{margin:0;font:inherit}</style>";
const TWO: &str = "<p>alpha beta gamma, delta</p><p>second <b>bold</b> line<br>after break</p>\
    <p>third</p>";

fn page(html: &str) -> Page {
    let resources = Resources {
        fonts: crate::font::shipped(),
        style_sheets: vec![],
        images: vec![],
    };
    let mut page = Page::load(
        format!("{LOOK}{html}").as_bytes(),
        "rust-browser:test/x",
        resources,
    );
    assert!(page.set_viewport(Viewport {
        width: 400,
        height: 300,
        scale: 1.0,
        scrollbar: 0
    }));
    page
}

fn press(page: &mut Page, at: (f32, f32), clicks: u8, shift: bool) -> Vec<Event> {
    let (x, y) = at;
    page.input(Input::PointerPressed {
        x,
        y,
        clicks,
        shift,
    })
}

fn go(page: &mut Page, (x, y): (f32, f32)) -> Vec<Event> {
    page.input(Input::PointerMoved { x, y, held: true })
}

fn release(page: &mut Page, (x, y): (f32, f32)) -> Vec<Event> {
    page.input(Input::PointerReleased {
        x,
        y,
        control: false,
    })
}

/// Presses and releases the button `clicks` times.
fn click(page: &mut Page, at: (f32, f32), clicks: u8) {
    for count in 1..=clicks {
        press(page, at, count, false);
        release(page, at);
    }
}

fn shift_click(page: &mut Page, at: (f32, f32)) {
    press(page, at, 1, true);
    release(page, at);
}

/// Presses the button `clicks` times and moves with it held down the last time.
fn drag(page: &mut Page, clicks: u8, from: (f32, f32), to: &[(f32, f32)]) {
    click(page, from, clicks - 1);
    press(page, from, clicks, false);
    for &to in to {
        go(page, to);
    }
    release(page, *to.last().unwrap());
}

fn control_a(page: &mut Page) -> Vec<Event> {
    page.input(Input::Key {
        key: Pressed::Character('a'),
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
    })
}

/// The marked text as it is drawn: a `|` between lines, cells and paragraphs.
fn marked(page: &mut Page) -> String {
    page.draw(&mut crate::Picture::new(400, 300).unwrap());
    let Some(ends) = page.marked_ends() else {
        return String::new();
    };
    let (marked, _) = page.marking.show(ends, &page.styles).unwrap();
    let mut out = String::new();
    let mut line = None;
    for step in &page.drawing.as_ref().unwrap().list.steps {
        let Step::Glyphs {
            node,
            pseudo: None,
            range,
            glyphs,
            ..
        } = step
        else {
            continue;
        };
        let Some(part) = marked.part(*node) else {
            continue;
        };
        let (from, to) = (range.start.max(part.start), range.end.min(part.end));
        if from >= to || glyphs.extents()(&part).is_none() {
            continue;
        }
        if line.is_some_and(|line| line != glyphs.line()) {
            out.push('|');
        }
        line = Some(glyphs.line());
        out += &page.document.text(*node).unwrap()[from..to];
    }
    out
}

/// What is marked in a page after something was done to it.
fn after(html: &str, act: impl FnOnce(&mut Page)) -> String {
    let mut page = page(html);
    act(&mut page);
    marked(&mut page)
}

#[test]
fn a_drag_marks_from_letter_to_letter_both_ways() {
    let dragged = |from, to| after(TWO, |page| drag(page, 1, from, &[to]));
    assert_eq!(dragged((7.0, 5.0), (19.0, 5.0)), "lp");
    assert_eq!(dragged((19.0, 5.0), (7.0, 5.0)), "lp");
    // Beside the text it is the end or the start of the line.
    assert_eq!(dragged((300.0, 5.0), (1.0, 41.0)), "second bold line");
    // Between two paragraphs it is the lower one.
    assert_eq!(dragged((20.0, 18.0), (31.0, 5.0)), " beta gamma, delta|sec");
    let rest = "lpha beta gamma, delta|second bold line|after break|third";
    assert_eq!(dragged((7.0, 5.0), (200.0, 290.0)), rest);
    // Outside the page area.
    assert_eq!(
        dragged((45.0, 29.0), (45.0, -5.0)),
        "eta gamma, delta|second "
    );
    assert_eq!(dragged((45.0, 29.0), (-20.0, 29.0)), "second ");
    assert_eq!(
        dragged((45.0, 29.0), (45.0, 310.0)),
        "bold line|after break|third"
    );
}

#[test]
fn a_point_without_text_leads_to_the_text_that_edge_takes() {
    let up_to = |html, at| {
        after(html, |page| {
            control_a(page);
            shift_click(page, at);
        })
    };
    // Below everything it goes by the last line.
    assert_eq!(up_to("<p>alpha beta</p>", (20.0, 100.0)), "alp");
    // A line with nothing on it is before what follows, or after everything.
    let empty = "<p>one<br><br>alpha beta<br><br></p><p>next</p>";
    assert_eq!(up_to(empty, (20.0, 18.0)), "one");
    assert_eq!(up_to(empty, (20.0, 42.0)), "one|alpha beta");
    let child = "<div>one<br><br><div>two</div></div>";
    assert_eq!(up_to(child, (20.0, 18.0)), "one");
    let inline_block = "<p>alpha <span style='display:inline-block'>end</span> beta</p>";
    assert_eq!(up_to(inline_block, (38.0, 5.0)), "alpha ");
    assert_eq!(up_to(inline_block, (38.0, 20.0)), "alpha end");
    // Outside a table it is before or after all of it.
    let table = "<table cellspacing=0 cellpadding=0><tr><td>one two<td>three<tr><td>four\
        <td>five</table>";
    assert_eq!(up_to(table, (100.0, 5.0)), "one twothree|fourfive");
    assert_eq!(up_to(table, (20.0, 40.0)), "");
    assert_eq!(up_to(table, (50.0, 40.0)), "one twothree|fourfive");
    assert_eq!(up_to(table, (45.0, 5.0)), "one two");
    // The word there is its last, at the end of the page.
    assert_eq!(after(table, |page| click(page, (300.0, 5.0), 2)), "five");
    assert_eq!(after(empty, |page| click(page, (20.0, 18.0), 2)), "");
    assert_eq!(after(empty, |page| click(page, (20.0, 18.0), 3)), "");
    let flex = "<div style='display:flex;gap:10px'><div>one</div><div>two</div></div>";
    assert_eq!(up_to(flex, (21.0, 5.0)), "one");
    assert_eq!(up_to(flex, (40.0, 40.0)), "onetw");
}

#[test]
fn a_double_click_marks_a_word_and_the_spaces_after_it() {
    let word = |html, x, y| after(html, |page| click(page, (x, y), 2));
    for (x, expected) in [
        (45.0, "beta "),
        (33.0, " "),
        (99.0, ", "),
        (123.0, "delta"),
        // Beside a paragraph, which another follows.
        (300.0, ""),
    ] {
        assert_eq!(word(TWO, x, 5.0), expected, "{x}");
    }
    let last = "<p>alpha beta</p><p>last one</p>";
    for (x, y, expected) in [
        // The nearest place decides, not the letter.
        (28.0, 5.0, " "),
        (31.0, 5.0, " "),
        (35.0, 5.0, "beta"),
        (58.5, 5.0, ""),
        // At the end of the page it is the last word.
        (47.0, 29.0, "one"),
        (100.0, 29.0, "one"),
        (100.0, 200.0, "one"),
    ] {
        assert_eq!(word(last, x, y), expected, "{x} {y}");
    }
    // The end of a line that goes on belongs to the word before it.
    let wrapped = "<p style='width:40px'>alpha beta gamma</p>";
    assert_eq!(word(wrapped, 38.0, 5.0), "alpha");
    assert_eq!(word(wrapped, 28.0, 5.0), "alpha");
    let pre = "<pre>a   b  \n\n  c\td</pre>";
    for (x, y, expected) in [
        (2.0, 5.0, "a   "),
        (14.0, 5.0, "   "),
        (26.0, 5.0, "b  "),
        (3.0, 29.0, "  "),
        (14.0, 29.0, "c\t"),
    ] {
        assert_eq!(word(pre, x, y), expected, "{x} {y}");
    }
}

#[test]
fn words_end_where_they_do_in_edge() {
    for (text, expected) in [
        ("a.b", "a"),
        ("1.2", "1.2 "),
        ("a:b", "a"),
        ("1,2", "1,2 "),
        ("a,b", "a"),
        ("a'b", "a'b "),
        ("a\u{2019}b", "a\u{2019}b "),
        ("a\u{b7}b", "a\u{b7}b "),
        ("1:2", "1"),
        ("a_b", "a_b "),
        ("1.a", "1"),
        ("a.1", "a"),
        ("1'2", "1'2 "),
        ("a-b", "a"),
        ("a&amp;b", "a"),
        ("a@b", "a"),
        ("$12", "$"),
        ("12%", "12"),
        ("a/b", "a"),
        ("1/2", "1"),
        ("x\u{2026}y", "x"),
        ("a\u{2014}b", "a"),
        ("na\u{ef}ve", "na\u{ef}ve "),
        ("a\u{301}b", "a\u{301}b "),
        ("\u{41f}\u{440}\u{438}", "\u{41f}\u{440}\u{438} "),
        ("a\u{ad}b", "a\u{ad}b "),
        ("a\u{200b}b", "a"),
        ("3e5", "3e5 "),
        ("#tag", "#"),
        ("x\u{b2}", "x"),
        ("a;b", "a"),
        ("1;2", "1;2 "),
        ("a\"b", "a"),
        ("\"ab\"", "\""),
        ("A.B.C", "A"),
        ("..", "."),
        ("--", "-"),
        ("((a", "("),
        ("\u{2026}", "\u{2026} "),
        ("a\u{a0}b", "a\u{a0}"),
    ] {
        let html = format!("<p>{text} q</p>");
        assert_eq!(
            after(&html, |p| click(p, (1.0, 5.0), 2)),
            expected,
            "{text}"
        );
    }
    let sentence = "<p>don't e-mail foo_bar 3.14 a.b http://x.org/y (hey) end.</p>";
    for (x, expected) in [
        (9.0, "don't "),
        (38.0, "e"),
        (50.0, "mail "),
        (86.0, "foo_bar "),
        (146.0, "3.14 "),
        (164.0, "."),
        (194.0, "http"),
        (230.0, "."),
        (242.0, "org"),
        (266.0, " "),
        (278.0, "hey"),
        (296.0, ") "),
        (332.0, "."),
    ] {
        assert_eq!(after(sentence, |p| click(p, (x, 5.0), 2)), expected, "{x}");
    }
}

#[test]
fn words_go_on_through_what_is_on_the_same_line() {
    let word = |html, x| after(html, |page| click(page, (x, 5.0), 2));
    assert_eq!(word("<p>un<b>believ</b>able x</p>", 15.0), "unbelievable ");
    let inline_block = "<p>aa<span style='display:inline-block'>in</span>bb</p>";
    assert_eq!(word(inline_block, 3.0), "aainbb");
    assert_eq!(word(inline_block, 15.0), "aainbb");
    let unmarked = "<p>one<span style='user-select:none'>two</span>three</p>";
    assert_eq!(word(unmarked, 3.0), "onethree");
    assert_eq!(word(unmarked, 40.0), "onethree");
    let hidden = "<p>one<span style='visibility:hidden'>two</span>three four</p>";
    assert_eq!(word(hidden, 3.0), "onethree ");
    let generated = "<style>b::before{content:'XX'}</style><p>one<b>two</b>three</p>";
    assert_eq!(word(generated, 3.0), "onetwothree");
    let picture = "<p>aa<img width=10 height=10 src=x>bb</p>";
    assert_eq!(after(picture, |p| click(p, (3.0, 8.0), 2)), "aa");
}

#[test]
fn a_triple_click_marks_a_paragraph() {
    let paragraph = |html, x, y| after(html, |page| click(page, (x, y), 3));
    assert_eq!(paragraph(TWO, 45.0, 5.0), "alpha beta gamma, delta");
    assert_eq!(paragraph(TWO, 45.0, 29.0), "second bold line");
    assert_eq!(paragraph(TWO, 45.0, 41.0), "after break");
    assert_eq!(paragraph(TWO, 300.0, 5.0), "alpha beta gamma, delta");
    assert_eq!(paragraph(TWO, 100.0, 200.0), "third");
    assert_eq!(
        after(TWO, |page| click(page, (45.0, 5.0), 4)),
        "alpha beta gamma, delta"
    );
    for (html, x, y, expected) in [
        (
            "<pre>line one\nline two\n\nfour</pre>",
            9.0,
            17.0,
            "line two",
        ),
        ("<div>one <div>two</div> three</div>", 3.0, 5.0, "one"),
        (
            "<p>one <span style='float:right'>two</span> three</p>",
            3.0,
            5.0,
            "one ",
        ),
        (
            "<p>three <span style='user-select:none'>no</span> four</p>",
            9.0,
            5.0,
            "three ",
        ),
        (
            "<table cellspacing=0 cellpadding=0><tr><td>one two<td>three</table>",
            5.0,
            5.0,
            "one two",
        ),
        ("<ul><li>one two<li>three</ul>", 45.0, 15.0, "one two"),
    ] {
        assert_eq!(paragraph(html, x, y), expected, "{html}");
    }
    let inline_block = "<p>aa <span style='display:inline-block'>in side</span> bb</p>";
    assert_eq!(paragraph(inline_block, 20.0, 5.0), "aa in side bb");
}

#[test]
fn a_drag_after_a_double_or_triple_click_goes_on_by_words_or_paragraphs() {
    let line = "<p>alpha beta gamma delta</p><p>last one</p>";
    let by_words = |from: f32, to: &[f32]| {
        let to: Vec<_> = to.iter().map(|&x| (x, 5.0)).collect();
        after(line, |page| drag(page, 2, (from, 5.0), &to))
    };
    // Any move leaves the space after the word out.
    assert_eq!(by_words(9.0, &[11.0]), "alpha");
    assert_eq!(by_words(9.0, &[45.0]), "alpha beta");
    assert_eq!(by_words(9.0, &[33.0]), "alpha ");
    assert_eq!(by_words(9.0, &[45.0, 9.0]), "alpha");
    assert_eq!(by_words(75.0, &[45.0]), "beta gamma");
    assert_eq!(by_words(75.0, &[45.0, 75.0]), "gamma");
    assert_eq!(by_words(75.0, &[300.0]), "gamma delta");
    assert_eq!(by_words(33.0, &[45.0]), " beta");
    let down = after(line, |p| {
        drag(p, 2, (45.0, 5.0), &[(50.0, 40.0), (9.0, 29.0)])
    });
    assert_eq!(down, "beta gamma delta|last");

    let both = "alpha beta gamma, delta|second bold line";
    let by_paragraphs = |from, to| after(TWO, |page| drag(page, 3, from, &[to]));
    assert_eq!(by_paragraphs((45.0, 5.0), (45.0, 29.0)), both);
    assert_eq!(by_paragraphs((45.0, 29.0), (45.0, 5.0)), both);
}

#[test]
fn a_click_with_shift_reaches_from_where_the_selection_began() {
    let shifted = |act: &dyn Fn(&mut Page), at| {
        after(TWO, |page| {
            act(page);
            shift_click(page, at);
        })
    };
    let one = |x| move |page: &mut Page| click(page, (x, 5.0), 1);
    assert_eq!(shifted(&one(13.0), (37.0, 5.0)), "pha ");
    assert_eq!(shifted(&|_| {}, (37.0, 5.0)), "");
    let right = |page: &mut Page| drag(page, 1, (25.0, 5.0), &[(43.0, 5.0)]);
    assert_eq!(shifted(&right, (7.0, 5.0)), "lph");
    let left = |page: &mut Page| drag(page, 1, (43.0, 5.0), &[(25.0, 5.0)]);
    assert_eq!(shifted(&left, (67.0, 5.0)), "eta ");
    let word = |page: &mut Page| click(page, (45.0, 5.0), 2);
    assert_eq!(shifted(&word, (75.0, 5.0)), "beta gamma");
    assert_eq!(shifted(&word, (9.0, 5.0)), "alpha beta");
    assert_eq!(shifted(&word, (48.0, 5.0)), "beta");
    let paragraph = |page: &mut Page| click(page, (45.0, 5.0), 3);
    let both = "alpha beta gamma, delta|second bold line";
    assert_eq!(shifted(&paragraph, (9.0, 29.0)), both);
    let all = |page: &mut Page| drop(control_a(page));
    assert_eq!(
        shifted(&all, (45.0, 29.0)),
        "alpha beta gamma, delta|second "
    );
    // Also when it is the second click there.
    let twice = after(TWO, |page| {
        click(page, (9.0, 5.0), 1);
        press(page, (75.0, 5.0), 1, true);
        release(page, (75.0, 5.0));
        press(page, (75.0, 5.0), 2, true);
    });
    assert_eq!(twice, "lpha beta g");
}

#[test]
fn a_click_elsewhere_takes_the_selection_away() {
    let clicked = |html, x, y| {
        after(html, |page| {
            drag(page, 1, (1.0, 5.0), &[(19.0, 5.0)]);
            assert_eq!(marked(page), "wor");
            click(page, (x, y), 1);
        })
    };
    let html = "<p>word <button>push me</button> <input value=abc> after</p>\
        <p style='user-select:none'>none</p><p>word <a href=x>link</a></p>\
        <img src=x width=50 height=50>";
    let mut shown = page(html);
    let mut spot = |name: &str| {
        let is_it = |shown: &Page, id| {
            let parent = shown.document.nodes.get(id).and_then(|node| node.parent);
            [Some(id), parent]
                .into_iter()
                .flatten()
                .any(|id| shown.document.element_name(id) == Some(name))
        };
        let mut points = (0..75).flat_map(|y| (0..100).map(move |x| (x, y)));
        let point = points.find(|&(x, y)| {
            let hit = shown.lookup(x as f32 * 4.0, y as f32 * 4.0).unwrap();
            is_it(&shown, hit.node)
        });
        let (x, y) = point.unwrap();
        (x as f32 * 4.0, y as f32 * 4.0)
    };
    let places = ["button", "input", "a", "img"].map(|name| (name, spot(name)));
    for (name, (x, y)) in places {
        // Text in a field cannot be marked here. Edge keeps the selection when a link is
        // followed; that it goes is the owner's decision (#198).
        let kept = if matches!(name, "input" | "a") {
            ""
        } else {
            "wor"
        };
        assert_eq!(clicked(html, x, y), kept, "{name}");
    }
    assert_eq!(clicked("<p>word</p>", 300.0, 250.0), "");
    assert_eq!(clicked("<p>word</p>", 9.0, 5.0), "");
    let unmarked = "<p>word</p><p style='user-select:none'>none</p>";
    assert_eq!(clicked(unmarked, 9.0, 29.0), "wor");
}

#[test]
fn text_that_cannot_be_marked_is_left_out() {
    let html = "<p>one two</p><p style='user-select:none'>none here</p>\
        <p>three <span style='user-select:none'>no</span> four</p>";
    let dragged = |from, to| after(html, |page| drag(page, 1, from, &[to]));
    assert_eq!(after(html, |p| drop(control_a(p))), "one two|three  four");
    assert_eq!(dragged((7.0, 5.0), (45.0, 53.0)), "ne two|three ");
    assert_eq!(dragged((7.0, 5.0), (25.0, 29.0)), "ne two");
    assert_eq!(dragged((7.0, 29.0), (45.0, 53.0)), "");
    assert_eq!(after(html, |page| click(page, (9.0, 29.0), 2)), "");
    let inner = "<div style='user-select:none'>aa <i style='user-select:text'>bb</i> cc</div>";
    assert_eq!(after(inner, |page| drop(control_a(page))), "bb");
    assert_eq!(after(inner, |page| click(page, (21.0, 5.0), 2)), "bb");
}

#[test]
fn only_the_pages_own_text_is_marked() {
    let html = "<style>p::before{content:'gen '}p::after{content:' end'}</style>\
        <p>real text</p><ul style='margin:0'><li>one<li>two</ul>";
    assert_eq!(after(html, |p| drop(control_a(p))), "real text|one|two");
    let dragged = |from, to| after(html, |page| drag(page, 1, from, &[to]));
    assert_eq!(dragged((7.0, 5.0), (45.0, 5.0)), "rea");
    assert_eq!(dragged((27.0, 29.0), (55.0, 41.0)), "one|tw");
    assert_eq!(after(html, |page| click(page, (9.0, 5.0), 2)), "real ");
    // The words of a button are the page's, what a field holds is not.
    let controls = "<p>x <button>push me</button> <input value=typed> <select><option>opt\
        </select> <select size=2><option>list</select> <textarea>area</textarea> z</p>";
    let all = after(controls, |page| drop(control_a(page)));
    let words: Vec<_> = all.split([' ', '|']).filter(|w| !w.is_empty()).collect();
    assert_eq!(words, ["x", "push", "me", "z"]);
}

#[test]
fn a_selection_follows_the_order_of_the_html() {
    let table = "<table cellspacing=0 cellpadding=0><tr><td>one <td>two <tr><td>three \
        <td>four</table>after";
    let down = after(table, |p| drag(p, 1, (7.0, 5.0), &[(43.0, 17.0)]));
    assert_eq!(down, "netwo|threefo");
    let turned = "<div style='display:flex;flex-direction:row-reverse;width:200px'>\
        <div>first</div><div>second</div></div>";
    // "first" is at the right, from 170 on, and "second" beside it.
    let over = after(turned, |p| drag(p, 1, (177.0, 5.0), &[(147.0, 5.0)]));
    assert_eq!(over, "irstse");
}

#[test]
fn a_link_is_followed_by_a_click_and_marked_by_a_drag() {
    let html = "<p>go <a href=there>to the link</a> now</p>";
    let mut shown = page(html);
    // A hand is never quite still.
    press(&mut shown, (25.0, 5.0), 1, false);
    assert_eq!(go(&mut shown, (28.0, 6.0)), []);
    let followed = Event::LinkFollowed {
        address: "rust-browser:test/there".into(),
        opens: crate::Opens::Here,
    };
    assert_eq!(release(&mut shown, (28.0, 6.0)), [followed]);
    assert_eq!(marked(&mut shown), "");

    press(&mut shown, (25.0, 5.0), 1, false);
    assert_eq!(go(&mut shown, (55.0, 5.0)), [Event::Changed]);
    // Nor is it when the pointer comes back to where it was.
    go(&mut shown, (25.0, 5.0));
    go(&mut shown, (55.0, 5.0));
    assert_eq!(release(&mut shown, (55.0, 5.0)), []);
    assert_eq!(marked(&mut shown), "o the");

    press(&mut shown, (3.0, 5.0), 1, false);
    go(&mut shown, (25.0, 5.0));
    assert_eq!(release(&mut shown, (25.0, 5.0)), []);
}

#[test]
fn a_drag_from_a_link_without_text_to_mark_does_not_follow_it() {
    let links = [
        "<a href=x style='user-select:none'>a long link</a>",
        "<a href=x><img src=x width=100 height=20></a>",
        "<a href=x><button style='width:100px'>push me</button></a>",
    ];
    for link in links {
        let mut shown = page(&format!("<p>{link}</p>"));
        for (to, follows) in [((28.0, 6.0), true), ((60.0, 6.0), false)] {
            press(&mut shown, (25.0, 6.0), 1, false);
            go(&mut shown, to);
            let events = release(&mut shown, to);
            assert_eq!(!events.is_empty(), follows, "{link} {to:?}");
            assert_eq!(marked(&mut shown), "");
        }
    }
}

#[test]
fn nothing_is_marked_from_inside_a_form_field() {
    let html = "<p>before <textarea>abc def</textarea> <input value='abc def'> after it</p>";
    let mut shown = page(html);
    let mut fields = Vec::new();
    for x in (0..400).step_by(4) {
        let hit = shown.lookup(x as f32, 20.0).unwrap();
        let name = shown.document.element_name(hit.node);
        let parent = shown.document.nodes.get(hit.node).and_then(|n| n.parent);
        let parent = parent.and_then(|id| shown.document.element_name(id));
        if [name, parent]
            .iter()
            .any(|&n| matches!(n, Some("textarea" | "input")))
        {
            fields.push(x as f32);
        }
    }
    let ends = [fields[2], fields[fields.len() - 3]];
    for x in ends {
        for clicks in 1..=3 {
            let got = after(html, |page| click(page, (x, 20.0), clicks));
            assert_eq!(got, "", "{clicks} clicks at {x}");
        }
        let got = after(html, |page| drag(page, 1, (x, 20.0), &[(390.0, 20.0)]));
        assert_eq!(got, "", "a drag from {x}");
    }
}

#[test]
fn a_lost_release_ends_the_drag_with_the_next_move() {
    let mut shown = page(TWO);
    press(&mut shown, (7.0, 5.0), 1, false);
    go(&mut shown, (19.0, 5.0));
    let away = Input::PointerMoved {
        x: 45.0,
        y: 5.0,
        held: false,
    };
    assert_eq!(shown.input(away), []);
    assert_eq!(go(&mut shown, (60.0, 5.0)), []);
    assert_eq!(marked(&mut shown), "lp");
}

#[test]
fn very_long_words_and_paragraphs_are_marked_in_reasonable_time() {
    let word = "a".repeat(200_000);
    let mut shown = page(&format!("<p>{word}</p><p>{}</p>", "b ".repeat(100_000)));
    click(&mut shown, (100.0, 5.0), 2);
    let ends = shown.marked_ends().unwrap();
    // Of a word without an end only what is near.
    assert_eq!(ends[1].1 - ends[0].1, NEAR + 17);
    click(&mut shown, (100.0, 5.0), 3);
    let ends = shown.marked_ends().unwrap();
    assert_eq!(ends[1].1 - ends[0].1, word.len());
}

#[test]
fn the_menu_takes_a_selection_away_unless_it_opens_on_it() {
    let mut shown = page(TWO);
    drag(&mut shown, 1, (37.0, 5.0), &[(61.0, 5.0)]);
    assert_eq!(marked(&mut shown), "beta");
    assert_eq!(shown.menu_at(45.0, 5.0).changed, None);
    assert_eq!(marked(&mut shown), "beta");
    assert_eq!(shown.menu_at(7.0, 5.0).changed, Some(Event::Changed));
    assert_eq!(marked(&mut shown), "");
    // It marks nothing itself.
    assert_eq!(shown.menu_at(45.0, 5.0).changed, None);
    assert_eq!(marked(&mut shown), "");

    // Between two lines that are marked is on the selection too, and below all is not.
    control_a(&mut shown);
    assert_eq!(shown.menu_at(200.0, 18.0).changed, None);
    drag(&mut shown, 1, (7.0, 5.0), &[(19.0, 5.0)]);
    assert_eq!(shown.menu_at(200.0, 250.0).changed, Some(Event::Changed));
    assert_eq!(marked(&mut shown), "");
}
