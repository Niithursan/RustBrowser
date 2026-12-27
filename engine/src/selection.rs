//! What a person marked of a page with the pointer or the keyboard, and which
//! letter, word or paragraph is at a point.
//!
//! The rules follow Edge on Windows, measured with real pointer input. A selection
//! goes by the order of the HTML, not by where things are on the screen, and is
//! kept as places in the page's nodes, so that it survives a new layout.

use crate::bars::{ACROSS, DOWN};
use crate::controls::Control;
use crate::copying::{self, TooLong};
use crate::dom::{Document, Namespace, Node, NodeData, NodeId};
use crate::flow::Source;
use crate::layout::columns::Spread;
use crate::layout::{BlockBox, LayoutTree};
use crate::lines::{Line, Piece, TextPiece};
use crate::planes::{Plane, Positions};
use crate::style::{Color, ComputedStyle, Display, Position, Styles};
use crate::{Event, Page, lookup};
use icu_segmenter::{WordSegmenter, options::WordBreakInvariantOptions};
use std::ops::Range;
use std::time::{Duration, Instant};

/// How much of a paragraph is looked at on each side of a place for the word there, in
/// bytes. A page can have a word of any length, and the pointer moves often.
const NEAR: usize = 2000;

/// The highlight, in one light blue, or grey while the page does not have the keyboard.
/// Both let through what is behind them, so that light text on a dark page stays
/// readable; these are what they look like on white.
const ACTIVE: Color = over_white([180, 213, 254], 75);
const INACTIVE: Color = over_white([200, 200, 200], 110);

/// The colour that at this opacity looks like `seen` on white.
const fn over_white(seen: [u8; 3], a: u8) -> Color {
    const fn under(seen: u8, a: u8) -> u8 {
        255 - ((255 - seen as u32) * 255 / a as u32) as u8
    }
    Color {
        r: under(seen[0], a),
        g: under(seen[1], a),
        b: under(seen[2], a),
        a,
    }
}

/// How far the pointer moves with the button down on a link before that is a drag, which
/// marks its text, and no longer a click: this many pixels, of the page or of the screen,
/// whichever is more.
const DRAG: f32 = 4.0;
/// How much further than the pointer is past the edge a drag scrolls, in screen pixels.
const PAST_EDGE: f32 = 4.0;

/// A place between two letters of the page's text, or before or after what a node holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub node: NodeId,
    pub at: At,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Start,
    /// This byte of the node's text.
    Byte(usize),
    End,
}

impl Place {
    fn start(node: NodeId) -> Place {
        Place {
            node,
            at: At::Start,
        }
    }

    fn end(node: NodeId) -> Place {
        Place { node, at: At::End }
    }

    fn byte(node: NodeId, at: usize) -> Place {
        Place {
            node,
            at: At::Byte(at),
        }
    }
}

/// Places that can be compared: how many nodes come before in the page, and the byte.
pub type Spot = (u32, usize);

/// Where each node stands in the page, by its slot: counted from 1.
#[derive(Debug)]
pub struct Order(Vec<u32>);

impl Order {
    pub fn of(document: &Document) -> Order {
        let mut order = vec![0; document.nodes.len()];
        let mut count = 0;
        let mut next = Some(document.root);
        while let Some(id) = next {
            let Some(node) = document.nodes.get(id) else {
                break;
            };
            count += 1;
            if let Some(place) = order.get_mut(id.index()) {
                *place = count;
            }
            next = node.first_child.or_else(|| after(document, id));
        }
        Order(order)
    }

    pub fn number(&self, node: NodeId) -> Option<u32> {
        self.0.get(node.index()).copied().filter(|&at| at > 0)
    }

    fn key(&self, document: &Document, place: Place) -> Option<Spot> {
        let mut node = place.node;
        document.nodes.get(node)?;
        let at = match place.at {
            At::Start => 0,
            At::Byte(at) => at,
            At::End => {
                while let Some(last) = document.nodes.get(node)?.last_child {
                    node = last;
                }
                usize::MAX
            }
        };
        Some((self.number(node)?, at))
    }
}

/// The last node that starts before a node.
pub fn before(document: &Document, id: NodeId) -> Option<NodeId> {
    let node = document.nodes.get(id)?;
    let Some(mut last) = node.previous_sibling else {
        return node.parent;
    };
    while let Some(child) = document.nodes.get(last)?.last_child {
        last = child;
    }
    Some(last)
}

/// The first node after a node and all it holds.
pub fn after(document: &Document, id: NodeId) -> Option<NodeId> {
    let mut node = document.nodes.get(id)?;
    loop {
        if node.next_sibling.is_some() {
            return node.next_sibling;
        }
        node = document.nodes.get(node.parent?)?;
    }
}

/// How much one step of the pointer marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Letter,
    Word,
    Paragraph,
}

impl Unit {
    /// By how often the button went down at the same point in a short time.
    pub fn of_clicks(clicks: u8) -> Unit {
        match clicks {
            0 | 1 => Unit::Letter,
            2 => Unit::Word,
            _ => Unit::Paragraph,
        }
    }
}

/// From the letter, word or paragraph it began with to the one it reaches, both
/// included, whichever comes first in the page.
#[derive(Clone, Copy, Debug)]
pub struct Selection {
    unit: Unit,
    first: [Place; 2],
    last: [Place; 2],
}

