//! The HTML standard's tree construction (section 13.2.6): builds the node tree
//! from the tokenizer's tokens, for any input, broken HTML, tables, SVG,
//! MathML and templates included. Fragments are not read.
//!
//! Like the tokenizer, it never recurses: a token is handled by a loop that
//! may hand it to another insertion mode. The `<select>` rules are those of
//! the standard since customizable selects (a select is read like any other
//! element, and the selected option's contents are copied into a
//! `<selectedcontent>`).
//!
//! Limits: elements nest at most [`MAX_DEPTH`] levels below the document
//! (deeper elements are kept, but follow the deepest instead of going inside
//! it, and text is at most one level further), and at [`MAX_NODES`] nodes
//! reading stops and the page keeps what it has.

use crate::dom::{
    Attribute, AttributeNamespace, Document, Element, Namespace, NodeData, NodeId, NodeTable,
    QuirksMode,
};

use std::collections::{HashMap, HashSet};

use super::tokenizer::{Doctype, Start, Tag, Token, Tokenizer};
use crate::pace::{Pace, Progress};

pub const MAX_DEPTH: usize = 512;
pub const MAX_NODES: usize = 2_000_000;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub depth: usize,
    pub nodes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            depth: MAX_DEPTH,
            nodes: MAX_NODES,
        }
    }
}

/// A page read into its tree.
#[derive(Debug)]
pub struct Parsed {
    pub document: Document,
    /// Reading stopped at a limit; the tree holds what came before.
    pub too_large: bool,
}

/// Reads text into a tree as it arrives, which it does after going through
/// [`super::tokenizer::LineEnds`].
#[derive(Debug)]
pub struct Reader {
    tokenizer: Tokenizer,
    builder: TreeBuilder,
    /// See [`Reader::stop_at`].
    stops_at: Option<usize>,
}

impl Reader {
    pub(crate) fn new(limits: Limits) -> Reader {
        Reader {
            tokenizer: Tokenizer::new(),
            builder: TreeBuilder::new(limits),
            stops_at: None,
        }
    }

    /// Has [`Reader::read`] end once as soon as there are so many nodes.
    pub fn stop_at(&mut self, nodes: usize) {
        self.stops_at = Some(nodes);
    }

    pub fn add(&mut self, text: &str) {
        if !self.builder.too_large {
            self.tokenizer.add(text);
        }
    }

    pub fn end(&mut self) {
        self.tokenizer.end();
    }

    /// Reads what there is, as far as the pace allows.
    pub fn read(&mut self, pace: &mut Pace) -> Progress {
        // Past the limit everything else is passed over.
        while !self.builder.too_large {
            if self
                .stops_at
                .take_if(|nodes| self.builder.nodes.len() >= *nodes)
                .is_some()
                || pace.ends_before_step()
            {
                return Progress::More;
            }
            self.tokenizer
                .set_cdata_allowed(self.builder.cdata_allowed());
            let Some(token) = self.tokenizer.next_token() else {
                // A long text shows as far as it is there. The builder takes any text in
                // parts, so where it is parted makes no difference.
                if let Some(text) = self.tokenizer.text_so_far() {
                    self.builder.process(text);
                }
                return Progress::Waiting;
            };
            let end = token == Token::EndOfFile;
            self.builder.process(token);
            if let Some(state) = self.builder.tokenizer_state.take() {
                self.tokenizer.set_state(state);
            }
            if end {
                break;
            }
        }
        Progress::Done
    }

    /// Whether the page went past the node limit.
    pub fn is_too_large(&self) -> bool {
        self.builder.too_large
    }

    /// How many nodes there are so far.
    pub fn nodes(&self) -> usize {
        self.builder.nodes.len()
    }

    /// How large the page is so far, see [`NodeTable::weight`](crate::dom::NodeTable::weight).
    pub fn weight(&self) -> usize {
        self.builder.nodes.weight()
    }

    /// Goes on copying the page as far as it is read into `copy`, which starts out
    /// empty. Nothing may be read in between.
    pub fn copy(&self, copy: &mut Copy, pace: &mut Pace) -> Progress {
        let builder = &self.builder;
        loop {
            if pace.ends_before_step() {
                return Progress::More;
            }
            if !copy.nodes.copy_next(&builder.nodes) {
                break;
            }
        }
        let root = copy.nodes.get_mut(builder.root).map(|node| &mut node.data);
        if let Some(NodeData::Document { quirks }) = root {
            *quirks = builder.quirks;
        }
        copy.root = Some(builder.root);
        copy.cuts_text = builder.mode == Mode::Text;
        Progress::Done
    }

    /// Goes through the `<base>`, `<link>` and `<meta>` elements read since this was last
    /// called, in order, without those in templates, and says of each whether it is in
    /// the page's `<head>`.
    pub fn found(&mut self, mut each: impl FnMut(&Element, bool)) {
        for id in std::mem::take(&mut self.builder.found) {
            if let Some(element) = self.builder.element(id) {
                each(element, self.builder.nodes.is_within(id, "head"));
            }
        }
    }

    pub fn finish(self) -> Parsed {
        self.builder.finish()
    }
}

/// A copy of a page that is still being read.
#[derive(Debug, Default)]
pub struct Copy {
    nodes: NodeTable,
    root: Option<NodeId>,
    /// It was inside an element of nothing but text, such as `<title>` or `<style>`.
    pub cuts_text: bool,
}

