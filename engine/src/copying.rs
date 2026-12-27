//! The plain text of what is marked, for the clipboard.
//!
//! It is what Edge on Windows puts there for the same selection, read from its clipboard,
//! but for soft hyphens, which are left out. The walk goes through the nodes in the order
//! of the HTML. White space is as the flow tree has it, letters are as the page wrote them,
//! whatever `text-transform` makes of them. A new line stands around each block and for
//! each `<br>`, two after a `<p>`, and a tab between the cells of a table. A picture gives
//! its description and a form field what is in it.

use crate::address::Base;
use crate::controls::{self, Control};
use crate::dom::{Document, Element, Namespace, NodeData, NodeId};
use crate::embedded::Embedded;
use crate::flow::{Content, FlowTree, Paragraph, is_white_space};
use crate::layout::LayoutTree;
use crate::selection::{At, Order, Place, Selection, Unit, after, before};
use crate::style::{ComputedStyle, Display, Float, Position, Styles, is_picture, picture_text};

/// The longest text that is copied, in bytes.
pub const MAX_COPIED: usize = 8 << 20;

/// What is marked is longer than [`MAX_COPIED`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong;

/// What copying reads of a page.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub document: &'a Document,
    pub base: &'a Base,
    pub styles: &'a Styles,
    pub flow: &'a FlowTree,
    pub tree: &'a LayoutTree,
}

/// The text of a selection.
pub fn text(sources: Sources<'_>, selection: &Selection, order: &Order) -> Result<String, TooLong> {
    let page = Shown::new(sources);
    let Some([first, last]) = selection.places(sources.document, order) else {
        return Ok(String::new());
    };
    let Some((start, end)) = page.start(first).zip(page.end(last, selection.unit())) else {
        return Ok(String::new());
    };
    // Between two places there may be nothing that shows.
    let is_backwards = order.number(start.node) > order.number(end.node);
    let is_empty = start.node == end.node && page.stop(end.node) == Some(Stop::EmptyBlock);
    if is_backwards || is_empty {
        return Ok(String::new());
    }
    let text = Writer::new(&page, &start).write(&start, &end)?;
    // What ends with the start of the next block has its line breaks since the last check.
    if text.len() > MAX_COPIED {
        return Err(TooLong);
    }
    Ok(text)
}

/// Where the text starts.
struct Start {
    node: NodeId,
    /// In the text of the node.
    byte: usize,
    /// The first block or cell after it starts a new line or cell even if nothing was
    /// written before it: the text starts in or at the end of another.
    is_apart: bool,
}

/// The node the text ends with, and how much of it counts.
struct End {
    node: NodeId,
    upto: Upto,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Upto {
    /// Only what is before it.
    Before,
    /// This byte of its text.
    Byte(usize),
    /// All of it, but nothing inside it.
    Whole,
}

/// Something a selection can start or end at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Text,
    Break,
    /// A block with nothing in it that still takes room.
    EmptyBlock,
    /// A picture, form control, rule or embedded page.
    Object,
}

/// Which parts of the page's text show, and as what.
struct Shown<'a> {
    sources: Sources<'a>,
    /// The runs of the flow tree with text of the page's own, by the slot of the node.
    runs: Vec<Run<'a>>,
    /// By node slot.
    boxes: Vec<Extent>,
}

/// A part of a node's text that shows.
struct Run<'a> {
    /// The slot of the node.
    node: u32,
    paragraph: &'a Paragraph,
    /// In the text of the paragraph.
    from: u32,
    to: u32,
}

/// What matters of an element's box.
#[derive(Clone, Copy, Default)]
struct Extent {
    is_tall: bool,
    /// It cuts its contents and has no room for any.
    cuts_all: bool,
}

