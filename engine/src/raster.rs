//! Turns a drawing list into pixels on the CPU.
//!
//! Letters are filled by our own code from the outlines the font gives: each
//! outline is flattened to straight edges, every edge adds the area it covers to
//! an accumulation buffer, and a running sum along each row gives each pixel's
//! coverage (grey smoothing, nonzero fill). Letters sit on quarter pixels
//! sideways and whole pixels up and down. Only `+ - * /`, `floor`, `ceil` and
//! `sqrt` are used, which IEEE 754 defines exactly, so the same input gives the
//! same pixels on every system.

use crate::bars::{BarPart, DOWN};
use crate::display::round::Filled;
use crate::display::{DrawingList, Edges, GLYPH_REACH, RoundClip, Step, Window};
use crate::finding::Highlights;
use crate::font::{self, Fonts};
use crate::image::{ImageId, Images, decoded::Decoded};
use crate::paint::MOST_ROUND;
use crate::planes::{Plane, Positions};
use crate::selection::Marked;
use crate::shapes::{Key, Shapes};
use crate::style::{Color, Repeat};
use crate::{Drawn, Picture};
use skrifa::{
    GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
};

/// A letter larger than this many pixels on a side is nonsense for its size.
const MAX_GLYPH_SIDE: f32 = 2048.0;
/// Letters of a larger size are filled only where they show, and not kept.
const LARGEST_KEPT: f32 = 512.0;
/// What copies of the picture behind things drawn as one may take, in bytes.
const MAX_SAVED: usize = 256 * 1024 * 1024;
/// Horizontal positions are rounded to this fraction of a pixel.
const SUBPIXEL: f32 = 4.0;

/// What a page draws with.
pub struct Supplies<'a> {
    pub fonts: &'a Fonts,
    pub images: &'a Images,
    /// The letters drawn, kept for the next time.
    pub shapes: &'a mut Shapes,
    /// The pictures decoded for this drawing.
    pub decoded: &'a mut Decoded,
    /// What a person marked, and the colour behind it.
    pub marked: Option<(Marked<'a>, Color)>,
    /// Where the words are that a person looks for.
    pub found: Option<&'a Highlights>,
}

/// Draws the part of the page that shows when everything is at these positions. Only the
/// first `shows` pixels across and down of the picture show it.
pub fn draw(
    list: &DrawingList,
    mut supplies: Supplies<'_>,
    positions: &Positions<'_>,
    shows: [u32; 2],
    picture: &mut Picture,
) -> Drawn {
    let whole = picture.area();
    let limits = Area {
        right: whole.right.min(shows[0].into()),
        bottom: whole.bottom.min(shows[1].into()),
        ..whole
    };
    let mut canvas = Canvas {
        limits,
        cut: limits,
        picture,
        positions,
        scroll: positions.of(Plane::PAGE).by,
        window: Window::default(),
        rounds: &list.rounds,
        veil: Veil::default(),
        filler: Filler::default(),
        groups: Vec::new(),
        saved: 0,
        fade: 1.0,
    };
    for step in &list.steps {
        canvas.step(step, &mut supplies);
    }
    while !canvas.groups.is_empty() {
        canvas.end_fade();
    }
    if list.cut_short {
        Drawn::CutShort
    } else {
        Drawn::Complete
    }
}

/// Whole pixels of the picture, from the first edges up to the last.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

impl Area {
    fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    /// The part of it inside `edges`, which are `right` and `down` pixels further.
    fn cut(self, edges: Edges, [right, down]: [f32; 2]) -> Area {
        // Nonsense becomes 0, and what is too far out the furthest there is.
        Area {
            left: self.left.max((edges.left - right).floor() as i64),
            top: self.top.max((edges.top - down).floor() as i64),
            right: self.right.min((edges.right - right).ceil() as i64),
            bottom: self.bottom.min((edges.bottom - down).ceil() as i64),
        }
    }

    fn bytes(self) -> usize {
        if self.is_empty() {
            return 0;
        }
        ((self.right - self.left) * (self.bottom - self.top) * 4) as usize
    }
}

/// Things being drawn as one, to fade once they are all there.
enum Group {
    /// They are drawn over the picture, which is then mixed with how it was.
    Saved {
        behind: Vec<u8>,
        area: Area,
        alpha: u8,
        /// [`Canvas::limits`] around it.
        limits: Area,
    },
    /// There was no room to keep the picture: each step fades on its own.
    Each {
        /// [`Canvas::fade`] around it.
        fade: f32,
    },
}

/// A picture being drawn, and what holds for the next step.
struct Canvas<'a> {
    picture: &'a mut Picture,
    positions: &'a Positions<'a>,
    /// How far the plane is scrolled that is drawn on.
    scroll: [f32; 2],
    window: Window,
    /// What the group being drawn may draw on.
    limits: Area,
    /// What the next step may draw on: `limits` and `window` together.
    cut: Area,
    rounds: &'a [RoundClip],
    /// What the round corners of the window leave of the picture.
    veil: Veil,
    filler: Filler,
    groups: Vec<Group>,
    /// The bytes the groups keep.
    saved: usize,
    /// Every colour is this opaque, besides its own transparency.
    fade: f32,
}