impl Copy {
    /// The page in it, once it is done.
    pub fn finish(self) -> Option<Document> {
        let (nodes, root) = (self.nodes, self.root?);
        Some(Document { nodes, root })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    InHeadNoscript,
    AfterHead,
    InBody,
    Text,
    InTable,
    InTableText,
    InCaption,
    InColumnGroup,
    InTableBody,
    InRow,
    InCell,
    InTemplate,
    AfterBody,
    InFrameset,
    AfterFrameset,
    AfterAfterBody,
    AfterAfterFrameset,
}

/// A token as the tree builder sees it: text comes in runs of one kind
/// (whitespace, NUL, or other), which every rule treats alike.
#[derive(Clone, Copy, Debug)]
enum Tok<'t> {
    Doctype(&'t Doctype),
    Start(&'t Tag),
    End(&'t Tag),
    Comment(&'t str),
    Instruction(&'t str, &'t str),
    Text(&'t str),
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Done,
    Reprocess,
}
use Step::{Done, Reprocess};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextKind {
    Whitespace,
    Null,
    Other,
}

fn is_whitespace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' ')
}

fn kind_of(c: char) -> TextKind {
    if is_whitespace(c) {
        TextKind::Whitespace
    } else if c == '\0' {
        TextKind::Null
    } else {
        TextKind::Other
    }
}

fn text_kind(text: &str) -> TextKind {
    text.chars().next().map_or(TextKind::Other, kind_of)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Default,
    ListItem,
    Button,
    Table,
}

/// An entry in the list of active formatting elements: an element and the
/// tag it was made from, to make it again.
#[derive(Clone, Debug)]
enum Formatting {
    Marker,
    Element(NodeId, FormattingTag),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FormattingTag {
    name: String,
    attributes: Vec<Attribute>,
}

#[derive(Debug)]
struct TreeBuilder {
    nodes: NodeTable,
    root: NodeId,
    limits: Limits,
    too_large: bool,
    stopped: bool,
    quirks: QuirksMode,

    mode: Mode,
    original_mode: Mode,
    template_modes: Vec<Mode>,
    open: Vec<NodeId>,
    formatting: Vec<Formatting>,
    head: Option<NodeId>,
    form: Option<NodeId>,
    frameset_ok: bool,
    foster_parenting: bool,
    ignore_line_feed: bool,
    table_text: String,
    table_text_has_other: bool,
    has_selected_content: bool,
    /// Each `<select>`'s selected option and `<selectedcontent>`, kept up to
    /// date as options are made, so closing an option never searches its
    /// select.
    selects: HashMap<NodeId, SelectState>,
    /// The names of the attributes of `<html>` and `<body>`, once such a tag came
    /// again, so that adding what is missing never searches the element.
    attribute_names: HashMap<NodeId, HashSet<String>>,
    tokenizer_state: Option<Start>,
    /// See [`Reader::found`].
    found: Vec<NodeId>,
}

#[derive(Debug, Default)]
struct SelectState {
    /// The first `<selectedcontent>` made inside the select that may have a
    /// copy of an option: not one inside an option or another one, which would
    /// be copied into itself.
    content: Option<NodeId>,
    /// The last option with `selected`, or else the first not disabled.
    selected: Option<NodeId>,
}

impl TreeBuilder {
    fn new(limits: Limits) -> Self {
        let (nodes, root) = NodeTable::with_root(NodeData::Document {
            quirks: QuirksMode::NoQuirks,
        });
        Self {
            nodes,
            root,
            limits,
            too_large: false,
            stopped: false,
            quirks: QuirksMode::NoQuirks,
            mode: Mode::Initial,
            original_mode: Mode::Initial,
            template_modes: Vec::new(),
            open: Vec::new(),
            formatting: Vec::new(),
            head: None,
            form: None,
            frameset_ok: true,
            foster_parenting: false,
            ignore_line_feed: false,
            table_text: String::new(),
            table_text_has_other: false,
            has_selected_content: false,
            selects: HashMap::new(),
            attribute_names: HashMap::new(),
            tokenizer_state: None,
            found: Vec::new(),
        }
    }

    fn finish(mut self) -> Parsed {
        if let Some(NodeData::Document { quirks }) =
            self.nodes.get_mut(self.root).map(|n| &mut n.data)
        {
            *quirks = self.quirks;
        }
        // Whatever is still open is closed, as when parsing stops.
        while self.pop().is_some() {}
        self.keep_within_depth();
        Parsed {
            document: Document {
                nodes: self.nodes,
                root: self.root,
            },
            too_large: self.too_large,
        }
    }

    // Looking at nodes.

    fn element(&self, id: NodeId) -> Option<&Element> {
        self.nodes.get(id)?.element()
    }

    fn is_html(&self, id: NodeId, name: &str) -> bool {
        self.element(id)
            .is_some_and(|e| e.is(Namespace::Html, name))
    }

    fn is_html_in(&self, id: NodeId, names: &[&str]) -> bool {
        self.element(id)
            .is_some_and(|e| e.namespace == Namespace::Html && names.contains(&e.name.as_str()))
    }

    fn current(&self) -> Option<NodeId> {
        self.open.last().copied()
    }

    fn current_is(&self, name: &str) -> bool {
        self.current().is_some_and(|id| self.is_html(id, name))
    }

    fn current_is_in(&self, names: &[&str]) -> bool {
        self.current().is_some_and(|id| self.is_html_in(id, names))
    }

    /// While the adjusted current node is not an HTML element, `<![CDATA[`
    /// starts a CDATA section.
    fn cdata_allowed(&self) -> bool {
        self.current()
            .and_then(|id| self.element(id))
            .is_some_and(|e| e.namespace != Namespace::Html)
    }

    fn in_stack(&self, id: NodeId) -> bool {
        self.open.contains(&id)
    }

    fn has_template_on_stack(&self) -> bool {
        self.open.iter().any(|&id| self.is_html(id, "template"))
    }

    fn is_scope_boundary(&self, element: &Element, scope: Scope) -> bool {
        match element.namespace {
            Namespace::Html => {
                let name = element.name.as_str();
                match scope {
                    Scope::Table => matches!(name, "html" | "table" | "template"),
                    _ => {
                        matches!(
                            name,
                            "applet"
                                | "caption"
                                | "html"
                                | "table"
                                | "td"
                                | "th"
                                | "marquee"
                                | "object"
                                | "template"
                        ) || (scope == Scope::ListItem && matches!(name, "ol" | "ul"))
                            || (scope == Scope::Button && name == "button")
                    }
                }
            }
            Namespace::MathMl => {
                scope != Scope::Table
                    && matches!(
                        element.name.as_str(),
                        "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml"
                    )
            }
            Namespace::Svg => {
                scope != Scope::Table
                    && matches!(element.name.as_str(), "foreignObject" | "desc" | "title")
            }
        }
    }

    /// Whether an HTML element named one of `names` is in the given scope.
    fn in_scope_any(&self, names: &[&str], scope: Scope) -> bool {
        for &id in self.open.iter().rev() {
            let Some(element) = self.element(id) else {
                continue;
            };
            if element.namespace == Namespace::Html && names.contains(&element.name.as_str()) {
                return true;
            }
            if self.is_scope_boundary(element, scope) {
                return false;
            }
        }
        false
    }

    fn in_scope(&self, name: &str, scope: Scope) -> bool {
        self.in_scope_any(&[name], scope)
    }

    fn node_in_scope(&self, target: NodeId) -> bool {
        for &id in self.open.iter().rev() {
            if id == target {
                return true;
            }
            if self
                .element(id)
                .is_some_and(|e| self.is_scope_boundary(e, Scope::Default))
            {
                return false;
            }
        }
        false
    }

    fn is_special(&self, id: NodeId) -> bool {
        let Some(element) = self.element(id) else {
            return false;
        };
        let name = element.name.as_str();
        match element.namespace {
            Namespace::Html => SPECIAL.contains(&name),
            Namespace::MathMl => {
                matches!(name, "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml")
            }
            Namespace::Svg => matches!(name, "foreignObject" | "desc" | "title"),
        }
    }

    fn is_mathml_text_integration_point(&self, id: NodeId) -> bool {
        self.element(id).is_some_and(|e| {
            e.namespace == Namespace::MathMl
                && matches!(e.name.as_str(), "mi" | "mo" | "mn" | "ms" | "mtext")
        })
    }

    fn is_html_integration_point(&self, id: NodeId) -> bool {
        self.element(id).is_some_and(|e| match e.namespace {
            Namespace::MathMl => {
                e.name == "annotation-xml"
                    && e.attribute("encoding").is_some_and(|v| {
                        v.eq_ignore_ascii_case("text/html")
                            || v.eq_ignore_ascii_case("application/xhtml+xml")
                    })
            }
            Namespace::Svg => matches!(e.name.as_str(), "foreignObject" | "desc" | "title"),
            Namespace::Html => false,
        })
    }

    // Making and placing nodes.

    fn add_node(&mut self, data: NodeData) -> Option<NodeId> {
        if self.nodes.weight() >= self.limits.nodes {
            self.too_large = true;
            return None;
        }
        let id = self.nodes.add(data);
        if id.is_none() {
            self.too_large = true;
        }
        id
    }

    fn create_element(
        &mut self,
        name: &str,
        namespace: Namespace,
        attributes: Vec<Attribute>,
    ) -> Option<NodeId> {
        let template_contents = if namespace == Namespace::Html && name == "template" {
            Some(self.add_node(NodeData::DocumentFragment)?)
        } else {
            None
        };
        let id = self.add_node(NodeData::Element(Element {
            name: name.to_owned(),
            namespace,
            attributes,
            template_contents,
        }))?;
        if namespace == Namespace::Html {
            self.note_select_parts(id, name);
        }
        Some(id)
    }

    /// Keeps [`SelectState`] up to date for a new `select`, `option` or
    /// `selectedcontent`, which belong to the innermost open select.
    fn note_select_parts(&mut self, id: NodeId, name: &str) {
        if name == "select" {
            self.selects.insert(id, SelectState::default());
            return;
        }
        if name != "option" && name != "selectedcontent" {
            return;
        }
        let Some(at) = self.open.iter().rposition(|&o| self.is_html(o, "select")) else {
            return;
        };
        let select = self.open[at];
        if name == "selectedcontent" {
            // The standard's "disabled" ones. They also are those in a select
            // that is inside another.
            let (outside, inside) = self.open.split_at(at);
            if outside.iter().any(|&o| self.is_html(o, "select"))
                || inside
                    .iter()
                    .any(|&o| self.is_html_in(o, &["option", "selectedcontent"]))
            {
                return;
            }
        }
        let (selected, disabled) = self
            .element(id)
            .map(|e| {
                (
                    e.attribute("selected").is_some(),
                    e.attribute("disabled").is_some(),
                )
            })
            .unwrap_or_default();
        let Some(state) = self.selects.get_mut(&select) else {
            return;
        };
        if name == "selectedcontent" {
            self.has_selected_content = true;
            state.content.get_or_insert(id);
        } else if selected || (state.selected.is_none() && !disabled) {
            // A later `selected` option wins; otherwise the first enabled one.
            state.selected = Some(id);
        }
    }

    /// The standard's "appropriate place for inserting a node": a parent, and
    /// the child to insert before (`None` for last).
    fn insertion_place(&self, override_target: Option<NodeId>) -> (NodeId, Option<NodeId>) {
        let target = override_target.or(self.current()).unwrap_or(self.root);
        let (parent, before) = if self.foster_parenting
            && self.is_html_in(target, &["table", "tbody", "tfoot", "thead", "tr"])
        {
            let last = |name: &str| {
                self.open
                    .iter()
                    .enumerate()
                    .rfind(|&(_, &id)| self.is_html(id, name))
                    .map(|(at, &id)| (at, id))
            };
            match (last("template"), last("table")) {
                (Some((template_at, template)), table)
                    if table.is_none_or(|(table_at, _)| template_at > table_at) =>
                {
                    (template, None)
                }
                (_, None) => (self.open.first().copied().unwrap_or(self.root), None),
                (_, Some((table, table_id))) => {
                    match self.nodes.get(table_id).and_then(|n| n.parent) {
                        Some(parent) => (parent, Some(table_id)),
                        None => (
                            table
                                .checked_sub(1)
                                .and_then(|i| self.open.get(i).copied())
                                .unwrap_or(self.root),
                            None,
                        ),
                    }
                }
            }
        } else {
            (target, None)
        };
        // Inside a template, nodes go into its contents.
        match self.element(parent).and_then(|e| e.template_contents) {
            Some(contents) => (contents, None),
            None => (parent, before),
        }
    }

    fn insert_at(&mut self, (parent, before): (NodeId, Option<NodeId>), child: NodeId) {
        self.nodes.insert(parent, child, before);
    }

    fn element_from_tag(&mut self, tag: &Tag, namespace: Namespace) -> Option<NodeId> {
        let attributes = html_attributes(tag);
        self.create_element(&tag.name, namespace, attributes)
    }

    /// Creates an element for the tag, inserts it and puts it on the stack of
    /// open elements.
    fn insert_html_element(&mut self, tag: &Tag) -> Option<NodeId> {
        let id = self.element_from_tag(tag, Namespace::Html)?;
        let place = self.insertion_place(None);
        self.insert_at(place, id);
        self.push(id);
        Some(id)
    }

    /// Inserts an element that is closed at once (`<br>`, `<img>` and the
    /// like): it never goes on the stack.
    fn insert_html_leaf(&mut self, tag: &Tag) -> Option<NodeId> {
        let id = self.element_from_tag(tag, Namespace::Html)?;
        let place = self.insertion_place(None);
        self.insert_at(place, id);
        if matches!(tag.name.as_str(), "base" | "link" | "meta") && !self.has_template_on_stack() {
            self.found.push(id);
        }
        Some(id)
    }

    fn insert_named(&mut self, name: &str) -> Option<NodeId> {
        let id = self.create_element(name, Namespace::Html, Vec::new())?;
        let place = self.insertion_place(None);
        self.insert_at(place, id);
        self.push(id);
        Some(id)
    }

    /// Every element opened goes on the stack, past the depth limit too, so
    /// that the insertion mode always matches it. [`Self::trim_to_depth`]
    /// keeps the stack short and [`Self::keep_within_depth`] the tree.
    fn push(&mut self, id: NodeId) {
        self.open.push(id);
    }

    /// Before a start tag, closes the elements opened past the depth limit,
    /// as their end tags would, and chooses the insertion mode again from what
    /// stays open. The stack then holds at most the limit plus what one token
    /// opens, which bounds the work of every scope check. Not while raw text
    /// or table text is being read: those modes are not chosen from the stack.
    fn trim_to_depth(&mut self) {
        if self.open.len() <= self.limits.depth
            || matches!(self.mode, Mode::Text | Mode::InTableText)
        {
            return;
        }
        while self.open.len() > self.limits.depth {
            let Some(id) = self.pop() else {
                break;
            };
            if self.is_html(id, "template") {
                self.template_modes.pop();
            }
            if self.is_html_in(
                id,
                &[
                    "applet", "caption", "marquee", "object", "td", "template", "th",
                ],
            ) {
                self.clear_formatting_to_marker();
            }
        }
        self.reset_insertion_mode();
    }

    /// Once the page is read, no element may be more than [`Limits::depth`]
    /// levels below the document. The stack alone cannot promise that: an
    /// element removed from the middle of it (`</form>`) or moved by the
    /// adoption agency leaves its contents deeper than their place on the
    /// stack. So an element at the limit keeps the text and comments before
    /// its first element child, and that child and everything after it move
    /// out to follow it, in order; each node moves at most once.
    fn keep_within_depth(&mut self) {
        let depth = self.limits.depth;
        let mut pending = vec![(self.root, 0)];
        while let Some((id, level)) = pending.pop() {
            if level >= depth {
                if self.element(id).is_none() {
                    continue;
                }
                let Some(node) = self.nodes.get(id) else {
                    continue;
                };
                let (Some(parent), after) = (node.parent, node.next_sibling) else {
                    continue;
                };
                let first = self
                    .nodes
                    .children(id)
                    .find(|&child| self.element(child).is_some());
                let moved: Vec<NodeId> = match first {
                    Some(first) => self
                        .nodes
                        .children(id)
                        .skip_while(|&child| child != first)
                        .collect(),
                    None => Vec::new(),
                };
                for &child in &moved {
                    self.nodes.detach(child);
                    self.nodes.insert(parent, child, after);
                }
                pending.extend(moved.into_iter().rev().map(|child| (child, level)));
                continue;
            }
            let children: Vec<NodeId> = self.nodes.children(id).collect();
            pending.extend(children.into_iter().rev().map(|child| (child, level + 1)));
        }
    }

    fn insert_foreign_element(&mut self, tag: &Tag, namespace: Namespace, leaf: bool) {
        let name = match namespace {
            Namespace::Svg => svg_tag_name(&tag.name),
            _ => tag.name.as_str(),
        };
        let attributes = foreign_attributes(tag, namespace);
        let Some(id) = self.create_element(name, namespace, attributes) else {
            return;
        };
        let place = self.insertion_place(None);
        self.insert_at(place, id);
        if !leaf {
            self.push(id);
        }
    }

    fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let (parent, before) = self.insertion_place(None);
        if parent == self.root {
            return;
        }
        let previous = match before {
            Some(before) => self.nodes.get(before).and_then(|n| n.previous_sibling),
            None => self.nodes.get(parent).and_then(|n| n.last_child),
        };
        if let Some(previous) = previous
            && let Some(NodeData::Text(existing)) =
                self.nodes.get_mut(previous).map(|n| &mut n.data)
        {
            existing.push_str(text);
            return;
        }
        if let Some(id) = self.add_node(NodeData::Text(text.to_owned())) {
            self.nodes.insert(parent, id, before);
        }
    }

    fn comment_node(&mut self, tok: Tok) -> Option<NodeId> {
        match tok {
            Tok::Comment(text) => self.add_node(NodeData::Comment(text.to_owned())),
            Tok::Instruction(target, data) => self.add_node(NodeData::ProcessingInstruction {
                target: target.to_owned(),
                data: data.to_owned(),
            }),
            _ => None,
        }
    }

    /// Inserts a comment or processing instruction where a node goes now.
    fn insert_comment(&mut self, tok: Tok) {
        let place = self.insertion_place(None);
        if let Some(id) = self.comment_node(tok) {
            self.insert_at(place, id);
        }
    }

    fn append_comment_to(&mut self, parent: NodeId, tok: Tok) {
        if let Some(id) = self.comment_node(tok) {
            self.nodes.append(parent, id);
        }
    }

    // The stack of open elements.

    fn pop(&mut self) -> Option<NodeId> {
        let id = self.open.pop()?;
        if self.has_selected_content && self.is_html(id, "option") {
            self.copy_into_selected_content(id);
        }
        Some(id)
    }

    /// Pops up to and including the last open HTML element named one of
    /// `names`; if none is open, nothing is popped.
    fn pop_until_html(&mut self, names: &[&str]) {
        if !self.open.iter().any(|&id| self.is_html_in(id, names)) {
            return;
        }
        while let Some(id) = self.pop() {
            if self.is_html_in(id, names) {
                break;
            }
        }
    }

    fn pop_until_node(&mut self, target: NodeId) {
        if !self.in_stack(target) {
            return;
        }
        while let Some(id) = self.pop() {
            if id == target {
                break;
            }
        }
    }

    fn remove_from_stack(&mut self, id: NodeId) {
        if let Some(at) = self.open.iter().rposition(|&o| o == id) {
            self.open.remove(at);
        }
    }

    fn generate_implied_end_tags(&mut self, except: Option<&str>) {
        while let Some(id) = self.current() {
            let implied = self.is_html_in(
                id,
                &[
                    "dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc",
                ],
            );
            if !implied || except.is_some_and(|name| self.is_html(id, name)) {
                break;
            }
            self.pop();
        }
    }

    fn generate_all_implied_end_tags(&mut self) {
        while self.current_is_in(&[
            "caption", "colgroup", "dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt",
            "rtc", "tbody", "td", "tfoot", "th", "thead", "tr",
        ]) {
            self.pop();
        }
    }

    fn close_p(&mut self) {
        self.generate_implied_end_tags(Some("p"));
        self.pop_until_html(&["p"]);
    }

    fn close_p_in_button_scope(&mut self) {
        if self.in_scope("p", Scope::Button) {
            self.close_p();
        }
    }

    fn clear_stack_back_to(&mut self, names: &[&str]) {
        while let Some(id) = self.current() {
            if self.is_html_in(id, names)
                || self.is_html(id, "template")
                || self.is_html(id, "html")
            {
                break;
            }
            self.pop();
        }
    }

    fn reset_insertion_mode(&mut self) {
        for (at, &id) in self.open.iter().enumerate().rev() {
            let last = at == 0;
            let Some(element) = self.element(id) else {
                continue;
            };
            if element.namespace != Namespace::Html {
                if last {
                    self.mode = Mode::InBody;
                    return;
                }
                continue;
            }
            let mode = match element.name.as_str() {
                "td" | "th" if !last => Mode::InCell,
                "tr" => Mode::InRow,
                "tbody" | "thead" | "tfoot" => Mode::InTableBody,
                "caption" => Mode::InCaption,
                "colgroup" => Mode::InColumnGroup,
                "table" => Mode::InTable,
                "template" => self.template_modes.last().copied().unwrap_or(Mode::InBody),
                "head" if !last => Mode::InHead,
                "body" => Mode::InBody,
                "frameset" => Mode::InFrameset,
                "html" => {
                    if self.head.is_none() {
                        Mode::BeforeHead
                    } else {
                        Mode::AfterHead
                    }
                }
                _ if last => Mode::InBody,
                _ => continue,
            };
            self.mode = mode;
            return;
        }
        self.mode = Mode::InBody;
    }

    // The list of active formatting elements.

    fn push_formatting(&mut self, id: NodeId, tag: &Tag) {
        let entry = FormattingTag {
            name: tag.name.clone(),
            attributes: html_attributes(tag),
        };
        // Noah's Ark: at most three equal entries after the last marker.
        let mut same = Vec::new();
        for (at, item) in self.formatting.iter().enumerate().rev() {
            match item {
                Formatting::Marker => break,
                Formatting::Element(_, other) if same_formatting(other, &entry) => same.push(at),
                Formatting::Element(..) => {}
            }
        }
        if same.len() >= 3
            && let Some(&earliest) = same.last()
        {
            self.formatting.remove(earliest);
        }
        self.formatting.push(Formatting::Element(id, entry));
    }

    fn reconstruct_formatting(&mut self) {
        let Some(last) = self.formatting.last() else {
            return;
        };
        match last {
            Formatting::Marker => return,
            Formatting::Element(id, _) if self.in_stack(*id) => return,
            Formatting::Element(..) => {}
        }
        // Rewind to the first entry after a marker or an element still open.
        let from = self
            .formatting
            .iter()
            .rposition(|entry| match entry {
                Formatting::Marker => true,
                Formatting::Element(id, _) => self.in_stack(*id),
            })
            .map_or(0, |at| at + 1);
        for index in from..self.formatting.len() {
            // The element and its list entry each keep the attributes.
            let Some(Formatting::Element(_, tag)) = self.formatting.get(index) else {
                continue;
            };
            let (tag_name, attributes) = (tag.name.clone(), tag.attributes.clone());
            let Some(id) = self.create_element(&tag_name, Namespace::Html, attributes) else {
                return;
            };
            let place = self.insertion_place(None);
            self.insert_at(place, id);
            self.push(id);
            if let Some(Formatting::Element(entry, _)) = self.formatting.get_mut(index) {
                *entry = id;
            }
        }
    }

    fn clear_formatting_to_marker(&mut self) {
        while let Some(entry) = self.formatting.pop() {
            if matches!(entry, Formatting::Marker) {
                break;
            }
        }
    }

    fn formatting_position(&self, id: NodeId) -> Option<usize> {
        self.formatting
            .iter()
            .position(|e| matches!(e, Formatting::Element(other, _) if *other == id))
    }

    /// The last formatting element named `name` after the last marker.
    fn formatting_after_marker(&self, name: &str) -> Option<usize> {
        for (at, entry) in self.formatting.iter().enumerate().rev() {
            match entry {
                Formatting::Marker => return None,
                Formatting::Element(_, tag) if tag.name == name => return Some(at),
                Formatting::Element(..) => {}
            }
        }
        None
    }

    /// The adoption agency algorithm. Returns false when the token should be
    /// handled as "any other end tag" instead.
    fn adoption_agency(&mut self, name: &str) -> bool {
        if let Some(current) = self.current()
            && self.is_html(current, name)
            && self.formatting_position(current).is_none()
        {
            self.pop();
            return true;
        }
        for _ in 0..8 {
            let Some(format_at) = self.formatting_after_marker(name) else {
                return false;
            };
            let Some(&Formatting::Element(format_id, _)) = self.formatting.get(format_at) else {
                return false;
            };
            let Some(stack_at) = self.open.iter().position(|&id| id == format_id) else {
                self.formatting.remove(format_at);
                return true;
            };
            if !self.node_in_scope(format_id) {
                return true;
            }
            let furthest = self
                .open
                .iter()
                .enumerate()
                .skip(stack_at + 1)
                .find(|&(_, &id)| self.is_special(id))
                .map(|(at, &id)| (at, id));
            let Some((furthest_at, furthest_id)) = furthest else {
                while self.open.len() > stack_at {
                    self.pop();
                }
                self.formatting.remove(format_at);
                return true;
            };
            let Some(common) = stack_at
                .checked_sub(1)
                .and_then(|at| self.open.get(at).copied())
            else {
                return true;
            };
            let mut bookmark = format_at;
            let mut node_at = furthest_at;
            let mut last = furthest_id;
            let mut inner = 0;
            loop {
                inner += 1;
                let Some(&node) = node_at.checked_sub(1).and_then(|at| self.open.get(at)) else {
                    break;
                };
                node_at -= 1;
                if node == format_id {
                    break;
                }
                let mut in_list = self.formatting_position(node);
                if inner > 3
                    && let Some(at) = in_list
                {
                    self.formatting.remove(at);
                    if at < bookmark {
                        bookmark -= 1;
                    }
                    in_list = None;
                }
                let Some(list_at) = in_list else {
                    self.open.remove(node_at);
                    continue;
                };
                // The element and its list entry each keep the attributes.
                let Some(Formatting::Element(_, tag)) = self.formatting.get(list_at) else {
                    continue;
                };
                let (tag_name, attributes) = (tag.name.clone(), tag.attributes.clone());
                let Some(new) = self.create_element(&tag_name, Namespace::Html, attributes) else {
                    return true;
                };
                if let Some(Formatting::Element(entry, _)) = self.formatting.get_mut(list_at) {
                    *entry = new;
                }
                if let Some(slot) = self.open.get_mut(node_at) {
                    *slot = new;
                }
                if last == furthest_id {
                    bookmark = list_at + 1;
                }
                self.nodes.detach(last);
                self.nodes.append(new, last);
                last = new;
            }
            self.nodes.detach(last);
            let place = self.insertion_place(Some(common));
            self.insert_at(place, last);
            // The formatting element's entry moves to the bookmark, for the
            // element that replaces it.
            let Some(at) = self.formatting_position(format_id) else {
                return true;
            };
            let Formatting::Element(_, format_tag) = self.formatting.remove(at) else {
                return true;
            };
            if at < bookmark {
                bookmark -= 1;
            }
            let Some(new) = self.create_element(
                &format_tag.name,
                Namespace::Html,
                format_tag.attributes.clone(),
            ) else {
                return true;
            };
            let children: Vec<_> = self.nodes.children(furthest_id).collect();
            for child in children {
                self.nodes.detach(child);
                self.nodes.append(new, child);
            }
            self.nodes.append(furthest_id, new);
            let bookmark = bookmark.min(self.formatting.len());
            self.formatting
                .insert(bookmark, Formatting::Element(new, format_tag));
            self.remove_from_stack(format_id);
            if let Some(at) = self.open.iter().position(|&id| id == furthest_id) {
                self.open.insert(at + 1, new);
            }
        }
        true
    }
    // `<selectedcontent>`: the selected option's contents, copied when an
    // option is closed.

    fn copy_into_selected_content(&mut self, option: NodeId) {
        let mut select = self.nodes.get(option).and_then(|n| n.parent);
        while let Some(id) = select {
            if self.is_html(id, "select") {
                break;
            }
            select = self.nodes.get(id).and_then(|n| n.parent);
        }
        let Some(state) = select.and_then(|select| self.selects.get(&select)) else {
            return;
        };
        let Some(target) = state.content else {
            return;
        };
        if state.selected != Some(option) {
            return;
        }
        // All of it is listed before anything is added: the target can have been
        // moved into the option, and the copy must not have itself in it. Each
        // entry is a node and the place of its parent in the list.
        let mut sources = vec![(option, 0)];
        let mut at = 0;
        while let Some(&(source, _)) = sources.get(at) {
            let children = self.nodes.children(source);
            sources.extend(children.map(|child| (child, at)));
            at += 1;
        }
        let old: Vec<_> = self.nodes.children(target).collect();
        for child in old {
            self.nodes.detach(child);
        }
        let mut copies = vec![target];
        for &(source, parent) in &sources[1..] {
            let Some(data) = self.nodes.get(source).map(|n| copy_data(&n.data)) else {
                return;
            };
            let Some(id) = self.add_node(data) else {
                return;
            };
            self.nodes.append(copies[parent], id);
            copies.push(id);
        }
    }

    // Tokens.

    fn process(&mut self, token: Token) {
        if self.stopped || self.too_large {
            return;
        }
        match &token {
            Token::Characters(text) => {
                let mut text = text.as_str();
                if std::mem::take(&mut self.ignore_line_feed) {
                    text = text.strip_prefix('\n').unwrap_or(text);
                }
                let mut rest = text;
                while let Some(first) = rest.chars().next() {
                    let kind = kind_of(first);
                    let end = rest
                        .char_indices()
                        .find(|&(_, c)| kind_of(c) != kind)
                        .map_or(rest.len(), |(at, _)| at);
                    self.dispatch(Tok::Text(&rest[..end]));
                    rest = &rest[end..];
                    if self.too_large {
                        return;
                    }
                }
            }
            Token::Doctype(doctype) => {
                self.ignore_line_feed = false;
                self.dispatch(Tok::Doctype(doctype));
            }
            Token::StartTag(tag) => {
                self.ignore_line_feed = false;
                self.trim_to_depth();
                self.dispatch(Tok::Start(tag));
            }
            Token::EndTag(tag) => {
                self.ignore_line_feed = false;
                self.dispatch(Tok::End(tag));
            }
            Token::Comment(text) => {
                self.ignore_line_feed = false;
                self.dispatch(Tok::Comment(text));
            }
            Token::ProcessingInstruction { target, data } => {
                self.ignore_line_feed = false;
                self.dispatch(Tok::Instruction(target, data));
            }
            Token::EndOfFile => self.dispatch(Tok::Eof),
        }
    }

    /// The tree construction dispatcher: HTML rules or foreign content.
    fn dispatch(&mut self, tok: Tok) {
        // Every hand-over ends a token or moves to another mode; a token is
        // handed over a bounded number of times, but stop rather than loop
        // should a rule ever keep handing it back.
        for _ in 0..64 {
            if self.stopped || self.too_large {
                return;
            }
            let step = if self.uses_html_rules(tok) {
                self.by_mode(self.mode, tok)
            } else {
                self.foreign_content(tok)
            };
            if step == Done {
                return;
            }
        }
    }

    fn uses_html_rules(&self, tok: Tok) -> bool {
        let Some(current) = self.current() else {
            return true;
        };
        let Some(element) = self.element(current) else {
            return true;
        };
        if element.namespace == Namespace::Html {
            return true;
        }
        match tok {
            Tok::Eof => true,
            Tok::Start(tag) => {
                (self.is_mathml_text_integration_point(current)
                    && tag.name != "mglyph"
                    && tag.name != "malignmark")
                    || (element.is(Namespace::MathMl, "annotation-xml") && tag.name == "svg")
                    || self.is_html_integration_point(current)
            }
            Tok::Text(_) => {
                self.is_mathml_text_integration_point(current)
                    || self.is_html_integration_point(current)
            }
            _ => false,
        }
    }

    fn by_mode(&mut self, mode: Mode, tok: Tok) -> Step {
        match mode {
            Mode::Initial => self.initial(tok),
            Mode::BeforeHtml => self.before_html(tok),
            Mode::BeforeHead => self.before_head(tok),
            Mode::InHead => self.in_head(tok),
            Mode::InHeadNoscript => self.in_head_noscript(tok),
            Mode::AfterHead => self.after_head(tok),
            Mode::InBody => self.in_body(tok),
            Mode::Text => self.text(tok),
            Mode::InTable => self.in_table(tok),
            Mode::InTableText => self.in_table_text(tok),
            Mode::InCaption => self.in_caption(tok),
            Mode::InColumnGroup => self.in_column_group(tok),
            Mode::InTableBody => self.in_table_body(tok),
            Mode::InRow => self.in_row(tok),
            Mode::InCell => self.in_cell(tok),
            Mode::InTemplate => self.in_template(tok),
            Mode::AfterBody => self.after_body(tok),
            Mode::InFrameset => self.in_frameset(tok),
            Mode::AfterFrameset => self.after_frameset(tok),
            Mode::AfterAfterBody => self.after_after_body(tok),
            Mode::AfterAfterFrameset => self.after_after_frameset(tok),
        }
    }

    fn initial(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) if text_kind(t) == TextKind::Whitespace => Done,
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.append_comment_to(self.root, tok);
                Done
            }
            Tok::Doctype(doctype) => {
                if let Some(id) = self.add_node(NodeData::Doctype {
                    name: doctype.name.clone().unwrap_or_default(),
                    public_id: doctype.public_id.clone().unwrap_or_default(),
                    system_id: doctype.system_id.clone().unwrap_or_default(),
                }) {
                    self.nodes.append(self.root, id);
                }
                self.quirks = quirks_mode(doctype);
                self.mode = Mode::BeforeHtml;
                Done
            }
            _ => {
                self.quirks = QuirksMode::Quirks;
                self.mode = Mode::BeforeHtml;
                Reprocess
            }
        }
    }

