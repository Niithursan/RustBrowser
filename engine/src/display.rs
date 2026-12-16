//! The drawing list: simple steps in page positions, in screen pixels, that the
//! rasteriser turns into pixels. The scroll position is kept apart from it.
//!
//! Steps follow the painting order of CSS 2 appendix E, which
//! [`LayoutTree::painted`] gives.
//! Box edges are snapped to whole screen pixels here, so that backgrounds
//! and borders are sharp; border widths already are whole screen pixels.

use crate::css::selector::PseudoElement;
use crate::dom::NodeId;
use crate::font::Face;
use crate::layout::{LayoutTree, Painted, Part};
use crate::lines::TextPiece;
use crate::style::{BOTTOM, Border, BorderStyle, Color, LEFT, RIGHT, TOP};
use skrifa::GlyphId;
use std::ops::Range;

#[derive(Debug)]
pub enum Step {
    /// Fill the whole picture, before anything else, with an opaque colour.
    Canvas(Color),
    /// Fill a rectangle whose edges are on whole pixels.
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Color,
    },
    /// Fill a polygon, smoothing its edges.
    Polygon {
        points: Vec<(f32, f32)>,
        color: Color,
    },
    /// Draw letters from one node.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "node, pseudo and range are room for selection; nothing reads them yet"
        )
    )]
    Glyphs {
        node: NodeId,
        /// Set for text a pseudo-element generates; `range` is then in it.
        pseudo: Option<PseudoElement>,
        /// The bytes of the node's text these letters show.
        range: Range<usize>,
        face: Face,
        /// Font size in screen pixels.
        size: f32,
        color: Color,
        baseline: f32,
        /// Each shape and where its left edge and baseline go.
        glyphs: Vec<(GlyphId, f32, f32)>,
    },
}

#[derive(Debug, Default)]
pub struct DrawingList {
    pub steps: Vec<Step>,
}

/// Turns a layout into drawing steps at `scale` screen pixels per CSS pixel.
pub fn build(tree: &LayoutTree, scale: f32) -> DrawingList {
    let mut steps = vec![Step::Canvas(over_white(tree.canvas))];
    for Painted { part, left, top } in tree.painted() {
        let outer = |width: f32, height: f32| Edges {
            left: (left * scale).round(),
            top: (top * scale).round(),
            right: ((left + width) * scale).round(),
            bottom: ((top + height) * scale).round(),
        };
        match part {
            Part::Block(block) => {
                let outer = outer(block.width, block.height);
                box_shape(&mut steps, outer, block.background, &block.border, scale);
            }
            Part::Inline(shape) => {
                let outer = outer(shape.width, shape.height);
                box_shape(&mut steps, outer, shape.background, &shape.border, scale);
            }
            Part::Text(piece) => text(&mut steps, piece, left, top, scale),
        }
    }
    DrawingList { steps }
}

/// Draws a box's background and borders.
fn box_shape(
    steps: &mut Vec<Step>,
    outer: Edges,
    background: Color,
    border: &[Border; 4],
    scale: f32,
) {
    if background.a != 0 && outer.right > outer.left && outer.bottom > outer.top {
        steps.push(Step::Rect {
            x: outer.left,
            y: outer.top,
            width: outer.right - outer.left,
            height: outer.bottom - outer.top,
            color: background,
        });
    }
    borders(steps, outer, border, scale);
}

