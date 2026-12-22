//! The size and position checks of web-platform-tests: pages that state in
//! `data-` attributes what a script, `resources/check-layout-th.js`, is to
//! measure. The runner reads the attributes and measures itself; no script runs.

use crate::markup::Piece;
use own_engine::Measured;

/// The scripts a page may load and still be read here: the test harness and
/// the checker, whose rules [`judge`] follows.
const HARNESS: [&str; 3] = [
    "/resources/testharness.js",
    "/resources/testharnessreport.js",
    CHECKER,
];
const CHECKER: &str = "/resources/check-layout-th.js";

/// The selectors a page checks, if checking is all that its scripts do: calls
/// of `checkLayout` with a plain string, and of `setup`.
pub fn selectors(pieces: &[Piece]) -> Option<Vec<String>> {
    let mut selectors = Vec::new();
    let mut checker = false;
    let mut in_script = false;
    for piece in pieces {
        match piece {
            Piece::Start {
                name, attributes, ..
            } => {
                in_script = name == "script";
                if let Some(address) = piece.attribute("src").filter(|_| in_script) {
                    if !HARNESS.contains(&address) {
                        return None;
                    }
                    checker |= address == CHECKER;
                }
                for (attribute, code) in attributes {
                    if attribute == "onload" && name == "body" {
                        read_calls(code, &mut selectors)?;
                    } else if attribute.starts_with("on") && attribute.len() > 3 {
                        return None;
                    }
                }
            }
            Piece::End(_) => in_script = false,
            Piece::Text(code) | Piece::CData(code) if in_script => {
                read_calls(code, &mut selectors)?;
            }
            _ => {}
        }
    }
    (checker && !selectors.is_empty()).then_some(selectors)
}

/// Adds the selectors of the calls in `code`; `None` if it does anything else.
fn read_calls(code: &str, selectors: &mut Vec<String>) -> Option<()> {
    let mut rest = after_space(code);
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(';') {
            rest = after_space(after);
            continue;
        }
        let call = rest.strip_prefix("window.").unwrap_or(rest);
        if let Some(arguments) = call.strip_prefix("checkLayout(") {
            let arguments = after_space(arguments);
            let quote = arguments.chars().next()?;
            if !matches!(quote, '"' | '\'' | '`') {
                return None;
            }
            let (selector, after) = arguments[1..].split_once(quote)?;
            // Escapes and `${}` would need a script engine.
            if selector.contains(['\\', '$']) {
                return None;
            }
            selectors.push(selector.to_owned());
            // Whether to end the test after this call does not matter.
            let (flag, after) = after.split_once(')')?;
            let flag = flag.trim().trim_start_matches(',').trim();
            if !matches!(flag, "" | "true" | "false") {
                return None;
            }
            rest = after_space(after);
        } else {
            let (settings, after) = call.strip_prefix("setup(")?.split_once(')')?;
            if settings.contains('(') {
                return None;
            }
            rest = after_space(after);
        }
    }
    Some(())
}

/// `code` without the white space and comments it starts with.
fn after_space(code: &str) -> &str {
    let mut rest = code.trim_start();
    loop {
        let after = if let Some(comment) = rest.strip_prefix("//") {
            comment.split_once('\n').map_or("", |(_, after)| after)
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.split_once("*/").map_or("", |(_, after)| after)
        } else {
            return rest;
        };
        rest = after.trim_start();
    }
}

/// How the checks of a page went.
#[derive(Debug, PartialEq, Eq)]
pub struct Judged {
    pub checks: usize,
    pub wrong: usize,
    /// What the first wrong one said.
    pub first: Option<String>,
}

/// Compares what was measured with what the elements' attributes expect.
pub fn judge(elements: &[Measured]) -> Judged {
    let mut judged = Judged {
        checks: 0,
        wrong: 0,
        first: None,
    };
    for element in elements {
        // The checker passes over an empty value.
        for (name, expected) in element.data.iter().filter(|(_, value)| !value.is_empty()) {
            if name.starts_with("data-test") || name == "data-anchor-polyfill" {
                continue;
            }
            judged.checks += 1;
            let found = measure(element, name);
            if found.is_some_and(|found| is_near(found, expected)) {
                continue;
            }
            judged.wrong += 1;
            judged.first.get_or_insert_with(|| {
                let found = found.map_or("not measured".to_owned(), |found| found.to_string());
                format!("{} {name} {expected}: {found}", element.name)
            });
        }
    }
    judged
}

