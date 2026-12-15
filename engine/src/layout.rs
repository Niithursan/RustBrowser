//! Block layout with the CSS 2 box model, and lines of text: block boxes
//! stacked down the page with their widths, heights, margins, borders and
//! padding, vertical margins collapsing where CSS 2 says they do, and text
//! broken into lines at spaces. Text an element's `::before` and `::after`
//! generate is laid out with the element's own.
//!
//! Layout is its own tree. Each box refers to the node it came from by number and
//! never owns it; its position is relative to its parent box, and a finished
//! layout is never edited. The walk uses an explicit stack, never recursion,
//! because the page decides how deep its tree is.
//!
//! While the walk runs, positions are kept on the page, because a box's top
//! is not known until margins that may collapse through it are settled; they
//! are made relative to the parent box once the whole page is laid out.

use crate::css::selector::PseudoElement;
use crate::dom::{Document, Namespace, NodeData, NodeId};
use crate::font::{self, Family, Fonts};
use crate::style::{
    BOTTOM, Border, BoxSizing, Color, ComputedStyle, Display, LEFT, RIGHT, Size, Styles, TOP,
};
use skrifa::GlyphId;
use std::ops::Range;

/// Lengths are in CSS pixels.
#[derive(Debug)]
pub struct BlockBox {
    pub node: NodeId,
    /// Set for a box an element's `::before` or `::after` makes.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "room for selection and screen readers; nothing reads it yet"
        )
    )]
    pub pseudo: Option<PseudoElement>,
    /// The border box, relative to the parent's border box.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// By side, with widths a whole number of screen pixels.
    pub border: [Border; 4],
    pub background: Color,
    /// Indexes into [`LayoutTree::boxes`].
    pub children: Vec<usize>,
    pub lines: Vec<Line>,
}

#[derive(Debug)]
pub struct Line {
    /// The line's left edge, relative to the box's left border edge.
    pub x: f32,
    /// Relative to the box's top border edge.
    pub y: f32,
    pub height: f32,
    /// From the line's top.
    pub baseline: f32,
    pub pieces: Vec<TextPiece>,
}

/// Text from one node on one line.
#[derive(Debug)]
pub struct TextPiece {
    pub node: NodeId,
    /// Set for text an element's `::before` or `::after` generates; `range`
    /// is then in that text.
    pub pseudo: Option<PseudoElement>,
    /// The bytes of the node's text this piece shows.
    pub range: Range<usize>,
    /// Relative to the line's left edge.
    pub x: f32,
    pub width: f32,
    pub family: Family,
    pub size: f32,
    pub color: Color,
    /// Each glyph and its position from the piece's left edge: one for each
    /// character of the range, and one for each run of white space in it.
    pub glyphs: Vec<(GlyphId, f32)>,
}

#[derive(Debug)]
pub struct LayoutTree {
    /// The first box is the page's root box: the viewport.
    pub boxes: Vec<BlockBox>,
    /// The canvas behind everything: the root element's background, or the
    /// body's when the root has none. Transparent when neither has one.
    pub canvas: Color,
    /// How far down the page its contents reach, the margins at its end and
    /// anything sticking out of its box included.
    pub height: f32,
}

/// The size of the area the page is laid out in, and how many screen pixels
/// make a CSS pixel, which border widths snap to.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

/// Vertical margins waiting to be placed: they collapse into the largest
/// positive one plus the most negative one.
#[derive(Clone, Copy, Debug, Default)]
struct Margins {
    positive: f32,
    negative: f32,
}

impl Margins {
    fn add(&mut self, margin: f32) {
        self.positive = self.positive.max(margin);
        self.negative = self.negative.min(margin);
    }

    fn total(self) -> f32 {
        self.positive + self.negative
    }
}

/// One open block box.
struct Frame {
    box_index: usize,
    /// The top of the border box on the page, once known. Until then, the
    /// box's top margin is among the margins waiting to be placed.
    top: Option<f32>,
    /// The content box's left edge on the page, and its width.
    content_left: f32,
    content_width: f32,
    /// The content box's height when it is known before the contents, for
    /// percentages.
    definite_height: Option<f32>,
    /// Starts a block formatting context: no margin collapses through its
    /// edges.
    contains_margins: bool,
    /// The border and padding above and below the content.
    above: f32,
    below: f32,
    /// The content height `height` asks for, and the limits.
    height: Option<f32>,
    min_height: f32,
    max_height: f32,
    margin_bottom: f32,
    words: Vec<Word>,
}