    fn before_html(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Doctype(_) => Done,
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.append_comment_to(self.root, tok);
                Done
            }
            Tok::Text(t) if text_kind(t) == TextKind::Whitespace => Done,
            Tok::Start(tag) if tag.name == "html" => {
                if let Some(id) = self.element_from_tag(tag, Namespace::Html) {
                    self.nodes.append(self.root, id);
                    self.push(id);
                }
                self.mode = Mode::BeforeHead;
                Done
            }
            Tok::End(tag) if !matches!(tag.name.as_str(), "head" | "body" | "html" | "br") => Done,
            _ => {
                if let Some(id) = self.create_element("html", Namespace::Html, Vec::new()) {
                    self.nodes.append(self.root, id);
                    self.push(id);
                }
                self.mode = Mode::BeforeHead;
                Reprocess
            }
        }
    }

    fn before_head(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) if text_kind(t) == TextKind::Whitespace => Done,
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.insert_comment(tok);
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(tag) if tag.name == "html" => self.in_body(tok),
            Tok::Start(tag) if tag.name == "head" => {
                self.head = self.insert_html_element(tag);
                self.mode = Mode::InHead;
                Done
            }
            Tok::End(tag) if !matches!(tag.name.as_str(), "head" | "body" | "html" | "br") => Done,
            _ => {
                self.head = self.insert_named("head");
                self.mode = Mode::InHead;
                Reprocess
            }
        }
    }

    fn in_head(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) if text_kind(t) == TextKind::Whitespace => {
                self.insert_text(t);
                Done
            }
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.insert_comment(tok);
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(tag) => match tag.name.as_str() {
                "html" => self.in_body(tok),
                "base" | "basefont" | "bgsound" | "link" | "meta" => {
                    self.insert_html_leaf(tag);
                    Done
                }
                "title" => self.generic_text(tag, Start::Rcdata),
                "noframes" | "style" => self.generic_text(tag, Start::Rawtext),
                "noscript" => {
                    // The engine runs no scripts, so `<noscript>` is read as
                    // its contents.
                    self.insert_html_element(tag);
                    self.mode = Mode::InHeadNoscript;
                    Done
                }
                "script" => {
                    let place = self.insertion_place(None);
                    if let Some(id) = self.element_from_tag(tag, Namespace::Html) {
                        self.insert_at(place, id);
                        self.push(id);
                    }
                    self.tokenizer_state = Some(Start::ScriptData);
                    self.original_mode = self.mode;
                    self.mode = Mode::Text;
                    Done
                }
                "template" => {
                    // A template in the head leaves a frameset possible; one
                    // in the body does not.
                    if !matches!(self.mode, Mode::InHead | Mode::AfterHead) {
                        self.frameset_ok = false;
                    }
                    self.insert_html_element(tag);
                    self.formatting.push(Formatting::Marker);
                    self.mode = Mode::InTemplate;
                    self.template_modes.push(Mode::InTemplate);
                    Done
                }
                "head" => Done,
                _ => self.leave_head(),
            },
            Tok::End(tag) => match tag.name.as_str() {
                "head" => {
                    self.pop();
                    self.mode = Mode::AfterHead;
                    Done
                }
                "body" | "html" | "br" => self.leave_head(),
                "template" => {
                    if !self.has_template_on_stack() {
                        return Done;
                    }
                    self.generate_all_implied_end_tags();
                    self.pop_until_html(&["template"]);
                    self.clear_formatting_to_marker();
                    self.template_modes.pop();
                    self.reset_insertion_mode();
                    Done
                }
                _ => Done,
            },
            _ => self.leave_head(),
        }
    }

    fn leave_head(&mut self) -> Step {
        self.pop();
        self.mode = Mode::AfterHead;
        Reprocess
    }

    fn generic_text(&mut self, tag: &Tag, state: Start) -> Step {
        self.insert_html_element(tag);
        self.tokenizer_state = Some(state);
        self.original_mode = self.mode;
        self.mode = Mode::Text;
        Done
    }

    fn in_head_noscript(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Doctype(_) => Done,
            Tok::Start(tag) if tag.name == "html" => self.in_body(tok),
            Tok::End(tag) if tag.name == "noscript" => {
                self.pop();
                self.mode = Mode::InHead;
                Done
            }
            Tok::Text(t) if text_kind(t) == TextKind::Whitespace => self.in_head(tok),
            Tok::Comment(_) | Tok::Instruction(..) => self.in_head(tok),
            Tok::Start(tag)
                if matches!(
                    tag.name.as_str(),
                    "basefont" | "bgsound" | "link" | "meta" | "noframes" | "style"
                ) =>
            {
                self.in_head(tok)
            }
            Tok::Start(tag) if matches!(tag.name.as_str(), "head" | "noscript") => Done,
            Tok::End(tag) if tag.name != "br" => Done,
            _ => {
                self.pop();
                self.mode = Mode::InHead;
                Reprocess
            }
        }
    }

    fn after_head(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) if text_kind(t) == TextKind::Whitespace => {
                self.insert_text(t);
                Done
            }
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.insert_comment(tok);
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(tag) => match tag.name.as_str() {
                "html" => self.in_body(tok),
                "body" => {
                    self.insert_html_element(tag);
                    self.frameset_ok = false;
                    self.mode = Mode::InBody;
                    Done
                }
                "frameset" => {
                    self.insert_html_element(tag);
                    self.mode = Mode::InFrameset;
                    Done
                }
                "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script"
                | "style" | "template" | "title" => {
                    let Some(head) = self.head else {
                        return self.in_head(tok);
                    };
                    self.open.push(head);
                    let step = self.in_head(tok);
                    self.remove_from_stack(head);
                    step
                }
                "head" => Done,
                _ => self.leave_after_head(),
            },
            Tok::End(tag) => match tag.name.as_str() {
                "template" => self.in_head(tok),
                "body" | "html" | "br" => self.leave_after_head(),
                _ => Done,
            },
            _ => self.leave_after_head(),
        }
    }

    fn leave_after_head(&mut self) -> Step {
        self.insert_named("body");
        self.mode = Mode::InBody;
        Reprocess
    }

    fn in_body(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) => {
                match text_kind(t) {
                    TextKind::Null => {}
                    kind => {
                        self.reconstruct_formatting();
                        self.insert_text(t);
                        // Text in a template's contents is not in the body.
                        if kind == TextKind::Other && self.template_modes.is_empty() {
                            self.frameset_ok = false;
                        }
                    }
                }
                Done
            }
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.insert_comment(tok);
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(tag) => self.in_body_start(tag),
            Tok::End(tag) => self.in_body_end(tag),
            Tok::Eof => {
                if !self.template_modes.is_empty() {
                    return self.in_template(tok);
                }
                self.stopped = true;
                Done
            }
        }
    }

    fn in_body_start(&mut self, tag: &Tag) -> Step {
        let name = tag.name.as_str();
        match name {
            "html" => {
                if self.has_template_on_stack() {
                    return Done;
                }
                if let Some(&html) = self.open.first() {
                    self.add_missing_attributes(html, tag);
                }
                Done
            }
            "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style"
            | "template" | "title" => self.in_head(Tok::Start(tag)),
            "body" => {
                let body = self.open.get(1).copied();
                if self.open.len() == 1
                    || !body.is_some_and(|b| self.is_html(b, "body"))
                    || self.has_template_on_stack()
                {
                    return Done;
                }
                self.frameset_ok = false;
                if let Some(body) = body {
                    self.add_missing_attributes(body, tag);
                }
                Done
            }
            "frameset" => {
                let body = self.open.get(1).copied();
                if self.open.len() == 1
                    || !body.is_some_and(|b| self.is_html(b, "body"))
                    || !self.frameset_ok
                {
                    return Done;
                }
                if let Some(body) = body {
                    self.nodes.detach(body);
                }
                while self.open.len() > 1 {
                    self.pop();
                }
                self.insert_html_element(tag);
                self.mode = Mode::InFrameset;
                Done
            }
            "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog"
            | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer" | "header"
            | "hgroup" | "main" | "menu" | "nav" | "ol" | "p" | "search" | "section"
            | "summary" | "ul" => {
                self.close_p_in_button_scope();
                self.insert_html_element(tag);
                Done
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.close_p_in_button_scope();
                if self.current_is_in(HEADINGS) {
                    self.pop();
                }
                self.insert_html_element(tag);
                Done
            }
            "pre" | "listing" => {
                self.close_p_in_button_scope();
                self.insert_html_element(tag);
                self.ignore_line_feed = true;
                self.frameset_ok = false;
                Done
            }
            "form" => {
                let template = self.has_template_on_stack();
                if self.form.is_some() && !template {
                    return Done;
                }
                self.close_p_in_button_scope();
                let id = self.insert_html_element(tag);
                if !template {
                    self.form = id;
                }
                Done
            }
            "li" => {
                self.frameset_ok = false;
                self.close_list_item(&["li"]);
                self.close_p_in_button_scope();
                self.insert_html_element(tag);
                Done
            }
            "dd" | "dt" => {
                self.frameset_ok = false;
                self.close_list_item(&["dd", "dt"]);
                self.close_p_in_button_scope();
                self.insert_html_element(tag);
                Done
            }
            "plaintext" => {
                self.close_p_in_button_scope();
                self.insert_html_element(tag);
                self.tokenizer_state = Some(Start::Plaintext);
                Done
            }
            "button" => {
                if self.in_scope("button", Scope::Default) {
                    self.generate_implied_end_tags(None);
                    self.pop_until_html(&["button"]);
                }
                self.reconstruct_formatting();
                self.insert_html_element(tag);
                self.frameset_ok = false;
                Done
            }
            "a" => {
                if let Some(at) = self.formatting_after_marker("a") {
                    let Some(&Formatting::Element(id, _)) = self.formatting.get(at) else {
                        return Done;
                    };
                    if !self.adoption_agency("a") {
                        self.any_other_end_tag("a");
                    }
                    if let Some(at) = self.formatting_position(id) {
                        self.formatting.remove(at);
                    }
                    self.remove_from_stack(id);
                }
                self.insert_formatting(tag);
                Done
            }
            "b" | "big" | "code" | "em" | "font" | "i" | "s" | "small" | "strike" | "strong"
            | "tt" | "u" => {
                self.insert_formatting(tag);
                Done
            }
            "nobr" => {
                self.reconstruct_formatting();
                if self.in_scope("nobr", Scope::Default) && !self.adoption_agency("nobr") {
                    self.any_other_end_tag("nobr");
                }
                self.insert_formatting(tag);
                Done
            }
            "applet" | "marquee" | "object" => {
                self.reconstruct_formatting();
                self.insert_html_element(tag);
                self.formatting.push(Formatting::Marker);
                self.frameset_ok = false;
                Done
            }
            "table" => {
                if self.quirks != QuirksMode::Quirks {
                    self.close_p_in_button_scope();
                }
                self.insert_html_element(tag);
                self.frameset_ok = false;
                self.mode = Mode::InTable;
                Done
            }
            "area" | "br" | "embed" | "img" | "keygen" | "wbr" => {
                self.reconstruct_formatting();
                self.insert_html_leaf(tag);
                self.frameset_ok = false;
                Done
            }
            "input" => {
                if self.in_scope("select", Scope::Default) {
                    self.pop_until_html(&["select"]);
                }
                self.reconstruct_formatting();
                self.insert_html_leaf(tag);
                if !is_hidden_input(tag) {
                    self.frameset_ok = false;
                }
                Done
            }
            "param" | "source" | "track" => {
                self.insert_html_leaf(tag);
                Done
            }
            "hr" => {
                self.close_p_in_button_scope();
                if self.in_scope("select", Scope::Default) {
                    self.generate_implied_end_tags(None);
                }
                self.insert_html_leaf(tag);
                self.frameset_ok = false;
                Done
            }
            "image" => {
                let img = Tag {
                    name: "img".into(),
                    ..tag.clone()
                };
                self.in_body_start(&img)
            }
            "textarea" => {
                self.insert_html_element(tag);
                self.ignore_line_feed = true;
                self.tokenizer_state = Some(Start::Rcdata);
                self.original_mode = self.mode;
                self.frameset_ok = false;
                self.mode = Mode::Text;
                Done
            }
            "xmp" => {
                self.close_p_in_button_scope();
                self.reconstruct_formatting();
                self.frameset_ok = false;
                self.generic_text(tag, Start::Rawtext)
            }
            "iframe" => {
                self.frameset_ok = false;
                self.generic_text(tag, Start::Rawtext)
            }
            "noembed" => self.generic_text(tag, Start::Rawtext),
            "select" => {
                if self.in_scope("select", Scope::Default) {
                    self.pop_until_html(&["select"]);
                    return Done;
                }
                self.reconstruct_formatting();
                self.insert_html_element(tag);
                self.frameset_ok = false;
                Done
            }
            "option" => {
                if self.in_scope("select", Scope::Default) {
                    self.generate_implied_end_tags(Some("optgroup"));
                } else if self.current_is("option") {
                    self.pop();
                }
                self.reconstruct_formatting();
                self.insert_html_element(tag);
                Done
            }
            "optgroup" => {
                if self.in_scope("select", Scope::Default) {
                    self.generate_implied_end_tags(None);
                } else if self.current_is("option") {
                    self.pop();
                }
                self.reconstruct_formatting();
                self.insert_html_element(tag);
                Done
            }
            "rb" | "rtc" => {
                if self.in_scope("ruby", Scope::Default) {
                    self.generate_implied_end_tags(None);
                }
                self.insert_html_element(tag);
                Done
            }
            "rp" | "rt" => {
                if self.in_scope("ruby", Scope::Default) {
                    self.generate_implied_end_tags(Some("rtc"));
                }
                self.insert_html_element(tag);
                Done
            }
            "math" | "svg" => {
                self.reconstruct_formatting();
                let namespace = if name == "math" {
                    Namespace::MathMl
                } else {
                    Namespace::Svg
                };
                self.insert_foreign_element(tag, namespace, tag.self_closing);
                Done
            }
            "caption" | "col" | "colgroup" | "frame" | "head" | "tbody" | "td" | "tfoot" | "th"
            | "thead" | "tr" => Done,
            _ => {
                self.reconstruct_formatting();
                self.insert_html_element(tag);
                Done
            }
        }
    }

    fn insert_formatting(&mut self, tag: &Tag) {
        self.reconstruct_formatting();
        if let Some(id) = self.insert_html_element(tag) {
            self.push_formatting(id, tag);
        }
    }

    /// The `li`, `dd` and `dt` start tags close an open item of their kind.
    fn close_list_item(&mut self, kinds: &[&str]) {
        for at in (0..self.open.len()).rev() {
            let Some(&id) = self.open.get(at) else {
                return;
            };
            if self.is_html_in(id, kinds) {
                let Some(element) = self.element(id) else {
                    return;
                };
                let name = element.name.clone();
                self.generate_implied_end_tags(Some(&name));
                self.pop_until_html(&[&name]);
                return;
            }
            if self.is_special(id) && !self.is_html_in(id, &["address", "div", "p"]) {
                return;
            }
        }
    }

    fn add_missing_attributes(&mut self, id: NodeId, tag: &Tag) {
        let Some(NodeData::Element(element)) = self.nodes.get(id).map(|n| &n.data) else {
            return;
        };
        if tag.attributes.is_empty() {
            return;
        }
        let mut missing = Vec::new();
        let names = self.attribute_names.entry(id).or_insert_with(|| {
            let own = element.attributes.iter();
            own.filter(|a| a.namespace.is_none())
                .map(|a| a.name.clone())
                .collect()
        });
        for attribute in &tag.attributes {
            if !names.contains(&attribute.name) {
                names.insert(attribute.name.clone());
                missing.push(Attribute {
                    name: attribute.name.clone(),
                    value: attribute.value.clone(),
                    namespace: None,
                });
            }
        }
        for attribute in missing {
            self.nodes.add_attribute(id, attribute);
        }
    }

    fn in_body_end(&mut self, tag: &Tag) -> Step {
        let name = tag.name.as_str();
        match name {
            "template" => self.in_head(Tok::End(tag)),
            "body" | "html" => {
                if !self.in_scope("body", Scope::Default) {
                    return Done;
                }
                self.mode = Mode::AfterBody;
                if name == "html" { Reprocess } else { Done }
            }
            "address" | "article" | "aside" | "blockquote" | "button" | "center" | "details"
            | "dialog" | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer"
            | "header" | "hgroup" | "listing" | "main" | "menu" | "nav" | "ol" | "pre"
            | "search" | "section" | "summary" | "ul" => {
                if self.in_scope(name, Scope::Default) {
                    self.generate_implied_end_tags(None);
                    self.pop_until_html(&[name]);
                }
                Done
            }
            "form" => {
                if self.has_template_on_stack() {
                    if self.in_scope("form", Scope::Default) {
                        self.generate_implied_end_tags(None);
                        self.pop_until_html(&["form"]);
                    }
                    return Done;
                }
                let form = self.form.take();
                let Some(form) = form else {
                    return Done;
                };
                if !self.node_in_scope(form) {
                    return Done;
                }
                self.generate_implied_end_tags(None);
                self.remove_from_stack(form);
                Done
            }
            "p" => {
                if !self.in_scope("p", Scope::Button) {
                    self.insert_named("p");
                }
                self.close_p();
                Done
            }
            "li" => {
                if self.in_scope("li", Scope::ListItem) {
                    self.generate_implied_end_tags(Some("li"));
                    self.pop_until_html(&["li"]);
                }
                Done
            }
            "dd" | "dt" => {
                if self.in_scope(name, Scope::Default) {
                    self.generate_implied_end_tags(Some(name));
                    self.pop_until_html(&[name]);
                }
                Done
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                if self.in_scope_any(HEADINGS, Scope::Default) {
                    self.generate_implied_end_tags(None);
                    self.pop_until_html(HEADINGS);
                }
                Done
            }
            "a" | "b" | "big" | "code" | "em" | "font" | "i" | "nobr" | "s" | "small"
            | "strike" | "strong" | "tt" | "u" => {
                if !self.adoption_agency(name) {
                    self.any_other_end_tag(name);
                }
                Done
            }
            "applet" | "marquee" | "object" => {
                if self.in_scope(name, Scope::Default) {
                    self.generate_implied_end_tags(None);
                    self.pop_until_html(&[name]);
                    self.clear_formatting_to_marker();
                }
                Done
            }
            "br" => {
                let br = Tag {
                    name: "br".into(),
                    self_closing: false,
                    attributes: Vec::new(),
                };
                self.in_body_start(&br)
            }
            _ => {
                self.any_other_end_tag(name);
                Done
            }
        }
    }

    fn any_other_end_tag(&mut self, name: &str) {
        for at in (0..self.open.len()).rev() {
            let Some(&id) = self.open.get(at) else {
                return;
            };
            if self.is_html(id, name) {
                self.generate_implied_end_tags(Some(name));
                self.pop_until_node(id);
                return;
            }
            if self.is_special(id) {
                return;
            }
        }
    }

    fn text(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) => {
                self.insert_text(t);
                Done
            }
            Tok::Eof => {
                self.pop();
                self.mode = self.original_mode;
                Reprocess
            }
            Tok::End(_) => {
                self.pop();
                self.mode = self.original_mode;
                Done
            }
            _ => Done,
        }
    }

    fn in_table(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(_)
                if self.current_is_in(&["table", "tbody", "template", "tfoot", "thead", "tr"]) =>
            {
                self.table_text.clear();
                self.table_text_has_other = false;
                self.original_mode = self.mode;
                self.mode = Mode::InTableText;
                Reprocess
            }
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.insert_comment(tok);
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(tag) => match tag.name.as_str() {
                "caption" => {
                    self.clear_stack_back_to(&["table"]);
                    self.formatting.push(Formatting::Marker);
                    self.insert_html_element(tag);
                    self.mode = Mode::InCaption;
                    Done
                }
                "colgroup" => {
                    self.clear_stack_back_to(&["table"]);
                    self.insert_html_element(tag);
                    self.mode = Mode::InColumnGroup;
                    Done
                }
                "col" => {
                    self.clear_stack_back_to(&["table"]);
                    self.insert_named("colgroup");
                    self.mode = Mode::InColumnGroup;
                    Reprocess
                }
                "tbody" | "tfoot" | "thead" => {
                    self.clear_stack_back_to(&["table"]);
                    self.insert_html_element(tag);
                    self.mode = Mode::InTableBody;
                    Done
                }
                "td" | "th" | "tr" => {
                    self.clear_stack_back_to(&["table"]);
                    self.insert_named("tbody");
                    self.mode = Mode::InTableBody;
                    Reprocess
                }
                "table" => {
                    if !self.in_scope("table", Scope::Table) {
                        return Done;
                    }
                    self.pop_until_html(&["table"]);
                    self.reset_insertion_mode();
                    Reprocess
                }
                "style" | "script" | "template" => self.in_head(tok),
                "input" if is_hidden_input(tag) => {
                    self.insert_html_leaf(tag);
                    Done
                }
                "form" => {
                    // Inside a template the form is kept but never becomes
                    // the form element pointer (as the tests expect).
                    let template = self.has_template_on_stack();
                    if self.form.is_some() && !template {
                        return Done;
                    }
                    let id = self.insert_html_leaf(tag);
                    if !template {
                        self.form = id;
                    }
                    Done
                }
                _ => self.foster(tok),
            },
            Tok::End(tag) => match tag.name.as_str() {
                "table" => {
                    if !self.in_scope("table", Scope::Table) {
                        return Done;
                    }
                    self.pop_until_html(&["table"]);
                    self.reset_insertion_mode();
                    Done
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot"
                | "th" | "thead" | "tr" => Done,
                "template" => self.in_head(tok),
                _ => self.foster(tok),
            },
            Tok::Eof => self.in_body(tok),
            Tok::Text(_) => self.foster(tok),
        }
    }

    /// "Anything else" in a table: read as in body, with foster parenting.
    fn foster(&mut self, tok: Tok) -> Step {
        self.foster_parenting = true;
        let step = self.in_body(tok);
        self.foster_parenting = false;
        step
    }

    fn in_table_text(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) => {
                match text_kind(t) {
                    TextKind::Null => {}
                    kind => {
                        if kind == TextKind::Other {
                            self.table_text_has_other = true;
                        }
                        self.table_text.push_str(t);
                    }
                }
                Done
            }
            _ => {
                let text = std::mem::take(&mut self.table_text);
                if self.table_text_has_other {
                    self.foster_parenting = true;
                    self.reconstruct_formatting();
                    self.insert_text(&text);
                    self.frameset_ok = false;
                    self.foster_parenting = false;
                } else {
                    self.insert_text(&text);
                }
                self.mode = self.original_mode;
                Reprocess
            }
        }
    }

    fn in_caption(&mut self, tok: Tok) -> Step {
        let closes = match tok {
            Tok::End(tag) if tag.name == "caption" => Some(false),
            Tok::Start(tag)
                if matches!(
                    tag.name.as_str(),
                    "caption"
                        | "col"
                        | "colgroup"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                ) =>
            {
                Some(true)
            }
            Tok::End(tag) if tag.name == "table" => Some(true),
            _ => None,
        };
        if let Some(reprocess) = closes {
            if !self.in_scope("caption", Scope::Table) {
                return Done;
            }
            self.generate_implied_end_tags(None);
            self.pop_until_html(&["caption"]);
            self.clear_formatting_to_marker();
            self.mode = Mode::InTable;
            return if reprocess { Reprocess } else { Done };
        }
        match tok {
            Tok::End(tag)
                if matches!(
                    tag.name.as_str(),
                    "body"
                        | "col"
                        | "colgroup"
                        | "html"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                ) =>
            {
                Done
            }
            _ => self.in_body(tok),
        }
    }

    fn in_column_group(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) if text_kind(t) == TextKind::Whitespace => {
                self.insert_text(t);
                Done
            }
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.insert_comment(tok);
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(tag) if tag.name == "html" => self.in_body(tok),
            Tok::Start(tag) if tag.name == "col" => {
                self.insert_html_leaf(tag);
                Done
            }
            Tok::End(tag) if tag.name == "colgroup" => {
                if self.current_is("colgroup") {
                    self.pop();
                    self.mode = Mode::InTable;
                }
                Done
            }
            Tok::End(tag) if tag.name == "col" => Done,
            Tok::Start(tag) if tag.name == "template" => self.in_head(tok),
            Tok::End(tag) if tag.name == "template" => self.in_head(tok),
            Tok::Eof => self.in_body(tok),
            _ => {
                if !self.current_is("colgroup") {
                    return Done;
                }
                self.pop();
                self.mode = Mode::InTable;
                Reprocess
            }
        }
    }

    fn in_table_body(&mut self, tok: Tok) -> Step {
        const BODIES: &[&str] = &["tbody", "tfoot", "thead"];
        match tok {
            Tok::Start(tag) if tag.name == "tr" => {
                self.clear_stack_back_to(BODIES);
                self.insert_html_element(tag);
                self.mode = Mode::InRow;
                Done
            }
            Tok::Start(tag) if matches!(tag.name.as_str(), "th" | "td") => {
                self.clear_stack_back_to(BODIES);
                self.insert_named("tr");
                self.mode = Mode::InRow;
                Reprocess
            }
            Tok::End(tag) if BODIES.contains(&tag.name.as_str()) => {
                if !self.in_scope(&tag.name, Scope::Table) {
                    return Done;
                }
                self.clear_stack_back_to(BODIES);
                self.pop();
                self.mode = Mode::InTable;
                Done
            }
            Tok::Start(tag)
                if matches!(
                    tag.name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead"
                ) =>
            {
                self.leave_table_body()
            }
            Tok::End(tag) if tag.name == "table" => self.leave_table_body(),
            Tok::End(tag)
                if matches!(
                    tag.name.as_str(),
                    "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" | "tr"
                ) =>
            {
                Done
            }
            _ => self.in_table(tok),
        }
    }

    fn leave_table_body(&mut self) -> Step {
        if !self.in_scope_any(&["tbody", "thead", "tfoot"], Scope::Table) {
            return Done;
        }
        self.clear_stack_back_to(&["tbody", "tfoot", "thead"]);
        self.pop();
        self.mode = Mode::InTable;
        Reprocess
    }

    fn in_row(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Start(tag) if matches!(tag.name.as_str(), "th" | "td") => {
                self.clear_stack_back_to(&["tr"]);
                self.insert_html_element(tag);
                self.mode = Mode::InCell;
                self.formatting.push(Formatting::Marker);
                Done
            }
            Tok::End(tag) if tag.name == "tr" => {
                if self.in_scope("tr", Scope::Table) {
                    self.clear_stack_back_to(&["tr"]);
                    self.pop();
                    self.mode = Mode::InTableBody;
                }
                Done
            }
            Tok::Start(tag)
                if matches!(
                    tag.name.as_str(),
                    "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr"
                ) =>
            {
                self.leave_row()
            }
            Tok::End(tag) if tag.name == "table" => self.leave_row(),
            Tok::End(tag) if matches!(tag.name.as_str(), "tbody" | "tfoot" | "thead") => {
                if !self.in_scope(&tag.name, Scope::Table) {
                    return Done;
                }
                self.leave_row()
            }
            Tok::End(tag)
                if matches!(
                    tag.name.as_str(),
                    "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th"
                ) =>
            {
                Done
            }
            _ => self.in_table(tok),
        }
    }

    fn leave_row(&mut self) -> Step {
        if !self.in_scope("tr", Scope::Table) {
            return Done;
        }
        self.clear_stack_back_to(&["tr"]);
        self.pop();
        self.mode = Mode::InTableBody;
        Reprocess
    }

    fn in_cell(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::End(tag) if matches!(tag.name.as_str(), "td" | "th") => {
                if !self.in_scope(&tag.name, Scope::Table) {
                    return Done;
                }
                self.generate_implied_end_tags(None);
                self.pop_until_html(&[&tag.name]);
                self.clear_formatting_to_marker();
                self.mode = Mode::InRow;
                Done
            }
            Tok::Start(tag)
                if matches!(
                    tag.name.as_str(),
                    "caption"
                        | "col"
                        | "colgroup"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                ) =>
            {
                if !self.in_scope_any(&["td", "th"], Scope::Table) {
                    return Done;
                }
                self.close_cell();
                Reprocess
            }
            Tok::End(tag)
                if matches!(
                    tag.name.as_str(),
                    "body" | "caption" | "col" | "colgroup" | "html"
                ) =>
            {
                Done
            }
            Tok::End(tag)
                if matches!(
                    tag.name.as_str(),
                    "table" | "tbody" | "tfoot" | "thead" | "tr"
                ) =>
            {
                if !self.in_scope(&tag.name, Scope::Table) {
                    return Done;
                }
                self.close_cell();
                Reprocess
            }
            _ => self.in_body(tok),
        }
    }

    fn close_cell(&mut self) {
        self.generate_implied_end_tags(None);
        self.pop_until_html(&["td", "th"]);
        self.clear_formatting_to_marker();
        self.mode = Mode::InRow;
    }

    fn in_template(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(_) | Tok::Comment(_) | Tok::Instruction(..) | Tok::Doctype(_) => {
                self.in_body(tok)
            }
            Tok::Start(tag) => {
                let mode = match tag.name.as_str() {
                    "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script"
                    | "style" | "template" | "title" => return self.in_head(tok),
                    "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => Mode::InTable,
                    "col" => Mode::InColumnGroup,
                    "tr" => Mode::InTableBody,
                    "td" | "th" => Mode::InRow,
                    _ => Mode::InBody,
                };
                self.template_modes.pop();
                self.template_modes.push(mode);
                self.mode = mode;
                Reprocess
            }
            Tok::End(tag) if tag.name == "template" => self.in_head(tok),
            Tok::End(_) => Done,
            Tok::Eof => {
                if !self.has_template_on_stack() {
                    self.stopped = true;
                    return Done;
                }
                self.pop_until_html(&["template"]);
                self.clear_formatting_to_marker();
                self.template_modes.pop();
                self.reset_insertion_mode();
                Reprocess
            }
        }
    }

    fn after_body(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) if text_kind(t) == TextKind::Whitespace => self.in_body(tok),
            Tok::Comment(_) | Tok::Instruction(..) => {
                if let Some(&html) = self.open.first() {
                    self.append_comment_to(html, tok);
                }
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(tag) if tag.name == "html" => self.in_body(tok),
            Tok::End(tag) if tag.name == "html" => {
                self.mode = Mode::AfterAfterBody;
                Done
            }
            Tok::Eof => {
                self.stopped = true;
                Done
            }
            _ => {
                self.mode = Mode::InBody;
                Reprocess
            }
        }
    }

    fn in_frameset(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) => {
                // Only whitespace is kept.
                if text_kind(t) == TextKind::Whitespace {
                    self.insert_text(t);
                } else {
                    let spaces: String = t.chars().filter(|&c| is_whitespace(c)).collect();
                    self.insert_text(&spaces);
                }
                Done
            }
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.insert_comment(tok);
                Done
            }
            Tok::Start(tag) => match tag.name.as_str() {
                "html" => self.in_body(tok),
                "frameset" => {
                    self.insert_html_element(tag);
                    Done
                }
                "frame" => {
                    self.insert_html_leaf(tag);
                    Done
                }
                "noframes" => self.in_head(tok),
                _ => Done,
            },
            Tok::End(tag) if tag.name == "frameset" => {
                if self.open.len() <= 1 {
                    return Done;
                }
                self.pop();
                if !self.current_is("frameset") {
                    self.mode = Mode::AfterFrameset;
                }
                Done
            }
            Tok::Eof => {
                self.stopped = true;
                Done
            }
            _ => Done,
        }
    }

    fn after_frameset(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) => {
                let spaces: String = t.chars().filter(|&c| is_whitespace(c)).collect();
                self.insert_text(&spaces);
                Done
            }
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.insert_comment(tok);
                Done
            }
            Tok::Start(tag) if tag.name == "html" => self.in_body(tok),
            Tok::End(tag) if tag.name == "html" => {
                self.mode = Mode::AfterAfterFrameset;
                Done
            }
            Tok::Start(tag) if tag.name == "noframes" => self.in_head(tok),
            Tok::Eof => {
                self.stopped = true;
                Done
            }
            _ => Done,
        }
    }

    fn after_after_body(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.append_comment_to(self.root, tok);
                Done
            }
            Tok::Doctype(_) => self.in_body(tok),
            Tok::Text(t) if text_kind(t) == TextKind::Whitespace => self.in_body(tok),
            Tok::Start(tag) if tag.name == "html" => self.in_body(tok),
            Tok::Eof => {
                self.stopped = true;
                Done
            }
            _ => {
                self.mode = Mode::InBody;
                Reprocess
            }
        }
    }

    fn after_after_frameset(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.append_comment_to(self.root, tok);
                Done
            }
            Tok::Doctype(_) => self.in_body(tok),
            Tok::Text(t) => {
                let spaces: String = t.chars().filter(|&c| is_whitespace(c)).collect();
                if !spaces.is_empty() {
                    self.in_body(Tok::Text(&spaces));
                }
                Done
            }
            Tok::Start(tag) if tag.name == "html" => self.in_body(tok),
            Tok::Start(tag) if tag.name == "noframes" => self.in_head(tok),
            Tok::Eof => {
                self.stopped = true;
                Done
            }
            _ => Done,
        }
    }

    fn foreign_content(&mut self, tok: Tok) -> Step {
        match tok {
            Tok::Text(t) => {
                match text_kind(t) {
                    TextKind::Null => {
                        let replaced = "\u{FFFD}".repeat(t.chars().count());
                        self.insert_text(&replaced);
                    }
                    TextKind::Whitespace => self.insert_text(t),
                    TextKind::Other => {
                        self.insert_text(t);
                        self.frameset_ok = false;
                    }
                }
                Done
            }
            Tok::Comment(_) | Tok::Instruction(..) => {
                self.insert_comment(tok);
                Done
            }
            Tok::Doctype(_) => Done,
            Tok::Start(tag) => {
                let breaks_out = BREAKOUT.contains(&tag.name.as_str())
                    || (tag.name == "font"
                        && tag
                            .attributes
                            .iter()
                            .any(|a| matches!(a.name.as_str(), "color" | "face" | "size")));
                if breaks_out {
                    return self.break_out_of_foreign_content(tok);
                }
                let namespace = self
                    .current()
                    .and_then(|id| self.element(id))
                    .map_or(Namespace::Html, |e| e.namespace);
                self.insert_foreign_element(tag, namespace, tag.self_closing);
                Done
            }
            Tok::End(tag) if matches!(tag.name.as_str(), "br" | "p") => {
                self.break_out_of_foreign_content(tok)
            }
            Tok::End(tag) => {
                for at in (0..self.open.len()).rev() {
                    let Some(&id) = self.open.get(at) else {
                        return Done;
                    };
                    if at == 0 {
                        return Done;
                    }
                    let Some(element) = self.element(id) else {
                        return Done;
                    };
                    if element.name.eq_ignore_ascii_case(&tag.name) {
                        while self.open.len() > at {
                            self.pop();
                        }
                        return Done;
                    }
                    let below_is_html = self
                        .open
                        .get(at - 1)
                        .and_then(|&below| self.element(below))
                        .is_some_and(|e| e.namespace == Namespace::Html);
                    if below_is_html {
                        return self.by_mode(self.mode, tok);
                    }
                }
                Done
            }
            Tok::Eof => self.by_mode(self.mode, tok),
        }
    }

    fn break_out_of_foreign_content(&mut self, tok: Tok) -> Step {
        while let Some(current) = self.current() {
            if self.is_mathml_text_integration_point(current)
                || self.is_html_integration_point(current)
                || self
                    .element(current)
                    .is_some_and(|e| e.namespace == Namespace::Html)
            {
                break;
            }
            self.pop();
        }
        self.by_mode(self.mode, tok)
    }
}

