//! A page's structure: the node tree, kept in a table of numbered slots.
//!
//! Only this table owns nodes. Styles and layout refer to them by [`NodeId`]. A
//! number whose slot has since been reused finds nothing, so a stale number can
//! never reach the wrong node. Taking a node out of the tree does not free it:
//! in milestone 1, nodes are freed only when the whole page is.

/// The number of a node: which slot it lives in, and which use of that slot.
/// Opaque, 8 bytes, and cheap to copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId {
    index: u32,
    generation: u32,
}

impl NodeId {
    /// The slot number, for side tables indexed by node.
    pub(crate) fn index(self) -> usize {
        self.index as usize
    }
}

/// The namespace of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Namespace {
    Html,
    Svg,
    MathMl,
}

/// The namespace of an attribute that has one (only on SVG and MathML
/// elements, as the HTML reader adjusts them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttributeNamespace {
    XLink,
    Xml,
    Xmlns,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    /// The local name.
    pub name: String,
    pub value: String,
    pub namespace: Option<AttributeNamespace>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuirksMode {
    #[default]
    NoQuirks,
    LimitedQuirks,
    Quirks,
}

#[derive(Clone, Debug)]
pub struct Element {
    pub name: String,
    pub namespace: Namespace,
    /// Every attribute, shown or not, in source order.
    pub attributes: Vec<Attribute>,
    /// A `<template>`'s contents: a document fragment outside the tree.
    pub template_contents: Option<NodeId>,
}

impl Element {
    pub fn is(&self, namespace: Namespace, name: &str) -> bool {
        self.namespace == namespace && self.name == name
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|a| a.namespace.is_none() && a.name == name)
            .map(|a| a.value.as_str())
    }
}

#[derive(Clone, Debug)]
pub enum NodeData {
    /// The document node. Its mode is recorded but layout follows modern rules
    /// either way.
    Document {
        quirks: QuirksMode,
    },
    /// Kept as written; nothing reads it but the tree tests yet.
    #[cfg_attr(not(test), allow(dead_code))]
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },
    Element(Element),
    Text(String),
    Comment(String),
    ProcessingInstruction {
        target: String,
        data: String,
    },
    /// A template's contents.
    DocumentFragment,
}

/// The kinds of number a node can hold, as [`Node::links`] names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Parent,
    FirstChild,
    LastChild,
    PreviousSibling,
    NextSibling,
    TemplateContents,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub data: NodeData,
    pub parent: Option<NodeId>,
    pub first_child: Option<NodeId>,
    pub last_child: Option<NodeId>,
    pub previous_sibling: Option<NodeId>,
    pub next_sibling: Option<NodeId>,
}

impl Node {
    fn unlinked(data: NodeData) -> Self {
        Self {
            data,
            parent: None,
            first_child: None,
            last_child: None,
            previous_sibling: None,
            next_sibling: None,
        }
    }

    /// Every number this node holds, in one place: its parent, children,
    /// siblings and a template's contents. Checks of the structure use this, so
    /// a new kind of link cannot be missed by them.
    pub fn links(&self) -> impl Iterator<Item = (Link, NodeId)> {
        let contents = match &self.data {
            NodeData::Element(element) => element.template_contents,
            _ => None,
        };
        [
            (Link::Parent, self.parent),
            (Link::FirstChild, self.first_child),
            (Link::LastChild, self.last_child),
            (Link::PreviousSibling, self.previous_sibling),
            (Link::NextSibling, self.next_sibling),
            (Link::TemplateContents, contents),
        ]
        .into_iter()
        .filter_map(|(link, id)| Some((link, id?)))
    }