/// Where the walk is in the flow of blocks.
struct Flow {
    /// The bottom of what was placed last, on the page.
    cursor: f32,
    /// Margins after it that are not placed yet.
    pending: Margins,
    scale: f32,
}

#[derive(Clone)]
struct Word {
    node: NodeId,
    /// Set for text an element's `::before` or `::after` generates.
    pseudo: Option<PseudoElement>,
    range: Range<usize>,
    space_before: bool,
}

/// One step of the walk through the tree.
#[derive(Clone, Copy)]
enum Walk {
    /// A node, or the text an element's pseudo-element generates.
    Open(NodeId, Option<PseudoElement>),
    /// The same, once its contents are laid out.
    Close(NodeId, Option<PseudoElement>),
}

/// The text a word shows and its style.
pub fn word_text<'d>(
    document: &'d Document,
    styles: &'d Styles,
    node: NodeId,
    pseudo: Option<PseudoElement>,
) -> Option<(&'d str, &'d ComputedStyle)> {
    match pseudo {
        None => Some((document.text(node)?, styles.of(node)?)),
        Some(pseudo) => {
            let style = styles.of_pseudo(node, pseudo)?;
            Some((style.generated_text()?, style))
        }
    }
}

/// The root element and the `<body>` that is its child, if any.
pub fn root_and_body(document: &Document) -> (Option<NodeId>, Option<NodeId>) {
    let root = document
        .nodes
        .children(document.root)
        .find(|&id| document.element(id).is_some());
    let body = root.and_then(|root| {
        document.nodes.children(root).find(|&id| {
            document
                .element(id)
                .is_some_and(|e| e.is(Namespace::Html, "body"))
        })
    });
    (root, body)
}

/// Lays the page out in `area`.
pub fn layout(document: &Document, styles: &Styles, fonts: &Fonts, area: Area) -> LayoutTree {
    let no_border = Border {
        width: 0.0,
        style: crate::style::BorderStyle::None,
        color: Color::BLACK,
    };
    // The canvas takes the root's background, or the body's: the element it
    // came from then paints none of its own.
    let (root, body) = root_and_body(document);
    let background = |id: Option<NodeId>| {
        id.and_then(|id| styles.of(id))
            .filter(|s| s.display != Display::None)
            .map_or(Color::TRANSPARENT, |s| s.background)
    };
    let (canvas, propagated) = if background(root).a != 0 {
        (background(root), root)
    } else if root.is_some_and(|r| {
        document
            .element(r)
            .is_some_and(|e| e.is(Namespace::Html, "html"))
    }) && background(body).a != 0
    {
        (background(body), body)
    } else {
        (Color::TRANSPARENT, None)
    };
    let mut tree = LayoutTree {
        boxes: vec![BlockBox {
            node: document.root,
            pseudo: None,
            x: 0.0,
            y: 0.0,
            width: area.width,
            height: 0.0,
            border: [no_border; 4],
            background: Color::TRANSPARENT,
            children: Vec::new(),
            lines: Vec::new(),
        }],
        canvas,
        height: 0.0,
    };
    let mut frames = vec![Frame {
        box_index: 0,
        top: Some(0.0),
        content_left: 0.0,
        content_width: area.width,
        definite_height: Some(area.height),
        contains_margins: true,
        above: 0.0,
        below: 0.0,
        height: None,
        min_height: 0.0,
        max_height: f32::INFINITY,
        margin_bottom: 0.0,
        words: Vec::new(),
    }];
    let mut flow = Flow {
        cursor: 0.0,
        pending: Margins::default(),
        scale: area.scale,
    };
    let mut walk: Vec<Walk> = document
        .nodes
        .children(document.root)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|id| Walk::Open(id, None))
        .collect();
    let mut space_pending = false;
    let mut layout = Layout {
        tree: &mut tree,
        frames: &mut frames,
        flow: &mut flow,
        document,
        styles,
        fonts,
        propagated,
    };
    while let Some(step) = walk.pop() {
        let (id, pseudo, closing) = match step {
            Walk::Open(id, pseudo) => (id, pseudo, false),
            Walk::Close(id, pseudo) => (id, pseudo, true),
        };
        let Some(node) = document.nodes.get(id) else {
            continue;
        };
        let style = match pseudo {
            None => styles.of(id),
            Some(pseudo) => styles.of_pseudo(id, pseudo),
        };
        let Some(style) = style else {
            continue;
        };
        if style.display == Display::None {
            continue;
        }
        let is_text = matches!(node.data, NodeData::Text(_)) && pseudo.is_none();
        if is_text || (pseudo.is_some() && !closing) {
            let Some((text, _)) = word_text(document, styles, id, pseudo) else {
                continue;
            };
            // Generated text that makes a block starts its own box first.
            if !is_text && style.display.is_block() {
                walk.push(Walk::Close(id, pseudo));
                space_pending = false;
                layout.open_block(id, pseudo, style);
            }
            if let Some(frame) = layout.frames.last_mut() {
                add_words(frame, text, id, pseudo, &mut space_pending);
            }
            continue;
        }
        if !closing {
            if !matches!(node.data, NodeData::Element(_)) {
                continue;
            }
            walk.push(Walk::Close(id, None));
            walk.push(Walk::Open(id, Some(PseudoElement::After)));
            let children: Vec<_> = document.nodes.children(id).collect();
            walk.extend(children.into_iter().rev().map(|c| Walk::Open(c, None)));
            walk.push(Walk::Open(id, Some(PseudoElement::Before)));
            if !style.display.is_block() {
                continue;
            }
            space_pending = false;
            layout.open_block(id, None, style);
        } else {
            if !style.display.is_block() || layout.frames.len() < 2 {
                continue;
            }
            space_pending = false;
            layout.close_block();
        }
    }
    while !layout.frames.is_empty() {
        layout.close_block();
    }
    tree.height = reach(&tree);
    relative(&mut tree);
    tree
}