impl<'a> Shown<'a> {
    fn new(sources: Sources<'a>) -> Shown<'a> {
        let mut runs = Vec::new();
        for holder in &sources.flow.boxes {
            for content in &holder.contents {
                let Content::Lines(paragraph) = content else {
                    continue;
                };
                for run in &paragraph.runs {
                    if run.source.pseudo.is_some() {
                        continue;
                    }
                    let style = sources.styles.of(run.source.node);
                    let collapses = style.is_some_and(|s| s.white_space.collapses());
                    let (text, rest) = paragraph.text.split_at(run.text.end);
                    // A space at the end of a paragraph or before a forced line break goes.
                    let is_cut = collapses
                        && text.ends_with(' ')
                        && (rest.is_empty() || rest.starts_with('\n'));
                    runs.push(Run {
                        node: run.source.node.index() as u32,
                        paragraph,
                        from: run.text.start as u32,
                        to: (run.text.end - usize::from(is_cut)) as u32,
                    });
                }
            }
        }
        // The runs of one node stay in their order.
        runs.sort_by_key(|run| run.node);
        let mut boxes = vec![Extent::default(); sources.document.nodes.len()];
        for shown in sources.tree.boxes.iter().filter(|b| b.pseudo.is_none()) {
            if let Some(extent) = boxes.get_mut(shown.node.index()) {
                extent.is_tall |= shown.height > 0.0;
                extent.cuts_all |= shown.clips && (shown.height <= 0.0 || shown.width <= 0.0);
            }
        }
        Shown {
            sources,
            runs,
            boxes,
        }
    }

    fn style(&self, node: NodeId) -> Option<&'a ComputedStyle> {
        let style = self.sources.styles.of(node)?;
        (style.display != Display::None).then_some(style)
    }