impl Canvas<'_> {
    fn update(&mut self) {
        let moved = self.positions.of(self.window.plane);
        self.scroll = moved.by;
        let limits = self.limits;
        let limits = moved.cut.map_or(limits, |cut| limits.cut(cut, [0.0; 2]));
        let clip = self.window.clip;
        self.cut = clip.map_or(limits, |clip| limits.cut(clip, self.scroll));
        let around = |round: &usize| self.rounds.get(*round)?.around;
        let rounds = std::iter::successors(self.window.round, around).take(MOST_ROUND);
        // Boxes in the same box follow each other, so most of the corners stay the same.
        let mut before = std::mem::take(&mut self.veil.0);
        for round in rounds {
            let known = before.iter().position(|corners| corners.round == round);
            let corners = match known {
                Some(at) => before.swap_remove(at),
                None => Corners {
                    round,
                    masks: self.corners(round),
                },
            };
            self.veil.0.push(corners);
        }
    }

    /// The coverage of the corners of [`DrawingList::rounds`]' `round`, as far as they are
    /// in the picture.
    fn corners(&mut self, round: usize) -> Vec<Mask> {
        let Some(&RoundClip { shape, plane, .. }) = self.rounds.get(round) else {
            return Vec::new();
        };
        // It can be around the box that scrolls what is drawn.
        let scroll = self.positions.of(plane).by;
        let picture = self.picture.area();
        let areas = [0, 1, 2, 3].map(|corner| shape.corner_area(corner));
        let areas = areas.into_iter().flatten();
        let areas = areas.map(|area| picture.cut(area, scroll));
        let mut shown = areas.filter(|area| !area.is_empty()).peekable();
        if shown.peek().is_none() {
            return Vec::new();
        }
        let outline = shape.outline(shape.fineness());
        shown
            .filter_map(|area| self.filler.fill(edges(&outline, scroll), area).cloned())
            .collect()
    }

    fn start_fade(&mut self, opacity: f32, [scrolled, fixed]: [Option<Edges>; 2]) {
        // What is too faint to see is not drawn at all.
        let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        let within = |edges: Option<Edges>, scroll: [f32; 2]| {
            let area = edges.map(|edges| self.limits.cut(edges, scroll));
            area.filter(|area| alpha != 0 && !area.is_empty())
        };
        let page = self.positions.of(Plane::PAGE).by;
        let area = match (within(scrolled, page), within(fixed, [0.0; 2])) {
            (Some(a), Some(b)) => Area {
                left: a.left.min(b.left),
                top: a.top.min(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
            },
            (one, other) => one.or(other).unwrap_or(Area {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            }),
        };
        if self.saved + area.bytes() > MAX_SAVED {
            self.groups.push(Group::Each { fade: self.fade });
            self.fade *= opacity;
            return;
        }
        self.saved += area.bytes();
        self.groups.push(Group::Saved {
            behind: self.picture.copy(area),
            area,
            alpha,
            limits: self.limits,
        });
        self.limits = area;
        self.update();
    }

    fn end_fade(&mut self) {
        match self.groups.pop() {
            Some(Group::Saved {
                behind,
                area,
                alpha,
                limits,
            }) => {
                self.saved -= area.bytes();
                self.picture.mix(&behind, area, alpha);
                self.limits = limits;
                self.update();
            }
            Some(Group::Each { fade }) => self.fade = fade,
            None => {}
        }
    }

    /// Draws the part of a picture that shows.
    fn draw_image(
        &mut self,
        image: ImageId,
        (area, tile): (Edges, Edges),
        repeat: Repeat,
        pinned: bool,
        supplies: &mut Supplies<'_>,
    ) {
        let mut shown = self.cut.cut(area, self.scroll);
        // Far enough out that nothing shows, and that nothing overflows.
        const FAR: f32 = (1u64 << 40) as f32;
        let [right, down] = if pinned { [0.0; 2] } else { self.scroll };
        let [left, top] = [tile.left - right, tile.top - down].map(|at| at.clamp(-FAR, FAR) as i64);
        let [across, down] = tile.sides(repeat);
        if !repeat.across {
            shown.left = shown.left.max(left);
            shown.right = shown.right.min(left + i64::from(across.length));
        }
        if !repeat.down {
            shown.top = shown.top.max(top);
            shown.bottom = shown.bottom.min(top + i64::from(down.length));
        }
        if shown.is_empty() || across.length == 0 || down.length == 0 {
            return;
        }
        let places = |from: i64, to: i64, start: i64, side: crate::image::Side| -> Vec<u32> {
            let length = i64::from(side.length);
            let place = |at: i64| (at - start).rem_euclid(length) as u32;
            (from..to).map(place).collect()
        };
        let columns = places(shown.left, shown.right, left, across);
        let rows = places(shown.top, shown.bottom, top, down);
        let sides = [across, down];
        let image = (supplies.images, image);
        let Some(tile) = supplies.decoded.tile(image, sides, columns, rows) else {
            return;
        };
        // In 255ths, as each pixel's own opacity.
        let fade = (self.fade * 255.0).round() as u32;
        let mut veiled = Vec::new();
        for (row, y) in (shown.top..shown.bottom).enumerate() {
            let veiled = self.veil.row(y, shown.left, shown.right, &mut veiled);
            let pixels = self.picture.row(y, shown.left, shown.right);
            let pixels = pixels.as_chunks_mut::<4>().0.iter_mut();
            for (at, (pixel, [r, g, b, a])) in pixels.zip(tile.row(row)).enumerate() {
                let mut alpha = (u32::from(a) * fade + 127) / 255;
                if let Some(veiled) = veiled {
                    alpha = (alpha * u32::from(veiled[at]) + 127) / 255;
                }
                // Most pixels of most pictures: there is nothing to mix.
                if alpha == 255 {
                    pixel[..3].copy_from_slice(&[r, g, b]);
                    continue;
                }
                blend_pixel(pixel, [r, g, b, 255], alpha as u16);
            }
        }
    }

    fn fill_polygon(&mut self, points: &[(f32, f32)], color: Color) {
        self.fill_rows(points, color, self.cut);
    }

    /// Fills the part of a polygon in `area`.
    fn fill_rows(&mut self, points: &[(f32, f32)], color: Color, area: Area) {
        if let Some(mask) = self.filler.fill(edges(points, self.scroll), area) {
            self.picture.blend(mask, (0, 0), color, area, &self.veil);
        }
    }

    /// Fills whole pixels between these edges on the page.
    fn fill_rect(&mut self, edges: Edges, color: Color) {
        let [right, down] = self.scroll;
        let edges = Edges {
            left: edges.left - right,
            top: edges.top - down,
            right: edges.right - right,
            bottom: edges.bottom - down,
        };
        self.picture.fill_rect(edges, color, self.cut, &self.veil);
    }

    /// What of the page may be drawn on.
    fn shown(&self) -> Edges {
        let Area {
            left,
            top,
            right,
            bottom,
        } = self.cut;
        let [across, down] = self.scroll;
        Edges {
            left: left as f32 + across,
            top: top as f32 + down,
            right: right as f32 + across,
            bottom: bottom as f32 + down,
        }
    }

    /// Whether something between these edges on the page may show. Most of a long
    /// page does not, so this is asked before anything else.
    fn may_show(&self, top: f32, bottom: f32) -> bool {
        // A pixel more on each side, for what rounding does. Nonsense may show.
        let above = bottom - self.scroll[DOWN] + 1.0 < self.cut.top as f32;
        let below = top - self.scroll[DOWN] - 1.0 > self.cut.bottom as f32;
        !above && !below
    }

    fn step(&mut self, step: &Step, supplies: &mut Supplies<'_>) {
        let fade = self.fade;
        let color = |color: &Color| Color {
            a: (f32::from(color.a) * fade).round() as u8,
            ..*color
        };
        match step {
            Step::Window(window) => {
                self.window = *window;
                self.update();
            }
            Step::Fade { opacity, bounds } => self.start_fade(*opacity, *bounds),
            Step::FadeEnd => self.end_fade(),
            Step::Canvas(color) => self.picture.fill(*color),
            _ if self.cut.is_empty() => {}
            Step::Rect {
                x,
                y,
                width,
                height,
                color: own,
            } => {
                if !self.may_show(*y, y + height) {
                    return;
                }
                let edges = Edges {
                    left: *x,
                    top: *y,
                    right: x + width,
                    bottom: y + height,
                };
                self.fill_rect(edges, color(own));
            }
            Step::Picture {
                image,
                area,
                tile,
                repeat,
                pinned,
            } => self.draw_image(*image, (*area, *tile), *repeat, *pinned, supplies),
            Step::Bars { number, .. } => {
                for BarPart { area, color: rgb } in self.positions.bars(*number) {
                    let [r, g, b] = rgb;
                    self.fill_rect(area, color(&Color { r, g, b, a: 255 }));
                }
            }
            Step::Polygon { points, color: own } => self.fill_polygon(points, color(own)),
            Step::Pattern(pattern) => {
                let own = color(&pattern.color);
                pattern.outlines(self.shown(), |outline| self.fill_polygon(outline, own));
            }
            Step::Round(round) => {
                let own = color(&round.color);
                round.draw(self.shown(), |filled| match filled {
                    Filled::Rect(edges) => self.fill_rect(edges, own),
                    Filled::Outline(points, [top, bottom]) => {
                        let rows = Edges {
                            left: f32::NEG_INFINITY,
                            top,
                            right: f32::INFINITY,
                            bottom,
                        };
                        self.fill_rows(points, own, self.cut.cut(rows, self.scroll));
                    }
                });
            }
            Step::Glyphs {
                node,
                pseudo,
                face,
                size,
                color: own,
                baseline,
                glyphs,
                ..
            } => {
                // What a style sheet generates cannot be marked.
                if let Some((marked, behind)) = &supplies.marked
                    && pseudo.is_none()
                    && let [top, bottom] = glyphs.line()
                    && self.may_show(top, bottom)
                    && let Some(part) = marked.part(*node)
                    && let Some([left, right]) = glyphs.extents()(&part)
                {
                    let edges = Edges {
                        left,
                        top,
                        right,
                        bottom,
                    };
                    self.fill_rect(edges, color(behind));
                }
                let mut found = Vec::new();
                if let Some(highlights) = supplies.found
                    && let [top, bottom] = glyphs.line()
                    && self.may_show(top, bottom)
                    && let Some(bytes) = glyphs.bytes()
                {
                    let from = highlights.from(*node, *pseudo, bytes.start);
                    let mut extents = None;
                    for (part, behind) in from.take_while(|(part, _)| part.start < bytes.end) {
                        let extent = extents.get_or_insert_with(|| glyphs.extents());
                        let Some([left, right]) = extent(part) else {
                            continue;
                        };
                        let edges = Edges {
                            left,
                            top,
                            right,
                            bottom,
                        };
                        self.fill_rect(edges, color(&behind));
                        found.push([left, right]);
                    }
                }
                // Text far above or below what shows is not worth filling.
                let reach = GLYPH_REACH * size;
                let [across, down] = self.scroll;
                let seen = baseline - down;
                let (top, bottom) = (self.cut.top as f32, self.cut.bottom as f32);
                if !seen.is_finite() || seen + reach < top || seen - reach > bottom {
                    return;
                }
                let own = color(own);
                let on_highlight = color(&Color::BLACK);
                for (glyph, x, y) in glyphs.placed() {
                    // Black is readable on the highlight, whatever the page's colours are.
                    let last = found.partition_point(|[left, _]| *left <= x + 0.5);
                    let highlight = last.checked_sub(1).and_then(|last| found.get(last));
                    let is_found = highlight.is_some_and(|[_, right]| x + 0.5 < *right);
                    let own = if is_found { on_highlight } else { own };
                    let at = (x * SUBPIXEL).round() / SUBPIXEL - across;
                    let whole = at.floor();
                    // Only for a shape that is not kept, as reading the font takes
                    // longer than drawing a word.
                    let outline = |shift: f32| {
                        let font = supplies.fonts.outlines(*face)?;
                        let mut pen = Flatten::new(shift);
                        if glyph == GlyphId::NOTDEF {
                            missing(&mut pen, font::advance(&font, glyph, *size), *size);
                        } else {
                            let size = Size::new(*size);
                            let settings = DrawSettings::unhinted(size, LocationRef::default());
                            let outline = font.outline_glyphs().get(glyph)?;
                            outline.draw(settings, &mut pen).ok()?;
                        }
                        Some(pen)
                    };
                    let baseline = y.round() - down;
                    if *size > LARGEST_KEPT {
                        let edges = outline(at).map(|pen| pen.edges).unwrap_or_default();
                        let edges = edges.iter();
                        let moved = edges.map(|edge| edge.map(|(x, down)| (x, down + baseline)));
                        if let Some(mask) = self.filler.fill(moved, self.cut) {
                            self.picture.blend(mask, (0, 0), own, self.cut, &self.veil);
                        }
                        continue;
                    }
                    let key = Key {
                        face: *face,
                        glyph,
                        size: size.to_bits(),
                        quarter: ((at - whole) * SUBPIXEL) as u8,
                    };
                    let mask = supplies
                        .shapes
                        .get(key, || outline(at - whole)?.into_mask());
                    if let Some(mask) = mask {
                        let (x, y) = (whole as i64, baseline as i64);
                        self.picture.blend(mask, (x, y), own, self.cut, &self.veil);
                    }
                }
            }
        }
    }
}