impl Selection {
    /// The whole page, as it is now: what is added later is not in it.
    pub fn all(document: &Document) -> Selection {
        let mut last = document.root;
        while let Some(child) = document.nodes.get(last).and_then(|node| node.last_child) {
            last = child;
        }
        let end = match document.text(last) {
            Some(text) => Place::byte(last, text.len()),
            None => Place::end(last),
        };
        Selection {
            unit: Unit::Letter,
            first: [Place::start(document.root); 2],
            last: [end; 2],
        }
    }

    /// The text from a byte of a node's text to one of another, or of the same.
    pub fn between(start: (NodeId, usize), end: (NodeId, usize)) -> Selection {
        Selection {
            unit: Unit::Letter,
            first: [Place::byte(start.0, start.1); 2],
            last: [Place::byte(end.0, end.1); 2],
        }
    }

    pub fn unit(&self) -> Unit {
        self.unit
    }

    /// Where it starts and ends, as [`Selection::ends`].
    pub fn places(&self, document: &Document, order: &Order) -> Option<[Place; 2]> {
        let [start, end] = self.ends(document, order)?;
        let places = [self.first, self.last].concat();
        let at = |spot| {
            let is_there = |place: &&Place| order.key(document, **place) == Some(spot);
            places.iter().find(is_there).copied()
        };
        Some([at(start)?, at(end)?])
    }

    /// Where it starts and ends. `None` if it marks nothing, or a node is gone.
    pub fn ends(&self, document: &Document, order: &Order) -> Option<[Spot; 2]> {
        let key = |place| order.key(document, place);
        let [first, last] = [self.first, self.last].map(|ends| ends.map(key));
        let start = first[0]?.min(last[0]?);
        let end = first[1]?.max(last[1]?);
        (start < end).then_some([start, end])
    }
}

/// What is marked, for drawing it.
pub struct Marked<'a> {
    pub ends: [Spot; 2],
    pub order: &'a Order,
    pub styles: &'a Styles,
}

impl Marked<'_> {
    /// The bytes marked in the text of a node, also past its end. `None` if there are
    /// none, or its text does not show or cannot be marked.
    pub fn part(&self, node: NodeId) -> Option<Range<usize>> {
        let number = self.order.number(node)?;
        let [(first, start), (last, end)] = self.ends;
        let style = self.styles.of(node)?;
        if !(first..=last).contains(&number) || !style.selectable || !style.visible {
            return None;
        }
        let start = if number == first { start } else { 0 };
        let end = if number == last { end } else { usize::MAX };
        (start < end).then_some(start..end)
    }
}

/// How far from the left edge of a piece of text its marked `part` starts and ends, by
/// its `letters` and its `width`. A letter is marked if its first byte is.
pub fn extent(letters: &[(usize, f32)], width: f32, part: &Range<usize>) -> Option<[f32; 2]> {
    let edge = |byte: usize| {
        let at = letters.partition_point(|&(start, _)| start < byte);
        letters.get(at).map_or(width, |&(_, x)| x)
    };
    let [from, to] = [edge(part.start), edge(part.end)];
    (from < to).then_some([from, to])
}

/// What pressing the button on a node does to the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pressing {
    /// It starts a new one.
    Starts,
    /// It takes the old one away: in a form field, whose text cannot be marked.
    Clears,
    /// The old one stays: on a picture, another form control or text that cannot be
    /// marked.
    Keeps,
}

fn pressing_on(document: &Document, styles: &Styles, node: NodeId) -> Pressing {
    let mut next = Some(node);
    while let Some(id) = next {
        let Some(node) = document.nodes.get(id) else {
            break;
        };
        if let Some(element) = node.element() {
            match Control::of(element) {
                Some(Control::Field | Control::Password | Control::TextArea) => {
                    return Pressing::Clears;
                }
                Some(_) => return Pressing::Keeps,
                None if element.is(Namespace::Html, "img") => return Pressing::Keeps,
                None => {}
            }
        }
        next = node.parent;
    }
    if styles.of(node).is_none_or(|style| style.selectable) {
        Pressing::Starts
    } else {
        Pressing::Keeps
    }
}

/// A page to find places in.
pub struct Places<'a> {
    pub document: &'a Document,
    pub styles: &'a Styles,
    pub tree: &'a LayoutTree,
    /// Where everything is in the page area.
    pub positions: Positions<'a>,
}

/// The nearest place to a point.
#[derive(Clone, Copy)]
struct Nearest {
    place: Place,
    /// It is at the end of a line, so it belongs to the letter before it.
    ends_line: bool,
    /// It stands for an empty line before it, which has no word or paragraph.
    after_empty_line: bool,
}

impl Nearest {
    fn at(place: Place) -> Nearest {
        Nearest {
            place,
            ends_line: false,
            after_empty_line: false,
        }
    }
}

/// Where to go on looking for a point.
#[derive(Clone, Copy)]
enum Next<'a> {
    Box(usize),
    Line(&'a Line),
}

/// Points before and after everything in a box.
const BEFORE: (f32, f32) = (-1e6, -1e6);
const AFTER: (f32, f32) = (1e6, 1e6);

