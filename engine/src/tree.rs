//! A page tree built from outside, for readers the engine does not have: the
//! layout test runner reads XHTML with an XML library and hands over what it
//! finds. Keeps the HTML reader's limits on depth and size.

use crate::dom::{
    Attribute, Document, Element, Namespace, NodeData, NodeId, NodeTable, QuirksMode,
};
use crate::html::{
    Parsed,
    tree_builder::{MAX_DEPTH, MAX_NODES},
};

/// Which language an element belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementKind {
    Html,
    Svg,
    MathMl,
}

/// An attribute of an element given to [`Tree::open`], by its local name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeAttribute {
    pub name: String,
    pub value: String,
}

/// A page tree being built: elements are opened and closed in document order.
#[derive(Debug)]
pub struct Tree {
    nodes: NodeTable,
    root: NodeId,
    /// The elements still open, with the document below them.
    open: Vec<NodeId>,
    too_large: bool,
}

impl Default for Tree {
    fn default() -> Self {
        let (nodes, root) = NodeTable::with_root(NodeData::Document {
            quirks: QuirksMode::NoQuirks,
        });
        Tree {
            nodes,
            root,
            open: vec![root],
            too_large: false,
        }
    }
}

impl Tree {
    /// Opens an element inside the one last opened, with its attributes.
    pub fn open(&mut self, kind: ElementKind, name: &str, attributes: Vec<TreeAttribute>) {
        let attributes = attributes
            .into_iter()
            .map(|TreeAttribute { name, value }| Attribute {
                name,
                value,
                namespace: None,
            })
            .collect();
        let element = Element {
            name: name.to_owned(),
            namespace: match kind {
                ElementKind::Html => Namespace::Html,
                ElementKind::Svg => Namespace::Svg,
                ElementKind::MathMl => Namespace::MathMl,
            },
            attributes,
            template_contents: None,
        };
        // As in the HTML reader, elements past the deepest level follow it.
        let parent = self.open.get(MAX_DEPTH - 1).or(self.open.last()).copied();
        // Past the size limit nothing is added, but ends still find their starts.
        let added = self.add(parent, NodeData::Element(element));
        self.open.extend(added.or(self.open.last().copied()));
    }

    /// Closes the element last opened. The document stays open.
    pub fn close(&mut self) {
        if self.open.len() > 1 {
            self.open.pop();
        }
    }

    /// Adds text, all that is between two tags at once.
    pub fn text(&mut self, text: &str) {
        self.add(self.open.last().copied(), NodeData::Text(text.to_owned()));
    }

    fn add(&mut self, parent: Option<NodeId>, data: NodeData) -> Option<NodeId> {
        if self.nodes.len() >= MAX_NODES {
            self.too_large = true;
            return None;
        }
        let node = self.nodes.add(data)?;
        self.nodes.append(parent?, node).then_some(node)
    }

    pub(crate) fn finish(self) -> Parsed {
        Parsed {
            document: Document {
                nodes: self.nodes,
                root: self.root,
            },
            too_large: self.too_large,
        }
    }
}
