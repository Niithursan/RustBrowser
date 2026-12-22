//! Reading HTML: the standard's tokenizer and tree builder.
//!
//! Elements nest at most [`tree_builder::MAX_DEPTH`] levels; deeper content is
//! kept, but nested no deeper. At [`tree_builder::MAX_NODES`] nodes reading
//! stops and the page keeps what it has.

mod entities;
pub mod tokenizer;
pub mod tree_builder;

pub use tree_builder::Parsed;

use crate::dom::Element;
use crate::pace::{Pace, Progress};
use std::collections::VecDeque;
use tokenizer::LineEnds;

/// The most bytes decoded at once, which is as much as is read between two looks at
/// the clock at the least.
const DECODED_AT_ONCE: usize = 16 * 1024;

/// Reads a page as its bytes arrive. They are taken as UTF-8; anything that is not
/// becomes U+FFFD.
#[derive(Debug)]
pub struct Reader {
    /// What arrived and is not decoded yet.
    pieces: VecDeque<Vec<u8>>,
    /// How much of the first piece is decoded.
    decoded: usize,
    ended: bool,
    decoder: Decoder,
    tree: tree_builder::Reader,
}

impl Reader {
    pub fn new() -> Reader {
        Reader::with(tree_builder::Limits::default())
    }

    fn with(limits: tree_builder::Limits) -> Reader {
        Reader {
            pieces: VecDeque::new(),
            decoded: 0,
            ended: false,
            decoder: Decoder::default(),
            tree: tree_builder::Reader::new(limits),
        }
    }

    pub fn add(&mut self, bytes: &[u8]) {
        if !self.ended {
            self.pieces.push_back(bytes.to_vec());
        }
    }

    pub fn end(&mut self) {
        self.ended = true;
    }

    /// Reads what there is, as far as the pace allows. Done is only a page that has
    /// ended.
    pub fn read(&mut self, pace: &mut Pace) -> Progress {
        loop {
            let tree = self.tree.read(pace);
            match tree {
                Progress::More => return Progress::More,
                // A page past the node limit is done before its end.
                Progress::Done => self.pieces.clear(),
                Progress::Waiting => {}
            }
            if let Some(piece) = self.pieces.front() {
                let end = (self.decoded + DECODED_AT_ONCE).min(piece.len());
                let mut text = String::new();
                self.decoder.add(&piece[self.decoded..end], &mut text);
                self.tree.add(&text);
                self.decoded = end;
                if end == piece.len() {
                    self.pieces.pop_front();
                    self.decoded = 0;
                }
            } else if !self.ended {
                return Progress::Waiting;
            } else if tree == Progress::Done {
                return Progress::Done;
            } else {
                let mut text = String::new();
                self.decoder.end(&mut text);
                self.tree.add(&text);
                self.tree.end();
            }
        }
    }

    /// See [`tree_builder::Reader::found`].
    pub fn found(&mut self, each: impl FnMut(&Element)) {
        self.tree.found(each);
    }

    /// The page once it is read, or as far as it is.
    pub fn finish(self) -> Parsed {
        self.tree.finish()
    }
}

/// The standard's UTF-8 decode for bytes that come in pieces: a leading byte order
/// mark is dropped, invalid bytes become U+FFFD, and line ends become LF.
#[derive(Debug, Default)]
struct Decoder {
    /// Bytes that may be the start of a character, or at the very start of a byte
    /// order mark, whose rest has not come.
    rest: Vec<u8>,
    /// Past where a byte order mark can be.
    started: bool,
    line_ends: LineEnds,
}

impl Decoder {
    const MARK: &[u8] = b"\xEF\xBB\xBF";

    fn add(&mut self, bytes: &[u8], out: &mut String) {
        let joined;
        let mut bytes = bytes;
        if !self.rest.is_empty() {
            self.rest.extend_from_slice(bytes);
            joined = std::mem::take(&mut self.rest);
            bytes = &joined;
        }
        if !self.started {
            if bytes.len() < Self::MARK.len() && Self::MARK.starts_with(bytes) {
                self.rest = bytes.to_vec();
                return;
            }
            self.started = true;
            bytes = bytes.strip_prefix(Self::MARK).unwrap_or(bytes);
        }
        while let Err(error) = std::str::from_utf8(bytes) {
            let (valid, after) = bytes.split_at(error.valid_up_to());
            self.line_ends.add(&String::from_utf8_lossy(valid), out);
            let Some(invalid) = error.error_len() else {
                self.rest = after.to_vec();
                return;
            };
            self.line_ends.add("\u{FFFD}", out);
            bytes = after.get(invalid..).unwrap_or_default();
        }
        self.line_ends.add(&String::from_utf8_lossy(bytes), out);
    }