fn html_attributes(tag: &Tag) -> Vec<Attribute> {
    tag.attributes
        .iter()
        .map(|a| Attribute {
            name: a.name.clone(),
            value: a.value.clone(),
            namespace: None,
        })
        .collect()
}

fn same_formatting(a: &FormattingTag, b: &FormattingTag) -> bool {
    a.name == b.name
        && a.attributes.len() == b.attributes.len()
        && a.attributes.iter().all(|x| b.attributes.contains(x))
}

fn is_hidden_input(tag: &Tag) -> bool {
    tag.attributes
        .iter()
        .any(|a| a.name == "type" && a.value.eq_ignore_ascii_case("hidden"))
}

fn copy_data(data: &NodeData) -> NodeData {
    match data {
        NodeData::Element(element) => NodeData::Element(Element {
            name: element.name.clone(),
            namespace: element.namespace,
            attributes: element.attributes.clone(),
            template_contents: None,
        }),
        NodeData::Text(text) => NodeData::Text(text.clone()),
        NodeData::Comment(text) => NodeData::Comment(text.clone()),
        NodeData::ProcessingInstruction { target, data } => NodeData::ProcessingInstruction {
            target: target.clone(),
            data: data.clone(),
        },
        NodeData::Document { .. } | NodeData::Doctype { .. } | NodeData::DocumentFragment => {
            NodeData::DocumentFragment
        }
    }
}

