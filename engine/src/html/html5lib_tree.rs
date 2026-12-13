//! Runs the tree construction tests (`engine/tests/wpt-tree/*.dat`, from
//! web-platform-tests, where the html5lib tree tests now live) against the
//! tree builder, comparing the whole tree in the tests' own notation.

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::dom::{AttributeNamespace, Document, Namespace, NodeData, NodeId};

/// Tests in the suite that are read without a context element.
const DOCUMENT_TESTS: usize = 1_767;
/// Of those, tests that need scripting, which the engine does not run.
const SCRIPT_ON_TESTS: usize = 14;

struct Case {
    file: String,
    data: String,
    document: String,
    fragment: bool,
    script_on: bool,
}

fn cases() -> Vec<Case> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/wpt-tree");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "dat"))
        .collect();
    files.sort();
    let mut cases = Vec::new();
    for path in files {
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
        let text = String::from_utf8(bytes).unwrap_or_else(|e| panic!("{file}: {e}"));
        let mut section = "";
        let mut case: Option<Case> = None;
        let mut data: Vec<&str> = Vec::new();
        let mut document: Vec<&str> = Vec::new();
        let finish = |case: Option<Case>, data: &mut Vec<&str>, document: &mut Vec<&str>| {
            case.map(|mut case| {
                case.data = data.join("\n");
                while document.last() == Some(&"") {
                    document.pop();
                }
                case.document = document.join("\n");
                data.clear();
                document.clear();
                case
            })
        };
        for line in text.split('\n') {
            let starts_test = (line == "#data" || line == "#description")
                && (section.is_empty() || section == "#document");
            if starts_test {
                cases.extend(finish(case.take(), &mut data, &mut document));
                case = Some(Case {
                    file: file.clone(),
                    data: String::new(),
                    document: String::new(),
                    fragment: false,
                    script_on: false,
                });
                section = line;
                continue;
            }
            match line {
                "#data" | "#errors" | "#new-errors" | "#document-fragment" | "#script-off"
                | "#script-on" | "#document"
                    if section != "#document" =>
                {
                    section = line;
                    if let Some(case) = case.as_mut() {
                        case.fragment |= line == "#document-fragment";
                        case.script_on |= line == "#script-on";
                    }
                    continue;
                }
                _ => {}
            }
            match section {
                "#data" => data.push(line),
                "#document" => document.push(line),
                _ => {}
            }
        }
        cases.extend(finish(case.take(), &mut data, &mut document));
    }
    cases
}

/// The tests' notation: one line per node, `| ` and two spaces per level.
fn serialize(document: &Document) -> String {
    let mut out = String::new();
    let mut stack: Vec<(NodeId, usize)> = document
        .nodes
        .children(document.root)
        .map(|c| (c, 0))
        .collect();
    stack.reverse();
    while let Some((id, depth)) = stack.pop() {
        let Some(node) = document.nodes.get(id) else {
            continue;
        };
        let indent = "  ".repeat(depth);
        let _ = write!(out, "| {indent}");
        let mut children: Vec<(NodeId, usize)> = Vec::new();
        match &node.data {
            NodeData::Doctype {
                name,
                public_id,
                system_id,
            } => {
                if public_id.is_empty() && system_id.is_empty() {
                    let _ = writeln!(out, "<!DOCTYPE {name}>");
                } else {
                    let _ = writeln!(out, "<!DOCTYPE {name} \"{public_id}\" \"{system_id}\">");
                }
            }
            NodeData::Element(element) => {
                let prefix = match element.namespace {
                    Namespace::Html => "",
                    Namespace::Svg => "svg ",
                    Namespace::MathMl => "math ",
                };
                let _ = writeln!(out, "<{prefix}{}>", element.name);
                let mut attributes: Vec<(String, &str)> = element
                    .attributes
                    .iter()
                    .map(|a| {
                        let name = match a.namespace {
                            None => a.name.clone(),
                            Some(AttributeNamespace::XLink) => format!("xlink {}", a.name),
                            Some(AttributeNamespace::Xml) => format!("xml {}", a.name),
                            Some(AttributeNamespace::Xmlns) => format!("xmlns {}", a.name),
                        };
                        (name, a.value.as_str())
                    })
                    .collect();
                attributes.sort();
                for (name, value) in attributes {
                    let _ = writeln!(out, "| {indent}  {name}=\"{value}\"");
                }
                if let Some(contents) = element.template_contents {
                    let _ = writeln!(out, "| {indent}  content");
                    children.extend(document.nodes.children(contents).map(|c| (c, depth + 2)));
                }
            }
            NodeData::Text(text) => {
                let _ = writeln!(out, "\"{text}\"");
            }
            NodeData::Comment(text) => {
                let _ = writeln!(out, "<!-- {text} -->");
            }
            NodeData::ProcessingInstruction { target, data } => {
                let _ = writeln!(out, "<?{target} {data}?>");
            }
            NodeData::Document { .. } | NodeData::DocumentFragment => {
                let _ = writeln!(out, "#fragment");
            }
        }
        children.extend(document.nodes.children(id).map(|c| (c, depth + 1)));
        stack.extend(children.into_iter().rev());
    }
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

#[test]
fn wpt_tree_construction_tests_pass() {
    let cases = cases();
    let document_cases: Vec<_> = cases.iter().filter(|c| !c.fragment).collect();
    assert_eq!(document_cases.len(), DOCUMENT_TESTS, "tests read");
    let mut failures = Vec::new();
    let mut skipped = 0;
    for case in &document_cases {
        if case.script_on {
            skipped += 1;
            continue;
        }
        let parsed = super::super::read(case.data.as_bytes());
        assert_eq!(parsed.document.nodes.verify(), Ok(()), "{}", case.data);
        let got = serialize(&parsed.document);
        if got != case.document {
            failures.push(format!(
                "{}: {:?}\n--- expected\n{}\n--- got\n{}\n",
                case.file, case.data, case.document, got
            ));
        }
    }
    assert_eq!(skipped, SCRIPT_ON_TESTS);
    let shown: String = failures.iter().take(30).cloned().collect();
    assert!(
        failures.is_empty(),
        "{} of {} failed\n{shown}",
        failures.len(),
        document_cases.len() - skipped
    );
}

/// Every tree test read with a small depth limit, so that tables, templates,
/// foreign content, formatting and broken markup all meet it: the tree stays
/// sound, no element goes deeper than the limit and no text more than one\n/// level further.
#[test]
fn every_tree_test_stays_within_a_small_depth_limit() {
    let cases = cases();
    for depth in 3..=8 {
        let limits = super::Limits {
            depth,
            nodes: super::MAX_NODES,
        };
        for case in &cases {
            let parsed = super::super::read_with(case.data.as_bytes(), limits);
            let document = &parsed.document;
            assert_eq!(document.nodes.verify(), Ok(()), "{depth}: {}", case.data);
            for (id, level) in document.in_order() {
                let limit = match document.element(id) {
                    Some(_) => depth,
                    None => depth + 1,
                };
                assert!(level <= limit, "{depth}: level {level}: {}", case.data);
            }
        }
    }
}

#[test]
fn every_prefix_of_every_tree_test_builds_a_sound_tree() {
    for case in cases() {
        for (at, _) in case.data.char_indices() {
            let parsed = super::super::read(&case.data.as_bytes()[..at]);
            assert_eq!(
                parsed.document.nodes.verify(),
                Ok(()),
                "{}",
                &case.data[..at]
            );
        }
    }
}