/// The edges of a polygon on the page, which is scrolled `right` and `down`.
fn edges(
    points: &[(f32, f32)],
    [right, down]: [f32; 2],
) -> impl Iterator<Item = [(f32, f32); 2]> + Clone + '_ {
    points.iter().enumerate().map(move |(i, &a)| {
        let b = points[(i + 1) % points.len()];
        [a, b].map(|(x, y)| (x - right, y - down))
    })
}

/// What round corners leave: the coverage of each in the pixels of the picture it is in.
/// Everything else shows in full.
#[derive(Default)]
struct Veil(Vec<Corners>);

/// Of one shape in [`DrawingList::rounds`].
struct Corners {
    /// Which it is.
    round: usize,
    masks: Vec<Mask>,
}

impl Veil {
    /// How much shows of the pixels in a row, or `None` if all of them do in full.
    fn row<'r>(&self, y: i64, left: i64, right: i64, row: &'r mut Vec<u8>) -> Option<&'r [u8]> {
        row.clear();
        for mask in self.0.iter().flat_map(|corners| &corners.masks) {
            let end = mask.left + mask.width as i64;
            let (from, to) = (left.max(mask.left), right.min(end));
            if from >= to || !(mask.top..mask.top + mask.height as i64).contains(&y) {
                continue;
            }
            if row.is_empty() {
                row.resize((right - left) as usize, 255);
            }
            let start = (y - mask.top) as usize * mask.width;
            let columns = (from - mask.left) as usize..(to - mask.left) as usize;
            let covered = &mask.coverage[start + columns.start..start + columns.end];
            for (shows, &covered) in row[(from - left) as usize..].iter_mut().zip(covered) {
                *shows = over_255(u16::from(*shows) * u16::from(covered)) as u8;
            }
        }
        (!row.is_empty()).then_some(row)
    }
}

