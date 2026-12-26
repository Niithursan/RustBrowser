//! Boxes with round corners in the drawing list: what is inside, and their borders.
//!
//! What a border side shows is cut from the ring between the outer and the inner shape,
//! along lines from the outer corners through the inner ones, as Chromium does it. Like
//! all patterns, dashes and dots are made only where they show.

use super::{Edges, MAX_DASHES, Step, circle, clip, plain_color, shade};
use crate::corners::{Rounded, sides};
use crate::style::{BOTTOM, Border, BorderStyle, Color, LEFT, RIGHT, TOP};
use std::sync::Arc;

type Point = (f32, f32);

/// A box with round corners, shared by the steps that draw it.
#[derive(Debug)]
pub struct RoundBox {
    outer: Rounded,
    /// How wide its border is by side, in whole pixels.
    widths: [f32; 4],
}

/// Something to fill in a box with round corners.
#[derive(Debug)]
pub struct Round {
    shape: Arc<RoundBox>,
    part: Part,
    /// The border sides it is of.
    sides: [bool; 4],
    pub color: Color,
    /// How many dashes or dots there are to draw, and 1 for everything else.
    pub count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    /// All of the box, or what an opaque border leaves of it and half of that border, so
    /// that nothing shows through at its outer edge.
    Inside { under_border: bool },
    /// What is between two shapes that are this part of the border's width further in.
    Band(Band),
    /// Along the middle of the border: how long each is, and how far apart they start.
    Dashes {
        dots: bool,
        /// Of the sides, which how far along something is goes by.
        width: f32,
        dash: f32,
        pitch: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Band {
    Whole,
    OuterThird,
    InnerThird,
    OuterHalf,
    InnerHalf,
}

/// What a border side shows, before it is known how many dashes fit.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Band(Band),
    Dashes { dotted: bool, width: f32 },
}

/// What the rasteriser fills.
pub enum Filled<'a> {
    Rect(Edges),
    /// The part of an outline between these heights.
    Outline(&'a [Point], [f32; 2]),
}

impl RoundBox {
    /// The box, or what is left of it half way in the border.
    fn inside(&self, under_border: bool) -> Rounded {
        let part = if under_border { 0.5 } else { 0.0 };
        self.outer.inset(self.widths.map(|width| width * part))
    }

    pub fn new(outer: Rounded, border: &[Border; 4], scale: f32) -> Arc<RoundBox> {
        let widths = border.map(|side| (side.width * scale).round());
        Arc::new(RoundBox { outer, widths })
    }

    /// The two shapes a band is between.
    fn band(&self, band: Band) -> [Rounded; 2] {
        let widths = self.widths;
        let third = widths.map(|width| ((width + 1.0) / 3.0).floor());
        let half = widths.map(|width| (width / 2.0).floor());
        let last_third = [0, 1, 2, 3].map(|side| widths[side] - third[side]);
        let (from, to) = match band {
            Band::Whole => ([0.0; 4], widths),
            Band::OuterThird => ([0.0; 4], third),
            Band::InnerThird => (last_third, widths),
            Band::OuterHalf => ([0.0; 4], half),
            Band::InnerHalf => (half, widths),
        };
        [from, to].map(|by| self.outer.inset(by))
    }

    /// What `side` has of the border: the corners of the box at its ends, and where the
    /// lines from there through the inner corners reach the inner curves.
    fn side(&self, side: usize) -> [Point; 4] {
        let inner = self.outer.inset(self.widths);
        let split = |corner: usize| {
            let (from, through) = (self.outer.corner(corner), inner.corner(corner));
            let [across, down] = inner.radii[corner];
            let by = (through.0 - from.0, through.1 - from.1);
            let steps = by.0.abs() / across + by.1.abs() / down;
            if across > 0.0 && steps > 0.0 {
                let edges = &inner.edges;
                (
                    (through.0 + by.0 / steps).max(edges.left).min(edges.right),
                    (through.1 + by.1 / steps).max(edges.top).min(edges.bottom),
                )
            } else {
                through
            }
        };
        let (start, end) = match side {
            TOP => (0, 1),
            RIGHT => (1, 2),
            BOTTOM => (2, 3),
            _ => (3, 0),
        };
        [
            self.outer.corner(start),
            self.outer.corner(end),
            split(end),
            split(start),
        ]
    }

