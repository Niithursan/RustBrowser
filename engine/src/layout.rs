//! Block layout with lines of text, for the tracer: block boxes stacked down the
//! page with their vertical margins between siblings collapsed, and text broken
//! into lines at spaces. Text an element's `::before` and `::after` generate
//! is laid out with the element's own.
//!
//! Layout is its own tree. Each box refers to the node it came from by number and
//! never owns it; its position is relative to its parent box, and a finished
//! layout is never edited. The walk uses an explicit stack, never recursion,
//! because the page decides how deep its tree is.

use crate::css::selector::PseudoElement;
use crate::dom::{Document, NodeData, NodeId};
use crate::font::{self, Family, Fonts};
use crate::style::{Color, ComputedStyle, Display, Styles};
use skrifa::GlyphId;
use std::ops::Range;

/// Lengths are in CSS pixels.
#[derive(Debug)]
pub struct BlockBox {
    #[expect(dead_code, reason = "room for the lookup; the tracer does not read it")]
    pub node: NodeId,
    /// Relative to the parent box's top-left corner.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Indexes into [`LayoutTree::boxes`].
    pub children: Vec<usize>,
    pub lines: Vec<Line>,
}

#[derive(Debug)]
pub struct Line {
    /// Relative to the box's top.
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
    pub family: Family,
    pub size: f32,
    pub color: Color,
    /// Each glyph and its position from the piece's left edge.
    pub glyphs: Vec<(GlyphId, f32)>,
}

#[derive(Debug, Default)]
pub struct LayoutTree {
    /// The first box is the page's root box.
    pub boxes: Vec<BlockBox>,
}

struct Frame {
    box_index: usize,
    /// Below the last child or line, in this box.
    cursor: f32,
    /// The bottom margin of the last child, not yet placed.
    margin: f32,
    words: Vec<Word>,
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
fn word_text<'d>(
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

/// Lays the page out for a viewport `width` CSS pixels wide.
pub fn layout(document: &Document, styles: &Styles, fonts: &Fonts, width: f32) -> LayoutTree {
    let mut tree = LayoutTree {
        boxes: vec![BlockBox {
            node: document.root,
            x: 0.0,
            y: 0.0,
            width,
            height: 0.0,
            children: Vec::new(),
            lines: Vec::new(),
        }],
    };
    let mut frames = vec![Frame {
        box_index: 0,
        cursor: 0.0,
        margin: 0.0,
        words: Vec::new(),
    }];
    let mut walk: Vec<Walk> = document
        .nodes
        .children(document.root)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|id| Walk::Open(id, None))
        .collect();
    let mut space_pending = false;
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
            if !is_text && style.display == Display::Block {
                walk.push(Walk::Close(id, pseudo));
                space_pending = false;
                open_block(&mut tree, &mut frames, document, styles, fonts, id, style);
            }
            if let Some(frame) = frames.last_mut() {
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
            if style.display != Display::Block {
                continue;
            }
            space_pending = false;
            open_block(&mut tree, &mut frames, document, styles, fonts, id, style);
        } else {
            if style.display != Display::Block || frames.len() < 2 {
                continue;
            }
            space_pending = false;
            let Some(mut frame) = frames.pop() else {
                continue;
            };
            flush_lines(&mut tree, &mut frame, document, styles, fonts);
            let child = &mut tree.boxes[frame.box_index];
            child.height = frame.cursor + frame.margin;
            let bottom = child.y + child.height;
            let containing = frames
                .last()
                .map_or(0.0, |parent| tree.boxes[parent.box_index].width);
            if let Some(parent) = frames.last_mut() {
                parent.cursor = bottom;
                parent.margin = style.margin_bottom.resolve(containing);
            }
        }
    }
    if let Some(mut root) = frames.pop() {
        flush_lines(&mut tree, &mut root, document, styles, fonts);
        tree.boxes[0].height = root.cursor + root.margin;
    }
    tree
}

/// Starts a block box for `id` (or its generated text) below what its
/// parent box holds so far.
fn open_block(
    tree: &mut LayoutTree,
    frames: &mut Vec<Frame>,
    document: &Document,
    styles: &Styles,
    fonts: &Fonts,
    id: NodeId,
    style: &ComputedStyle,
) {
    let Some(parent) = frames.last_mut() else {
        return;
    };
    flush_lines(tree, parent, document, styles, fonts);
    let parent_box = parent.box_index;
    let parent_width = tree.boxes[parent_box].width;
    let margin_left = style.margin_left.resolve(parent_width);
    let margin_right = style.margin_right.resolve(parent_width);
    let y = parent.cursor + parent.margin.max(style.margin_top.resolve(parent_width));
    let index = tree.boxes.len();
    tree.boxes.push(BlockBox {
        node: id,
        x: margin_left,
        y,
        width: (parent_width - margin_left - margin_right).max(0.0),
        height: 0.0,
        children: Vec::new(),
        lines: Vec::new(),
    });
    tree.boxes[parent_box].children.push(index);
    frames.push(Frame {
        box_index: index,
        cursor: 0.0,
        margin: 0.0,
        words: Vec::new(),
    });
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
    document: &Document,
    styles: &Styles,
    fonts: &Fonts,
) {
    if frame.words.is_empty() {
        return;
    }
    let words = std::mem::take(&mut frame.words);
    let width = tree.boxes[frame.box_index].width;
    frame.cursor += frame.margin;
    frame.margin = 0.0;
    let mut lines: Vec<Line> = Vec::new();
    let mut current = Line {
        y: frame.cursor,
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
                if gap > 0.0 {
                    let space_at = offset - gap;
                    piece.glyphs.push((font::glyph(&face, ' '), space_at));
                }
                piece
                    .glyphs
                    .extend(glyphs.into_iter().map(|(g, at)| (g, at + offset)));
                piece.range.end = word.range.end;
            }
            _ => current.pieces.push(TextPiece {
                node: word.node,
                pseudo: word.pseudo,
                range: word.range.clone(),
                x,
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
        frame.cursor = last.y + last.height;
    }
    tree.boxes[frame.box_index].lines.extend(lines);
}