/// Draws the empty box that stands for a character the font does not have.
/// Most of the shipped fonts have a blank there.
fn missing(pen: &mut Flatten, advance: f32, size: f32) {
    let thick = (size / 16.0).max(1.0);
    let (left, right) = (advance * 0.1, advance * 0.9);
    let top = size * 0.66;
    pen.move_to(left, 0.0);
    pen.line_to(left, top);
    pen.line_to(right, top);
    pen.line_to(right, 0.0);
    pen.close();
    // The other way round, which cuts it out.
    pen.move_to(left + thick, thick);
    pen.line_to(right - thick, thick);
    pen.line_to(right - thick, top - thick);
    pen.line_to(left + thick, top - thick);
    pen.close();
}

/// A rectangle around edges: left, top, right and bottom. `None` when there are
/// none, or one is nowhere.
fn bounds(edges: impl Iterator<Item = [(f32, f32); 2]>) -> Option<[f32; 4]> {
    let mut bounds: Option<[f32; 4]> = None;
    for (x, y) in edges.flatten() {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let [left, top, right, bottom] = bounds.unwrap_or([x, y, x, y]);
        bounds = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
    }
    bounds
}

/// Fills shapes that are not kept, one after the other in the same memory.
#[derive(Default)]
struct Filler {
    buffer: Accumulator,
    mask: Mask,
}

impl Filler {
    /// The coverage of the outline `edges` make in the picture, for the part of it
    /// inside `area` alone: however large a shape is, it costs no more than that.
    fn fill(
        &mut self,
        edges: impl Iterator<Item = [(f32, f32); 2]> + Clone,
        area: Area,
    ) -> Option<&Mask> {
        let [left, top, right, bottom] = bounds(edges.clone())?;
        let shape = Edges {
            left,
            top,
            right,
            bottom,
        };
        let area = area.cut(shape, [0.0; 2]);
        if area.is_empty() {
            return None;
        }
        let (width, height) = (
            (area.right - area.left) as usize,
            (area.bottom - area.top) as usize,
        );
        let (left, top) = (area.left as f32, area.top as f32);
        self.buffer.start(width, height);
        for [a, b] in edges {
            self.buffer
                .cut_edge((a.0 - left, a.1 - top), (b.0 - left, b.1 - top));
        }
        (self.mask.left, self.mask.top) = (area.left, area.top);
        (self.mask.width, self.mask.height) = (width, height);
        self.buffer.coverage(&mut self.mask.coverage);
        Some(&self.mask)
    }
}