    /// What is left at the end stands for one character that cannot be read.
    fn end(&mut self, out: &mut String) {
        self.started = true;
        let rest = std::mem::take(&mut self.rest);
        self.line_ends.add(&String::from_utf8_lossy(&rest), out);
    }
}

/// Reads a page from all its bytes.
#[cfg(test)]
pub fn read(bytes: &[u8]) -> Parsed {
    read_with(bytes, tree_builder::Limits::default())
}

/// What `&name;` stands for among the standard's named character references,
/// for the layout test runner's XHTML reader.
#[cfg(feature = "layout-tests")]
pub fn named_reference(name: &str) -> Option<String> {
    let name = format!("{name};");
    let at = entities::NAMED
        .binary_search_by_key(&name.as_str(), |&(name, _, _)| name)
        .ok()?;
    let (_, first, second) = entities::NAMED.get(at)?;
    let second = Some(*second).filter(|&code| code != 0);
    [Some(*first), second]
        .into_iter()
        .flatten()
        .map(char::from_u32)
        .collect()
}

#[cfg(test)]
pub(crate) fn read_with(bytes: &[u8], limits: tree_builder::Limits) -> Parsed {
    let mut reader = Reader::with(limits);
    reader.add(bytes);
    reader.end();
    assert_eq!(reader.read(&mut Pace::unlimited()), Progress::Done);
    reader.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::{Document, NodeData, NodeId, QuirksMode};

    fn names(document: &Document) -> Vec<String> {
        document
            .in_order()
            .into_iter()
            .filter_map(|(id, depth)| {
                let label = match &document.nodes.get(id)?.data {
                    NodeData::Element(element) => element.name.clone(),
                    NodeData::Text(text) => format!("{text:?}"),
                    NodeData::Comment(text) => format!("<!--{text}-->"),
                    _ => return None,
                };
                Some(format!("{}{label}", " ".repeat(depth - 1)))
            })
            .collect()
    }

    fn quirks(document: &Document) -> Option<QuirksMode> {
        match document.nodes.get(document.root)?.data {
            NodeData::Document { quirks } => Some(quirks),
            _ => None,
        }
    }

    #[test]
    fn a_selectedcontent_inside_an_option_gets_no_copy() {
        let contents = |page: &str| {
            let names = names(&read(page.as_bytes()).document);
            let options = names.iter().filter(|n| n.contains("\"x\"")).count();
            let marks = names.iter().filter(|n| n.ends_with(" b")).count();
            (options, marks)
        };
        let inside = "<select><option>x<b></b><selectedcontent></selectedcontent></option>";
        assert_eq!(contents(inside), (1, 1));
        // The next one, outside of it, still gets its copy, with what is in it.
        let both = "<select><option>a<selectedcontent></selectedcontent></option>\
            <button><selectedcontent></selectedcontent></button>\
            <option selected>x<b></b></option>";
        assert_eq!(contents(both), (2, 2));
        // Nor does one in a select inside another, which could double it.
        let nested = "<select><object><select><selectedcontent></selectedcontent>\
            <option>x<b></b></option></select></object></select>";
        assert_eq!(contents(nested), (1, 1));
    }

    #[test]
    fn reads_nested_elements_text_and_references() {
        let parsed = read(b"<!DOCTYPE html><html><head><title>A &amp; B</title></head><body><h1 class=x>Hi</h1><p>One<br>two &lt;3 &hearts;</p><!-- kept --></body></html>");
        assert!(!parsed.too_large);
        assert_eq!(
            names(&parsed.document),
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
                "   \"two <3 \u{2665}\"",
                "  <!-- kept -->",
            ]
        );
        assert_eq!(quirks(&parsed.document), Some(QuirksMode::NoQuirks));
    }

    #[test]
    fn a_page_without_a_doctype_is_recognised_as_quirks() {
        let parsed = read(b"<p>Old page");
        assert_eq!(quirks(&parsed.document), Some(QuirksMode::Quirks));
    }

    #[test]
    fn every_attribute_and_all_text_are_kept() {
        let parsed = read(
            b"<img alt='A cat' role=img aria-label=cat data-x=1><script>if (a < b) x();</script><style>p{}</style><div hidden>Unseen</div>",
        );
        let document = &parsed.document;
        let img = document
            .in_order()
            .into_iter()
            .find_map(|(id, _)| document.element(id).filter(|e| e.name == "img"))
            .map(|e| {
                e.attributes
                    .iter()
                    .map(|a| (a.name.as_str(), a.value.as_str()))
                    .collect::<Vec<_>>()
            });
        assert_eq!(
            img,
            Some(vec![
                ("alt", "A cat"),
                ("role", "img"),
                ("aria-label", "cat"),
                ("data-x", "1")
            ])
        );
        let texts: Vec<_> = document
            .in_order()
            .into_iter()
            .filter_map(|(id, _)| document.text(id))
            .collect();
        assert_eq!(texts, ["if (a < b) x();", "p{}", "Unseen"]);
    }

    /// The deepest element and the deepest node of any kind, in levels below
    /// the document.
    fn depths(document: &Document) -> (usize, usize) {
        document
            .in_order()
            .into_iter()
            .fold((0, 0), |(element, any), (id, depth)| {
                let element = match document.element(id) {
                    Some(_) => element.max(depth),
                    None => element,
                };
                (element, any.max(depth))
            })
    }

    fn texts(document: &Document) -> Vec<&str> {
        document
            .in_order()
            .into_iter()
            .filter_map(|(id, _)| document.text(id))
            .collect()
    }

    #[test]
    fn a_byte_order_mark_is_dropped() {
        let parsed = read(b"\xEF\xBB\xBF<!DOCTYPE html><p>x");
        assert_eq!(quirks(&parsed.document), Some(QuirksMode::NoQuirks));
        assert_eq!(texts(&parsed.document), ["x"]);
        // Only the first one: a second is text.
        let parsed = read(b"\xEF\xBB\xBF\xEF\xBB\xBFx");
        assert_eq!(texts(&parsed.document), ["\u{FEFF}x"]);
    }

    #[test]
    fn nesting_stops_at_the_limit_but_keeps_content() {
        let page = "<div>".repeat(tree_builder::MAX_DEPTH + 100) + "deep</div>after";
        let document = read(page.as_bytes()).document;
        // The document is level 0 and `html` level 1: elements reach 512
        // levels, and their text one more.
        assert_eq!(
            depths(&document),
            (tree_builder::MAX_DEPTH, tree_builder::MAX_DEPTH + 1)
        );
        assert_eq!(texts(&document), ["deep", "after"]);
        assert_eq!(document.nodes.verify(), Ok(()));
    }

    #[test]
    fn deep_formatting_tables_and_templates_stop_at_the_limit() {
        for unit in [
            "<b>",
            "<table><tr><td>",
            "<a>x",
            "<svg><g>",
            "<math><mi>",
            "<p><b><i>",
            "<select><option>",
            "<template>",
            "<table><caption>",
            "<ul><li>",
            "<b id=1><i id=2>x",
        ] {
            let page = unit.repeat(3_000) + "end";
            let parsed = read(page.as_bytes());
            let (element, any) = depths(&parsed.document);
            assert!(element <= tree_builder::MAX_DEPTH, "{unit}: {element}");
            assert!(any <= tree_builder::MAX_DEPTH + 1, "{unit}: {any}");
            assert_eq!(parsed.document.nodes.verify(), Ok(()), "{unit}");
        }
    }

    #[test]
    fn elements_past_the_limit_keep_the_insertion_mode_in_step() {
        let deep = "<div>".repeat(tree_builder::MAX_DEPTH);
        // A table past the limit is closed before its rows: they are read as
        // in a body (ignored), and its text stays in the page.
        let page = format!("{deep}<table><tr><td>cell</td></tr></table>after");
        let parsed = read(page.as_bytes());
        assert_eq!(texts(&parsed.document), ["cellafter"]);
        // A script past the limit still reads its contents as raw text.
        let page = format!("{deep}<script>if (a<b) x();</script>after");
        let parsed = read(page.as_bytes());
        assert_eq!(texts(&parsed.document), ["if (a<b) x();", "after"]);
        // A template past the limit leaves no template mode behind.
        let page = format!("{deep}<template><tr></template><table><tr><td>in</td></tr></table>");
        let parsed = read(page.as_bytes());
        assert_eq!(parsed.document.nodes.verify(), Ok(()));
        assert!(texts(&parsed.document).contains(&"in"));
        assert!(depths(&parsed.document).0 <= tree_builder::MAX_DEPTH);
    }

    #[test]
    fn reading_stops_at_the_node_limit_and_keeps_what_it_has() {
        let page = "<p>x".repeat(200);
        let limits = tree_builder::Limits {
            depth: tree_builder::MAX_DEPTH,
            nodes: 100,
        };
        let parsed = read_with(page.as_bytes(), limits);
        assert!(parsed.too_large);
        assert!(parsed.document.nodes.len() <= 100);
        assert!(parsed.document.nodes.len() > 90);
        assert_eq!(parsed.document.nodes.verify(), Ok(()));
        let whole = read(page.as_bytes());
        assert!(!whole.too_large);
    }

    #[test]
    fn a_generated_page_of_two_million_nodes_stops_loading() {
        // A million paragraphs, each with its text, make two million nodes
        // and one more: over the limit.
        let page = "<p>x".repeat(1_000_001);
        let parsed = read(page.as_bytes());
        assert!(parsed.too_large);
        assert_eq!(parsed.document.nodes.len(), tree_builder::MAX_NODES);
    }

    #[test]
    fn moved_nodes_keep_their_number() {
        // The adoption agency moves nodes; a moved node is never freed.
        let parsed = read(b"<a><p>one</a>two");
        let document = &parsed.document;
        let ids: Vec<NodeId> = document.in_order().into_iter().map(|(id, _)| id).collect();
        for id in ids {
            assert!(document.nodes.get(id).is_some());
        }
        assert_eq!(document.nodes.verify(), Ok(()));
    }

    #[test]
    fn a_node_removed_from_the_tree_keeps_its_number() {
        // A frameset after the body has started removes the body from the
        // tree; it stays in the table, found by its number, until the page
        // is dropped.
        let parsed = read(b"<p class=kept><frameset>");
        let document = &parsed.document;
        let in_tree: Vec<NodeId> = document.in_order().into_iter().map(|(id, _)| id).collect();
        let removed: Vec<NodeId> = document
            .nodes
            .ids()
            .filter(|id| !in_tree.contains(id))
            .collect();
        let body = removed
            .iter()
            .copied()
            .find(|&id| document.element(id).is_some_and(|e| e.name == "body"));
        let Some(body) = body else {
            panic!("the body was not removed: {:?}", names(document));
        };
        let node = document.nodes.get(body);
        assert!(node.is_some_and(|n| n.parent.is_none()));
        // Its contents stay with it.
        let kept = document
            .nodes
            .children(body)
            .find_map(|id| document.element(id))
            .map(|e| (e.name.as_str(), e.attributes.len()));
        assert_eq!(kept, Some(("p", 1)));
        assert_eq!(document.nodes.verify(), Ok(()));
    }

    #[test]
    fn a_large_select_with_selectedcontent_reads_in_linear_time() {
        // Closing each option once searched its whole select, which made
        // this page take minutes; now each option costs the same.
        let page = "<select><button><selectedcontent></selectedcontent></button>".to_owned()
            + &"<option>x".repeat(20_000)
            + "<option selected>chosen</select>";
        let started = std::time::Instant::now();
        let parsed = read(page.as_bytes());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let document = &parsed.document;
        let content = document
            .in_order()
            .into_iter()
            .find(|&(id, _)| document.element_name(id) == Some("selectedcontent"))
            .map(|(id, _)| id)
            .unwrap();
        let copied: Vec<_> = document
            .nodes
            .children(content)
            .filter_map(|id| document.text(id))
            .collect();
        assert_eq!(copied, ["chosen"]);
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
            "<table><td><svg><desc><table><td>",
            "<template><tr><template><td></template>",
            "<frameset><frameset></frameset>x</frameset>",
            "<math><annotation-xml encoding=text/html><div>",
            "<select><option><select><button><selectedcontent></button><option>x",
        ] {
            let parsed = read(page.as_bytes());
            assert_eq!(parsed.document.nodes.verify(), Ok(()), "{page}");
        }
        read(&[0xff, 0xfe, b'<', 0x80]);
    }
}