/// What an attribute is about, or `None` for what the engine cannot say yet:
/// scrolled sizes and computed styles, and names the checker does not know.
fn measure(element: &Measured, attribute: &str) -> Option<f32> {
    let of = element;
    Some(match attribute {
        // Scripts read all of these as whole numbers.
        "data-expected-width" => of.width.round(),
        "data-expected-height" => of.height.round(),
        "data-offset-x" => of.offset_left.round(),
        "data-offset-y" => of.offset_top.round(),
        "data-expected-client-width" => of.client_width.round(),
        "data-expected-client-height" => of.client_height.round(),
        "data-total-x" => of.client_left.round() + of.offset_left.round(),
        "data-total-y" => of.client_top.round() + of.offset_top.round(),
        // Only these are not.
        "data-expected-bounding-client-rect-width" => of.width,
        "data-expected-bounding-client-rect-height" => of.height,
        _ => return None,
    })
}

/// The checker's own tolerance: less than a pixel.
fn is_near(found: f32, expected: &str) -> bool {
    let expected: Result<f64, _> = expected.trim().parse();
    expected.is_ok_and(|expected| (f64::from(found) - expected).abs() < 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markup::pieces;

    fn of(scripts: &str) -> Option<Vec<String>> {
        let page = format!(
            "<!DOCTYPE html><script src=/resources/testharness.js></script>\
             <script src='/resources/check-layout-th.js'></script>{scripts}<p>checkLayout('x')"
        );
        selectors(&pieces(&page))
    }

    #[test]
    fn the_selectors_are_read_from_plain_calls() {
        for scripts in [
            "<body onload=\"checkLayout('.a > b')\">",
            "<script>checkLayout(\".a > b\");</script>",
            "<script>\n// one\nsetup({ explicit_done: true }); /* two */\n\
             window.checkLayout( `.a > b`, false )\n</script>",
        ] {
            assert_eq!(of(scripts).unwrap(), [".a > b"], "{scripts}");
        }
        let twice = "<script>checkLayout('a', false); checkLayout('b')</script>";
        assert_eq!(of(twice).unwrap(), ["a", "b"]);
    }

    #[test]
    fn a_page_whose_scripts_do_more_is_not_read() {
        for scripts in [
            "",
            "<script>checkLayout(name)</script>",
            "<script>checkLayout('a' + b)</script>",
            "<script>checkLayout(`${a}`)</script>",
            "<script>checkLayout('a'",
            "<script>checkLayout('</script>",
            "<script>checkLayout('a'); b()</script>",
            "<script>checkLayout('a', b())</script>",
            "<script>setup(a())</script>",
            "<script src=other.js></script><script>checkLayout('a')</script>",
            "<body onload=\"checkLayout('a')\" onclick='b()'>",
            "<script>document.fonts.ready.then(() => { checkLayout('a') })</script>",
        ] {
            assert_eq!(of(scripts), None, "{scripts}");
        }
        assert_eq!(
            selectors(&pieces("<script>checkLayout('a')</script>")),
            None
        );
    }

    #[test]
    fn measures_are_compared_as_the_checker_does() {
        let element = |data: &[(&str, &str)]| Measured {
            name: "p".into(),
            data: data
                .iter()
                .map(|(n, v)| ((*n).into(), (*v).into()))
                .collect(),
            offset_left: 10.0,
            client_left: 3.0,
            width: 99.4,
            height: 20.0,
            ..Measured::default()
        };
        let judge = |data: &[(&str, &str)]| judge(&[element(data)]);
        let good = judge(&[
            ("data-expected-width", " 99.9 "),
            ("data-expected-bounding-client-rect-width", "100.3"),
            ("data-total-x", "13"),
            ("data-expected-height", ""),
            ("data-test-name", "x"),
        ]);
        assert_eq!((good.checks, good.wrong), (3, 0), "{good:?}");
        let bad = judge(&[
            ("data-offset-x", "11"),
            ("data-expected-height", "20px"),
            ("data-expected-scroll-width", "99"),
            ("data-expected-hieght", "20"),
        ]);
        assert_eq!((bad.checks, bad.wrong), (4, 4));
        assert_eq!(bad.first.as_deref(), Some("p data-offset-x 11: 10"));
    }
}