/// The lowest edge of any box or line, while positions are still on the page.
fn reach(tree: &LayoutTree) -> f32 {
    tree.boxes
        .iter()
        .flat_map(|block| {
            let lines = block.lines.iter().map(|line| line.y + line.height);
            lines.chain([block.y + block.height])
        })
        .filter(|bottom| bottom.is_finite())
        .fold(0.0, f32::max)
}

/// Makes every position relative to the parent box. A child always comes
/// after its parent in the list, so going backwards turns each child
/// relative while its parent is still on the page.
fn relative(tree: &mut LayoutTree) {
    for index in (0..tree.boxes.len()).rev() {
        let (x, y) = (tree.boxes[index].x, tree.boxes[index].y);
        for line in &mut tree.boxes[index].lines {
            line.y -= y;
        }
        let children = std::mem::take(&mut tree.boxes[index].children);
        for &child in &children {
            if let Some(child) = tree.boxes.get_mut(child) {
                child.x -= x;
                child.y -= y;
            }
        }
        tree.boxes[index].children = children;
    }
}

/// A border width as drawn: a whole number of screen pixels, and at least
/// one when the width is not zero.
fn snap_border(width: f32, scale: f32) -> f32 {
    if width <= 0.0 {
        0.0
    } else if width * scale < 1.0 {
        1.0 / scale
    } else {
        (width * scale + 0.001).floor() / scale
    }
}

/// A size limit in CSS pixels: `None` for `auto` or `none`.
fn limit(size: Size, of: Option<f32>) -> Option<f32> {
    size.definite(of).filter(|v| v.is_finite())
}

/// The walk's state, borrowed.
struct Layout<'a> {
    tree: &'a mut LayoutTree,
    frames: &'a mut Vec<Frame>,
    flow: &'a mut Flow,
    document: &'a Document,
    styles: &'a Styles,
    fonts: &'a Fonts,
    /// The element whose background the canvas took.
    propagated: Option<NodeId>,
}