/// A shape's coverage, 0 to 255 per pixel, and where its top-left pixel is: for
/// a letter from the pen position on the baseline.
#[derive(Clone, Debug, Default)]
pub struct Mask {
    pub left: i64,
    pub top: i64,
    pub width: usize,
    pub height: usize,
    pub coverage: Vec<u8>,
}

/// Collects an outline as straight edges in pixels, y pointing down.
struct Flatten {
    shift: f32,
    edges: Vec<[(f32, f32); 2]>,
    start: (f32, f32),
    at: (f32, f32),
}

impl Flatten {
    fn new(shift: f32) -> Self {
        Self {
            shift,
            edges: Vec::new(),
            start: (0.0, 0.0),
            at: (0.0, 0.0),
        }
    }

    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        (x + self.shift, -y)
    }

    fn edge_to(&mut self, to: (f32, f32)) {
        self.edges.push([self.at, to]);
        self.at = to;
    }

    fn into_mask(self) -> Option<Mask> {
        let [min_x, min_y, max_x, max_y] = bounds(self.edges.iter().copied())?;
        let (left, top) = (min_x.floor(), min_y.floor());
        let (width, height) = (max_x.ceil() - left, max_y.ceil() - top);
        if width <= 0.0 || height <= 0.0 || width > MAX_GLYPH_SIDE || height > MAX_GLYPH_SIDE {
            return None;
        }
        let (width, height) = (width as usize, height as usize);
        let mut buffer = Accumulator::default();
        buffer.start(width, height);
        for &[a, b] in &self.edges {
            buffer.edge((a.0 - left, a.1 - top), (b.0 - left, b.1 - top));
        }
        let mut coverage = Vec::with_capacity(width * height);
        buffer.coverage(&mut coverage);
        Some(Mask {
            left: left as i64,
            top: top as i64,
            width,
            height,
            coverage,
        })
    }
}

impl OutlinePen for Flatten {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.start = self.point(x, y);
        self.at = self.start;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let to = self.point(x, y);
        self.edge_to(to);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (p0, p1, p2) = (self.at, self.point(cx, cy), self.point(x, y));
        let dx = p0.0 - 2.0 * p1.0 + p2.0;
        let dy = p0.1 - 2.0 * p1.1 + p2.1;
        let steps = segments(dx * dx + dy * dy);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            let to = (
                u * u * p0.0 + 2.0 * u * t * p1.0 + t * t * p2.0,
                u * u * p0.1 + 2.0 * u * t * p1.1 + t * t * p2.1,
            );
            self.edge_to(to);
        }
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (p0, p1, p2, p3) = (
            self.at,
            self.point(cx0, cy0),
            self.point(cx1, cy1),
            self.point(x, y),
        );
        let d1 = (p0.0 - 2.0 * p1.0 + p2.0, p0.1 - 2.0 * p1.1 + p2.1);
        let d2 = (p1.0 - 2.0 * p2.0 + p3.0, p1.1 - 2.0 * p2.1 + p3.1);
        let deviation = (d1.0 * d1.0 + d1.1 * d1.1).max(d2.0 * d2.0 + d2.1 * d2.1);
        let steps = segments(deviation * 2.0);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            let to = (
                a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
                a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
            );
            self.edge_to(to);
        }
    }

    fn close(&mut self) {
        if self.at != self.start {
            self.edge_to(self.start);
        }
    }
}

/// How many straight edges replace a curve whose control points stray from a
/// straight line by `deviation` (squared pixels): enough to keep within about a
/// tenth of a pixel, at most 64.
fn segments(deviation: f32) -> usize {
    if !deviation.is_finite() || deviation < 0.1 {
        return 1;
    }
    let steps = 1.0 + (3.0 * deviation).sqrt().sqrt().floor();
    steps.min(64.0) as usize
}

/// Signed area per pixel; a running sum along a row gives coverage.
#[derive(Default)]
struct Accumulator {
    width: usize,
    height: usize,
    /// One spare column on the right takes area from edges on the last column.
    area: Vec<f32>,
}

impl Accumulator {
    /// Makes it an empty one of this size.
    fn start(&mut self, width: usize, height: usize) {
        (self.width, self.height) = (width, height);
        self.area.clear();
        self.area.resize((width + 2) * height, 0.0);
    }

    fn add(&mut self, row: usize, column: i64, value: f32) {
        let column = column.clamp(0, self.width as i64 + 1) as usize;
        if let Some(cell) = self.area.get_mut(row * (self.width + 2) + column) {
            *cell += value;
        }
    }

    /// The same as [`Accumulator::edge`] for one that may reach far out on either
    /// side, which would take a step for every pixel on its way.
    fn cut_edge(&mut self, a: (f32, f32), b: (f32, f32)) {
        let width = self.width as f32;
        let inside = |p: (f32, f32)| (0.0..=width).contains(&p.0);
        if inside(a) && inside(b) {
            self.edge(a, b);
            return;
        }
        // Cut where it crosses the two sides. What is past one is moved onto it,
        // where it covers the same pixels.
        let crossing = |side: f32| {
            let (from, to) = (f64::from(a.0), f64::from(b.0));
            let along = (f64::from(side) - from) / (to - from);
            let y = f64::from(a.1) + (f64::from(b.1) - f64::from(a.1)) * along;
            (along > 0.0 && along < 1.0).then_some((side, y as f32))
        };
        let mut crossings = [crossing(0.0), crossing(width)];
        if a.0 > b.0 {
            crossings.reverse();
        }
        let held = |p: (f32, f32)| (p.0.clamp(0.0, width), p.1);
        let mut from = a;
        for to in crossings.into_iter().flatten() {
            self.edge(held(from), to);
            from = to;
        }
        self.edge(held(from), held(b));
    }