/// Draws a piece of text and the lines along it.
fn text(steps: &mut Vec<Step>, piece: &TextPiece, left: f32, top: f32, scale: f32) {
    let baseline = ((top + piece.baseline) * scale).round();
    let (from, to) = (
        (left * scale).round(),
        ((left + piece.width) * scale).round(),
    );
    let strokes = |steps: &mut Vec<Step>, over: bool| {
        let shown = piece.strokes.iter().filter(|stroke| {
            stroke.over == over && stroke.color.a != 0 && stroke.thickness > 0.0 && to > from
        });
        steps.extend(shown.map(|stroke| Step::Rect {
            x: from,
            y: baseline + (stroke.y * scale).round(),
            width: to - from,
            height: (stroke.thickness * scale).round(),
            color: stroke.color,
        }));
    };
    strokes(steps, false);
    steps.push(Step::Glyphs {
        node: piece.node,
        pseudo: piece.pseudo,
        range: piece.range.clone(),
        face: piece.face,
        size: piece.size * scale,
        color: piece.color,
        baseline,
        glyphs: piece
            .glyphs
            .iter()
            .map(|glyph| {
                let x = (left + glyph.x) * scale;
                (glyph.id, x, baseline - glyph.y * scale)
            })
            .collect(),
    });
    strokes(steps, true);
}

/// `color` drawn over white, as the canvas sits on a white page.
pub fn over_white(color: Color) -> Color {
    let alpha = u32::from(color.a);
    let mix = |channel: u8| ((u32::from(channel) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
    Color {
        r: mix(color.r),
        g: mix(color.g),
        b: mix(color.b),
        a: 255,
    }
}

/// A rectangle by its edges, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Edges {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Edges {
    /// Moved in by `by` on each side, never past the opposite edge.
    fn inset(self, by: [f32; 4]) -> Edges {
        let left = (self.left + by[LEFT]).min(self.right);
        let top = (self.top + by[TOP]).min(self.bottom);
        Edges {
            left,
            top,
            right: (self.right - by[RIGHT]).max(left),
            bottom: (self.bottom - by[BOTTOM]).max(top),
        }
    }
}

/// How one end of a border side meets the next side.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Corner {
    /// Split along the diagonal from the outer corner to the inner one.
    Diagonal,
    /// This side covers the whole corner.
    Own,
    /// The next side covers it.
    Give,
}

/// The two sides that meet at each end of a side: (start, end), going left
/// to right or top to bottom.
fn neighbours(side: usize) -> (usize, usize) {
    match side {
        TOP | BOTTOM => (LEFT, RIGHT),
        _ => (TOP, BOTTOM),
    }
}

/// The band of `side` between `outer` and `inner`, as four points going
/// around it, with each end shaped by its corner.
fn band(side: usize, outer: Edges, inner: Edges, ends: (Corner, Corner)) -> [(f32, f32); 4] {
    // Along the side: where the outer and inner edges start and end.
    let (outer_start, outer_end, inner_start, inner_end) = match side {
        TOP | BOTTOM => (outer.left, outer.right, inner.left, inner.right),
        _ => (outer.top, outer.bottom, inner.top, inner.bottom),
    };
    let start = match ends.0 {
        Corner::Diagonal => (outer_start, inner_start),
        Corner::Own => (outer_start, outer_start),
        Corner::Give => (inner_start, inner_start),
    };
    let end = match ends.1 {
        Corner::Diagonal => (outer_end, inner_end),
        Corner::Own => (outer_end, outer_end),
        Corner::Give => (inner_end, inner_end),
    };
    // Across the side: the outer edge and the inner edge.
    let (outside, inside) = match side {
        TOP => (outer.top, inner.top),
        BOTTOM => (outer.bottom, inner.bottom),
        LEFT => (outer.left, inner.left),
        _ => (outer.right, inner.right),
    };
    match side {
        TOP | BOTTOM => [
            (start.0, outside),
            (end.0, outside),
            (end.1, inside),
            (start.1, inside),
        ],
        _ => [
            (outside, start.0),
            (outside, end.0),
            (inside, end.1),
            (inside, start.1),
        ],
    }
}