impl Layout<'_> {
    /// Lays the innermost box's waiting words out in lines. Lines settle the
    /// margins above them.
    fn flush(&mut self) {
        if self.frames.last().is_none_or(|f| f.words.is_empty()) {
            return;
        }
        self.settle();
        if let Some(frame) = self.frames.last_mut() {
            flush_lines(
                self.tree,
                frame,
                self.flow,
                self.document,
                self.styles,
                self.fonts,
            );
        }
    }

    /// Places the waiting margins: what comes next starts below them, and
    /// every box whose top waited for them starts there too.
    fn settle(&mut self) {
        let y = self.flow.cursor + self.flow.pending.total();
        self.flow.pending = Margins::default();
        self.flow.cursor = y;
        for frame in self.frames.iter_mut().rev() {
            if frame.top.is_some() {
                break;
            }
            frame.top = Some(y);
            if let Some(block) = self.tree.boxes.get_mut(frame.box_index) {
                block.y = y;
            }
        }
    }

    /// Starts a block box for `id` (or its generated text) below what its
    /// parent box holds so far.
    fn open_block(&mut self, id: NodeId, pseudo: Option<PseudoElement>, style: &ComputedStyle) {
        self.flush();
        let Some(parent) = self.frames.last() else {
            return;
        };
        let parent_index = parent.box_index;
        let containing = parent.content_width;
        let containing_height = parent.definite_height;
        let contains_margins = style.display == Display::FlowRoot || self.frames.len() == 1;
        let scale = self.flow.scale;
        let border = style.border.map(|side| Border {
            width: snap_border(side.width, scale),
            ..side
        });
        let padding = style.padding.map(|p| p.resolve(containing).max(0.0));
        let horizontal_edges =
            border[LEFT].width + padding[LEFT] + border[RIGHT].width + padding[RIGHT];
        let vertical_edges =
            border[TOP].width + padding[TOP] + border[BOTTOM].width + padding[BOTTOM];
        // `box-sizing: border-box` sizes include the border and padding.
        let (less_width, less_height) = match style.box_sizing {
            BoxSizing::ContentBox => (0.0, 0.0),
            BoxSizing::BorderBox => (horizontal_edges, vertical_edges),
        };
        let content = |value: f32, less: f32| (value - less).max(0.0);
        let min_width = content(style.min_width.resolve(containing), less_width);
        let max_width = limit(style.max_width, Some(containing)).map(|w| content(w, less_width));
        let clamp_width = |w: f32| w.min(max_width.unwrap_or(f32::INFINITY)).max(min_width);
        let margin = |side: usize| style.margin[side];
        // CSS 2 section 10.3.3, left to right.
        let mut width = limit(style.width, Some(containing)).map(|w| content(w, less_width));
        let mut used = None;
        for _ in 0..3 {
            let (w, left, right) = match width {
                None => {
                    let left = margin(LEFT).resolve(containing);
                    let right = margin(RIGHT).resolve(containing);
                    (
                        (containing - left - right - horizontal_edges).max(0.0),
                        left,
                        right,
                    )
                }
                Some(w) => {
                    let rest = containing - w - horizontal_edges;
                    let (auto_left, auto_right) =
                        (margin(LEFT) == Size::Auto, margin(RIGHT) == Size::Auto);
                    let left = margin(LEFT).resolve(containing);
                    let right = margin(RIGHT).resolve(containing);
                    let left = match (auto_left, auto_right) {
                        _ if rest - left - right < 0.0 && (auto_left || auto_right) => {
                            if auto_left { 0.0 } else { left }
                        }
                        (true, true) => rest / 2.0,
                        (true, false) => rest - right,
                        _ => left,
                    };
                    // Over-constrained: the right margin gives way.
                    (w, left, rest - left)
                }
            };
            let clamped = clamp_width(w);
            used = Some((clamped, left, right));
            if clamped == w {
                break;
            }
            width = Some(clamped);
        }
        let (width, margin_left, _) = used.unwrap_or((0.0, 0.0, 0.0));

        let min_height = content(
            style.min_height.resolve(containing_height.unwrap_or(0.0)),
            less_height,
        );
        let max_height = limit(style.max_height, containing_height)
            .map_or(f32::INFINITY, |h| content(h, less_height));
        let height = limit(style.height, containing_height).map(|h| content(h, less_height));
        let definite_height = height.map(|h| h.min(max_height).max(min_height));

        let margin_top = margin(TOP).resolve(containing);
        let margin_bottom = margin(BOTTOM).resolve(containing);
        self.flow.pending.add(margin_top);
        let x = parent.content_left + margin_left;
        let index = self.tree.boxes.len();
        let background = if self.propagated == Some(id) && pseudo.is_none() {
            Color::TRANSPARENT
        } else {
            style.background
        };
        self.tree.boxes.push(BlockBox {
            node: id,
            pseudo,
            x,
            y: 0.0,
            width: width + horizontal_edges,
            height: 0.0,
            border,
            background,
            children: Vec::new(),
            lines: Vec::new(),
        });
        self.tree.boxes[parent_index].children.push(index);
        let above = border[TOP].width + padding[TOP];
        self.frames.push(Frame {
            box_index: index,
            top: None,
            content_left: x + border[LEFT].width + padding[LEFT],
            content_width: width,
            definite_height,
            contains_margins,
            above,
            below: border[BOTTOM].width + padding[BOTTOM],
            height,
            min_height,
            max_height,
            margin_bottom,
            words: Vec::new(),
        });
        // A border or padding above the contents, or a new formatting
        // context, keeps the first child's margin apart: the box's top is
        // settled now.
        if above > 0.0 || contains_margins {
            self.settle();
            self.flow.cursor += above;
        }
    }

    /// Ends the innermost block box: its height from its contents, and the
    /// margin below it waiting for what follows.
    fn close_block(&mut self) {
        self.flush();
        let Some(frame) = self.frames.last() else {
            return;
        };
        let clamp = |h: f32| h.min(frame.max_height).max(frame.min_height);
        if frame.top.is_none() {
            let inner = clamp(frame.height.unwrap_or(0.0));
            if inner <= 0.0 && frame.below <= 0.0 {
                // Nothing in it and nothing to hold margins apart: its
                // margins collapse through it, and it sits where its top
                // margin ends.
                let y = self.flow.cursor + self.flow.pending.total();
                if let Some(block) = self.tree.boxes.get_mut(frame.box_index) {
                    block.y = y;
                    block.height = 0.0;
                }
                let margin_bottom = frame.margin_bottom;
                self.flow.pending.add(margin_bottom);
                self.frames.pop();
                return;
            }
            self.settle();
        }
        let Some(frame) = self.frames.pop() else {
            return;
        };
        let top = frame.top.unwrap_or(self.flow.cursor);
        let content_top = top + frame.above;
        let clamp = |h: f32| h.min(frame.max_height).max(frame.min_height);
        // The last child's bottom margin collapses with this box's own unless
        // something holds them apart.
        let mut collapses = !frame.contains_margins && frame.below <= 0.0 && frame.height.is_none();
        let mut inner = if collapses {
            self.flow.cursor - content_top
        } else {
            self.flow.cursor + self.flow.pending.total() - content_top
        };
        let mut used = clamp(frame.height.unwrap_or(inner));
        if collapses && used != inner {
            collapses = false;
            inner = self.flow.cursor + self.flow.pending.total() - content_top;
            used = clamp(inner);
        }
        if !collapses {
            self.flow.pending = Margins::default();
        }
        let height = frame.above + used.max(0.0) + frame.below;
        if let Some(block) = self.tree.boxes.get_mut(frame.box_index) {
            block.y = top;
            block.height = height;
        }
        self.flow.cursor = top + height;
        self.flow.pending.add(frame.margin_bottom);
        if frame.contains_margins && self.frames.is_empty() {
            // The root box holds everything.
            self.flow.pending = Margins::default();
        }
    }
}