/// Attributes of an SVG or MathML element, with the standard's adjustments:
/// SVG's camel-case names, MathML's `definitionURL`, and the `xlink:`,
/// `xml:` and `xmlns` attributes in their namespaces.
fn foreign_attributes(tag: &Tag, namespace: Namespace) -> Vec<Attribute> {
    tag.attributes
        .iter()
        .map(|a| {
            let name = a.name.as_str();
            let (name, attribute_namespace) = match name {
                "xlink:actuate" | "xlink:arcrole" | "xlink:href" | "xlink:role" | "xlink:show"
                | "xlink:title" | "xlink:type" => (&name[6..], Some(AttributeNamespace::XLink)),
                "xml:lang" | "xml:space" => (&name[4..], Some(AttributeNamespace::Xml)),
                "xmlns" => (name, Some(AttributeNamespace::Xmlns)),
                "xmlns:xlink" => (&name[6..], Some(AttributeNamespace::Xmlns)),
                _ => match namespace {
                    Namespace::Svg => (svg_attribute_name(name), None),
                    Namespace::MathMl if name == "definitionurl" => ("definitionURL", None),
                    _ => (name, None),
                },
            };
            Attribute {
                name: name.to_owned(),
                value: a.value.clone(),
                namespace: attribute_namespace,
            }
        })
        .collect()
}