/// Draws one band: a rectangle when its ends are square, a polygon when not.
fn fill(steps: &mut Vec<Step>, points: [(f32, f32); 4], color: Color) {
    if color.a == 0 {
        return;
    }
    let xs = points.map(|p| p.0);
    let ys = points.map(|p| p.1);
    let (left, right) = (min(xs), max(xs));
    let (top, bottom) = (min(ys), max(ys));
    if right <= left || bottom <= top {
        return;
    }
    let square = points
        .iter()
        .all(|&(x, y)| (x == left || x == right) && (y == top || y == bottom));
    if square {
        steps.push(Step::Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
            color,
        });
    } else {
        steps.push(Step::Polygon {
            points: points.to_vec(),
            color,
        });
    }
}

fn min(values: [f32; 4]) -> f32 {
    values.into_iter().fold(f32::INFINITY, f32::min)
}

fn max(values: [f32; 4]) -> f32 {
    values.into_iter().fold(f32::NEG_INFINITY, f32::max)
}

/// The colour a side drawn as one colour shows: `inset` and `outset` shade
/// it. `None` for styles drawn in parts.
fn plain_color(border: &Border, side: usize) -> Option<Color> {
    match border.style {
        BorderStyle::Solid => Some(border.color),
        BorderStyle::Inset | BorderStyle::Outset => Some(shade(border.color, side, border.style)),
        _ => None,
    }
}

/// The largest `f32` below 256, which Chromium scales shaded colours by.
const JUST_UNDER_256: f32 = f32::from_bits(256f32.to_bits() - 1);

/// The colour of `side` drawn `inset` or `outset`: the top and left of an
/// inset border are darker, the bottom and right lighter, and the other way
/// round for outset, as Chromium draws them.
fn shade(color: Color, side: usize, style: BorderStyle) -> Color {
    let darken = matches!(side, TOP | LEFT) == (style == BorderStyle::Inset);
    let distance = |a: Color, b: [u8; 3]| {
        let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).pow(2);
        d(a.r, b[0]) + d(a.g, b[1]) + d(a.b, b[2])
    };
    let rgb = [color.r, color.g, color.b].map(|c| f32::from(c) / 255.0);
    let largest = rgb[0].max(rgb[1]).max(rgb[2]);
    let scaled = |multiplier: f32| {
        let [r, g, b] =
            rgb.map(|c| (c * multiplier * JUST_UNDER_256).floor().clamp(0.0, 255.0) as u8);
        Color {
            r,
            g,
            b,
            a: color.a,
        }
    };
    let grey = Color {
        r: 0x54,
        g: 0x54,
        b: 0x54,
        a: color.a,
    };
    if darken {
        if distance(color, [0, 0, 0]) <= distance(color, [0x20; 3]) {
            return color;
        }
        if largest == 0.0 {
            return grey;
        }
        scaled(((largest - 0.33) / largest).max(0.0))
    } else {
        if distance(color, [255; 3]) <= distance(color, [0xEB; 3]) {
            return color;
        }
        if largest == 0.0 {
            return grey;
        }
        scaled((largest + 0.33).min(1.0) / largest)
    }
}

