//! Reading HTML: the standard's tokenizer and tree builder.
//!
//! Elements nest at most [`tree_builder::MAX_DEPTH`] levels; deeper content is
//! kept, but nested no deeper. At [`tree_builder::MAX_NODES`] nodes reading
//! stops and the page keeps what it has.

mod entities;
// Parse errors with their positions, and the starting states pages never
// need, are checked by the html5lib tests; pages do not report errors.
#[cfg_attr(not(test), allow(dead_code))]
pub mod tokenizer;
pub mod tree_builder;

pub use tree_builder::Parsed;

/// Reads a page from its bytes, which are taken as UTF-8 (anything that is
/// not becomes U+FFFD).
pub fn read(bytes: &[u8]) -> Parsed {
    let text = tokenizer::preprocess(&String::from_utf8_lossy(bytes));
    tree_builder::parse(&text)
}

#[cfg(test)]
pub(crate) fn read_with(bytes: &[u8], limits: tree_builder::Limits) -> Parsed {
    let text = tokenizer::preprocess(&String::from_utf8_lossy(bytes));
    tree_builder::parse_with(&text, limits)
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

    #[test]
    fn nesting_stops_at_the_limit_but_keeps_content() {
        let page = "<div>".repeat(tree_builder::MAX_DEPTH + 100) + "deep</div>after";
        let document = read(page.as_bytes()).document;
        let deepest = document.in_order().into_iter().map(|(_, d)| d).max();
        // The document is level 0, `html` level 1; the stack holds 512
        // elements, and anything opened past them is their child.
        assert_eq!(deepest, Some(tree_builder::MAX_DEPTH + 1));
        let texts: Vec<_> = document
            .in_order()
            .into_iter()
            .filter_map(|(id, _)| document.text(id))
            .collect();
        assert_eq!(texts, ["deep", "after"]);
        assert_eq!(document.nodes.verify(), Ok(()));
    }

    #[test]
    fn deep_formatting_and_tables_past_the_limit_stay_bounded() {
        for unit in [
            "<b>",
            "<table><tr><td>",
            "<a>x",
            "<svg><g>",
            "<p><b><i>",
            "<select><option>",
        ] {
            let page = unit.repeat(3_000) + "end";
            let parsed = read(page.as_bytes());
            let depth = parsed.document.in_order().into_iter().map(|(_, d)| d).max();
            assert!(
                depth <= Some(tree_builder::MAX_DEPTH + 2),
                "{unit}: {depth:?}"
            );
            assert_eq!(parsed.document.nodes.verify(), Ok(()), "{unit}");
        }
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
        // 700,000 paragraphs make 1.4 million nodes plus their text: over the
        // limit.
        let page = "<p>x".repeat(1_000_001);
        let parsed = read(page.as_bytes());
        assert!(parsed.too_large);
        assert_eq!(parsed.document.nodes.len(), tree_builder::MAX_NODES);
    }

    #[test]
    fn removed_nodes_keep_their_number() {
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