    /// Adds the area to the left of the edge from `a` to `b`, in buffer pixels.
    fn edge(&mut self, a: (f32, f32), b: (f32, f32)) {
        if a.1 == b.1 {
            return;
        }
        let (direction, top, bottom) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
        let slope = (bottom.0 - top.0) / (bottom.1 - top.1);
        let first = top.1.max(0.0).floor() as usize;
        let last = (bottom.1.ceil().max(0.0) as usize).min(self.height);
        let mut x = top.0 + (first as f32 - top.1).max(0.0) * slope;
        for row in first..last {
            let row_top = (row as f32).max(top.1);
            let row_bottom = (row as f32 + 1.0).min(bottom.1);
            let dy = row_bottom - row_top;
            if dy <= 0.0 {
                continue;
            }
            let next = x + slope * dy;
            let d = dy * direction;
            let (x0, x1) = if x < next { (x, next) } else { (next, x) };
            let x0_floor = x0.floor();
            let x1_ceil = x1.ceil();
            let (i0, i1) = (x0_floor as i64, x1_ceil as i64);
            if i1 <= i0 + 1 {
                // Within one column: split by the average position.
                let middle = 0.5 * (x + next) - x0_floor;
                self.add(row, i0, d - d * middle);
                self.add(row, i0 + 1, d * middle);
            } else {
                let inverse = 1.0 / (x1 - x0);
                let x0_part = x0 - x0_floor;
                let first_area = 0.5 * inverse * (1.0 - x0_part) * (1.0 - x0_part);
                let x1_part = x1 - x1_ceil + 1.0;
                let last_area = 0.5 * inverse * x1_part * x1_part;
                self.add(row, i0, d * first_area);
                if i1 == i0 + 2 {
                    self.add(row, i0 + 1, d * (1.0 - first_area - last_area));
                } else {
                    let second = inverse * (1.5 - x0_part);
                    self.add(row, i0 + 1, d * (second - first_area));
                    for column in i0 + 2..i1 - 1 {
                        self.add(row, column, d * inverse);
                    }
                    let before_last = second + (i1 - i0 - 3) as f32 * inverse;
                    self.add(row, i1 - 1, d * (1.0 - before_last - last_area));
                }
                self.add(row, i1, d * last_area);
            }
            x = next;
        }
    }

    /// Replaces what is in `out` with the coverage.
    fn coverage(&self, out: &mut Vec<u8>) {
        out.clear();
        for row in self.area.chunks(self.width + 2) {
            let mut sum = 0.0f32;
            for &cell in &row[..self.width] {
                sum += cell;
                let value = sum.abs().min(1.0);
                // Rounds down, as the value is never negative; `floor` is a call here.
                out.push((value * 255.0 + 0.5) as u8);
            }
        }
    }
}

/// `value` divided by 255 and rounded to the nearest whole number, for products
/// of two bytes.
fn over_255(value: u16) -> u16 {
    let value = value + 128;
    (value + (value >> 8)) >> 8
}

/// `over` drawn on `under`, `alpha` of 255 parts opaque, for two bytes at once:
/// those that `TWO` covers, each with a byte of room above it. The products and
/// [`over_255`] of them stay within their 16 bits.
fn mix_two(under: u32, over: u32, alpha: u32) -> u32 {
    const TWO: u32 = 0x00FF_00FF;
    let mixed = (over & TWO) * alpha + (under & TWO) * (255 - alpha) + 0x0080_0080;
    ((mixed + ((mixed >> 8) & TWO)) >> 8) & TWO
}

/// Blends `source`, which is this opaque, into pixels as far as each is covered. Large
/// shapes cover most of their pixels in full or not at all, so those go many at a time.
fn blend_row(pixels: &mut [[u8; 4]], covered: &[u8], source: [u8; 4], alpha: u16) {
    const MANY: usize = 16;
    for (pixels, covered) in pixels.chunks_mut(MANY).zip(covered.chunks(MANY)) {
        // Without an early end, so that the compiler looks at all of them at once.
        let (all, any) = covered
            .iter()
            .fold((255, 0), |(all, any), &c| (all & c, any | c));
        if any == 0 {
            continue;
        }
        if all == 255 && alpha == 255 && pixels.len() == covered.len() {
            pixels.fill(source);
            continue;
        }
        for (pixel, &covered) in pixels.iter_mut().zip(covered) {
            blend_pixel(pixel, source, over_255(alpha * u16::from(covered)));
        }
    }
}

/// `over` drawn on a pixel, `alpha` of 255 parts opaque. Pictures are opaque, and
/// so is `over`.
fn blend_pixel(under: &mut [u8; 4], over: [u8; 4], alpha: u16) {
    let (below, over, alpha) = (
        u32::from_le_bytes(*under),
        u32::from_le_bytes(over),
        u32::from(alpha),
    );
    let (even, odd) = (
        mix_two(below, over, alpha),
        mix_two(below >> 8, over >> 8, alpha),
    );
    *under = (even | (odd << 8)).to_le_bytes();
}

impl Picture {
    fn fill(&mut self, color: Color) {
        let pixels = self.pixels.as_chunks_mut::<4>().0;
        pixels.fill([color.r, color.g, color.b, 255]);
    }