/// Draws a box's four border sides around `outer`.
fn borders(steps: &mut Vec<Step>, outer: Edges, border: &[Border; 4], scale: f32) {
    let widths = border.map(|b| (b.width * scale).round());
    if widths.iter().all(|&w| w <= 0.0) {
        return;
    }
    let inner = outer.inset(widths);
    // Where two sides drawn in the same plain colour meet, the top or bottom
    // covers the corner, so that no seam shows along the diagonal.
    let same = |a: usize, b: usize| {
        widths[a] > 0.0
            && widths[b] > 0.0
            && plain_color(&border[a], a).is_some()
            && plain_color(&border[a], a) == plain_color(&border[b], b)
    };
    for side in [TOP, RIGHT, BOTTOM, LEFT] {
        if widths[side] <= 0.0 || border[side].color.a == 0 {
            continue;
        }
        let (first, last) = neighbours(side);
        let horizontal = matches!(side, TOP | BOTTOM);
        let corner = |other: usize| match (same(side, other), horizontal) {
            (false, _) => Corner::Diagonal,
            (true, true) => Corner::Own,
            (true, false) => Corner::Give,
        };
        let ends = (corner(first), corner(last));
        let color = border[side].color;
        let width = widths[side];
        match border[side].style {
            BorderStyle::None | BorderStyle::Hidden => {}
            BorderStyle::Solid | BorderStyle::Inset | BorderStyle::Outset => {
                let color = plain_color(&border[side], side).unwrap_or(color);
                fill(steps, band(side, outer, inner, ends), color);
            }
            BorderStyle::Double if width >= 3.0 => {
                // Two lines of a third each, the rest a gap between them.
                let thirds = widths.map(|w| ((w + 1.0) / 3.0).floor());
                let gap_out = outer.inset(thirds);
                let gap_in = inner.inset(thirds.map(|t| -t));
                fill(steps, band(side, outer, gap_out, ends), color);
                fill(steps, band(side, gap_in, inner, ends), color);
            }
            BorderStyle::Double => fill(steps, band(side, outer, inner, ends), color),
            // Too thin to split in halves: one line in the plain colour, as
            // Chromium draws it.
            BorderStyle::Groove | BorderStyle::Ridge if width < 2.0 => {
                fill(steps, band(side, outer, inner, ends), color);
            }
            BorderStyle::Groove | BorderStyle::Ridge => {
                // The outer half sunk and the inner raised, or the other way
                // round.
                let (out_style, in_style) = if border[side].style == BorderStyle::Groove {
                    (BorderStyle::Inset, BorderStyle::Outset)
                } else {
                    (BorderStyle::Outset, BorderStyle::Inset)
                };
                let middle = outer.inset(widths.map(|w| (w / 2.0).floor()));
                fill(
                    steps,
                    band(side, outer, middle, ends),
                    shade(color, side, out_style),
                );
                fill(
                    steps,
                    band(side, middle, inner, ends),
                    shade(color, side, in_style),
                );
            }
            BorderStyle::Dashed | BorderStyle::Dotted => {
                let shape = band(side, outer, inner, (Corner::Diagonal, Corner::Diagonal));
                pattern(steps, side, outer, width, border[side].style, shape, color);
            }
        }
    }
}

/// The gap between dashes that fits whole dashes along `length`, with a dash
/// at each end, closest to `gap`. Chromium chooses it the same way.
fn best_gap(length: f32, dash: f32, gap: f32) -> f32 {
    let fewer = ((length + gap) / (dash + gap)).floor();
    let more = fewer + 1.0;
    let fewer_gap = (length - fewer * dash) / (fewer - 1.0);
    let more_gap = (length - more * dash) / (more - 1.0);
    if more_gap <= 0.0 || (fewer_gap - gap).abs() < (more_gap - gap).abs() {
        fewer_gap
    } else {
        more_gap
    }
}

/// Most dashes or dots drawn along one side; a longer side is drawn solid.
const MAX_DASHES: f32 = 2000.0;