/// The left and right edge of what is on a line, from the box it is in.
fn ends(line: &Line, boxes: &[BlockBox]) -> (f32, f32) {
    let ends = line.pieces.iter().map(|piece| match piece {
        Piece::Text(text) => (text.x, text.width),
        Piece::Inline(shape) => (shape.x, shape.width),
        Piece::Block { index, x, .. } => (*x, boxes.get(*index).map_or(0.0, |b| b.width)),
    });
    let ends = ends.map(|(x, width)| (x, x + width));
    let ends = ends.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
    let (left, right) = ends.unwrap_or_default();
    (line.x + left, line.x + right)
}

impl Places<'_> {
    /// A selection that begins at a point of the page area.
    pub fn select(&self, unit: Unit, holder: usize, point: (f32, f32)) -> Selection {
        let nearest = self.nearest(holder, point);
        Selection {
            unit,
            first: self.unit(unit, nearest, false),
            // As in Edge on Windows, until the pointer moves.
            last: self.unit(unit, nearest, true),
        }
    }

    /// The selection, reaching to a point.
    pub fn extend(&self, selection: Selection, holder: usize, point: (f32, f32)) -> Selection {
        Selection {
            last: self.unit(selection.unit, self.nearest(holder, point), false),
            ..selection
        }
    }

    /// What is at a place; a word also with the spaces after it.
    fn unit(&self, unit: Unit, nearest: Nearest, with_spaces: bool) -> [Place; 2] {
        let whole = match unit {
            _ if nearest.after_empty_line => None,
            Unit::Letter => None,
            Unit::Word => {
                let place = self.last_text(nearest.place);
                self.word(Nearest { place, ..nearest }, with_spaces)
            }
            Unit::Paragraph => self.paragraph(self.last_text(nearest.place)),
        };
        whole.unwrap_or([nearest.place; 2])
    }

    /// The end of the last text in an element, for the place after it: beside a table.
    fn last_text(&self, place: Place) -> Place {
        let mut node = place.node;
        while place.at == At::End
            && let Some(last) = self
                .document
                .nodes
                .get(node)
                .and_then(|node| node.last_child)
        {
            node = last;
        }
        let shows = |id| self.styles.of(id).is_some_and(|style| style.visible);
        let mut next = Some(node);
        while place.at == At::End
            && let Some(id) = next
            && id != place.node
        {
            if let Some(text) = self.document.text(id)
                && shows(id)
                && !text.trim().is_empty()
            {
                return Place::byte(id, text.trim_end().len());
            }
            next = before(self.document, id);
        }
        place
    }

    /// The place in or beside the text of a box, or the boxes in it, that is nearest to a
    /// point of the page area.
    fn nearest(&self, holder: usize, (mut x, mut y): (f32, f32)) -> Nearest {
        let mut at = holder;
        let mut plane = None;
        // A box comes after its parent, so this ends.
        while let Some(block) = self.tree.boxes.get(at) {
            (x, y) = (x - block.x, y - block.y);
            if at == 0 {
                break;
            }
            let around = || self.tree.scroll_box_at(block.parent).map(Plane::inside);
            let own = || block.fixed.then_some(Plane::FIXED).or_else(around);
            plane = plane.or_else(own);
            at = block.parent;
        }
        (x, y) = self.positions.on(plane.unwrap_or(Plane::PAGE), (x, y));
        let mut at = holder;
        let mut nearest = Place::start(self.document.root);
        let mut after_empty_line = false;
        while let Some(block) = self.tree.boxes.get(at) {
            nearest = if x < block.width / 2.0 {
                Place::start(block.node)
            } else {
                Place::end(block.node)
            };
            if let Some(number) = self.tree.scroll_box_at(at) {
                (x, y) = self.positions.inside(number, (x, y));
            }
            let next = self.next(block, (x, y));
            after_empty_line |= next.is_some_and(|(_, point)| point == BEFORE);
            let next = match next {
                Some((Next::Line(line), point)) => match self.on_line(line, point.0) {
                    Some(Piece::Text(piece)) => {
                        let from = point.0 - line.x - piece.x;
                        let found = self.in_text(line, piece, from);
                        return Nearest {
                            after_empty_line,
                            ..found.unwrap_or(Nearest::at(nearest))
                        };
                    }
                    Some(Piece::Block { index, .. }) => {
                        let inner = self.tree.boxes.get(*index);
                        let is_below =
                            inner.is_some_and(|b| point.0 >= b.x && point.1 >= b.y + b.height);
                        (x, y) = if is_below { AFTER } else { point };
                        Some(*index)
                    }
                    _ => None,
                },
                Some((Next::Box(index), point)) => {
                    (x, y) = point;
                    Some(index)
                }
                None => None,
            };
            let Some((index, inner)) = next.and_then(|i| Some((i, self.tree.boxes.get(i)?))) else {
                break;
            };
            (x, y) = (x - inner.x, y - inner.y);
            at = index;
        }
        Nearest::at(nearest)
    }

    fn style(&self, block: &BlockBox) -> Option<&ComputedStyle> {
        match block.pseudo {
            None => self.styles.of(block.node),
            Some(pseudo) => self.styles.of_pseudo(block.node, pseudo),
        }
    }

    /// The child or line of a box in which the place nearest to a point is, and the point to
    /// go on with. `None` if there is none, or the place is before or after the box.
    fn next<'a>(
        &'a self,
        block: &'a BlockBox,
        point: (f32, f32),
    ) -> Option<(Next<'a>, (f32, f32))> {
        let (x, y) = point;
        let children = block.children.iter().filter_map(|&index| {
            let child = self.tree.boxes.get(index)?;
            let out =
                |s: &ComputedStyle| matches!(s.position, Position::Absolute | Position::Fixed);
            let in_flow = !child.floats && !self.style(child).is_some_and(out);
            Some((index, child, in_flow && child.visible && child.height > 0.0))
        });
        let display = self.style(block).map_or(Display::Block, |s| s.display);
        let is_inside = (0.0..=block.width).contains(&x) && (0.0..=block.height).contains(&y);
        if display.is_table() && !is_inside {
            return None;
        }
        if display.places_children() {
            let past =
                |at: f32, from: f32, length: f32| (from - at).max(at - from - length).max(0.0);
            let far = |child: &BlockBox| {
                let across = past(x, child.x, child.width);
                across.hypot(past(y, child.y, child.height))
            };
            let children = children.filter(|&(_, _, counts)| counts);
            let nearest = children.min_by(|(_, a, _), (_, b, _)| far(a).total_cmp(&far(b)));
            return nearest.map(|(index, _, _)| (Next::Box(index), point));
        }
        let column = self.nearest_column(block, x);
        let is_near = |left: f32, width: f32| {
            column.is_none_or(|(spread, column)| spread.of(left, width) == column)
        };
        // The first that ends below the point, or else the last. On a line with nothing but a
        // `<br>` it is before the next, or after the last. Lines of generated text are passed over.
        let mut last = None;
        let mut on_empty_line = false;
        let mut look = |next, bottom: f32, has_places: bool| {
            if !has_places {
                on_empty_line |= y < bottom;
                return None;
            }
            last = Some(next);
            if on_empty_line {
                Some((next, BEFORE))
            } else {
                (y < bottom).then_some((next, point))
            }
        };
        let mut lines = block.lines.iter().peekable();
        let in_line = |line: &'a Line, look: &mut dyn FnMut(_, _, _) -> Option<_>| {
            let has_places = line.pieces.iter().any(is_place);
            let is_empty = line
                .pieces
                .iter()
                .all(|piece| matches!(piece, Piece::Inline(_)));
            let (left, right) = ends(line, &self.tree.boxes);
            if (!has_places && !is_empty) || !is_near(left, right - left) {
                return None;
            }
            look(Next::Line(line), line.y + line.height, has_places)
        };
        for (count, (index, child, counts)) in children.enumerate() {
            while let Some(line) = lines.next_if(|line| line.after <= count) {
                if let Some(found) = in_line(line, &mut look) {
                    return Some(found);
                }
            }
            let mut parts = child.parts().filter(|_| counts);
            if let Some(part) = parts.find(|part| is_near(child.x + part.x, child.width))
                && let Some(found) = look(Next::Box(index), child.y + part.y + part.to, true)
            {
                return Some(found);
            }
        }
        for line in lines {
            if let Some(found) = in_line(line, &mut look) {
                return Some(found);
            }
        }
        Some((last?, if on_empty_line { AFTER } else { point }))
    }

    /// Of the columns that hold the contents of a box, the nearest to a place that has any
    /// in it, by its number.
    fn nearest_column(&self, block: &BlockBox, x: f32) -> Option<(Spread, usize)> {
        let spread = block.spread()?;
        let wanted = spread.nearest(x);
        let children = block.children.iter().filter_map(|&at| {
            let child = self.tree.boxes.get(at)?;
            (child.visible && !child.floats && child.height > 0.0).then_some(child)
        });
        let children = children.flat_map(|child| {
            let parts = child.parts();
            parts.map(|part| spread.of(child.x + part.x, child.width))
        });
        let lines = block.lines.iter();
        let lines = lines.filter(|line| line.pieces.iter().any(is_place));
        let lines = lines.map(|line| {
            let (left, right) = ends(line, &self.tree.boxes);
            spread.of(left, right - left)
        });
        let nearest = children.chain(lines);
        let nearest = nearest.min_by_key(|column| column.abs_diff(wanted))?;
        Some((spread, nearest))
    }

    /// The piece of a line nearest to a point, by how far from its box that is.
    fn on_line<'a>(&self, line: &'a Line, x: f32) -> Option<&'a Piece> {
        let x = x - line.x;
        let past = |piece: &Piece| {
            let (left, width) = match piece {
                Piece::Text(text) => (text.x, text.width),
                Piece::Block { index, x, .. } => {
                    (*x, self.tree.boxes.get(*index).map_or(0.0, |b| b.width))
                }
                Piece::Inline(_) => return f32::INFINITY,
            };
            (left - x).max(x - left - width).max(0.0)
        };
        let places = line.pieces.iter().filter(|piece| is_place(piece));
        places.min_by(|a, b| past(a).total_cmp(&past(b)))
    }

    fn in_text(&self, line: &Line, piece: &TextPiece, x: f32) -> Option<Nearest> {
        let at = lookup::position(piece, x)?;
        let is_last = |other: &Piece| match other {
            Piece::Text(other) => other.x <= piece.x,
            Piece::Block { x, .. } => *x <= piece.x,
            Piece::Inline(_) => true,
        };
        Some(Nearest {
            place: Place::byte(piece.node, at),
            after_empty_line: false,
            ends_line: at == piece.range.end
                && line
                    .pieces
                    .iter()
                    .filter(|other| is_place(other))
                    .all(is_last),
        })
    }

    /// The word at a place, or the spaces there. `None` at the end of a paragraph, but for
    /// the last of the page, where it is the last word.
    fn word(&self, nearest: Nearest, with_spaces: bool) -> Option<[Place; 2]> {
        let Nearest {
            place, ends_line, ..
        } = nearest;
        let near = Near::of(self, place)?;
        let text = near.text.as_str();
        let rest = &text[near.at..];
        let is_over = if near.collapses {
            rest.trim().is_empty()
        } else {
            rest.is_empty()
        };
        let ends_paragraph = is_over && near.whole;
        if ends_paragraph && self.has_text_after(place.node) {
            return None;
        }
        let at = if ends_paragraph || ends_line || rest.is_empty() {
            let before = text[..near.at].trim_end();
            before.char_indices().next_back()?.0
        } else {
            near.at
        };
        let spaces = |from: usize| {
            let rest = &text[from..];
            from + (rest.len() - rest.trim_start().len())
        };
        if spaces(at) > at {
            let start = text[..at].trim_end().len();
            return Some([near.place(start, false), near.place(spaces(at), true)]);
        }
        let start = text[..at].rfind(char::is_whitespace).map_or(0, |space| {
            space + text[space..].chars().next().map_or(0, char::len_utf8)
        });
        let end = text[at..].find(char::is_whitespace);
        let end = end.map_or(text.len(), |space| at + space);
        let word = word_in(&text[start..end], at - start);
        let (from, to) = (start + word.start, start + word.end);
        let to = if with_spaces { spaces(to) } else { to };
        Some([near.place(from, false), near.place(to, true)])
    }

    /// Whether the page has text that shows after the paragraph of a node.
    fn has_text_after(&self, mut node: NodeId) -> bool {
        let mut has_left = false;
        while let Some(next) = self.next_text(node, true) {
            has_left |= next.ends_paragraph;
            let text = self.document.text(next.node).unwrap_or_default();
            if has_left && !text.trim().is_empty() {
                return true;
            }
            node = next.node;
        }
        false
    }

    /// The paragraph around a place: up to the next block, forced line break or, as in
    /// Edge, text that cannot be marked.
    fn paragraph(&self, place: Place) -> Option<[Place; 2]> {
        let At::Byte(at) = place.at else {
            return None;
        };
        let mut ends = [place; 2];
        for (end, forward) in ends.iter_mut().zip([false, true]) {
            let (mut node, mut from) = (place.node, Some(at));
            loop {
                let (text, stops) = self.up_to_line_end(node, from, forward)?;
                *end = Place::byte(node, if forward { text.end } else { text.start });
                let next = self.next_text(node, forward).filter(|_| !stops);
                match next.filter(|next| next.selectable && !next.ends_paragraph) {
                    Some(next) => (node, from) = (next.node, None),
                    None => break,
                }
            }
        }
        Some(ends)
    }

    /// The text of a node in one direction from a byte, or from its near end, and whether
    /// a line feed that ends a line stops it.
    fn up_to_line_end(
        &self,
        node: NodeId,
        from: Option<usize>,
        forward: bool,
    ) -> Option<(Range<usize>, bool)> {
        let text = self.document.text(node)?;
        let ends_lines = self.styles.of(node)?.white_space.keeps_line_feeds();
        let feed = |text: &str| match (ends_lines, forward) {
            (false, _) => None,
            (true, true) => text.find('\n'),
            (true, false) => text.rfind('\n'),
        };
        if forward {
            let from = from.unwrap_or(0);
            let feed = feed(text.get(from..)?);
            let end = feed.map_or(text.len(), |feed| from + feed);
            Some((from..end, feed.is_some()))
        } else {
            let to = from.unwrap_or(text.len());
            let feed = feed(text.get(..to)?);
            Some((feed.map_or(0, |feed| feed + 1)..to, feed.is_some()))
        }
    }

    /// The next text of the page in one direction that shows.
    fn next_text(&self, from: NodeId, forward: bool) -> Option<NextText> {
        let sides = |node: &Node| {
            if forward {
                (node.first_child, node.next_sibling)
            } else {
                (node.last_child, node.previous_sibling)
            }
        };
        let (mut ends_word, mut ends_paragraph) = (false, false);
        let (mut at, mut enters) = (from, false);
        loop {
            let mut node = self.document.nodes.get(at)?;
            let (inner, mut next) = sides(node);
            if enters && inner.is_some() {
                next = inner;
            }
            while next.is_none() {
                at = node.parent?;
                node = self.document.nodes.get(at)?;
                ends_paragraph |= self.is_apart(at, node);
                next = sides(node).1;
            }
            at = next?;
            let node = self.document.nodes.get(at)?;
            let style = self.styles.of(at);
            if let NodeData::Text(_) = node.data
                && let Some(style) = style.filter(|style| style.visible)
            {
                return Some(NextText {
                    node: at,
                    selectable: style.selectable,
                    ends_word,
                    ends_paragraph,
                });
            }
            enters = node.element().is_some() && style.is_some_and(|s| s.display != Display::None);
            if enters {
                ends_paragraph |= self.is_apart(at, node);
                ends_word |= node.element().is_some_and(|e| e.is(Namespace::Html, "img"));
            }
        }
    }

    /// Whether an element stands apart from the text around it.
    fn is_apart(&self, id: NodeId, node: &Node) -> bool {
        let is_block = |style: &ComputedStyle| {
            !matches!(
                style.display,
                Display::Inline
                    | Display::InlineBlock
                    | Display::InlineFlex
                    | Display::InlineGrid
                    | Display::InlineTable
                    | Display::None
            )
        };
        let ends_line = node.element().is_some_and(|e| e.is(Namespace::Html, "br"));
        ends_line || self.styles.of(id).is_some_and(is_block)
    }
}

