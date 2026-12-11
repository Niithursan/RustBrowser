//! A page's structure: the node tree, kept in a table of numbered slots.
//!
//! Only this table owns nodes. Styles and layout refer to them by [`NodeId`]. A
//! number whose slot has since been reused finds nothing, so a stale number can
//! never reach the wrong node.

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

#[derive(Debug)]
pub enum NodeData {
    Document,
    #[expect(
        dead_code,
        reason = "attributes are kept for links, styles and screen readers; the tracer reads none"
    )]
    Element {
        name: String,
        attributes: Vec<(String, String)>,
    },
    Text(String),
}

#[derive(Debug)]
pub struct Node {
    pub data: NodeData,
    pub parent: Option<NodeId>,
    pub first_child: Option<NodeId>,
    pub last_child: Option<NodeId>,
    pub next_sibling: Option<NodeId>,
}

#[derive(Debug)]
struct Slot {
    generation: u32,
    node: Option<Node>,
}

/// Every node of a page. Milestone 1 frees nodes only by dropping the whole table.
#[derive(Debug, Default)]
pub struct NodeTable {
    slots: Vec<Slot>,
}

impl NodeTable {
    pub fn add(&mut self, data: NodeData) -> Option<NodeId> {
        let index = u32::try_from(self.slots.len()).ok()?;
        self.slots.push(Slot {
            generation: 0,
            node: Some(Node {
                data,
                parent: None,
                first_child: None,
                last_child: None,
                next_sibling: None,
            }),
        });
        Some(NodeId {
            index,
            generation: 0,
        })
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        let slot = self.slots.get(id.index())?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_ref()
    }

    fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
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
        if parent == child
            || self.get(parent).is_none()
            || self.get(child).is_none_or(|c| c.parent.is_some())
        {
            return false;
        }
        let previous = self.get(parent).and_then(|p| p.last_child);
        if let Some(previous) = previous.and_then(|id| self.get_mut(id)) {
            previous.next_sibling = Some(child);
        }
        if let Some(node) = self.get_mut(child) {
            node.parent = Some(parent);
        }
        if let Some(node) = self.get_mut(parent) {
            if node.first_child.is_none() {
                node.first_child = Some(child);
            }
            node.last_child = Some(child);
        }
        true
    }

    /// The children of `id`, in order. Empty for a stale number.
    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children {
            table: self,
            next: self.get(id).and_then(|n| n.first_child),
        }
    }

    /// How many slots the table has ever used.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    #[cfg(test)]
    fn retire(&mut self, id: NodeId) {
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

impl Document {
    pub fn element_name(&self, id: NodeId) -> Option<&str> {
        match &self.nodes.get(id)?.data {
            NodeData::Element { name, .. } => Some(name),
            _ => None,
        }
    }

    pub fn text(&self, id: NodeId) -> Option<&str> {
        match &self.nodes.get(id)?.data {
            NodeData::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Every node in document order, without recursion.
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

    #[test]
    fn a_node_number_is_eight_bytes() {
        assert_eq!(std::mem::size_of::<NodeId>(), 8);
    }

    #[test]
    fn a_stale_number_finds_nothing() {
        let mut table = NodeTable::default();
        let id = table.add(NodeData::Text("a".into())).unwrap();
        assert!(table.get(id).is_some());
        table.retire(id);
        assert!(table.get(id).is_none());
        assert_eq!(table.children(id).count(), 0);
    }

    #[test]
    fn children_keep_their_order_and_a_node_has_one_parent() {
        let mut table = NodeTable::default();
        let parent = table.add(NodeData::Document).unwrap();
        let a = table.add(NodeData::Text("a".into())).unwrap();
        let b = table.add(NodeData::Text("b".into())).unwrap();
        assert!(table.append(parent, a));
        assert!(table.append(parent, b));
        assert!(!table.append(parent, a));
        assert!(!table.append(parent, parent));
        assert_eq!(table.children(parent).collect::<Vec<_>>(), vec![a, b]);
    }
}
