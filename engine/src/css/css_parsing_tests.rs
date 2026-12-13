//! Runs the CSS parsing tests (`engine/tests/css-parsing/`, from
//! css-parsing-tests) against the tokenizer and parser, writing results in the
//! tests' own JSON notation.

use std::path::PathBuf;

use serde_json::{Value as Json, json};

use super::color;
use super::parser::{self, Declaration, Failure, Item, Value, siblings};
use super::tokenizer::{Number, Token};

fn cases(file: &str) -> Vec<(Json, Json)> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/css-parsing")
        .join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
    let list: Vec<Json> = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
    assert!(
        list.len().is_multiple_of(2),
        "{file}: an odd number of entries"
    );
    list.chunks(2)
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect()
}

fn number(kind: &str, n: &Number) -> Vec<Json> {
    vec![
        json!(kind),
        json!(n.written),
        json!(n.value),
        json!(if n.integer { "integer" } else { "number" }),
    ]
}

/// The values of a list in the tests' notation. Blocks hold their contents
/// as further entries, so this goes down one level per block; test inputs
/// are shallow.
fn values(list: &[Value]) -> Vec<Json> {
    let mut out = Vec::new();
    for (value, contents) in siblings(list) {
        match value {
            Value::Block { kind, .. } => {
                let name = match kind {
                    parser::BlockKind::Curly => "{}",
                    parser::BlockKind::Square => "[]",
                    parser::BlockKind::Paren => "()",
                };
                let mut entry = vec![json!(name)];
                entry.extend(values(contents));
                out.push(Json::Array(entry));
            }
            Value::Function { name, .. } => {
                let mut entry = vec![json!("function"), json!(name)];
                entry.extend(values(contents));
                out.push(Json::Array(entry));
            }
            Value::Token(token) => token_json(token, &mut out),
        }
    }
    out
}

fn token_json(token: &Token, out: &mut Vec<Json>) {
    let entry = match token {
        Token::Ident(v) => json!(["ident", v]),
        Token::Function(v) => json!(["function", v]),
        Token::AtKeyword(v) => json!(["at-keyword", v]),
        Token::Hash { value, id } => {
            json!(["hash", value, if *id { "id" } else { "unrestricted" }])
        }
        Token::String { value, cut_off } => {
            out.push(json!(["string", value]));
            if *cut_off {
                out.push(json!(["error", "eof-in-string"]));
            }
            return;
        }
        Token::Url { value, cut_off } => {
            out.push(json!(["url", value]));
            if *cut_off {
                out.push(json!(["error", "eof-in-url"]));
            }
            return;
        }
        Token::BadString => json!(["error", "bad-string"]),
        Token::BadUrl => json!(["error", "bad-url"]),
        Token::Delim(c) => json!(c.to_string()),
        Token::Number(n) => Json::Array(number("number", n)),
        Token::Percentage(n) => Json::Array(number("percentage", n)),
        Token::Dimension { number: n, unit } => {
            let mut entry = number("dimension", n);
            entry.push(json!(unit));
            Json::Array(entry)
        }
        Token::UnicodeRange { start, end } => json!(["unicode-range", start, end]),
        Token::IncludeMatch => json!("~="),
        Token::DashMatch => json!("|="),
        Token::PrefixMatch => json!("^="),
        Token::SuffixMatch => json!("$="),
        Token::SubstringMatch => json!("*="),
        Token::Column => json!("||"),
        Token::Whitespace => json!(" "),
        Token::Cdo => json!("<!--"),
        Token::Cdc => json!("-->"),
        Token::Colon => json!(":"),
        Token::Semicolon => json!(";"),
        Token::Comma => json!(","),
        Token::CloseSquare => json!(["error", "]"]),
        Token::CloseParen => json!(["error", ")"]),
        Token::CloseCurly => json!(["error", "}"]),
        // Opening brackets always become blocks.
        Token::OpenSquare | Token::OpenParen | Token::OpenCurly => json!(["error", "bracket"]),
    };
    out.push(entry);
}

fn declaration_json(d: &Declaration) -> Json {
    json!(["declaration", d.name, values(&d.value), d.important])
}

fn item(item: &Item) -> Json {
    match item {
        Item::QualifiedRule { prelude, block } => {
            json!(["qualified rule", values(prelude), values(block)])
        }
        Item::AtRule {
            name,
            prelude,
            block,
        } => json!([
            "at-rule",
            name,
            values(prelude),
            block.as_ref().map(|b| values(b))
        ]),
        Item::Declaration(d) => declaration_json(d),
        Item::Invalid => json!(["error", "invalid"]),
    }
}

fn failure(f: Failure) -> Json {
    json!([
        "error",
        match f {
            Failure::Empty => "empty",
            Failure::Invalid => "invalid",
            Failure::ExtraInput => "extra-input",
        }
    ])
}

/// Numbers compare by value: the tests write `45` where the reader has
/// `45.0`, and decimals as JSON reads them.
fn same(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Number(x), Json::Number(y)) => {
            let (x, y) = (
                x.as_f64().unwrap_or(f64::NAN),
                y.as_f64().unwrap_or(f64::NAN),
            );
            x == y || (x - y).abs() <= 1e-6 * x.abs().max(y.abs())
        }
        (Json::Array(x), Json::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        _ => a == b,
    }
}

fn input(case: &Json) -> &str {
    case.as_str()
        .unwrap_or_else(|| panic!("not a string input: {case}"))
}