/// The next text of the page, and what is between it and where the search began.
struct NextText {
    node: NodeId,
    selectable: bool,
    /// There is a picture.
    ends_word: bool,
    /// There is the edge of a block or a forced line break.
    ends_paragraph: bool,
}

/// The text of a paragraph near a place, without what cannot be marked.
struct Near {
    text: String,
    /// Where each node's part starts in `text`, the node, and the byte of it that is.
    parts: Vec<(usize, NodeId, usize)>,
    /// The place, in `text`.
    at: usize,
    /// It reaches to the end of the paragraph.
    whole: bool,
    /// Runs of spaces show as one, and none at the end of a line.
    collapses: bool,
}

impl Near {
    fn of(places: &Places<'_>, place: Place) -> Option<Near> {
        let At::Byte(at) = place.at else {
            return None;
        };
        // What comes before, the nearest first, and then what comes after.
        let (mut before, mut parts) = (Vec::new(), Vec::new());
        let mut whole = false;
        for forward in [false, true] {
            let (mut node, mut from, mut room) = (place.node, Some(at), NEAR);
            loop {
                let text = places.document.text(node)?;
                let (mut range, stops) = places.up_to_line_end(node, from, forward)?;
                let is_cut = range.len() > room;
                if is_cut && forward {
                    range.end = text.floor_char_boundary(range.start + room);
                } else if is_cut {
                    range.start = text.ceil_char_boundary(range.end - room);
                }
                room -= range.len().min(room);
                let side = if forward { &mut parts } else { &mut before };
                side.push((node, range));
                if stops || is_cut {
                    whole = forward && !is_cut;
                    break;
                }
                let mut next = places.next_text(node, forward);
                while let Some(skipped) = &next
                    && !skipped.selectable
                {
                    let further = places.next_text(skipped.node, forward);
                    next = further.map(|further| NextText {
                        ends_word: further.ends_word || skipped.ends_word,
                        ends_paragraph: further.ends_paragraph || skipped.ends_paragraph,
                        ..further
                    });
                }
                match next.filter(|next| !next.ends_word && !next.ends_paragraph) {
                    Some(next) => (node, from) = (next.node, None),
                    None => {
                        whole = forward;
                        break;
                    }
                }
            }
        }
        let style = places.styles.of(place.node)?;
        let mut near = Near {
            text: String::new(),
            parts: Vec::new(),
            at: before.iter().map(|(_, range)| range.len()).sum(),
            whole,
            collapses: style.white_space.collapses(),
        };
        for (node, range) in before.into_iter().rev().chain(parts) {
            near.parts.push((near.text.len(), node, range.start));
            near.text += places.document.text(node)?.get(range)?;
        }
        Some(near)
    }