fn svg_tag_name(name: &str) -> &str {
    SVG_TAG_NAMES
        .iter()
        .find(|(lower, _)| *lower == name)
        .map_or(name, |(_, fixed)| fixed)
}

fn svg_attribute_name(name: &str) -> &str {
    SVG_ATTRIBUTE_NAMES
        .iter()
        .find(|(lower, _)| *lower == name)
        .map_or(name, |(_, fixed)| fixed)
}

fn quirks_mode(doctype: &Doctype) -> QuirksMode {
    let public = doctype.public_id.as_deref().map(str::to_ascii_lowercase);
    let system = doctype.system_id.as_deref().map(str::to_ascii_lowercase);
    let public_is = |s: &str| public.as_deref() == Some(s);
    let public_starts = |prefixes: &[&str]| {
        public
            .as_deref()
            .is_some_and(|p| prefixes.iter().any(|prefix| p.starts_with(prefix)))
    };
    if doctype.force_quirks
        || doctype.name.as_deref() != Some("html")
        || public_is("-//w3o//dtd w3 html strict 3.0//en//")
        || public_is("-/w3c/dtd html 4.0 transitional/en")
        || public_is("html")
        || system.as_deref() == Some("http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd")
        || public_starts(QUIRKS_PUBLIC_PREFIXES)
        || (system.is_none() && public_starts(HTML401_PREFIXES))
    {
        QuirksMode::Quirks
    } else if public_starts(&[
        "-//w3c//dtd xhtml 1.0 frameset//",
        "-//w3c//dtd xhtml 1.0 transitional//",
    ]) || (system.is_some() && public_starts(HTML401_PREFIXES))
    {
        QuirksMode::LimitedQuirks
    } else {
        QuirksMode::NoQuirks
    }
}

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// HTML elements in the standard's "special" category. Since customizable
/// selects, `select` is not among them.
const SPECIAL: &[&str] = &[
    "address",
    "applet",
    "area",
    "article",
    "aside",
    "base",
    "basefont",
    "bgsound",
    "blockquote",
    "body",
    "br",
    "button",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "iframe",
    "img",
    "input",
    "keygen",
    "li",
    "link",
    "listing",
    "main",
    "marquee",
    "menu",
    "meta",
    "nav",
    "noembed",
    "noframes",
    "noscript",
    "object",
    "ol",
    "p",
    "param",
    "plaintext",
    "pre",
    "script",
    "search",
    "section",
    "source",
    "style",
    "summary",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
    "wbr",
    "xmp",
];