    pub fn element(&self) -> Option<&Element> {
        match &self.data {
            NodeData::Element(element) => Some(element),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
struct Slot {
    generation: u32,
    node: Option<Node>,
}

/// A number inside a page's own structure that finds no node: the structure
/// is broken, and the page stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrokenStructure;

/// Every node of a page. Milestone 1 frees nodes only by dropping the whole table.
#[derive(Debug, Default)]
pub struct NodeTable {
    slots: Vec<Slot>,
    /// About how many bytes the attributes of all elements take.
    attributes: usize,
}

/// About how much memory a node takes, without its attributes, and an attribute besides what
/// is written in it.
const NODE_MEMORY: usize = 300;
const ATTRIBUTE_MEMORY: usize = 150;

impl Attribute {
    fn memory(&self) -> usize {
        ATTRIBUTE_MEMORY + self.name.len() + self.value.len()
    }
}

impl NodeTable {
    /// A table holding only `root`, the first node, which always has room.
    pub fn with_root(root: NodeData) -> (Self, NodeId) {
        let table = Self {
            slots: vec![Slot {
                generation: 0,
                node: Some(Node::unlinked(root)),
            }],
            attributes: 0,
        };
        let id = NodeId {
            index: 0,
            generation: 0,
        };
        (table, id)
    }

    pub fn add(&mut self, data: NodeData) -> Option<NodeId> {
        let index = u32::try_from(self.slots.len()).ok()?;
        if let NodeData::Element(element) = &data {
            self.attributes += element
                .attributes
                .iter()
                .map(Attribute::memory)
                .sum::<usize>();
        }
        self.slots.push(Slot {
            generation: 0,
            node: Some(Node::unlinked(data)),
        });
        Some(NodeId {
            index,
            generation: 0,
        })
    }

    /// Gives an element that is in the table already one more attribute.
    pub fn add_attribute(&mut self, id: NodeId, attribute: Attribute) {
        if let Some(NodeData::Element(element)) = self.get_mut(id).map(|node| &mut node.data) {
            let memory = attribute.memory();
            element.attributes.push(attribute);
            self.attributes += memory;
        }
    }

    /// About how much memory all of them take, as a number of nodes without attributes.
    pub fn weight(&self) -> usize {
        self.slots.len() + self.attributes / NODE_MEMORY
    }

    /// The same in bytes.
    pub fn memory(&self) -> usize {
        self.slots.len() * NODE_MEMORY + self.attributes
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        let slot = self.slots.get(id.index())?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_ref()
    }

    pub(crate) fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        let slot = self.slots.get_mut(id.index())?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_mut()
    }

    /// Adds `child`, which has no parent yet, as the last child of `parent`.
    /// Returns false, changing nothing, if either number is stale or the child
    /// already has a parent.
    pub fn append(&mut self, parent: NodeId, child: NodeId) -> bool {
        self.insert(parent, child, None)
    }

    /// Adds `child`, which has no parent yet, to `parent` just before
    /// `reference`, or last for `None`. Returns false, changing nothing, if a
    /// number is stale, the child already has a parent, the child is the parent
    /// or the reference is not the parent's child.
    pub fn insert(&mut self, parent: NodeId, child: NodeId, reference: Option<NodeId>) -> bool {
        if parent == child
            || self.get(parent).is_none()
            || self.get(child).is_none_or(|c| c.parent.is_some())
        {
            return false;
        }
        if let Some(reference) = reference
            && self.get(reference).and_then(|r| r.parent) != Some(parent)
        {
            return false;
        }
        let previous = match reference {
            Some(reference) => self.get(reference).and_then(|r| r.previous_sibling),
            None => self.get(parent).and_then(|p| p.last_child),
        };
        if let Some(node) = self.get_mut(child) {
            node.parent = Some(parent);
            node.previous_sibling = previous;
            node.next_sibling = reference;
        }
        match previous.and_then(|id| self.get_mut(id)) {
            Some(previous) => previous.next_sibling = Some(child),
            None => {
                if let Some(node) = self.get_mut(parent) {
                    node.first_child = Some(child);
                }
            }
        }
        match reference.and_then(|id| self.get_mut(id)) {
            Some(reference) => reference.previous_sibling = Some(child),
            None => {
                if let Some(node) = self.get_mut(parent) {
                    node.last_child = Some(child);
                }
            }
        }
        true
    }

    /// Takes `id` out of its parent. The node stays in the table, with its own
    /// children, and can be added again.
    pub fn detach(&mut self, id: NodeId) {
        let Some(node) = self.get(id) else {
            return;
        };
        let (Some(parent), previous, next) =
            (node.parent, node.previous_sibling, node.next_sibling)
        else {
            return;
        };
        match previous.and_then(|p| self.get_mut(p)) {
            Some(previous) => previous.next_sibling = next,
            None => {
                if let Some(parent) = self.get_mut(parent) {
                    parent.first_child = next;
                }
            }
        }
        match next.and_then(|n| self.get_mut(n)) {
            Some(next) => next.previous_sibling = previous,
            None => {
                if let Some(parent) = self.get_mut(parent) {
                    parent.last_child = previous;
                }
            }
        }
        if let Some(node) = self.get_mut(id) {
            node.parent = None;
            node.previous_sibling = None;
            node.next_sibling = None;
        }
    }

    /// The children of `id`, in order. Empty for a stale number.
    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children {
            table: self,
            next: self.get(id).and_then(|n| n.first_child),
        }
    }

    /// Whether an HTML element of this name is around `id`.
    pub fn is_within(&self, id: NodeId, name: &str) -> bool {
        let mut next = self.get(id).and_then(|node| node.parent);
        while let Some(node) = next.and_then(|id| self.get(id)) {
            if node.element().is_some_and(|e| e.is(Namespace::Html, name)) {
                return true;
            }
            next = node.parent;
        }
        false
    }

    /// How many slots the table has ever used.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Copies the next node of `original` that is not here yet: all of them in turn give a
    /// table with the same numbers. False if there is none left. The original must not
    /// change in between.
    pub fn copy_next(&mut self, original: &NodeTable) -> bool {
        let next = original.slots.get(self.slots.len());
        self.slots.extend(next.cloned());
        next.is_some()
    }

    /// Checks that every number held by every node finds a node.
    pub fn verify(&self) -> Result<(), BrokenStructure> {
        for node in self.slots.iter().filter_map(|slot| slot.node.as_ref()) {
            for (_, id) in node.links() {
                if self.get(id).is_none() {
                    return Err(BrokenStructure);
                }
            }
        }
        Ok(())
    }

    /// Every node the table holds, in the tree or not.
    #[cfg(test)]
    pub(crate) fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            slot.node.as_ref()?;
            Some(NodeId {
                index: u32::try_from(index).ok()?,
                generation: slot.generation,
            })
        })
    }

    #[cfg(test)]
    pub(crate) fn retire(&mut self, id: NodeId) {
        if let Some(slot) = self.slots.get_mut(id.index())
            && slot.generation == id.generation
        {
            slot.node = None;
            slot.generation = slot.generation.wrapping_add(1);
        }
    }
}