    /// The place at a byte of `text`. Between two nodes it is in the one that a selection
    /// with this end holds something of.
    fn place(&self, at: usize, is_end: bool) -> Place {
        let before = |&(start, _, _): &(usize, NodeId, usize)| {
            if is_end { start < at } else { start <= at }
        };
        let part = self.parts.partition_point(before).saturating_sub(1);
        let (start, node, from) = self.parts[part];
        Place::byte(node, from + (at - start))
    }
}

/// The word that the letter at a byte of `text` is in, which has no spaces.
fn word_in(text: &str, at: usize) -> Range<usize> {
    let segmenter =
        WordSegmenter::new_for_non_complex_scripts(WordBreakInvariantOptions::default());
    let mut start = 0;
    for end in segmenter.segment_str(text) {
        if end <= at {
            start = end;
            continue;
        }
        let word = &text[start..end];
        // Unlike the Unicode rules, Edge keeps these together only between digits.
        let parts = word.char_indices().flat_map(|(at, letter)| {
            let is_digit = |letter: Option<char>| letter.is_some_and(|l| l.is_ascii_digit());
            let between_digits = is_digit(word[..at].chars().next_back())
                && is_digit(word[at + letter.len_utf8()..].chars().next());
            let splits = matches!(letter, '.' | ':') && word.len() > 1 && !between_digits;
            splits.then_some([start + at, start + at + letter.len_utf8()])
        });
        let parts: Vec<usize> = parts.flatten().collect();
        let from = parts.iter().rfind(|&&part| part <= at);
        let to = parts.iter().find(|&&part| part > at);
        return from.copied().unwrap_or(start)..to.copied().unwrap_or(end);
    }
    start..text.len()
}