    fn element(&self, node: NodeId) -> Option<&'a Element> {
        self.sources.document.element(node)
    }

    fn extent(&self, node: NodeId) -> Extent {
        self.boxes.get(node.index()).copied().unwrap_or_default()
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.sources.document.nodes.get(node)?.parent
    }

    /// The letters of a text node that show, each with its byte in the node's text: a
    /// space for white space that became one.
    fn letters(&self, node: NodeId) -> impl Iterator<Item = (usize, char)> {
        let written = self.sources.document.text(node).unwrap_or_default();
        let space = self.sources.styles.of(node).map(|style| style.white_space);
        let collapses = space.is_none_or(|space| space.collapses());
        // White space directly in a flex container, a grid or a table is no text, even where
        // it shows between two things in a table.
        let holder = self.parent(node).and_then(|parent| self.style(parent));
        let is_left_out = holder.is_some_and(|holder| holder.display.places_children())
            && written.chars().all(is_white_space);
        let keeps_feeds = space.is_some_and(|space| space.keeps_line_feeds()) && !is_left_out;
        let slot = node.index() as u32;
        let from = self.runs.partition_point(|run| run.node < slot);
        let runs = self.runs.get(from..).unwrap_or_default();
        let runs = runs.iter().take_while(move |run| run.node == slot);
        let bytes = |run: &Run<'a>| {
            let paragraph = run.paragraph;
            (run.from..run.to).map(move |at| paragraph.source_of(at as usize))
        };
        let mut kept = runs.flat_map(bytes).peekable();
        written.char_indices().filter_map(move |(at, letter)| {
            // One letter can show as several.
            while kept.next_if(|&byte| byte < at).is_some() {}
            let shows = kept.peek() == Some(&at);
            match letter {
                '\n' | '\r' if keeps_feeds => Some((at, '\n')),
                _ if !shows || is_left_out => None,
                _ if collapses && is_white_space(letter) => Some((at, ' ')),
                _ => Some((at, letter)),
            }
        })
    }

    fn shows_letters(&self, node: NodeId) -> bool {
        self.sources.document.text(node).is_some() && self.letters(node).next().is_some()
    }

    fn is_cell(&self, node: NodeId) -> bool {
        self.style(node).is_some_and(|s| s.display == Display::Cell)
    }

    /// Whether an element stands on lines of its own.
    fn is_block(&self, node: NodeId, style: &ComputedStyle) -> bool {
        let is_aside = style.float != Float::None
            || matches!(style.position, Position::Absolute | Position::Fixed);
        is_block_level(style.display) && !is_aside && !self.is_html(node, "body")
    }

    /// Whether Edge leaves out the line break after a block: the last thing in it has no box,
    /// such as a comment, and what is around it is no block.
    fn joins_next(&self, node: NodeId) -> bool {
        let nodes = &self.sources.document.nodes;
        let last = nodes.get(node).and_then(|node| node.last_child);
        let has_box =
            |last: NodeId| self.sources.document.text(last).is_some() || self.style(last).is_some();
        let around = self.parent(node).and_then(|around| self.style(around));
        last.is_some_and(|last| !has_box(last))
            && around.is_some_and(|around| {
                around.display != Display::Cell && !is_block_level(around.display)
            })
    }

    fn is_html(&self, node: NodeId, name: &str) -> bool {
        self.element(node)
            .is_some_and(|element| element.is(Namespace::Html, name))
    }

    /// Whether nobody sees an element, or it is in one that does not show.
    fn is_hidden(&self, node: NodeId) -> bool {
        let mut next = Some(node);
        while let Some(at) = next {
            let is_element = self.element(at).is_some();
            if is_element && self.style(at).is_none() {
                return true;
            }
            next = self.parent(at);
        }
        false
    }

    /// Whether a selection can start or end at a node, and as what.
    fn stop(&self, node: NodeId) -> Option<Stop> {
        let data = &self.sources.document.nodes.get(node)?.data;
        let style = self.style(node)?;
        let control = self.element(node).and_then(Control::of);
        // What a text area or list holds cannot be marked, but it can.
        let holds_own = matches!(control, Some(Control::TextArea | Control::List));
        let around = || self.style(self.parent(node)?);
        let selectable =
            style.selectable || holds_own && around().is_none_or(|around| around.selectable);
        if !style.visible || !selectable {
            return None;
        }
        let stop = match data {
            NodeData::Text(_) => self.shows_letters(node).then_some(Stop::Text),
            NodeData::Element(element) if element.is(Namespace::Html, "br") => Some(Stop::Break),
            NodeData::Element(element) => {
                let is_object = element.is(Namespace::Html, "img")
                    || element.is(Namespace::Html, "hr")
                    || control.is_some()
                    || self.embeds(node);
                let takes_room = || {
                    (self.is_block(node, style) || style.display == Display::Cell)
                        && self.extent(node).is_tall
                        && !self.holds_anything(node)
                };
                if is_object {
                    Some(Stop::Object)
                } else {
                    takes_room().then_some(Stop::EmptyBlock)
                }
            }
            _ => None,
        };
        stop.filter(|_| !self.is_hidden(node) && !self.is_passed_over(node))
    }

    /// Whether it is in an element that counts as a whole, such as a list. A page can make
    /// the text in there one that can be marked.
    fn is_passed_over(&self, node: NodeId) -> bool {
        let mut around = self.parent(node);
        while let Some(at) = around {
            if !self.is_entered(at) {
                return true;
            }
            around = self.parent(at);
        }
        false
    }

    fn embeds(&self, node: NodeId) -> bool {
        Embedded::of(self.sources.document, node, self.sources.base).is_some()
    }

    fn holds_anything(&self, node: NodeId) -> bool {
        let mut children = self.sources.document.nodes.children(node);
        children.any(|child| match self.element(child) {
            Some(_) => self
                .style(child)
                .is_some_and(|style| self.extent(child).is_tall || !self.is_block(child, style)),
            None => self.shows_letters(child),
        })
    }

    /// The next node after `node`, passing over what is in it unless `enters`.
    fn following(&self, node: NodeId, enters: bool) -> Option<NodeId> {
        let first = self.sources.document.nodes.get(node)?.first_child;
        first
            .filter(|_| enters)
            .or_else(|| after(self.sources.document, node))
    }

    /// Whether what is in an element is not passed over.
    fn is_entered(&self, node: NodeId) -> bool {
        match self.element(node) {
            None => true,
            Some(element) => {
                let control = Control::of(element);
                self.style(node).is_some()
                    && control.is_none_or(|control| control == Control::Button)
                    && !self.embeds(node)
            }
        }
    }

    /// The first place to stop at from a node on, that included. Also stops at a table if
    /// told so.
    fn first_stop(&self, from: NodeId, at_tables: bool) -> Option<(NodeId, Option<Stop>)> {
        let mut next = Some(from);
        while let Some(node) = next {
            let is_table = |style: &ComputedStyle| style.display.is_table();
            if at_tables && self.style(node).is_some_and(is_table) && !self.is_hidden(node) {
                return Some((node, None));
            }
            if let Some(stop) = self.stop(node) {
                return Some((node, Some(stop)));
            }
            next = self.following(node, self.is_entered(node));
        }
        None
    }

    fn start(&self, place: Place) -> Option<Start> {
        let from = match place.at {
            At::Byte(byte) if self.stop(place.node) == Some(Stop::Text) => {
                return Some(Start {
                    node: place.node,
                    byte,
                    is_apart: true,
                });
            }
            At::Byte(_) | At::End => after(self.sources.document, place.node)?,
            At::Start => place.node,
        };
        let (node, stop) = self.first_stop(from, true)?;
        Some(Start {
            node,
            byte: 0,
            is_apart: matches!(stop, Some(Stop::Text | Stop::EmptyBlock)),
        })
    }

    fn end(&self, place: Place, unit: Unit) -> Option<End> {
        let document = self.sources.document;
        let mut from = match place.at {
            At::Byte(byte) if self.stop(place.node) == Some(Stop::Text) => {
                let is_at_feed = || self.letters(place.node).next() == Some((0, '\n'));
                if (byte > 0 || is_at_feed())
                    && unit == Unit::Paragraph
                    && let Some(end) = self.after_paragraph(place.node, byte)
                {
                    return Some(end);
                }
                return Some(End {
                    node: place.node,
                    upto: match byte {
                        0 => Upto::Before,
                        byte => Upto::Byte(self.before_last_feed(place.node).min(byte)),
                    },
                });
            }
            At::Byte(_) | At::Start => before(document, place.node)?,
            At::End => {
                let mut last = place.node;
                while let Some(child) = document.nodes.get(last)?.last_child {
                    last = child;
                }
                last
            }
        };
        loop {
            if let Some(stop) = self.stop(from) {
                // White space that does not show is between the paragraph and the next.
                if stop == Stop::Text
                    && unit == Unit::Paragraph
                    && matches!(place.at, At::Byte(_))
                    && let Some(end) = self.after_paragraph(from, document.text(from)?.len())
                {
                    return Some(end);
                }
                return Some(End {
                    node: from,
                    upto: match stop {
                        Stop::Break => Upto::Before,
                        Stop::Text => Upto::Byte(self.before_last_feed(from)),
                        _ => Upto::Whole,
                    },
                });
            }
            from = before(document, from)?;
        }
    }

    /// Where the text of a node ends. A line feed that ends the last line of a block is
    /// left out: there is no place after it.
    fn before_last_feed(&self, node: NodeId) -> usize {
        let text = self.sources.document.text(node).unwrap_or_default();
        let Some((at, '\n')) = self.letters(node).last() else {
            return text.len();
        };
        let next = after(self.sources.document, node);
        let next = next.and_then(|next| self.first_stop(next, false));
        let is_last = next.is_none_or(|(next, _)| self.line_holder(next) != self.line_holder(node));
        if is_last { at } else { text.len() }
    }

    /// The block or cell whose lines a node is on.
    fn line_holder(&self, node: NodeId) -> Option<NodeId> {
        self.around(node, |at| {
            self.is_cell(at) || self.style(at).is_some_and(|style| self.is_block(at, style))
        })
    }

    /// Where a selection of whole paragraphs ends that reaches to `byte` of this text, the
    /// end of a paragraph: with the line break after it, if anything follows, but never in a
    /// cell of a table.
    fn after_paragraph(&self, node: NodeId, byte: usize) -> Option<End> {
        if self.around(node, |at| self.is_cell(at)).is_some() {
            return None;
        }
        let text = self.sources.document.text(node)?;
        let style = self.sources.styles.of(node)?;
        let feeds = style.white_space.keeps_line_feeds() && text.get(byte..)?.starts_with('\n');
        if feeds && self.letters(node).any(|(at, _)| at > byte) {
            return Some(End {
                node,
                upto: Upto::Byte(byte + 1),
            });
        }
        let next = |from| self.first_stop(after(self.sources.document, from)?, false);
        let (found, stop) = next(node)?;
        let ends_line =
            stop == Some(Stop::Break) && self.line_holder(found) == self.line_holder(node);
        if ends_line {
            let (after_break, _) = next(found)?;
            // The end of the block counts too if the line break is the last in it.
            if self.line_holder(after_break) != self.line_holder(found) {
                return Some(End {
                    node: after_break,
                    upto: Upto::Before,
                });
            }
        }
        let is_whole = ends_line || stop == Some(Stop::EmptyBlock);
        let upto = if is_whole { Upto::Whole } else { Upto::Before };
        Some(End { node: found, upto })
    }

    /// The nearest element around a node that is such a one.
    fn around(&self, node: NodeId, is: impl Fn(NodeId) -> bool) -> Option<NodeId> {
        let mut next = self.parent(node);
        while let Some(at) = next.filter(|&at| !is(at)) {
            next = self.parent(at);
        }
        next
    }
}

