//! Runs the html5lib tokenizer tests (copied into `engine/tests/html5lib`) through
//! the tokenizer: every token and every parse error, with its line and column,
//! must match.
//!
//! Exceptions, each with its reason:
//! - `xmlViolation.test` expects the changes of "coercing an HTML DOM into an
//!   infoset", which the engine never makes (it builds no XML infoset).
//! - Inputs with a lone surrogate (four in `unicodeCharsProblematic.test`): the
//!   engine reads only UTF-8, which cannot hold one, so such input never
//!   reaches the tokenizer.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::{Start, Token, Tokenizer, line_and_column, preprocess};

const SKIPPED_FILES: &[&str] = &["xmlViolation.test"];

/// Every run of a test in one of its initial states, as the files list them.
const RUNS: usize = 7_046;
/// The runs left out because their input holds a lone surrogate.
const SURROGATE_RUNS: usize = 4;

#[test]
fn html5lib_tokenizer_tests_pass() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/html5lib/tokenizer");
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .expect("the html5lib tokenizer tests are in the repository")
        .map(|entry| entry.expect("a readable entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "test"))
        .collect();
    files.sort();
    let mut runs = 0;
    let mut skipped = 0;
    let mut failures = Vec::new();
    for path in &files {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if SKIPPED_FILES.contains(&name) {
            continue;
        }
        let text = std::fs::read_to_string(path).expect("a readable test file");
        let file: Value = serde_json::from_str(&text).expect("a test file is JSON");
        for test in file["tests"].as_array().expect("a list of tests") {
            let states = match test.get("initialStates") {
                Some(states) => states
                    .as_array()
                    .expect("a list of states")
                    .iter()
                    .map(|s| s.as_str().expect("a state name").to_owned())
                    .collect(),
                None => vec!["Data state".to_owned()],
            };
            for state in states {
                runs += 1;
                match run(test, &state) {
                    Outcome::Passed => {}
                    Outcome::LoneSurrogate => skipped += 1,
                    Outcome::Failed(report) => failures.push(format!(
                        "{name}: {} ({state})\n{report}",
                        test["description"]
                    )),
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {runs} runs failed:\n\n{}",
        failures.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
    assert_eq!(skipped, SURROGATE_RUNS, "runs left out for lone surrogates");
    assert_eq!(runs, RUNS, "every test file was read");
}

enum Outcome {
    Passed,
    LoneSurrogate,
    Failed(String),
}

fn run(test: &Value, state: &str) -> Outcome {
    let double_escaped = test["doubleEscaped"].as_bool().unwrap_or(false);
    let raw_input = test["input"].as_str().expect("an input");
    let Some(input) = unescape_if(double_escaped, raw_input) else {
        return Outcome::LoneSurrogate;
    };
    let mut expected = test["output"].clone();
    if double_escaped && !unescape_strings(&mut expected) {
        return Outcome::LoneSurrogate;
    }

    let text = preprocess(&input);
    let mut tokenizer = Tokenizer::new();
    // A character at a time, which has to give what the whole text does.
    let mut rest = text
        .char_indices()
        .map(|(at, c)| &text[at..at + c.len_utf8()]);
    tokenizer.set_state(match state {
        "Data state" => Start::Data,
        "PLAINTEXT state" => Start::Plaintext,
        "RCDATA state" => Start::Rcdata,
        "RAWTEXT state" => Start::Rawtext,
        "Script data state" => Start::ScriptData,
        "CDATA section state" => Start::CdataSection,
        other => return Outcome::Failed(format!("unknown state {other}")),
    });
    tokenizer.set_last_start_tag(test["lastStartTag"].as_str());

    let mut output: Vec<Value> = Vec::new();
    loop {
        let Some(token) = tokenizer.next_token() else {
            match rest.next() {
                Some(piece) => tokenizer.add(piece),
                None => tokenizer.end(),
            }
            continue;
        };
        let value = match token {
            Token::EndOfFile => break,
            Token::Characters(text) => {
                if let Some(last) = output.last_mut()
                    && last[0] == "Character"
                {
                    let joined = format!("{}{text}", last[1].as_str().unwrap_or(""));
                    last[1] = Value::String(joined);
                    continue;
                }
                json!(["Character", text])
            }
            Token::Comment(text) => json!(["Comment", text]),
            Token::ProcessingInstruction { target, data } => {
                json!(["ProcessingInstruction", target, data])
            }
            Token::StartTag(tag) => {
                let attributes: Map<String, Value> = tag
                    .attributes
                    .into_iter()
                    .map(|a| (a.name, Value::String(a.value)))
                    .collect();
                if tag.self_closing {
                    json!(["StartTag", tag.name, attributes, true])
                } else {
                    json!(["StartTag", tag.name, attributes])
                }
            }
            Token::EndTag(tag) => json!(["EndTag", tag.name]),
            Token::Doctype(d) => {
                json!(["DOCTYPE", d.name, d.public_id, d.system_id, !d.force_quirks])
            }
        };
        output.push(value);
    }

    let errors: Vec<Value> = tokenizer
        .errors()
        .iter()
        .map(|error| {
            let (line, col) = line_and_column(&text, error.offset);
            json!({ "code": error.kind.code(), "line": line, "col": col })
        })
        .collect();
    let expected_errors = test
        .get("errors")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));

    let tokens_match = Value::Array(output.clone()) == expected;
    let errors_match = Value::Array(errors.clone()) == expected_errors;
    if tokens_match && errors_match {
        Outcome::Passed
    } else {
        Outcome::Failed(format!(
            "input:    {raw_input:?}\nexpected: {expected}\nactual:   {}\nexpected errors: {expected_errors}\nactual errors:   {}",
            Value::Array(output),
            Value::Array(errors)
        ))
    }
}

/// The second round of unescaping for `doubleEscaped` tests: each `\uHHHH`
/// becomes its character. `None` if that leaves a lone surrogate.
fn unescape_if(double_escaped: bool, text: &str) -> Option<String> {
    if !double_escaped {
        return Some(text.to_owned());
    }
    let mut units = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("\\u") {
        units.extend(rest[..at].encode_utf16());
        let hex = rest.get(at + 2..at + 6)?;
        units.push(u16::from_str_radix(hex, 16).ok()?);
        rest = &rest[at + 6..];
    }
    units.extend(rest.encode_utf16());
    String::from_utf16(&units).ok()
}

fn unescape_strings(value: &mut Value) -> bool {
    match value {
        Value::String(text) => match unescape_if(true, text) {
            Some(plain) => {
                *text = plain;
                true
            }
            None => false,
        },
        Value::Array(items) => items.iter_mut().all(unescape_strings),
        Value::Object(map) => map.values_mut().all(unescape_strings),
        _ => true,
    }
}

/// Every test input, cut short at every character, in every starting state:
/// the tokenizer must finish without panicking, whatever it is given.
#[test]
fn every_prefix_of_every_test_input_tokenizes() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/html5lib/tokenizer");
    let starts = [
        Start::Data,
        Start::Rcdata,
        Start::Rawtext,
        Start::ScriptData,
        Start::Plaintext,
        Start::CdataSection,
    ];
    for entry in std::fs::read_dir(folder).expect("the html5lib tokenizer tests") {
        let path = entry.expect("a readable entry").path();
        if path.extension().is_none_or(|e| e != "test") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a readable test file");
        let file: Value = serde_json::from_str(&text).expect("a test file is JSON");
        let tests = file
            .get("tests")
            .or_else(|| file.get("xmlViolationTests"))
            .and_then(Value::as_array)
            .expect("a list of tests");
        for test in tests {
            let input = test["input"].as_str().expect("an input");
            let ends = input.char_indices().map(|(at, _)| at).skip(1);
            for end in ends.chain([input.len()]) {
                let text = preprocess(&input[..end]);
                for start in starts {
                    let mut tokenizer = Tokenizer::new();
                    tokenizer.add(&text);
                    tokenizer.end();
                    tokenizer.set_state(start);
                    tokenizer.set_cdata_allowed(true);
                    while tokenizer.next_token() != Some(Token::EndOfFile) {}
                }
            }
        }
    }
}