/// Splits text into words at white space, for the frame's next lines.
fn add_words(
    frame: &mut Frame,
    text: &str,
    node: NodeId,
    pseudo: Option<PseudoElement>,
    space_pending: &mut bool,
) {
    *space_pending |= text.starts_with(char::is_whitespace);
    let mut start = None;
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(at),
            (true, Some(from)) => {
                frame.words.push(Word {
                    node,
                    pseudo,
                    range: from..at,
                    space_before: *space_pending,
                });
                *space_pending = true;
                start = None;
            }
            _ => {}
        }
    }
    *space_pending = text.ends_with(char::is_whitespace);
}

/// Breaks the frame's pending words into lines at the bottom of its box.
fn flush_lines(
    tree: &mut LayoutTree,
    frame: &mut Frame,
    flow: &mut Flow,
    document: &Document,
    styles: &Styles,
    fonts: &Fonts,
) {
    if frame.words.is_empty() {
        return;
    }
    let words = std::mem::take(&mut frame.words);
    let width = frame.content_width;
    let line_x = frame.content_left - tree.boxes[frame.box_index].x;
    let mut lines: Vec<Line> = Vec::new();
    let mut current = Line {
        x: line_x,
        y: flow.cursor,
        height: 0.0,
        baseline: 0.0,
        pieces: Vec::new(),
    };
    let mut x = 0.0;
    let mut below: f32 = 0.0;
    for word in words {
        let Some((text, style)) = word_text(document, styles, word.node, word.pseudo) else {
            continue;
        };
        let Some(face) = fonts.face(style.family) else {
            continue;
        };
        let size = style.font_size;
        let space = font::advance(&face, font::glyph(&face, ' '), size);
        let mut glyphs = Vec::new();
        let mut advance = 0.0;
        for c in text[word.range.clone()].chars() {
            let glyph = font::glyph(&face, c);
            glyphs.push((glyph, advance));
            advance += font::advance(&face, glyph, size);
        }
        let gap = if word.space_before && !current.pieces.is_empty() {
            space
        } else {
            0.0
        };
        if !current.pieces.is_empty() && x + gap + advance > width {
            current.height = current.baseline + below;
            let next_y = current.y + current.height;
            lines.push(std::mem::replace(
                &mut current,
                Line {
                    x: line_x,
                    y: next_y,
                    height: 0.0,
                    baseline: 0.0,
                    pieces: Vec::new(),
                },
            ));
            x = 0.0;
            below = 0.0;
        } else {
            x += gap;
        }
        let metrics = font::line_metrics(&face, size);
        current.baseline = current.baseline.max(metrics.gap / 2.0 + metrics.ascent);
        below = below.max(metrics.descent + metrics.gap / 2.0);
        // Words of the same node continue the same piece, spaces included.
        match current.pieces.last_mut() {
            Some(piece)
                if piece.node == word.node
                    && piece.pseudo == word.pseudo
                    && piece.family == style.family
                    && piece.size == size =>
            {
                let offset = x - piece.x;
                // Words of one node always have white space between them.
                piece.glyphs.push((font::glyph(&face, ' '), offset - gap));
                piece
                    .glyphs
                    .extend(glyphs.into_iter().map(|(g, at)| (g, at + offset)));
                piece.range.end = word.range.end;
                piece.width = offset + advance;
            }
            _ => current.pieces.push(TextPiece {
                node: word.node,
                pseudo: word.pseudo,
                range: word.range.clone(),
                x,
                width: advance,
                family: style.family,
                size,
                color: style.color,
                glyphs,
            }),
        }
        x += advance;
    }
    if !current.pieces.is_empty() {
        current.height = current.baseline + below;
        lines.push(current);
    }
    if let Some(last) = lines.last() {
        flow.cursor = last.y + last.height;
    }
    tree.boxes[frame.box_index].lines.extend(lines);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html;
    use crate::style::{self, Ignored, sheets};

    /// Each element box with an `id`: its border box on the page.
    fn laid_out(page: &str, scale: f32) -> (LayoutTree, Vec<(String, [f32; 4])>) {
        let document = html::read(page.as_bytes()).document;
        let mut ignored = Ignored::default();
        let rules = sheets::page_rules(&document, "rust-browser:test/t", &[], &mut ignored);
        let fonts = Fonts::default();
        let styles = style::compute(&document, &rules, &fonts, &mut ignored);
        let area = Area {
            width: 800.0,
            height: 600.0,
            scale,
        };
        let tree = layout(&document, &styles, &fonts, area);
        let mut found = Vec::new();
        let mut stack = vec![(0usize, 0.0f32, 0.0f32)];
        while let Some((index, px, py)) = stack.pop() {
            let block = &tree.boxes[index];
            let (x, y) = (px + block.x, py + block.y);
            if block.pseudo.is_none()
                && let Some(id) = document.element(block.node).and_then(|e| e.attribute("id"))
            {
                found.push((id.to_owned(), [x, y, block.width, block.height]));
            }
            stack.extend(block.children.iter().map(|&c| (c, x, y)));
        }
        (tree, found)
    }

    fn rect(page: &str, id: &str) -> [f32; 4] {
        rect_at(page, id, 1.0)
    }

    fn rect_at(page: &str, id: &str, scale: f32) -> [f32; 4] {
        let (_, found) = laid_out(page, scale);
        found
            .into_iter()
            .find(|(name, _)| name == id)
            .unwrap_or_else(|| panic!("no box #{id}"))
            .1
    }

    const PAGE: &str = "<!DOCTYPE html><style>body { margin: 0 } div { height: 10px }</style>";

    #[test]
    fn auto_widths_fill_the_containing_block_less_margins_border_and_padding() {
        let page = format!(
            "{PAGE}<div id=a style='margin: 0 10px 0 20px; padding: 0 5px; border: 3px solid'></div>"
        );
        assert_eq!(rect(&page, "a"), [20.0, 0.0, 770.0, 16.0]);
    }

    #[test]
    fn auto_margins_centre_and_too_much_takes_from_the_right_margin() {
        let page = format!(
            "{PAGE}<div id=c style='width: 200px; margin: 0 auto'></div>\
             <div id=r style='width: 200px; margin-left: auto'></div>\
             <div id=o style='width: 700px; margin: 0 200px 0 50px'></div>\
             <div id=w style='width: 900px; margin: 0 auto'></div>"
        );
        assert_eq!(rect(&page, "c")[0], 300.0);
        assert_eq!(rect(&page, "r")[0], 600.0);
        assert_eq!(rect(&page, "o")[0], 50.0);
        assert_eq!(rect(&page, "w")[0], 0.0);
    }

    #[test]
    fn minimums_win_over_maximums_and_box_sizing_counts_border_and_padding() {
        let page = format!(
            "{PAGE}<div id=m style='width: 100px; max-width: 50px; min-width: 80px'></div>\
             <div id=p style='width: 50%; max-width: 300px'></div>\
             <div id=b style='width: 100px; padding: 0 10px; border: 5px solid; box-sizing: border-box'></div>\
             <div id=c style='width: 100px; padding: 0 10px; border: 5px solid'></div>\
             <div id=t style='width: 10px; padding: 0 10px; box-sizing: border-box'></div>"
        );
        assert_eq!(rect(&page, "m")[2], 80.0);
        assert_eq!(rect(&page, "p")[2], 300.0);
        assert_eq!(rect(&page, "b")[2], 100.0);
        assert_eq!(rect(&page, "c")[2], 130.0);
        // The content cannot be narrower than nothing.
        assert_eq!(rect(&page, "t")[2], 20.0);
    }

    #[test]
    fn heights_and_their_limits() {
        let page = "<!DOCTYPE html><style>body { margin: 0 }</style>\
             <div id=h style='height: 30px; padding: 5px'></div>\
             <div id=min style='height: 10px; min-height: 40px'></div>\
             <div id=max style='height: 60px; max-height: 20px'></div>\
             <div id=auto><div style='height: 25px'></div></div>\
             <div id=percent style='height: 50%'></div>\
             <div style='height: 100px'><div id=inner style='height: 50%'></div></div>";
        assert_eq!(rect(page, "h")[3], 40.0);
        assert_eq!(rect(page, "min")[3], 40.0);
        assert_eq!(rect(page, "max")[3], 20.0);
        assert_eq!(rect(page, "auto")[3], 25.0);
        // The body's height is not known: the percentage is ignored.
        assert_eq!(rect(page, "percent")[3], 0.0);
        assert_eq!(rect(page, "inner")[3], 50.0);
    }

    #[test]
    fn percentages_of_the_viewport_from_the_root() {
        let page = "<!DOCTYPE html><style>html, body { height: 100%; margin: 0 }</style>\
                    <body id=body><div id=half style='height: 50%'></div>";
        assert_eq!(rect(page, "body")[3], 600.0);
        assert_eq!(rect(page, "half")[3], 300.0);
    }

    #[test]
    fn sibling_margins_collapse_to_the_largest_with_negatives_subtracted() {
        let page = format!(
            "{PAGE}<div id=a style='margin-bottom: 20px'></div>\
             <div id=b style='margin-top: 30px; margin-bottom: 30px'></div>\
             <div id=c style='margin-top: -10px'></div>\
             <div id=d style='margin: -5px 0'></div>\
             <div id=e style='margin-top: -8px'></div>"
        );
        assert_eq!(rect(&page, "a")[1], 0.0);
        assert_eq!(rect(&page, "b")[1], 40.0);
        assert_eq!(rect(&page, "c")[1], 70.0);
        assert_eq!(rect(&page, "d")[1], 75.0);
        // Only negative margins: the most negative.
        assert_eq!(rect(&page, "e")[1], 77.0);
    }

    #[test]
    fn a_first_childs_margin_goes_through_its_parent_unless_held() {
        let page = format!(
            "{PAGE}<section id=free><div id=c1 style='margin-top: 20px'></div></section>\
             <section id=held style='padding-top: 1px'><div id=c2 style='margin-top: 20px'></div></section>\
             <section id=root style='display: flow-root'><div id=c3 style='margin-top: 20px'></div></section>"
        );
        assert_eq!(rect(&page, "free")[1], 20.0);
        assert_eq!(rect(&page, "c1")[1], 20.0);
        assert_eq!(rect(&page, "free")[3], 10.0);
        assert_eq!(rect(&page, "held")[1], 30.0);
        assert_eq!(rect(&page, "c2")[1], 51.0);
        assert_eq!(rect(&page, "held")[3], 31.0);
        assert_eq!(rect(&page, "root")[1], 61.0);
        assert_eq!(rect(&page, "c3")[1], 81.0);
        assert_eq!(rect(&page, "root")[3], 30.0);
    }

    #[test]
    fn a_last_childs_margin_goes_through_an_auto_height_parent() {
        let page = format!(
            "{PAGE}<section id=p><div style='margin-bottom: 25px'></div></section>\
             <div id=after style='margin-top: 10px'></div>\
             <section id=q style='padding-bottom: 2px'><div style='margin-bottom: 25px'></div></section>\
             <div id=after2></div>"
        );
        assert_eq!(rect(&page, "p")[3], 10.0);
        assert_eq!(rect(&page, "after")[1], 35.0);
        assert_eq!(rect(&page, "q")[3], 37.0);
        assert_eq!(rect(&page, "after2")[1], 82.0);
    }

    #[test]
    fn empty_boxes_let_margins_collapse_through_them() {
        let page = "<!DOCTYPE html><style>body { margin: 0 } .s { height: 10px }</style>\
                    <div class=s id=a></div><div id=empty style='margin: 40px 0'></div>\
                    <div class=s id=b></div>\
                    <div id=tall style='margin: 40px 0; min-height: 1px'></div><div class=s id=c></div>";
        assert_eq!(rect(page, "b")[1], 50.0);
        assert_eq!(rect(page, "empty")[3], 0.0);
        assert_eq!(rect(page, "tall")[1], 100.0);
        assert_eq!(rect(page, "c")[1], 141.0);
    }

    #[test]
    fn the_root_elements_margins_never_collapse_with_its_children() {
        let page = "<!DOCTYPE html><style>html { margin-top: 5px } body { margin: 10px }</style>\
                    <body id=b><div id=d style='margin-top: 20px; height: 1px'></div>";
        assert_eq!(rect(page, "b")[1], 25.0);
        assert_eq!(rect(page, "d")[1], 25.0);
    }

    #[test]
    fn border_widths_snap_to_screen_pixels() {
        let page = format!(
            "{PAGE}<div id=half style='border: 0.5px solid; width: 10px'></div>\
             <div id=one style='border: 1.5px solid; width: 10px'></div>\
             <div id=none style='border: 5px none; width: 10px'></div>"
        );
        assert_eq!(rect(&page, "half")[2], 12.0);
        assert_eq!(rect_at(&page, "half", 2.0)[2], 11.0);
        assert_eq!(rect(&page, "one")[2], 12.0);
        assert_eq!(rect_at(&page, "one", 2.0)[2], 13.0);
        assert_eq!(rect(&page, "none")[2], 10.0);
    }

    #[test]
    fn positions_are_relative_to_the_parent_box() {
        let page = "<!DOCTYPE html><style>body { margin: 0 }</style>\
                    <div style='padding: 7px 0 0 9px; border: 1px solid'><div id=c style='height: 3px'></div></div>";
        let (tree, _) = laid_out(page, 1.0);
        let child = tree.boxes.iter().find(|b| b.height == 3.0).unwrap();
        assert_eq!((child.x, child.y), (10.0, 8.0));
    }

    #[test]
    fn the_canvas_takes_the_roots_background_or_else_the_bodys() {
        let canvas = |page: &str| laid_out(page, 1.0).0.canvas;
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        assert_eq!(canvas("<body>"), Color::TRANSPARENT);
        assert_eq!(canvas("<style>body { background: red }</style>"), red);
        assert_eq!(
            canvas("<style>html { background: red } body { background: blue }</style>"),
            red
        );
        // The body that gave the canvas its colour paints none of its own.
        let (tree, _) = laid_out("<style>body { background: red }</style><body>", 1.0);
        assert!(tree.boxes.iter().all(|b| b.background.a == 0));
    }

    #[test]
    fn very_deep_pages_lay_out_without_recursion() {
        let mut page = String::from("<!DOCTYPE html>");
        for _ in 0..600 {
            page.push_str("<div style='margin-top: 1px; padding-left: 1px'>");
        }
        page.push('x');
        let (tree, _) = laid_out(&page, 1.0);
        assert!(tree.boxes.len() > 500);
    }
}