/// Writes the text of a selection down.
struct Writer<'a> {
    page: &'a Shown<'a>,
    text: String,
    /// What it ends with, before soft hyphens were left out. `None` at its start, and after
    /// a picture or control, after which a line or cell starts anew.
    last: Option<char>,
    /// Something was written, or left out for having no text.
    has_begun: bool,
    /// There was text of the page's own.
    had_text: bool,
    /// See [`Start::is_apart`].
    is_apart: bool,
    /// The elements being read that cut all they hold, or stand outside such a one.
    cuts: Vec<(NodeId, bool)>,
}

impl<'a> Writer<'a> {
    fn new(page: &'a Shown<'a>, start: &Start) -> Writer<'a> {
        let mut writer = Writer {
            page,
            text: String::new(),
            last: None,
            has_begun: false,
            had_text: false,
            is_apart: start.is_apart,
            cuts: Vec::new(),
        };
        let mut around = Vec::new();
        let mut next = page.parent(start.node);
        while let Some(at) = next {
            around.push(at);
            next = page.parent(at);
        }
        for at in around.into_iter().rev() {
            writer.open(at);
        }
        writer
    }

    fn write(mut self, start: &Start, end: &End) -> Result<String, TooLong> {
        let document = self.page.sources.document;
        let mut at = start.node;
        loop {
            let is_end = at == end.node;
            if is_end && end.upto == Upto::Before {
                break;
            }
            let from = if at == start.node { start.byte } else { 0 };
            let to = match end.upto {
                Upto::Byte(byte) if is_end => byte,
                _ => usize::MAX,
            };
            self.node(at, from, to, is_end);
            if self.text.len() > MAX_COPIED {
                return Err(TooLong);
            }
            if is_end {
                break;
            }
            let Some(node) = document.nodes.get(at) else {
                break;
            };
            if let Some(first) = node.first_child.filter(|_| self.page.is_entered(at)) {
                self.open(at);
                at = first;
                continue;
            }
            let mut next = node.next_sibling;
            while next.is_none() {
                let Some(parent) = self.page.parent(at) else {
                    return Ok(self.text);
                };
                at = parent;
                self.leave(at);
                next = document.nodes.get(at).and_then(|node| node.next_sibling);
            }
            let Some(next) = next else { break };
            at = next;
        }
        Ok(self.text)
    }

    /// What is in an element comes next.
    fn open(&mut self, node: NodeId) {
        let is_out = self
            .page
            .style(node)
            .is_some_and(|style| matches!(style.position, Position::Absolute | Position::Fixed));
        let is_cut = self.is_cut();
        if self.page.extent(node).cuts_all {
            self.cuts.push((node, true));
        } else if is_cut && is_out {
            self.cuts.push((node, false));
        }
    }

    /// Nothing of what is read now can be seen.
    fn is_cut(&self) -> bool {
        self.cuts.last().is_some_and(|&(_, is_cut)| is_cut)
    }

    fn push(&mut self, letter: char) {
        self.last = Some(letter);
        self.has_begun = true;
        match letter {
            '\u{AD}' => {}
            '\u{A0}' => self.text.push(' '),
            letter => self.text.push(letter),
        }
    }

    fn push_all(&mut self, text: &str) {
        text.chars().for_each(|letter| self.push(letter));
    }

    /// Starts a line or cell with this, unless a line has just started or the text begins
    /// in it.
    fn set_apart(&mut self, with: char) {
        if self.last != Some('\n') && (self.has_begun || self.is_apart) {
            self.push(with);
        }
    }

    /// `is_end` is whether nothing comes after it.
    fn node(&mut self, node: NodeId, from: usize, to: usize, is_end: bool) {
        let page = self.page;
        let Some(style) = page.style(node) else {
            return;
        };
        let Some(element) = page.element(node) else {
            if style.selectable && page.shows_letters(node) {
                self.had_text = true;
                if style.visible && !self.is_cut() {
                    let letters = page.letters(node);
                    letters
                        .skip_while(|&(at, _)| at < from)
                        .take_while(|&(at, _)| at < to)
                        .for_each(|(_, letter)| self.push(letter));
                }
            }
            return;
        };
        let control = Control::of(element);
        if let Some(control) = control
            && let Control::Field | Control::Password | Control::TextArea | Control::DropDown =
                control
        {
            return self.field(node, element, control, style, is_end);
        }
        if !style.selectable {
            return;
        }
        let shows = style.visible && !self.is_cut();
        if element.is(Namespace::Html, "br") {
            self.push('\n');
        } else if control == Some(Control::Push) {
            // Its words are not copied, and a line or cell goes on after it.
            self.has_begun = true;
        } else if control.is_some() || stands_alone(element) || page.embeds(node) {
            if !shows {
                return;
            }
            self.has_begun = true;
            self.last = None;
            let document = page.sources.document;
            match control {
                Some(Control::List) => self.push_all(&controls::options_text(document, node)),
                Some(control @ Control::File) => {
                    let label = control.label(document, node, element);
                    self.push_all(&label.map(|label| label.text).unwrap_or_default());
                }
                None if is_picture(element) => {
                    // A button without words says what it does.
                    let is_button = !element.is(Namespace::Html, "img");
                    let button = || element.attribute("value").or(Some("Submit"));
                    let words = picture_text(element);
                    let words = words.or_else(|| button().filter(|_| is_button));
                    self.push_all(words.unwrap_or_default());
                }
                _ => {}
            }
        } else if style.display == Display::Cell {
            if self.follows_cell(node) {
                self.set_apart('\t');
            }
        } else if page.is_block(node, style) {
            self.set_apart('\n');
        } else if style.display == Display::InlineTable {
            self.set_apart(' ');
        }
    }

    /// A form field holds a line of its own.
    fn field(
        &mut self,
        node: NodeId,
        element: &Element,
        control: Control,
        style: &ComputedStyle,
        is_end: bool,
    ) {
        match control {
            // Its box starts a line even where one has just started.
            Control::DropDown => self.push('\n'),
            _ => self.set_apart('\n'),
        }
        let document = self.page.sources.document;
        let label = control.label(document, node, element);
        let text = match &label {
            Some(label) => label.text.to_string(),
            None => controls::typed_text(document, node),
        };
        if style.visible && !self.is_cut() {
            self.had_text |= !text.is_empty();
            self.push_all(&text);
        }
        // A last line that is empty, as the cursor could be there.
        if control == Control::TextArea && (text.is_empty() || text.ends_with('\n')) {
            self.push('\n');
        }
        let nodes = &document.nodes;
        let has_next = nodes
            .get(node)
            .is_some_and(|node| node.next_sibling.is_some());
        if self.has_begun && self.last != Some('\n') && (has_next || !is_end) {
            self.push('\n');
        }
    }

    /// Whether there is a cell before this one in its row.
    fn follows_cell(&self, node: NodeId) -> bool {
        let previous = |node| {
            let nodes = &self.page.sources.document.nodes;
            nodes.get(node).and_then(|node| node.previous_sibling)
        };
        let mut next = previous(node);
        while let Some(at) = next {
            if self.page.is_cell(at) {
                return true;
            }
            next = previous(at);
        }
        false
    }

    /// All in an element was read.
    fn leave(&mut self, node: NodeId) {
        self.cuts.pop_if(|&mut (of, _)| of == node);
        let Some(style) = self.page.style(node).filter(|_| self.has_begun) else {
            return;
        };
        if self.had_text && self.page.is_block(node, style) && !self.page.joins_next(node) {
            if self.last != Some('\n') {
                self.push('\n');
            }
            if self.page.is_html(node, "p") {
                self.push('\n');
            }
        } else if style.display == Display::InlineTable {
            self.push(' ');
        }
    }
}

fn is_block_level(display: Display) -> bool {
    let is_block = matches!(
        display,
        Display::Block
            | Display::FlowRoot
            | Display::ListItem
            | Display::Flex
            | Display::Grid
            | Display::Table
            | Display::Row
            | Display::Caption
    );
    is_block || display.is_row_group()
}

/// Elements that Edge takes for a thing on the line like a picture, although some hold
/// text: no new line stands before them.
fn stands_alone(element: &Element) -> bool {
    const NAMES: [&str; 3] = ["fieldset", "legend", "output"];
    let is_named = element.namespace == Namespace::Html && NAMES.contains(&element.name.as_str());
    is_named || is_picture(element)
}