/// Start tags that end foreign content.
const BREAKOUT: &[&str] = &[
    "b",
    "big",
    "blockquote",
    "body",
    "br",
    "center",
    "code",
    "dd",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "hr",
    "i",
    "img",
    "li",
    "listing",
    "menu",
    "meta",
    "nobr",
    "ol",
    "p",
    "pre",
    "ruby",
    "s",
    "small",
    "span",
    "strong",
    "strike",
    "sub",
    "sup",
    "table",
    "tt",
    "u",
    "ul",
    "var",
];

const HTML401_PREFIXES: &[&str] = &[
    "-//w3c//dtd html 4.01 frameset//",
    "-//w3c//dtd html 4.01 transitional//",
];

const QUIRKS_PUBLIC_PREFIXES: &[&str] = &[
    "+//silmaril//dtd html pro v0r11 19970101//",
    "-//as//dtd html 3.0 aswedit + extensions//",
    "-//advasoft ltd//dtd html 3.0 aswedit + extensions//",
    "-//ietf//dtd html 2.0 level 1//",
    "-//ietf//dtd html 2.0 level 2//",
    "-//ietf//dtd html 2.0 strict level 1//",
    "-//ietf//dtd html 2.0 strict level 2//",
    "-//ietf//dtd html 2.0 strict//",
    "-//ietf//dtd html 2.0//",
    "-//ietf//dtd html 2.1e//",
    "-//ietf//dtd html 3.0//",
    "-//ietf//dtd html 3.2 final//",
    "-//ietf//dtd html 3.2//",
    "-//ietf//dtd html 3//",
    "-//ietf//dtd html level 0//",
    "-//ietf//dtd html level 1//",
    "-//ietf//dtd html level 2//",
    "-//ietf//dtd html level 3//",
    "-//ietf//dtd html strict level 0//",
    "-//ietf//dtd html strict level 1//",
    "-//ietf//dtd html strict level 2//",
    "-//ietf//dtd html strict level 3//",
    "-//ietf//dtd html strict//",
    "-//ietf//dtd html//",
    "-//metrius//dtd metrius presentational//",
    "-//microsoft//dtd internet explorer 2.0 html strict//",
    "-//microsoft//dtd internet explorer 2.0 html//",
    "-//microsoft//dtd internet explorer 2.0 tables//",
    "-//microsoft//dtd internet explorer 3.0 html strict//",
    "-//microsoft//dtd internet explorer 3.0 html//",
    "-//microsoft//dtd internet explorer 3.0 tables//",
    "-//netscape comm. corp.//dtd html//",
    "-//netscape comm. corp.//dtd strict html//",
    "-//o'reilly and associates//dtd html 2.0//",
    "-//o'reilly and associates//dtd html extended 1.0//",
    "-//o'reilly and associates//dtd html extended relaxed 1.0//",
    "-//sq//dtd html 2.0 hotmetal + extensions//",
    "-//softquad software//dtd hotmetal pro 6.0::19990601::extensions to html 4.0//",
    "-//softquad//dtd hotmetal pro 4.0::19971010::extensions to html 4.0//",
    "-//spyglass//dtd html 2.0 extended//",
    "-//sun microsystems corp.//dtd hotjava html//",
    "-//sun microsystems corp.//dtd hotjava strict html//",
    "-//w3c//dtd html 3 1995-03-24//",
    "-//w3c//dtd html 3.2 draft//",
    "-//w3c//dtd html 3.2 final//",
    "-//w3c//dtd html 3.2//",
    "-//w3c//dtd html 3.2s draft//",
    "-//w3c//dtd html 4.0 frameset//",
    "-//w3c//dtd html 4.0 transitional//",
    "-//w3c//dtd html experimental 19960712//",
    "-//w3c//dtd html experimental 970421//",
    "-//w3c//dtd w3 html//",
    "-//w3o//dtd w3 html 3.0//",
    "-//webtechs//dtd mozilla html 2.0//",
    "-//webtechs//dtd mozilla html//",
];