/// Draws a dashed or dotted side: dashes or dots along it, cut to its band.
fn pattern(
    steps: &mut Vec<Step>,
    side: usize,
    outer: Edges,
    width: f32,
    style: BorderStyle,
    shape: [(f32, f32); 4],
    color: Color,
) {
    let horizontal = matches!(side, TOP | BOTTOM);
    let (start, length) = if horizontal {
        (outer.left, outer.right - outer.left)
    } else {
        (outer.top, outer.bottom - outer.top)
    };
    // Across the side: where the band lies.
    let (across_start, across_end) = match side {
        TOP => (outer.top, outer.top + width),
        BOTTOM => (outer.bottom - width, outer.bottom),
        LEFT => (outer.left, outer.left + width),
        _ => (outer.right - width, outer.right),
    };
    let round_dots = style == BorderStyle::Dotted && width >= 3.0;
    let (dash, gap) = match style {
        BorderStyle::Dotted => (width, width),
        _ if width >= 3.0 => (2.0 * width, width),
        _ => (3.0 * width, 2.0 * width),
    };
    if length <= 2.0 * dash + gap || length / (dash + gap) > MAX_DASHES {
        fill(steps, shape, color);
        return;
    }
    let gap = best_gap(length, dash, gap);
    if !gap.is_finite() || gap < 0.0 {
        fill(steps, shape, color);
        return;
    }
    let mut at = start;
    while at < start + length - 0.01 {
        let piece: Vec<(f32, f32)> = if round_dots {
            let radius = width / 2.0;
            let centre_along = at + radius;
            let centre_across = across_start + radius;
            circle(radius)
                .into_iter()
                .map(|(along, across)| {
                    let (a, c) = (centre_along + along, centre_across + across);
                    if horizontal { (a, c) } else { (c, a) }
                })
                .collect()
        } else {
            let end = at + dash;
            [
                (at, across_start),
                (end, across_start),
                (end, across_end),
                (at, across_end),
            ]
            .into_iter()
            .map(|(a, c)| if horizontal { (a, c) } else { (c, a) })
            .collect()
        };
        let cut = clip(&piece, &shape);
        if cut.len() >= 3 {
            steps.push(Step::Polygon { points: cut, color });
        }
        at += dash + gap;
    }
}

/// Points around a circle of `radius` centred on the origin, from `sqrt`
/// alone so that every system finds the same ones.
fn circle(radius: f32) -> Vec<(f32, f32)> {
    let count = 16;
    let mut top = Vec::with_capacity(count + 1);
    for i in 0..=count {
        let x = -radius + 2.0 * radius * i as f32 / count as f32;
        let y = (radius * radius - x * x).max(0.0).sqrt();
        top.push((x, y));
    }
    let bottom: Vec<(f32, f32)> = top[1..count].iter().rev().map(|&(x, y)| (x, -y)).collect();
    top.into_iter().chain(bottom).collect()
}