    fn area(&self) -> Area {
        Area {
            left: 0,
            top: 0,
            right: i64::from(self.width),
            bottom: i64::from(self.height),
        }
    }

    /// The bytes of one row between two pixels, both inside the picture.
    fn row(&mut self, y: i64, left: i64, right: i64) -> &mut [u8] {
        let start = y * i64::from(self.width);
        let bytes = ((start + left) * 4) as usize..((start + right) * 4) as usize;
        self.pixels.get_mut(bytes).unwrap_or_default()
    }

    /// Copies the pixels of `area`.
    fn copy(&mut self, area: Area) -> Vec<u8> {
        let mut copy = Vec::with_capacity(area.bytes());
        if !area.is_empty() {
            for y in area.top..area.bottom {
                copy.extend_from_slice(self.row(y, area.left, area.right));
            }
        }
        copy
    }

    /// Mixes `area` with how it was before: `alpha` of 255 parts are what it is
    /// now.
    fn mix(&mut self, before: &[u8], area: Area, alpha: u8) {
        if area.is_empty() {
            return;
        }
        let alpha = u16::from(alpha);
        let rows = before.chunks_exact((area.right - area.left) as usize * 4);
        for (y, before) in (area.top..area.bottom).zip(rows) {
            let row = self.row(y, area.left, area.right).as_chunks_mut::<4>().0;
            for (now, before) in row.iter_mut().zip(before.as_chunks::<4>().0) {
                let over = std::mem::replace(now, *before);
                blend_pixel(now, over, alpha);
            }
        }
    }

    /// Fills the pixels between `edges`, rounded to whole ones, as far as they are in
    /// `area` and `veil` leaves them, blending when the colour is not opaque.
    fn fill_rect(&mut self, edges: Edges, color: Color, area: Area, veil: &Veil) {
        let edges = Edges {
            left: edges.left.round(),
            top: edges.top.round(),
            right: edges.right.round(),
            bottom: edges.bottom.round(),
        };
        let area = area.cut(edges, [0.0; 2]);
        if area.is_empty() || color.a == 0 {
            return;
        }
        let source = [color.r, color.g, color.b, 255];
        let alpha = u16::from(color.a);
        let mut veiled = Vec::new();
        for y in area.top..area.bottom {
            let pixels = self.row(y, area.left, area.right).as_chunks_mut::<4>().0;
            if let Some(veiled) = veil.row(y, area.left, area.right, &mut veiled) {
                blend_row(pixels, veiled, source, alpha);
            } else if alpha == 255 {
                pixels.fill(source);
            } else {
                for pixel in pixels {
                    blend_pixel(pixel, source, alpha);
                }
            }
        }
    }