const SVG_TAG_NAMES: &[(&str, &str)] = &[
    ("altglyph", "altGlyph"),
    ("altglyphdef", "altGlyphDef"),
    ("altglyphitem", "altGlyphItem"),
    ("animatecolor", "animateColor"),
    ("animatemotion", "animateMotion"),
    ("animatetransform", "animateTransform"),
    ("clippath", "clipPath"),
    ("feblend", "feBlend"),
    ("fecolormatrix", "feColorMatrix"),
    ("fecomponenttransfer", "feComponentTransfer"),
    ("fecomposite", "feComposite"),
    ("feconvolvematrix", "feConvolveMatrix"),
    ("fediffuselighting", "feDiffuseLighting"),
    ("fedisplacementmap", "feDisplacementMap"),
    ("fedistantlight", "feDistantLight"),
    ("fedropshadow", "feDropShadow"),
    ("feflood", "feFlood"),
    ("fefunca", "feFuncA"),
    ("fefuncb", "feFuncB"),
    ("fefuncg", "feFuncG"),
    ("fefuncr", "feFuncR"),
    ("fegaussianblur", "feGaussianBlur"),
    ("feimage", "feImage"),
    ("femerge", "feMerge"),
    ("femergenode", "feMergeNode"),
    ("femorphology", "feMorphology"),
    ("feoffset", "feOffset"),
    ("fepointlight", "fePointLight"),
    ("fespecularlighting", "feSpecularLighting"),
    ("fespotlight", "feSpotLight"),
    ("fetile", "feTile"),
    ("feturbulence", "feTurbulence"),
    ("foreignobject", "foreignObject"),
    ("glyphref", "glyphRef"),
    ("lineargradient", "linearGradient"),
    ("radialgradient", "radialGradient"),
    ("textpath", "textPath"),
];

const SVG_ATTRIBUTE_NAMES: &[(&str, &str)] = &[
    ("attributename", "attributeName"),
    ("attributetype", "attributeType"),
    ("basefrequency", "baseFrequency"),
    ("baseprofile", "baseProfile"),
    ("calcmode", "calcMode"),
    ("clippathunits", "clipPathUnits"),
    ("diffuseconstant", "diffuseConstant"),
    ("edgemode", "edgeMode"),
    ("filterunits", "filterUnits"),
    ("glyphref", "glyphRef"),
    ("gradienttransform", "gradientTransform"),
    ("gradientunits", "gradientUnits"),
    ("kernelmatrix", "kernelMatrix"),
    ("kernelunitlength", "kernelUnitLength"),
    ("keypoints", "keyPoints"),
    ("keysplines", "keySplines"),
    ("keytimes", "keyTimes"),
    ("lengthadjust", "lengthAdjust"),
    ("limitingconeangle", "limitingConeAngle"),
    ("markerheight", "markerHeight"),
    ("markerunits", "markerUnits"),
    ("markerwidth", "markerWidth"),
    ("maskcontentunits", "maskContentUnits"),
    ("maskunits", "maskUnits"),
    ("numoctaves", "numOctaves"),
    ("pathlength", "pathLength"),
    ("patterncontentunits", "patternContentUnits"),
    ("patterntransform", "patternTransform"),
    ("patternunits", "patternUnits"),
    ("pointsatx", "pointsAtX"),
    ("pointsaty", "pointsAtY"),
    ("pointsatz", "pointsAtZ"),
    ("preservealpha", "preserveAlpha"),
    ("preserveaspectratio", "preserveAspectRatio"),
    ("primitiveunits", "primitiveUnits"),
    ("refx", "refX"),
    ("refy", "refY"),
    ("repeatcount", "repeatCount"),
    ("repeatdur", "repeatDur"),
    ("requiredextensions", "requiredExtensions"),
    ("requiredfeatures", "requiredFeatures"),
    ("specularconstant", "specularConstant"),
    ("specularexponent", "specularExponent"),
    ("spreadmethod", "spreadMethod"),
    ("startoffset", "startOffset"),
    ("stddeviation", "stdDeviation"),
    ("stitchtiles", "stitchTiles"),
    ("surfacescale", "surfaceScale"),
    ("systemlanguage", "systemLanguage"),
    ("tablevalues", "tableValues"),
    ("targetx", "targetX"),
    ("targety", "targetY"),
    ("textlength", "textLength"),
    ("viewbox", "viewBox"),
    ("viewtarget", "viewTarget"),
    ("xchannelselector", "xChannelSelector"),
    ("ychannelselector", "yChannelSelector"),
    ("zoomandpan", "zoomAndPan"),
];

#[cfg(test)]
#[path = "html5lib_tree.rs"]
mod html5lib;
