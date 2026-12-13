//! The drawing list: simple steps in page positions, in screen pixels, that the
//! rasteriser turns into pixels. The scroll position is kept apart from it.

use crate::css::selector::PseudoElement;
use crate::dom::NodeId;
use crate::font::Family;
use crate::layout::LayoutTree;
use crate::style::Color;
use skrifa::GlyphId;
use std::ops::Range;

#[derive(Debug)]
pub enum Step {
    /// Fill the whole picture, before anything else.
    Canvas(Color),
    /// Draw letters with their left edges at `x + offset` and their baseline at
    /// `baseline`.
    #[expect(
        dead_code,
        reason = "node, pseudo and range are room for the lookup and selection; the tracer does not read them"
    )]
    Glyphs {
        node: NodeId,
        /// Set for text a pseudo-element generates; `range` is then in it.
        pseudo: Option<PseudoElement>,
        /// The bytes of the node's text these letters show.
        range: Range<usize>,
        family: Family,
        /// Font size in screen pixels.
        size: f32,
        color: Color,
        x: f32,
        baseline: f32,
        glyphs: Vec<(GlyphId, f32)>,
    },
}

#[derive(Debug, Default)]
pub struct DrawingList {
    pub steps: Vec<Step>,
}

/// Turns a layout into drawing steps at `scale` screen pixels per CSS pixel.
pub fn build(tree: &LayoutTree, scale: f32) -> DrawingList {
    let mut steps = vec![Step::Canvas(Color::WHITE)];
    // (box, its parent's top-left corner on the page, in CSS pixels)
    let mut stack = vec![(0usize, 0.0f32, 0.0f32)];
    while let Some((index, parent_x, parent_y)) = stack.pop() {
        let Some(block) = tree.boxes.get(index) else {
            continue;
        };
        let (left, top) = (parent_x + block.x, parent_y + block.y);
        for line in &block.lines {
            for piece in &line.pieces {
                steps.push(Step::Glyphs {
                    node: piece.node,
                    pseudo: piece.pseudo,
                    range: piece.range.clone(),
                    family: piece.family,
                    size: piece.size * scale,
                    color: piece.color,
                    x: (left + piece.x) * scale,
                    baseline: (top + line.y + line.baseline) * scale,
                    glyphs: piece
                        .glyphs
                        .iter()
                        .map(|&(glyph, at)| (glyph, at * scale))
                        .collect(),
                });
            }
        }
        stack.extend(block.children.iter().rev().map(|&child| (child, left, top)));
    }
    DrawingList { steps }
}
