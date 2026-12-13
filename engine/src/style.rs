//! Computed styles. For the tracer every element gets the HTML standard's default
//! for its name; style sheets come later.
//!
//! Styles live in their own table, written only here: equal styles are stored
//! once, and each node points at one by number.

use crate::dom::{Document, Namespace, NodeData, NodeId};
use crate::font::Family;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    None,
}

/// An sRGB colour with alpha, 0 to 255 each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const WHITE: Color = Color {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
}

/// Lengths are in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComputedStyle {
    pub display: Display,
    pub family: Family,
    pub font_size: f32,
    pub color: Color,
    pub margin_top: f32,
    pub margin_bottom: f32,
    pub margin_left: f32,
    pub margin_right: f32,
}

impl ComputedStyle {
    const INITIAL: ComputedStyle = ComputedStyle {
        display: Display::Inline,
        family: Family::Serif,
        font_size: 16.0,
        color: Color::BLACK,
        margin_top: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        margin_right: 0.0,
    };
}

/// Index into [`Styles::shared`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleId(u32);

#[derive(Debug, Default)]
pub struct Styles {
    shared: Vec<ComputedStyle>,
    /// By node slot; `None` for a node without a style (the document, a stale slot).
    by_node: Vec<Option<StyleId>>,
}

impl Styles {
    pub fn of(&self, node: NodeId) -> Option<&ComputedStyle> {
        let id = (*self.by_node.get(node.index())?)?;
        self.shared.get(id.0 as usize)
    }

    #[cfg(test)]
    pub fn distinct(&self) -> usize {
        self.shared.len()
    }

    fn intern(&mut self, style: ComputedStyle) -> Option<StyleId> {
        if let Some(at) = self.shared.iter().position(|s| *s == style) {
            return Some(StyleId(at as u32));
        }
        let id = StyleId(u32::try_from(self.shared.len()).ok()?);
        self.shared.push(style);
        Some(id)
    }
}

/// Computes every node's style from its parent's, in document order.
pub fn compute(document: &Document) -> Styles {
    let mut styles = Styles {
        shared: Vec::new(),
        by_node: vec![None; document.nodes.len()],
    };
    for (id, _) in document.in_order() {
        let Some(node) = document.nodes.get(id) else {
            continue;
        };
        let parent = node
            .parent
            .and_then(|p| styles.of(p).copied())
            .unwrap_or(ComputedStyle::INITIAL);
        let style = match &node.data {
            NodeData::Element(element) if element.namespace == Namespace::Html => {
                element_default(&element.name, parent)
            }
            // SVG and MathML are read but not drawn yet.
            NodeData::Element(_) => ComputedStyle {
                display: Display::None,
                ..parent
            },
            NodeData::Text(_) => ComputedStyle {
                display: Display::Inline,
                margin_top: 0.0,
                margin_bottom: 0.0,
                margin_left: 0.0,
                margin_right: 0.0,
                ..parent
            },
            // Not drawn, so without a style.
            NodeData::Document { .. }
            | NodeData::Doctype { .. }
            | NodeData::Comment(_)
            | NodeData::ProcessingInstruction { .. }
            | NodeData::DocumentFragment => continue,
        };
        styles.by_node[id.index()] = styles.intern(style);
    }
    styles
}

/// The HTML standard's rendering defaults for the tracer's elements.
fn element_default(name: &str, parent: ComputedStyle) -> ComputedStyle {
    let inherited = ComputedStyle {
        display: Display::Inline,
        margin_top: 0.0,
        margin_bottom: 0.0,
        margin_left: 0.0,
        margin_right: 0.0,
        ..parent
    };
    let block = |size: f32, margin_em: f32| {
        let font_size = parent.font_size * size;
        ComputedStyle {
            display: Display::Block,
            font_size,
            margin_top: font_size * margin_em,
            margin_bottom: font_size * margin_em,
            ..inherited
        }
    };
    match name {
        "head" | "title" | "style" | "script" | "meta" | "link" | "base" | "template" => {
            ComputedStyle {
                display: Display::None,
                ..inherited
            }
        }
        "html" | "div" | "main" | "article" | "section" | "header" | "footer" | "nav"
        | "address" | "blockquote" | "ul" | "ol" | "li" => ComputedStyle {
            display: Display::Block,
            ..inherited
        },
        "body" => ComputedStyle {
            display: Display::Block,
            margin_top: 8.0,
            margin_bottom: 8.0,
            margin_left: 8.0,
            margin_right: 8.0,
            ..inherited
        },
        "p" => block(1.0, 1.0),
        "h1" => block(2.0, 0.67),
        "h2" => block(1.5, 0.83),
        "h3" => block(1.17, 1.0),
        "h4" => block(1.0, 1.33),
        "h5" => block(0.83, 1.67),
        "h6" => block(0.67, 2.33),
        "code" | "pre" | "kbd" | "samp" | "tt" => ComputedStyle {
            family: Family::Mono,
            font_size: parent.font_size * 13.0 / 16.0,
            display: if name == "pre" {
                Display::Block
            } else {
                Display::Inline
            },
            ..inherited
        },
        _ => inherited,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html;

    #[test]
    fn headings_scale_from_their_parent_and_equal_styles_are_shared() {
        let document = html::read(b"<body><h1>A</h1><p>B</p><p>C</p></body>").document;
        let styles = compute(&document);
        let found: Vec<_> = document
            .in_order()
            .into_iter()
            .filter_map(|(id, _)| Some((document.element_name(id)?.to_owned(), *styles.of(id)?)))
            .collect();
        let h1 = found.iter().find(|(n, _)| n == "h1").unwrap().1;
        assert_eq!(h1.font_size, 32.0);
        assert_eq!(h1.display, Display::Block);
        // html, the hidden head, body, h1, p and the texts (two kinds) need
        // few distinct styles.
        assert!(styles.distinct() <= 7, "{}", styles.distinct());
    }

    #[test]
    fn hidden_elements_do_not_display() {
        let document = html::read(b"<head><title>T</title></head>").document;
        let styles = compute(&document);
        for (id, _) in document.in_order() {
            if document.element_name(id) == Some("title") {
                assert_eq!(styles.of(id).unwrap().display, Display::None);
            }
        }
    }
}