pub struct Children<'a> {
    table: &'a NodeTable,
    next: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let id = self.next?;
        self.next = self.table.get(id).and_then(|n| n.next_sibling);
        Some(id)
    }
}

/// A page's structure: its nodes and the document node at the root.
#[derive(Debug)]
pub struct Document {
    pub nodes: NodeTable,
    pub root: NodeId,
}

/// A document with nothing in it.
impl Default for Document {
    fn default() -> Self {
        let quirks = QuirksMode::NoQuirks;
        let (nodes, root) = NodeTable::with_root(NodeData::Document { quirks });
        Document { nodes, root }
    }
}

impl Document {
    pub fn element(&self, id: NodeId) -> Option<&Element> {
        self.nodes.get(id)?.element()
    }

    /// The local name of an HTML element.
    pub fn element_name(&self, id: NodeId) -> Option<&str> {
        self.element(id)
            .filter(|e| e.namespace == Namespace::Html)
            .map(|e| e.name.as_str())
    }

    pub fn text(&self, id: NodeId) -> Option<&str> {
        match &self.nodes.get(id)?.data {
            NodeData::Text(text) => Some(text),
            _ => None,
        }
    }

    /// It has no doctype, or an old one, and so follows the rules of old browsers.
    pub fn in_quirks_mode(&self) -> bool {
        self.quirks_mode() == QuirksMode::Quirks
    }

    /// Its lines are as tall as old browsers had them, which some old doctypes ask for too.
    pub fn has_quirky_lines(&self) -> bool {
        self.quirks_mode() != QuirksMode::NoQuirks
    }