/// Whether a place can be beside or in a piece of a line: text that the page has itself, or
/// a box on the line.
fn is_place(piece: &Piece) -> bool {
    match piece {
        Piece::Text(text) => text.pseudo.is_none() && text.visible,
        Piece::Block { .. } => true,
        Piece::Inline(_) => false,
    }
}

/// What a person marked of the page shown, and is marking.
#[derive(Debug, Default)]
pub struct Marking {
    selection: Option<Selection>,
    drag: Option<Drag>,
    /// Of the document shown; made when it is first needed.
    order: Option<Order>,
    /// The page has the keyboard.
    focused: bool,
}

impl Marking {
    /// What to draw behind the text between two places, and in which colour.
    pub fn show<'a>(&'a self, ends: [Spot; 2], styles: &'a Styles) -> Option<(Marked<'a>, Color)> {
        let order = self.order.as_ref()?;
        let marked = Marked {
            ends,
            order,
            styles,
        };
        Some((marked, if self.focused { ACTIVE } else { INACTIVE }))
    }
}

/// The button is down.
#[derive(Clone, Copy, Debug)]
struct Drag {
    /// Where it went down and where the pointer was last, in the page area.
    from: (f32, f32),
    to: (f32, f32),
    does: Dragging,
    /// The innermost box around where it went down that scrolls on its own.
    inside: Option<Source>,
    /// When that may scroll again because the pointer is past its edge.
    next: Instant,
}

