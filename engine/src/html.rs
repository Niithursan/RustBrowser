//! The first page's HTML reader: tags, attributes, text, comments and the five
//! common character references. It is the tracer's stand-in; the standard
//! tokenizer and tree builder replace it.
//!
//! Elements nest at most [`MAX_DEPTH`] levels; deeper content is kept, but nested
//! no deeper.

use crate::dom::{Document, NodeData, NodeId, NodeTable};

mod entities;
// The tree builder (#126) is the tokenizer's first user; until then only the
// tests call it.
#[allow(dead_code)]
pub mod tokenizer;

pub const MAX_DEPTH: usize = 512;

/// Elements that never have contents.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Elements whose contents are text up to their own end tag.
const RAW_TEXT: &[&str] = &["script", "style", "title", "textarea"];

pub fn read(bytes: &[u8]) -> Document {
    let text = String::from_utf8_lossy(bytes);
    let mut nodes = NodeTable::default();
    // A table with nothing in it always has room for its first node.
    let root = nodes
        .add(NodeData::Document)
        .unwrap_or_else(|| unreachable!());
    let mut builder = Builder {
        document: Document { nodes, root },
        open: vec![(root, String::new())],
    };
    let mut rest: &str = &text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
        } else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>').unwrap_or(after.len());
            builder.close(&after[..end].trim().to_ascii_lowercase());
            rest = after.get(end + 1..).unwrap_or("");
        } else if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic())
        {
            let end = rest.find('>').unwrap_or(rest.len());
            let (name, attributes) = tag(&rest[1..end]);
            rest = rest.get(end + 1..).unwrap_or("");
            if RAW_TEXT.contains(&name.as_str()) {
                let close = format!("</{name}");
                let stop = find_ascii_case_insensitive(rest, &close).unwrap_or(rest.len());
                let element = builder.open(name.clone(), attributes);
                if let Some(element) = element {
                    builder.text_in(element, &decode(&rest[..stop]));
                }
                builder.close(&name);
                rest = &rest[stop..];
                rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
            } else if VOID.contains(&name.as_str()) {
                builder.void(name, attributes);
            } else {
                builder.open(name, attributes);
            }
        } else {
            // Text runs to the next `<` after its first character, which may be
            // a `<` that starts no tag.
            let end = rest
                .char_indices()
                .skip(1)
                .find(|&(_, c)| c == '<')
                .map_or(rest.len(), |(i, _)| i);
            builder.text(&decode(&rest[..end]));
            rest = &rest[end..];
        }
    }
    builder.document
}

struct Builder {
    document: Document,
    /// The open elements, outermost first, with their names.
    open: Vec<(NodeId, String)>,
}

impl Builder {
    fn parent(&self) -> NodeId {
        self.open.last().map_or(self.document.root, |(id, _)| *id)
    }

    fn element(&mut self, name: String, attributes: Vec<(String, String)>) -> Option<NodeId> {
        let id = self
            .document
            .nodes
            .add(NodeData::Element { name, attributes })?;
        let parent = self.parent();
        self.document.nodes.append(parent, id);
        Some(id)
    }

    fn open(&mut self, name: String, attributes: Vec<(String, String)>) -> Option<NodeId> {
        let id = self.element(name.clone(), attributes)?;
        // The document node counts as one level.
        if self.open.len() <= MAX_DEPTH {
            self.open.push((id, name));
        }
        Some(id)
    }

    fn void(&mut self, name: String, attributes: Vec<(String, String)>) {
        self.element(name, attributes);
    }

    fn close(&mut self, name: &str) {
        if let Some(at) = self.open.iter().rposition(|(_, open)| open == name)
            && at > 0
        {
            self.open.truncate(at);
        }
    }

    fn text(&mut self, text: &str) {
        let parent = self.parent();
        self.text_in(parent, text);
    }

    fn text_in(&mut self, parent: NodeId, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(id) = self.document.nodes.add(NodeData::Text(text.to_owned())) {
            self.document.nodes.append(parent, id);
        }
    }
}