    fn quirks_mode(&self) -> QuirksMode {
        match self.nodes.get(self.root).map(|node| &node.data) {
            Some(NodeData::Document { quirks }) => *quirks,
            _ => QuirksMode::NoQuirks,
        }
    }

    /// Every node in document order, without recursion. Template contents are
    /// not part of the tree and are left out.
    pub fn in_order(&self) -> Vec<(NodeId, usize)> {
        let mut out = Vec::new();
        let mut stack = vec![(self.root, 0)];
        while let Some((id, depth)) = stack.pop() {
            out.push((id, depth));
            let children: Vec<_> = self.nodes.children(id).collect();
            stack.extend(children.into_iter().rev().map(|c| (c, depth + 1)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(table: &mut NodeTable, s: &str) -> NodeId {
        table.add(NodeData::Text(s.into())).unwrap()
    }

    #[test]
    fn a_node_number_is_eight_bytes() {
        assert_eq!(std::mem::size_of::<NodeId>(), 8);
    }

    #[test]
    fn a_stale_number_finds_nothing() {
        let mut table = NodeTable::default();
        let id = text(&mut table, "a");
        assert!(table.get(id).is_some());
        table.retire(id);
        assert!(table.get(id).is_none());
        assert_eq!(table.children(id).count(), 0);
    }

    #[test]
    fn children_keep_their_order_and_a_node_has_one_parent() {
        let mut table = NodeTable::default();
        let parent = table.add(NodeData::DocumentFragment).unwrap();
        let a = text(&mut table, "a");
        let b = text(&mut table, "b");
        assert!(table.append(parent, a));
        assert!(table.append(parent, b));
        assert!(!table.append(parent, a));
        assert!(!table.append(parent, parent));
        assert_eq!(table.children(parent).collect::<Vec<_>>(), vec![a, b]);
    }

    #[test]
    fn insert_before_and_detach_keep_both_directions_linked() {
        let mut table = NodeTable::default();
        let parent = table.add(NodeData::DocumentFragment).unwrap();
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|s| text(&mut table, s));
        assert!(table.append(parent, b));
        assert!(table.insert(parent, a, Some(b)));
        assert!(table.insert(parent, d, None));
        assert!(table.insert(parent, c, Some(d)));
        assert!(!table.insert(parent, a, Some(c)), "a already has a parent");
        assert_eq!(table.children(parent).collect::<Vec<_>>(), [a, b, c, d]);

        table.detach(a);
        table.detach(c);
        table.detach(d);
        assert_eq!(table.children(parent).collect::<Vec<_>>(), [b]);
        let parent_node = table.get(parent).unwrap();
        assert_eq!(
            (parent_node.first_child, parent_node.last_child),
            (Some(b), Some(b))
        );
        let b_node = table.get(b).unwrap();
        assert_eq!((b_node.previous_sibling, b_node.next_sibling), (None, None));

        // A node taken out is not freed and can be added again.
        assert_eq!(table.get(c).and_then(|n| n.parent), None);
        assert!(table.append(parent, c));
        assert_eq!(table.children(parent).collect::<Vec<_>>(), [b, c]);
    }

    #[test]
    fn a_stale_number_inside_the_structure_is_found() {
        let mut table = NodeTable::default();
        let parent = table.add(NodeData::DocumentFragment).unwrap();
        let child = text(&mut table, "a");
        assert!(table.append(parent, child));
        assert_eq!(table.verify(), Ok(()));
        table.retire(child);
        assert_eq!(table.verify(), Err(BrokenStructure));
    }

    #[test]
    fn links_name_every_number_a_node_holds() {
        let mut table = NodeTable::default();
        let contents = table.add(NodeData::DocumentFragment).unwrap();
        let template = table
            .add(NodeData::Element(Element {
                name: "template".into(),
                namespace: Namespace::Html,
                attributes: Vec::new(),
                template_contents: Some(contents),
            }))
            .unwrap();
        let links: Vec<_> = table.get(template).unwrap().links().collect();
        assert_eq!(links, [(Link::TemplateContents, contents)]);
        table.retire(contents);
        assert_eq!(table.verify(), Err(BrokenStructure));
    }
}