/// How far a drag scrolls whose pointer is `at` a place, in screen pixels: nothing between
/// `start` and `end`. The outermost pixels of the page area, which is `side` long, count as
/// past what reaches up to them, as there is nothing beyond them on a full screen.
pub(crate) fn past_edge(at: f32, [start, end]: [f32; 2], side: u32) -> f32 {
    // It was divided by the scale and is a whole pixel again.
    let at = at.round();
    let (first, last, side) = (1.0, side as f32 - 1.0, side as f32);
    let start = if start == 0.0 { first } else { start };
    let end = if end == side { last } else { end };
    if at >= end {
        at - end + PAST_EDGE
    } else if at < start {
        at - start - PAST_EDGE
    } else {
        0.0
    }
}

impl Marking {
    /// Text is being marked: the box that scrolls in which that began, if in any, and where
    /// the pointer is.
    pub(crate) fn marks_from(&self) -> Option<(Source, (f32, f32))> {
        let drag = self
            .drag
            .filter(|drag| matches!(drag.does, Dragging::Marks))?;
        // Until it moves it is no drag, wherever it is.
        let moved = drag.from != drag.to;
        Some((drag.inside.filter(|_| moved)?, drag.to))
    }

    pub(crate) fn next_scroll(&self) -> Option<Instant> {
        self.drag.map(|drag| drag.next)
    }

    /// Whether a box may scroll again; if so, not again before `wait` is over.
    pub(crate) fn goes_on_after(&mut self, wait: Duration) -> bool {
        let now = Instant::now();
        let due = self.drag.as_mut().filter(|drag| drag.next <= now);
        due.map(|drag| drag.next = now + wait).is_some()
    }
}

/// What moving the pointer with the button down does.
#[derive(Clone, Copy, Debug)]
enum Dragging {
    Marks,
    /// The button went down on a link. Once the pointer moved far enough that is no click
    /// any more, and this is marked from there on, if there is text to mark.
    LeavesLink(Option<Selection>),
}

impl Page {
    /// What is marked, if that is anything.
    pub(crate) fn marked_ends(&mut self) -> Option<[Spot; 2]> {
        let selection = self.marking.selection?;
        let order = &mut self.marking.order;
        let order = order.get_or_insert_with(|| Order::of(&self.document));
        selection.ends(&self.document, order)
    }

    /// Makes a selection, and says so if something else is marked than before.
    fn mark(&mut self, selection: Option<Selection>) -> Option<Event> {
        let before = self.marked_ends();
        self.marking.selection = selection;
        (self.marked_ends() != before).then_some(Event::Changed)
    }

    /// Marks everything there is of the page, as Ctrl+A does.
    pub fn select_all(&mut self) -> Option<Event> {
        self.marking.drag = None;
        let is_shown = self.shows();
        is_shown.then(|| self.mark(Some(Selection::all(&self.document))))?
    }

    /// Marks something in place of what is marked.
    pub(crate) fn select(&mut self, selection: Selection) -> Option<Event> {
        self.marking.drag = None;
        self.mark(Some(selection))
    }

    /// The text of what is marked, as other browsers put it on the clipboard.
    pub fn selected_text(&mut self) -> Result<String, TooLong> {
        if !self.shows() || self.marked_ends().is_none() {
            return Ok(String::new());
        }
        self.lay_out();
        let (Some(selection), Some(order), Some(drawing)) =
            (&self.marking.selection, &self.marking.order, &self.drawing)
        else {
            return Ok(String::new());
        };
        let sources = copying::Sources {
            document: &self.document,
            base: &self.base,
            styles: &self.styles,
            flow: &self.flow,
            tree: &drawing.tree,
        };
        copying::text(sources, selection, order)
    }