    /// Blends `color` through `mask`, whose origin is at (`x`, `y`), as far as
    /// that is in `area` and `veil` leaves it.
    fn blend(&mut self, mask: &Mask, (x, y): (i64, i64), color: Color, area: Area, veil: &Veil) {
        // Far enough out that nothing shows, and that nothing overflows.
        const FAR: i64 = 1 << 40;
        let (x, y) = (x.clamp(-FAR, FAR), y.clamp(-FAR, FAR));
        let (from_x, from_y) = (x + mask.left, y + mask.top);
        let left = area.left.max(from_x);
        let right = area.right.min(from_x + mask.width as i64);
        let top = area.top.max(from_y);
        let bottom = area.bottom.min(from_y + mask.height as i64);
        if left >= right {
            return;
        }
        let source = [color.r, color.g, color.b, 255];
        let mut veiled = Vec::new();
        for y in top..bottom {
            let veiled = veil.row(y, left, right, &mut veiled);
            let start = (y - from_y) as usize * mask.width;
            let columns = (left - from_x) as usize..(right - from_x) as usize;
            let covered = mask
                .coverage
                .get(start + columns.start..start + columns.end);
            let pixels = self.row(y, left, right).as_chunks_mut::<4>().0;
            let covered = covered.unwrap_or_default();
            let Some(veiled) = veiled else {
                blend_row(pixels, covered, source, u16::from(color.a));
                continue;
            };
            for ((pixel, &coverage), &shows) in pixels.iter_mut().zip(covered).zip(veiled) {
                if coverage == 0 {
                    continue;
                }
                let alpha = over_255(u16::from(coverage) * u16::from(color.a));
                blend_pixel(pixel, source, over_255(alpha * u16::from(shows)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(size: f32) -> Mask {
        let mut pen = Flatten::new(0.0);
        pen.move_to(0.0, 0.0);
        pen.line_to(size, 0.0);
        pen.line_to(size, size);
        pen.line_to(0.0, size);
        pen.close();
        pen.into_mask().unwrap()
    }

    #[test]
    fn a_whole_pixel_square_is_fully_covered() {
        let mask = square(3.0);
        assert_eq!(
            (mask.width, mask.height, mask.left, mask.top),
            (3, 3, 0, -3)
        );
        assert!(
            mask.coverage.iter().all(|&c| c == 255),
            "{:?}",
            mask.coverage
        );
    }

    #[test]
    fn a_half_pixel_shift_gives_half_covered_edges() {
        let mut pen = Flatten::new(0.5);
        pen.move_to(0.0, 0.0);
        pen.line_to(2.0, 0.0);
        pen.line_to(2.0, 1.0);
        pen.line_to(0.0, 1.0);
        pen.close();
        let mask = pen.into_mask().unwrap();
        assert_eq!(mask.coverage, [128, 255, 128]);
    }

    #[test]
    fn curves_never_leave_the_mask() {
        let mut pen = Flatten::new(0.25);
        pen.move_to(0.0, 0.0);
        pen.quad_to(50.0, 100.0, 100.0, 0.0);
        pen.curve_to(80.0, -40.0, 20.0, -40.0, 0.0, 0.0);
        pen.close();
        let mask = pen.into_mask().unwrap();
        assert_eq!(mask.coverage.len(), mask.width * mask.height);
        assert!(mask.coverage.contains(&255));
    }

    #[test]
    fn products_of_bytes_are_divided_exactly() {
        for value in 0..=255 * 255u16 {
            let rounded = (u32::from(value) + 127) / 255;
            assert_eq!(u32::from(over_255(value)), rounded, "{value}");
        }
    }

    #[test]
    fn pixels_are_mixed_byte_by_byte() {
        let numbers = [0u8, 1, 2, 77, 127, 128, 129, 200, 254, 255];
        for alpha in 0..=255u16 {
            for under in numbers {
                for over in numbers {
                    let (under, over) = ([under, 255 - under, 9, 255], [over, 3, 255 - over, 255]);
                    let byte = |at: usize| {
                        let (under, over) = (u32::from(under[at]), u32::from(over[at]));
                        let alpha = u32::from(alpha);
                        ((over * alpha + under * (255 - alpha) + 127) / 255) as u8
                    };
                    let mut pixel = under;
                    blend_pixel(&mut pixel, over, alpha);
                    assert_eq!(pixel, std::array::from_fn(byte));
                }
            }
        }
    }

    #[test]
    fn rectangles_fill_whole_pixels_and_blend_translucent_colours() {
        let mut picture = Picture::new(4, 4).unwrap();
        let half_red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 128,
        };
        let all = picture.area();
        let mut fill = |[left, top, right, bottom]: [f32; 4], color, area| {
            let edges = Edges {
                left,
                top,
                right,
                bottom,
            };
            picture.fill_rect(edges, color, area, &Veil::default());
        };
        fill([1.0, 1.0, 3.0, 2.0], half_red, all);
        fill([-5.0, 3.0, 99.0, 99.0], Color::BLACK, all);
        let none = Area { right: 0, ..all };
        fill([f32::NAN, 0.0, 99.0, 99.0], Color::BLACK, none);
        let pixel = |x: usize, y: usize| &picture.pixels()[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
        assert_eq!(pixel(0, 1), [255, 255, 255, 255]);
        assert_eq!(pixel(1, 1), [255, 127, 127, 255]);
        assert_eq!(pixel(3, 1), [255, 255, 255, 255]);
        assert_eq!(pixel(0, 3), [0, 0, 0, 255]);
    }

    #[test]
    fn polygons_are_cut_to_the_picture_and_smoothed_on_their_slopes() {
        let area = Picture::new(10, 10).unwrap().area();
        let outline = |points: [(f32, f32); 3]| {
            let [a, b, c] = points;
            [[a, b], [b, c], [c, a]].into_iter()
        };
        // A triangle half outside.
        let mut filler = Filler::default();
        let mask = filler
            .fill(outline([(-5.0, 0.0), (5.0, 0.0), (5.0, 10.0)]), area)
            .unwrap();
        assert_eq!(
            (mask.left, mask.top, mask.width, mask.height),
            (0, 0, 5, 10)
        );
        assert_eq!(mask.coverage[0], 255);
        assert_eq!(mask.coverage[9 * 5], 0);
        assert_eq!(mask.coverage[9 * 5 + 4], 128);
        assert!(
            filler
                .fill(outline([(20.0, 0.0), (30.0, 0.0), (30.0, 5.0)]), area)
                .is_none()
        );
    }

    #[test]
    fn a_shape_far_larger_than_the_picture_costs_no_more_than_the_picture() {
        let area = Picture::new(10, 10).unwrap().area();
        // Slopes that cross a billion pixels sideways within one row.
        let far = 1e9;
        let [a, b, c, d] = [(-far, 4.0), (far, 5.0), (far, 1e9), (-far, 1e9)];
        let edges = [[a, b], [b, c], [c, d], [d, a]];
        let start = std::time::Instant::now();
        let mut filler = Filler::default();
        for _ in 0..1000 {
            let mask = filler.fill(edges.into_iter(), area).unwrap();
            assert_eq!((mask.top, mask.width, mask.height), (4, 10, 6));
            assert!(mask.coverage[..10].iter().all(|&c| c.abs_diff(128) <= 1));
            assert!(mask.coverage[10..].iter().all(|&c| c == 255));
        }
        assert!(start.elapsed().as_secs() < 5);
        let nowhere = [[(0.0, 0.0), (f32::INFINITY, 5.0)], [(0.0, 5.0), (0.0, 0.0)]];
        assert!(filler.fill(nowhere.into_iter(), area).is_none());
    }

    #[test]
    fn a_missing_character_is_an_empty_box() {
        let mut pen = Flatten::new(0.0);
        missing(&mut pen, 20.0, 20.0);
        let mask = pen.into_mask().unwrap();
        assert_eq!((mask.left, mask.width, mask.height), (2, 16, 14));
        let at = |x: usize, y: usize| mask.coverage[y * mask.width + x];
        assert_eq!((at(0, 7), at(15, 7), at(8, 13)), (255, 255, 255));
        assert_eq!(at(8, 7), 0);
    }

    #[test]
    fn nonsense_outlines_are_refused() {
        let mut pen = Flatten::new(0.0);
        pen.move_to(0.0, 0.0);
        pen.line_to(f32::NAN, 1.0);
        assert!(pen.into_mask().is_none());
        let mut pen = Flatten::new(0.0);
        pen.move_to(0.0, 0.0);
        pen.line_to(1e6, 0.0);
        pen.line_to(1e6, 1e6);
        assert!(pen.into_mask().is_none());
    }
}