    /// The outlines of the outer and the inner shape, point by matching point, and how
    /// far each is along the middle between them for sides of this `width`. The first
    /// point comes again at the end.
    fn ways(&self, width: f32) -> (Vec<[Point; 2]>, Vec<f32>) {
        let fineness = self.outer.fineness();
        let [outer, inner] = self.band(Band::Whole).map(|shape| shape.outline(fineness));
        let mut pairs: Vec<[Point; 2]> =
            outer.into_iter().zip(inner).map(|(a, b)| [a, b]).collect();
        // It starts at the right end of the top left corner.
        pairs.rotate_right(1);
        pairs.extend(pairs.first().copied());
        // Chromium measures whole pixels from the outside.
        let part = (width / 2.0).floor() / width;
        let mut far = 0.0;
        let mut before: Option<Point> = None;
        let along = pairs.iter().map(|pair| {
            let at = between(pair[0], pair[1], part);
            if let Some(before) = before.replace(at) {
                let (x, y) = (at.0 - before.0, at.1 - before.1);
                far += (x * x + y * y).sqrt();
            }
            far
        });
        let along = along.collect();
        (pairs, along)
    }
}

fn middle([a, b]: [Point; 2]) -> Point {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

fn between(a: Point, b: Point, part: f32) -> Point {
    (a.0 + (b.0 - a.0) * part, a.1 + (b.1 - a.1) * part)
}

/// Whether nothing shows through the border, so that the background does not have to reach
/// its outer edge, where it would show in the smoothed pixels.
fn hides(border: &[Border; 4], shape: &RoundBox) -> bool {
    let covers = |(side, width): (&Border, &f32)| {
        let dense = !matches!(
            side.style,
            BorderStyle::Dashed | BorderStyle::Dotted | BorderStyle::Double
        );
        *width > 0.0 && side.color.a == 255 && dense
    };
    border.iter().zip(&shape.widths).all(covers)
}

/// What the background of the box is cut to.
pub fn background(shape: &RoundBox, border: &[Border; 4]) -> Rounded {
    shape.inside(hides(border, shape))
}

/// Fills the box, but for its border if that covers its edge.
pub fn fill(steps: &mut Vec<Step>, shape: &Arc<RoundBox>, border: &[Border; 4], color: Color) {
    if color.a == 0 {
        return;
    }
    steps.push(Step::Round(Box::new(Round {
        shape: shape.clone(),
        part: Part::Inside {
            under_border: hides(border, shape),
        },
        sides: [true; 4],
        color,
        count: 1,
    })));
}

/// Draws the border. Sides that look the same are one step, without a seam between them.
pub fn borders(steps: &mut Vec<Step>, shape: &Arc<RoundBox>, border: &[Border; 4]) {
    let mut groups: Vec<(Look, Color, [bool; 4])> = Vec::new();
    for side in [TOP, RIGHT, BOTTOM, LEFT] {
        let (style, color, width) = (border[side].style, border[side].color, shape.widths[side]);
        if width <= 0.0 || color.a == 0 {
            continue;
        }
        let whole = |color| [Some((Look::Band(Band::Whole), color)), None];
        let halves = |outer: BorderStyle, inner: BorderStyle| {
            [(Band::OuterHalf, outer), (Band::InnerHalf, inner)]
                .map(|(band, style)| Some((Look::Band(band), shade(color, side, style))))
        };
        let looks = match style {
            BorderStyle::None | BorderStyle::Hidden => [None, None],
            BorderStyle::Double if width >= 3.0 => {
                [Band::OuterThird, Band::InnerThird].map(|band| Some((Look::Band(band), color)))
            }
            BorderStyle::Groove if width >= 2.0 => halves(BorderStyle::Inset, BorderStyle::Outset),
            BorderStyle::Ridge if width >= 2.0 => halves(BorderStyle::Outset, BorderStyle::Inset),
            BorderStyle::Dashed | BorderStyle::Dotted => {
                let dotted = style == BorderStyle::Dotted;
                [Some((Look::Dashes { dotted, width }, color)), None]
            }
            _ => whole(plain_color(&border[side], side).unwrap_or(color)),
        };
        for (look, color) in looks.into_iter().flatten() {
            let same = groups.iter_mut().find(|g| (g.0, g.1) == (look, color));
            if let Some((_, _, sides)) = same {
                sides[side] = true;
            } else {
                let mut sides = [false; 4];
                sides[side] = true;
                groups.push((look, color, sides));
            }
        }
    }
    for (look, color, sides) in groups {
        let (part, count) = match look {
            Look::Band(band) => (Part::Band(band), 1),
            Look::Dashes { dotted, width } => {
                let (_, along) = shape.ways(width);
                dashes(along.last().copied().unwrap_or(0.0), dotted, width)
            }
        };
        steps.push(Step::Round(Box::new(Round {
            shape: shape.clone(),
            part,
            sides,
            color,
            count,
        })));
    }
}

/// The dashes or dots of this width that fit all the way round, and how many. It is a
/// plain border if none do.
fn dashes(length: f32, dotted: bool, width: f32) -> (Part, usize) {
    let dots = dotted && width > 3.0;
    let (dash, gap) = match (dotted, width >= 3.0) {
        (true, _) => (width, width),
        (false, true) => (2.0 * width, width),
        (false, false) => (3.0 * width, 2.0 * width),
    };
    // The number of them whose gaps are closest to that, as Chromium chooses it.
    let fewer = (length / (dash + gap)).floor();
    let more = fewer + 1.0;
    let [fewer_gap, more_gap] = [fewer, more].map(|count| length / count - dash);
    let is_fewer = more_gap <= 0.0 || (fewer_gap - gap).abs() < (more_gap - gap).abs();
    let count = if is_fewer { fewer } else { more };
    // Nonsense is no such number either.
    if !(2.0..=4.0 * MAX_DASHES).contains(&count) {
        return (Part::Band(Band::Whole), 1);
    }
    let pitch = length / count;
    let part = Part::Dashes {
        dots,
        width,
        dash,
        pitch,
    };
    (part, count as usize)
}

impl Round {
    /// A rectangle around it.
    pub fn reach(&self) -> Edges {
        self.shape.outer.edges
    }

    /// Whether it is of the border all the way round.
    fn all_sides(&self) -> bool {
        let widths = self.shape.widths.iter();
        widths
            .zip(self.sides)
            .all(|(&width, on)| on || width <= 0.0)
    }

    /// Gives `fill` what is to be filled, as far as it may show inside `shown`.
    pub fn draw(&self, shown: Edges, mut fill: impl FnMut(Filled<'_>)) {
        let reach = self.reach();
        // A pixel more on each side, for what rounding does.
        let away = reach.bottom + 1.0 < shown.top
            || reach.top - 1.0 > shown.bottom
            || reach.right + 1.0 < shown.left
            || reach.left - 1.0 > shown.right;
        if away {
            return;
        }
        match self.part {
            Part::Inside { under_border } => {
                let shape = self.shape.inside(under_border);
                let middle = rows(&[shape]);
                let outline = || shape.outline(shape.fineness());
                in_rows(reach, middle, shown, outline, &mut fill);
                if let Some([top, bottom]) = middle {
                    fill(Filled::Rect(Edges {
                        top,
                        bottom,
                        ..shape.edges
                    }));
                }
            }
            Part::Band(band) => self.draw_band(band, shown, &mut fill),
            Part::Dashes {
                dots,
                width,
                dash,
                pitch,
            } => {
                let (pairs, along) = self.shape.ways(width);
                self.draw_dashes(&pairs, &along, dots, [dash, pitch], shown, &mut fill);
            }
        }
    }

    fn draw_band(&self, band: Band, shown: Edges, fill: &mut impl FnMut(Filled<'_>)) {
        let [outer, inner] = self.shape.band(band);
        // Where sides meet is above or below that too.
        let whole = self.shape.band(Band::Whole);
        let middle = rows(&[outer, inner, whole[1]]);
        let outline = || {
            let fineness = outer.fineness();
            let ring = joined(vec![
                outer.outline(fineness),
                inner.outline(fineness).into_iter().rev().collect(),
            ]);
            if self.all_sides() {
                return ring;
            }
            let sides = (0..4).filter(|&side| self.sides[side]);
            joined(
                sides
                    .map(|side| clip(&ring, &self.shape.side(side)))
                    .collect(),
            )
        };
        in_rows(self.reach(), middle, shown, outline, fill);
        if let Some([top, bottom]) = middle {
            for (side, left, right) in [
                (LEFT, outer.edges.left, inner.edges.left),
                (RIGHT, inner.edges.right, outer.edges.right),
            ] {
                if self.sides[side] && right > left {
                    fill(Filled::Rect(Edges {
                        left,
                        top,
                        right,
                        bottom,
                    }));
                }
            }
        }
    }

    fn draw_dashes(
        &self,
        pairs: &[[Point; 2]],
        along: &[f32],
        dots: bool,
        [dash, pitch]: [f32; 2],
        shown: Edges,
        fill: &mut impl FnMut(Filled<'_>),
    ) {
        let all_sides = self.all_sides();
        let sides: Vec<[Point; 4]> = (0..4)
            .filter(|&side| self.sides[side] && !all_sides)
            .map(|side| self.shape.side(side))
            .collect();
        let everywhere = [f32::NEG_INFINITY, f32::INFINITY];
        let mut draw = |outline: &[Point]| {
            let above = outline.iter().all(|p| p.1 + 1.0 < shown.top);
            let below = outline.iter().all(|p| p.1 - 1.0 > shown.bottom);
            if above || below {
                return;
            }
            if all_sides {
                fill(Filled::Outline(outline, everywhere));
            }
            for side in &sides {
                let cut = clip(outline, side);
                if cut.len() >= 3 {
                    fill(Filled::Outline(&cut, everywhere));
                }
            }
        };
        // The pair at a place, which is after `next - 1` and not after `next`.
        let at = |next: usize, place: f32| {
            let (from, to) = (along[next - 1], along[next]);
            let part = if to > from {
                (place - from) / (to - from)
            } else {
                0.0
            };
            let part = part.clamp(0.0, 1.0);
            let (a, b) = (pairs[next - 1], pairs[next]);
            // Straight across the way there, also where one edge is longer.
            let (from, to) = (middle(a), middle(b));
            let way = (to.0 - from.0, to.1 - from.1);
            let here = between(from, to, part);
            [0, 1].map(|edge| {
                let (from, to) = (a[edge], b[edge]);
                let along = |p: Point| (p.0 - from.0) * way.0 + (p.1 - from.1) * way.1;
                let length = along(to);
                let part = if length > 0.0 {
                    (along(here) / length).clamp(0.0, 1.0)
                } else {
                    part
                };
                between(from, to, part)
            })
        };
        let step_to = |mut next: usize, place: f32| {
            while next + 1 < along.len() && along[next] < place {
                next += 1;
            }
            next
        };
        let widest = self.shape.widths.iter().fold(0.0f32, |a, b| a.max(*b));
        let circle = if dots { circle(dash / 2.0) } else { Vec::new() };
        let mut next = 1;
        for index in 0..self.count {
            let start = index as f32 * pitch;
            next = step_to(next, start);
            let first = at(next, start);
            let (x, y) = middle(first);
            // It ends no further away than it is long, and is as wide as the widest side.
            let reach = dash + widest + 1.0;
            let away = x + reach < shown.left
                || x - reach > shown.right
                || y + reach < shown.top
                || y - reach > shown.bottom;
            if away {
                continue;
            }
            if dots {
                let dot: Vec<Point> = circle.iter().map(|p| (x + p.0, y + p.1)).collect();
                draw(&dot);
                continue;
            }
            let end = step_to(next, start + dash);
            let mut way = vec![first];
            way.extend(&pairs[next..end]);
            way.push(at(end, start + dash));
            let outside = way.iter().map(|pair| pair[0]);
            let inside = way.iter().rev().map(|pair| pair[1]);
            draw(&outside.chain(inside).collect::<Vec<_>>());
        }
    }
}

/// The rows between the corners of all these shapes, where every edge goes straight down.
fn rows(shapes: &[Rounded]) -> Option<[f32; 2]> {
    let (mut top, mut bottom) = (f32::NEG_INFINITY, f32::INFINITY);
    for shape in shapes {
        for corner in 0..4 {
            let (_, y) = shape.corner(corner);
            let [_, down] = shape.radii[corner];
            if sides(corner)[1] == TOP {
                top = top.max((y + down).ceil());
            } else {
                bottom = bottom.min((y - down).floor());
            }
        }
    }
    (bottom > top).then_some([top, bottom])
}

/// Fills an outline above and below the `middle` rows, or all of it without any.
fn in_rows(
    reach: Edges,
    middle: Option<[f32; 2]>,
    shown: Edges,
    outline: impl FnOnce() -> Vec<Point>,
    fill: &mut impl FnMut(Filled<'_>),
) {
    let parts = match middle {
        Some([top, bottom]) => [[reach.top, top], [bottom, reach.bottom]],
        None => [[reach.top, reach.bottom], [0.0, 0.0]],
    };
    let shows = |[top, bottom]: &[f32; 2]| {
        bottom > top && *top <= shown.bottom + 1.0 && *bottom >= shown.top - 1.0
    };
    if parts.iter().any(shows) {
        let outline = outline();
        for part in parts.into_iter().filter(|part| shows(part)) {
            fill(Filled::Outline(&outline, part));
        }
    }
}

/// One outline of several: each goes on from the first point of all and back to it,
/// and what is gone over twice adds nothing.
fn joined(outlines: Vec<Vec<Point>>) -> Vec<Point> {
    let mut points: Vec<Point> = Vec::with_capacity(outlines.iter().map(|o| o.len() + 2).sum());
    for outline in outlines {
        let start = points.first().copied();
        points.extend(&outline);
        points.extend(outline.first());
        points.extend(start);
    }
    points
}