/// Runs one file, returning how many cases ran.
fn run(file: &str, mut read: impl FnMut(&Json, &Json) -> Option<Json>) -> usize {
    let mut failures = Vec::new();
    let mut ran = 0;
    for (case, expected) in cases(file) {
        let Some(got) = read(&case, &expected) else {
            continue;
        };
        ran += 1;
        if !same(&got, &expected) {
            failures.push(format!("{case}\n  expected {expected}\n  got      {got}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{file}: {} failed\n{}",
        failures.len(),
        failures.join("\n")
    );
    ran
}

#[test]
fn css_syntax_tests_pass() {
    let mut ran = 0;
    ran += run("component_value_list.json", |c, _| {
        Some(json!(values(&parser::component_values(input(c)))))
    });
    ran += run("one_component_value.json", |c, _| {
        Some(match parser::one_component_value(input(c)) {
            Ok(v) => values(&v).into_iter().next().unwrap_or(Json::Null),
            Err(f) => failure(f),
        })
    });
    ran += run("declaration_list.json", |c, _| {
        Some(json!(
            parser::declaration_list(input(c))
                .iter()
                .map(item)
                .collect::<Vec<_>>()
        ))
    });
    ran += run("blocks_contents.json", |c, _| {
        let values = parser::component_values(input(c));
        Some(json!(
            parser::block_contents(&values)
                .iter()
                .map(item)
                .collect::<Vec<_>>()
        ))
    });
    ran += run("one_declaration.json", |c, _| {
        Some(match parser::one_declaration(input(c)) {
            Ok(d) => declaration_json(&d),
            Err(f) => failure(f),
        })
    });
    ran += run("one_rule.json", |c, _| {
        Some(match parser::one_rule(input(c)) {
            Ok(i) => item(&i),
            Err(f) => failure(f),
        })
    });
    ran += run("rule_list.json", |c, _| {
        Some(json!(
            parser::rule_list(input(c))
                .iter()
                .map(item)
                .collect::<Vec<_>>()
        ))
    });
    ran += run("stylesheet.json", |c, _| {
        Some(json!(
            parser::stylesheet(input(c))
                .iter()
                .map(item)
                .collect::<Vec<_>>()
        ))
    });
    let mut other_encodings = 0;
    ran += run("stylesheet_bytes.json", |c, expected| {
        if expected[1] != "utf-8" {
            other_encodings += 1;
            return None;
        }
        // The bytes are written as one character per byte.
        let bytes: Vec<u8> = c["css_bytes"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .map(|ch| u8::try_from(u32::from(ch)).unwrap_or(0))
            .collect();
        let rules: Vec<Json> = parser::stylesheet(&super::decode(&bytes))
            .iter()
            .map(item)
            .collect();
        Some(json!([rules, "utf-8"]))
    });
    ran += run("An+B.json", |c, _| {
        let values = parser::component_values(input(c));
        Some(parser::an_plus_b(&values).map_or(Json::Null, |(a, b)| json!([a, b])))
    });
    assert_eq!(other_encodings, OTHER_ENCODING_CASES);
    assert_eq!(ran, 305 - OTHER_ENCODING_CASES);
}

/// Cases of `stylesheet_bytes.json` that expect another encoding than UTF-8
/// (from a UTF-16 byte order mark, `@charset`, or the HTTP or page
/// encoding): the engine reads only UTF-8, like its HTML reader.
const OTHER_ENCODING_CASES: usize = 13;

#[test]
fn supported_colour_tests_pass() {
    let read = |c: &Json, _: &Json| {
        let values = parser::component_values(input(c));
        Some(color::parse(&values).map_or(Json::Null, |c| json!(c.serialize())))
    };
    let ran = run("color_keywords_3.json", read)
        + run("color_keywords_4.json", read)
        + run("color_hexadecimal_3.json", read)
        + run("color_hexadecimal_4.json", read);
    assert_eq!(ran, 160 + 1 + 81 + 324);
}

/// Every way in: none may panic, whatever the text.
fn read_every_way(text: &str) {
    let values = parser::component_values(text);
    let _ = parser::block_contents(&values);
    let _ = parser::an_plus_b(&values);
    let _ = color::parse(&values);
    let _ = parser::one_component_value(text);
    let _ = parser::declaration_list(text);
    let _ = parser::one_declaration(text);
    let _ = parser::one_rule(text);
    let _ = parser::rule_list(text);
    let _ = parser::stylesheet(text);
}

#[test]
fn every_prefix_of_every_test_input_reads_every_way() {
    let files = [
        "An+B.json",
        "blocks_contents.json",
        "component_value_list.json",
        "declaration_list.json",
        "one_component_value.json",
        "one_declaration.json",
        "one_rule.json",
        "rule_list.json",
        "stylesheet.json",
        "color_keywords_3.json",
        "color_hexadecimal_4.json",
    ];
    for file in files {
        for (case, _) in cases(file) {
            let text = input(&case);
            for (at, _) in text.char_indices().chain([(text.len(), ' ')]) {
                read_every_way(&text[..at]);
            }
        }
    }
}

#[test]
fn deep_nesting_is_read_without_recursion() {
    // Deep enough to overflow the stack if building, reading or dropping
    // the values recursed.
    for unit in ["(", "[", "{", "f(", "a{b:", "@a{", "url(", "/*"] {
        let text = unit.repeat(100_000);
        read_every_way(&text);
    }
    let values = parser::component_values(&"(".repeat(100_000));
    assert_eq!(values.len(), 100_000);
    assert_eq!(values[0].span(), 100_000);
}

#[test]
fn rules_without_semicolons_read_in_linear_time() {
    for text in [
        "a{} ".repeat(50_000),
        "a:b{} ".repeat(50_000),
        "x:y z{} ".repeat(50_000),
    ] {
        let started = std::time::Instant::now();
        let values = parser::component_values(&text);
        assert_eq!(parser::block_contents(&values).len(), 50_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