    /// The main button went down for the `clicks`th time at a point of the page area.
    pub(crate) fn press(&mut self, x: f32, y: f32, clicks: u8, shift: bool) -> Option<Event> {
        self.marking.drag = None;
        let is_link = self.pressed.is_some();
        let found = self.find(x, y)?;
        let pressing = pressing_on(&self.document, &self.styles, found.hit.node);
        let from = (x, y);
        let around = self.positions()?.around(found.plane).next();
        let boxes = &self.drawing.as_ref()?.tree.scroll_boxes;
        let inside = around.and_then(|number| Some(boxes.get(number)?.source));
        let next = Instant::now();
        if is_link && pressing != Pressing::Starts {
            self.marking.drag = Some(Drag {
                from,
                to: from,
                does: Dragging::LeavesLink(None),
                inside,
                next,
            });
        }
        match pressing {
            Pressing::Starts => {}
            Pressing::Clears if !shift => return self.mark(None),
            // As in Edge, Shift reaches up to a field.
            Pressing::Clears => {}
            Pressing::Keeps => return None,
        }
        let places = self.places()?;
        let unit = if is_link {
            Unit::Letter
        } else {
            Unit::of_clicks(clicks)
        };
        let selection = match self.marking.selection.filter(|_| shift && !is_link) {
            Some(old) => places.extend(old, found.holder, from),
            None => places.select(unit, found.holder, from),
        };
        self.marking.drag = Some(Drag {
            from,
            to: from,
            does: if is_link {
                Dragging::LeavesLink(Some(selection))
            } else {
                Dragging::Marks
            },
            inside,
            next,
        });
        if is_link {
            return None;
        }
        self.mark(Some(selection))
    }

    /// The pointer moved to a point, which can be outside the page area, with the button
    /// still down if it is `held`.
    pub(crate) fn drag_to(&mut self, x: f32, y: f32, held: bool) -> Vec<Event> {
        let (Some(viewport), Some(mut drag)) = (self.viewport, self.marking.drag) else {
            return Vec::new();
        };
        if !held {
            self.marking.drag = None;
            return Vec::new();
        }
        let pixel = 1.0 / viewport.scale;
        if drag.from == (x, y) && drag.to == (x, y) {
            // It did not move yet, and is no drag, wherever it is.
            return Vec::new();
        }
        let Some(drawing) = &self.drawing else {
            return Vec::new();
        };
        // The scrollbars are not the page any more.
        let [width, height] = drawing.bars.pixels();
        let past = [(x, width), (y, height)]
            .map(|(at, side)| past_edge(at * viewport.scale, [0.0, side as f32], side) * pixel);
        let scrolls = past.iter().zip(drawing.furthest);
        let scrolls = scrolls.map(|(past, furthest)| *past != 0.0 && furthest > 0.0);
        let scrolls = scrolls.fold(false, |any, scrolls| any | scrolls);
        drag.to = (x, y);
        if let Dragging::LeavesLink(selection) = drag.does {
            let moved = (x - drag.from.0).hypot(y - drag.from.1);
            if moved <= DRAG * pixel.max(1.0) {
                return Vec::new();
            }
            self.pressed = None;
            if selection.is_none() {
                self.marking.drag = None;
                return Vec::new();
            }
            // Something else is marked as soon as the pointer is reached, below.
            self.marking.selection = selection;
            drag.does = Dragging::Marks;
        }
        self.marking.drag = Some(drag);
        // The page waits until the box is at its end.
        let waits = self.box_past_edge().map_or([0.0; 2], |(_, by)| by);
        let in_box = self.scroll_past_edge();
        let past = [ACROSS, DOWN].map(|way| if waits[way] == 0.0 { past[way] } else { 0.0 });
        let scrolls = scrolls && past != [0.0; 2];
        let scrolled = scrolls
            .then(|| self.scroll_by_hand([ACROSS, DOWN].map(|way| self.scroll[way] + past[way])));
        let marked = self.reach().or(in_box);
        scrolled.flatten().into_iter().chain(marked).collect()
    }

    /// Marks up to where the pointer is, if it is marking.
    pub(crate) fn reach(&mut self) -> Option<Event> {
        let is_marking = |drag: &Drag| matches!(drag.does, Dragging::Marks);
        let drag = self.marking.drag.filter(is_marking)?;
        let selection = self.marking.selection?;
        let found = self.whatever_is_at(drag.to.0, drag.to.1)?;
        let places = self.places()?;
        self.mark(Some(places.extend(selection, found.holder, drag.to)))
    }

    /// The button came up.
    pub(crate) fn release(&mut self) {
        self.marking.drag = None;
    }

    /// A click on a link followed it.
    pub(crate) fn left_by_link(&mut self) -> Option<Event> {
        self.mark(None)
    }

    /// A menu opened at a point: what is marked stays only if it is there.
    pub(crate) fn unmark_beside(&mut self, x: f32, y: f32) -> Option<Event> {
        let [start, end] = self.marked_ends()?;
        let found = self.find_beside_bars(x, y)?;
        let there = self.places()?;
        let there = there.select(Unit::Letter, found.holder, (x, y));
        let order = self.marking.order.as_ref()?;
        let there = order.key(&self.document, there.first[0])?;
        if (start..=end).contains(&there) {
            return None;
        }
        self.mark(None)
    }

    /// The page got or lost the keyboard.
    pub(crate) fn set_focused(&mut self, focused: bool) -> Option<Event> {
        let changed = std::mem::replace(&mut self.marking.focused, focused) != focused;
        (changed && self.shows() && self.marked_ends().is_some()).then_some(Event::Changed)
    }

    /// The page's nodes are others, or there are more of them. What is marked stays, as
    /// long as its ends are still there.
    pub(crate) fn renumber(&mut self) {
        self.marking.order = None;
    }

    fn places(&self) -> Option<Places<'_>> {
        Some(Places {
            document: &self.document,
            styles: &self.styles,
            tree: &self.drawing.as_ref()?.tree,
            positions: self.positions()?,
        })
    }
}

#[cfg(test)]
mod tests;