/// The name and attributes inside `<...>`, without the angle brackets.
fn tag(inside: &str) -> (String, Vec<(String, String)>) {
    let inside = inside.trim_end_matches('/');
    let name_end = inside
        .find(|c: char| c.is_ascii_whitespace() || c == '/')
        .unwrap_or(inside.len());
    let name = inside[..name_end].to_ascii_lowercase();
    let mut attributes = Vec::new();
    let mut rest =
        inside[name_end..].trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
    while !rest.is_empty() {
        let key_end = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '=' || c == '/')
            .unwrap_or(rest.len());
        let key = rest[..key_end].to_ascii_lowercase();
        rest = rest[key_end..].trim_start();
        let mut value = String::new();
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (raw, remaining) = match after.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let body = &after[1..];
                    let end = body.find(quote).unwrap_or(body.len());
                    (&body[..end], body.get(end + 1..).unwrap_or(""))
                }
                _ => {
                    let end = after
                        .find(|c: char| c.is_ascii_whitespace())
                        .unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            value = decode(raw);
            rest = remaining;
        }
        if !key.is_empty() && !attributes.iter().any(|(k, _): &(String, String)| *k == key) {
            attributes.push((key, value));
        }
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
    }
    (name, attributes)
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

/// Replaces the common character references; anything else stays as written.
fn decode(text: &str) -> String {
    const NAMED: &[(&str, char)] = &[
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&#39;", '\''),
        ("&nbsp;", '\u{a0}'),
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match NAMED.iter().find(|(name, _)| rest.starts_with(name)) {
            Some((name, value)) => {
                out.push(*value);
                rest = &rest[name.len()..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(document: &Document) -> Vec<String> {
        document
            .in_order()
            .into_iter()
            .filter_map(|(id, depth)| {
                let label = match &document.nodes.get(id)?.data {
                    NodeData::Element { name, .. } => name.clone(),
                    NodeData::Text(text) => format!("{text:?}"),
                    NodeData::Document => return None,
                };
                Some(format!("{}{label}", " ".repeat(depth - 1)))
            })
            .collect()
    }

    #[test]
    fn reads_nested_elements_text_and_references() {
        let document = read(b"<!DOCTYPE html><html><head><title>A &amp; B</title></head><body><h1 class=x>Hi</h1><p>One<br>two &lt;3</p><!-- gone --></body></html>");
        assert_eq!(
            names(&document),
            [
                "html",
                " head",
                "  title",
                "   \"A & B\"",
                " body",
                "  h1",
                "   \"Hi\"",
                "  p",
                "   \"One\"",
                "   br",
                "   \"two <3\"",
            ]
        );
    }

    #[test]
    fn attributes_are_read_once_and_lowercased() {
        let (name, attributes) = tag("A HREF='x.html' id=y href=z disabled");
        assert_eq!(name, "a");
        assert_eq!(
            attributes,
            [
                ("href".into(), "x.html".into()),
                ("id".into(), "y".into()),
                ("disabled".into(), String::new())
            ]
        );
    }

    #[test]
    fn nesting_stops_at_the_limit_but_keeps_content() {
        let page = "<div>".repeat(MAX_DEPTH + 100) + "deep";
        let document = read(page.as_bytes());
        let deepest = document.in_order().into_iter().map(|(_, d)| d).max();
        assert_eq!(deepest, Some(MAX_DEPTH + 1));
        assert!(
            document
                .in_order()
                .iter()
                .any(|(id, _)| document.text(*id) == Some("deep"))
        );
    }

    #[test]
    fn broken_input_never_panics() {
        for page in [
            "<",
            "</",
            "<a",
            "<a href='",
            "&",
            "<!--",
            "<title>x",
            "</p></p>",
            "<!x",
            "\u{fffd}<\u{e9}>",
        ] {
            read(page.as_bytes());
        }
        read(&[0xff, 0xfe, b'<', 0x80]);
    }
}