/// The part of the polygon `subject` inside the convex polygon `shape`
/// (Sutherland and Hodgman).
fn clip(subject: &[(f32, f32)], shape: &[(f32, f32); 4]) -> Vec<(f32, f32)> {
    // Which way round the shape goes decides which side of an edge is in.
    let area: f32 = (0..4)
        .map(|i| {
            let (a, b) = (shape[i], shape[(i + 1) % 4]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum();
    let orientation = if area < 0.0 { -1.0 } else { 1.0 };
    let mut out = subject.to_vec();
    for i in 0..4 {
        let (a, b) = (shape[i], shape[(i + 1) % 4]);
        if a == b {
            continue;
        }
        let side =
            |p: (f32, f32)| orientation * ((b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0));
        let input = std::mem::take(&mut out);
        for (j, &current) in input.iter().enumerate() {
            let previous = input[(j + input.len() - 1) % input.len()];
            let (now, before) = (side(current), side(previous));
            if now >= 0.0 {
                if before < 0.0 {
                    out.push(cross(previous, current, before, now));
                }
                out.push(current);
            } else if before >= 0.0 {
                out.push(cross(previous, current, before, now));
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// Where the segment from `p` to `q` crosses an edge, given their signed
/// distances from it.
fn cross(p: (f32, f32), q: (f32, f32), dp: f32, dq: f32) -> (f32, f32) {
    let t = dp / (dp - dq);
    (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };

    fn solid(width: f32, color: Color) -> Border {
        Border {
            width,
            style: BorderStyle::Solid,
            color,
        }
    }

    fn outer() -> Edges {
        Edges {
            left: 10.0,
            top: 10.0,
            right: 110.0,
            bottom: 60.0,
        }
    }

    #[test]
    fn a_border_of_one_colour_is_four_rectangles() {
        let mut steps = Vec::new();
        borders(&mut steps, outer(), &[solid(2.0, RED); 4], 1.0);
        assert_eq!(steps.len(), 4);
        assert!(steps.iter().all(|s| matches!(s, Step::Rect { .. })));
        // The top covers both corners, the sides only what is between.
        let Step::Rect { width, .. } = steps[0] else {
            panic!()
        };
        assert_eq!(width, 100.0);
        let Step::Rect { height, .. } = steps[1] else {
            panic!()
        };
        assert_eq!(height, 46.0);
    }

    #[test]
    fn sides_of_different_colours_meet_on_the_diagonal() {
        let mut steps = Vec::new();
        let mut sides = [solid(4.0, RED); 4];
        sides[LEFT].color = Color::BLACK;
        borders(&mut steps, outer(), &sides, 1.0);
        let polygons = steps
            .iter()
            .filter(|s| matches!(s, Step::Polygon { .. }))
            .count();
        // The top, bottom and left each have a diagonal end.
        assert_eq!(polygons, 3);
    }

    #[test]
    fn inset_and_outset_shade_like_chromium() {
        let grey = Color {
            r: 128,
            g: 128,
            b: 128,
            a: 255,
        };
        assert_eq!(shade(Color::BLACK, TOP, BorderStyle::Inset), Color::BLACK);
        assert_eq!(
            shade(Color::BLACK, BOTTOM, BorderStyle::Inset),
            Color {
                r: 0x54,
                g: 0x54,
                b: 0x54,
                a: 255
            }
        );
        let dark = shade(grey, TOP, BorderStyle::Inset);
        let light = shade(grey, BOTTOM, BorderStyle::Inset);
        assert!(dark.r < grey.r && light.r > grey.r, "{dark:?} {light:?}");
        assert_eq!(shade(grey, TOP, BorderStyle::Outset), light);
    }

    #[test]
    fn dashes_fit_whole_with_one_at_each_end() {
        let gap = best_gap(100.0, 6.0, 3.0);
        let count = (100.0 + gap) / (6.0 + gap);
        assert!((count - count.round()).abs() < 1e-4, "{count}");
        let mut steps = Vec::new();
        let mut sides = [solid(0.0, RED); 4];
        sides[TOP] = Border {
            width: 3.0,
            style: BorderStyle::Dashed,
            color: RED,
        };
        borders(&mut steps, outer(), &sides, 1.0);
        let first = steps.first().unwrap();
        let Step::Polygon { points, .. } = first else {
            panic!("{first:?}")
        };
        assert!(points.iter().any(|&(x, _)| x == 10.0));
    }

    #[test]
    fn a_groove_too_thin_to_split_is_drawn_in_its_own_colour() {
        let colors = |width: f32| {
            let mut steps = Vec::new();
            let groove = Border {
                width,
                style: BorderStyle::Groove,
                color: RED,
            };
            borders(&mut steps, outer(), &[groove; 4], 1.0);
            steps
                .iter()
                .filter_map(|s| match s {
                    Step::Rect { color, .. } | Step::Polygon { color, .. } => Some(*color),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(colors(1.0).iter().all(|&c| c == RED));
        assert!(colors(2.0).iter().any(|&c| c != RED));
    }

    #[test]
    fn clipping_keeps_what_is_inside() {
        let shape = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let cut = clip(&[(5.0, 5.0), (15.0, 5.0), (15.0, 8.0), (5.0, 8.0)], &shape);
        let xs: Vec<f32> = cut.iter().map(|p| p.0).collect();
        assert!(xs.iter().all(|&x| (5.0..=10.0).contains(&x)), "{cut:?}");
        assert!(clip(&[(20.0, 20.0), (30.0, 20.0), (30.0, 30.0)], &shape).is_empty());
    }

    #[test]
    fn transparent_canvases_are_white() {
        assert_eq!(over_white(Color::TRANSPARENT), Color::WHITE);
        assert_eq!(over_white(RED), RED);
    }
}
