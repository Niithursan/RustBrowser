//! Block layout with lines of text, for the tracer: block boxes stacked down the
//! page with their vertical margins between siblings collapsed, and text broken
//! into lines at spaces.
//!
//! Layout is its own tree. Each box refers to the node it came from by number and
//! never owns it; its position is relative to its parent box, and a finished
//! layout is never edited. The walk uses an explicit stack, never recursion,
//! because the page decides how deep its tree is.

use crate::dom::{Document, NodeData, NodeId};
use crate::font::{self, Family, Fonts};
use crate::style::{Color, Display, Styles};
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
    range: Range<usize>,
    space_before: bool,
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
    // (node, whether its children are done)
    let mut walk: Vec<(NodeId, bool)> = document
        .nodes
        .children(document.root)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|id| (id, false))
        .collect();
    let mut space_pending = false;
    while let Some((id, done)) = walk.pop() {
        let Some(node) = document.nodes.get(id) else {
            continue;
        };
        let Some(style) = styles.of(id) else {
            continue;
        };
        if style.display == Display::None {
            continue;
        }
        match (&node.data, done) {
            (NodeData::Text(text), _) => {
                let Some(frame) = frames.last_mut() else {
                    continue;
                };
                space_pending |= text.starts_with(char::is_whitespace);
                let mut start = None;
                for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
                    match (c.is_whitespace(), start) {
                        (false, None) => start = Some(at),
                        (true, Some(from)) => {
                            frame.words.push(Word {
                                node: id,
                                range: from..at,
                                space_before: space_pending,
                            });
                            space_pending = true;
                            start = None;
                        }
                        (false, Some(_)) | (true, None) => {}
                    }
                }
                space_pending = text.ends_with(char::is_whitespace);
            }
            (NodeData::Element(_), false) => {
                walk.push((id, true));
                let children: Vec<_> = document.nodes.children(id).collect();
                walk.extend(children.into_iter().rev().map(|c| (c, false)));
                if style.display != Display::Block {
                    continue;
                }
                space_pending = false;
                let Some(parent) = frames.last_mut() else {
                    continue;
                };
                flush_lines(&mut tree, parent, document, styles, fonts);
                let parent_box = parent.box_index;
                let parent_width = tree.boxes[parent_box].width;
                let y = parent.cursor + parent.margin.max(style.margin_top);
                let index = tree.boxes.len();
                tree.boxes.push(BlockBox {
                    node: id,
                    x: style.margin_left,
                    y,
                    width: (parent_width - style.margin_left - style.margin_right).max(0.0),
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
            (NodeData::Element(_), true) => {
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
                if let Some(parent) = frames.last_mut() {
                    parent.cursor = bottom;
                    parent.margin = style.margin_bottom;
                }
            }
            // Nothing else is drawn; only elements and text get styles.
            (
                NodeData::Document { .. }
                | NodeData::Doctype { .. }
                | NodeData::Comment(_)
                | NodeData::ProcessingInstruction { .. }
                | NodeData::DocumentFragment,
                _,
            ) => {}
        }
    }
    if let Some(mut root) = frames.pop() {
        flush_lines(&mut tree, &mut root, document, styles, fonts);
        tree.boxes[0].height = root.cursor + root.margin;
    }
    tree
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
        let (Some(text), Some(style)) = (document.text(word.node), styles.of(word.node)) else {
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
