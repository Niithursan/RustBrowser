//! Turns a drawing list into pixels on the CPU.
//!
//! Letters are filled by our own code from the outlines the font gives: each
//! outline is flattened to straight edges, every edge adds the area it covers to
//! an accumulation buffer, and a running sum along each row gives each pixel's
//! coverage (grey smoothing, nonzero fill). Letters sit on quarter pixels
//! sideways and whole pixels up and down. Only `+ - * /`, `floor`, `ceil` and
//! `sqrt` are used, which IEEE 754 defines exactly, so the same input gives the
//! same pixels on every system.

use crate::display::{DrawingList, Step};
use crate::font::{self, Fonts};
use crate::shapes::{Key, Shapes};
use crate::style::Color;
use crate::{Drawn, Picture};
use skrifa::{
    GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
};

/// At most this many steps are drawn into one picture; the rest is cut off.
pub const MAX_STEPS: usize = 1_000_000;
/// A letter larger than this many pixels on a side is not drawn.
const MAX_GLYPH_SIDE: f32 = 2048.0;
/// Horizontal positions are rounded to this fraction of a pixel.
const SUBPIXEL: f32 = 4.0;

/// No letter reaches further than this many times its size from its baseline.
const REACH: f32 = 4.0;

/// Draws the part of the page that starts `scroll` whole screen pixels down.
/// `shapes` keeps the letters drawn for the next time.
pub fn draw(
    list: &DrawingList,
    fonts: &Fonts,
    shapes: &mut Shapes,
    scroll: f32,
    picture: &mut Picture,
) -> Drawn {
    for (count, step) in list.steps.iter().enumerate() {
        if count >= MAX_STEPS {
            return Drawn::CutShort;
        }
        match step {
            Step::Canvas(color) => picture.fill(*color),
            Step::Rect {
                x,
                y,
                width,
                height,
                color,
            } => {
                let top = y - scroll;
                picture.fill_rect(*x, top, *x + width, top + height, *color);
            }
            Step::Polygon { points, color } => {
                if let Some((mask, left, top)) = polygon_mask(points, scroll, picture) {
                    picture.blend(&mask, left, top, *color);
                }
            }
            Step::Glyphs {
                face,
                size,
                color,
                baseline,
                glyphs,
                ..
            } => {
                // Text far above or below the picture is not worth filling.
                let reach = REACH * size;
                let seen = baseline - scroll;
                if seen + reach < 0.0 || seen - reach > picture.height as f32 {
                    continue;
                }
                let Some(font) = fonts.outlines(*face) else {
                    continue;
                };
                let outlines = font.outline_glyphs();
                for &(glyph, x, y) in glyphs {
                    let at = (x * SUBPIXEL).round() / SUBPIXEL;
                    let whole = at.floor();
                    let key = Key {
                        face: *face,
                        glyph,
                        size: size.to_bits(),
                        quarter: ((at - whole) * SUBPIXEL) as u8,
                    };
                    let mask = shapes.get(key, || {
                        let mut pen = Flatten::new(at - whole);
                        if glyph == GlyphId::NOTDEF {
                            missing(&mut pen, font::advance(&font, glyph, *size), *size);
                        } else {
                            let size = Size::new(*size);
                            let settings = DrawSettings::unhinted(size, LocationRef::default());
                            outlines.get(glyph)?.draw(settings, &mut pen).ok()?;
                        }
                        pen.into_mask()
                    });
                    if let Some(mask) = mask {
                        let baseline = y.round() - scroll;
                        picture.blend(mask, whole as i64, baseline as i64, *color);
                    }
                }
            }
        }
    }
    Drawn::Complete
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

/// The coverage of a polygon given in page pixels, for the part of it the
/// picture shows, and where that part's top-left pixel goes.
fn polygon_mask(points: &[(f32, f32)], scroll: f32, picture: &Picture) -> Option<(Mask, i64, i64)> {
    let first = points.first()?;
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (first.0, first.1, first.0, first.1);
    for &(x, y) in points {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y - scroll);
        max_y = max_y.max(y - scroll);
    }
    // Only the part inside the picture is filled.
    let left = min_x.floor().max(0.0);
    let top = min_y.floor().max(0.0);
    let right = max_x.ceil().min(picture.width as f32);
    let bottom = max_y.ceil().min(picture.height as f32);
    if right <= left || bottom <= top {
        return None;
    }
    let (width, height) = ((right - left) as usize, (bottom - top) as usize);
    let mut buffer = Accumulator::new(width, height);
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        buffer.edge(
            (a.0 - left, a.1 - scroll - top),
            (b.0 - left, b.1 - scroll - top),
        );
    }
    let mask = Mask {
        left: 0,
        top: 0,
        width,
        height,
        coverage: buffer.coverage(),
    };
    Some((mask, left as i64, top as i64))
}

/// A letter's coverage, 0 to 255 per pixel, and where its top-left pixel sits
/// relative to the pen position on the baseline.
#[derive(Debug)]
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
        let first = self.edges.first()?;
        let (mut min_x, mut min_y, mut max_x, mut max_y) =
            (first[0].0, first[0].1, first[0].0, first[0].1);
        for &(x, y) in self.edges.iter().flatten() {
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        let (left, top) = (min_x.floor(), min_y.floor());
        let (width, height) = (max_x.ceil() - left, max_y.ceil() - top);
        if width <= 0.0 || height <= 0.0 || width > MAX_GLYPH_SIDE || height > MAX_GLYPH_SIDE {
            return None;
        }
        let (width, height) = (width as usize, height as usize);
        let mut buffer = Accumulator::new(width, height);
        for &[a, b] in &self.edges {
            buffer.edge((a.0 - left, a.1 - top), (b.0 - left, b.1 - top));
        }
        Some(Mask {
            left: left as i64,
            top: top as i64,
            width,
            height,
            coverage: buffer.coverage(),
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
struct Accumulator {
    width: usize,
    height: usize,
    /// One spare column on the right takes area from edges on the last column.
    area: Vec<f32>,
}

impl Accumulator {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            area: vec![0.0; (width + 2) * height],
        }
    }

    fn add(&mut self, row: usize, column: i64, value: f32) {
        let column = column.clamp(0, self.width as i64 + 1) as usize;
        if let Some(cell) = self.area.get_mut(row * (self.width + 2) + column) {
            *cell += value;
        }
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

    fn coverage(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.width * self.height);
        for row in self.area.chunks(self.width + 2) {
            let mut sum = 0.0f32;
            for &cell in &row[..self.width] {
                sum += cell;
                let value = sum.abs().min(1.0);
                out.push((value * 255.0 + 0.5).floor() as u8);
            }
        }
        out
    }
}

impl Picture {
    fn fill(&mut self, color: Color) {
        for pixel in self.pixels.as_chunks_mut::<4>().0 {
            pixel.copy_from_slice(&[color.r, color.g, color.b, 255]);
        }
    }

    /// Fills the pixels from `left` to `right` and `top` to `bottom`, whole
    /// pixel positions, blending when the colour is not opaque.
    fn fill_rect(&mut self, left: f32, top: f32, right: f32, bottom: f32, color: Color) {
        let clamp = |v: f32, most: u32| v.round().clamp(0.0, most as f32) as usize;
        let (left, right) = (clamp(left, self.width), clamp(right, self.width));
        let (top, bottom) = (clamp(top, self.height), clamp(bottom, self.height));
        if left >= right || top >= bottom || color.a == 0 {
            return;
        }
        let alpha = u32::from(color.a);
        let width = self.width as usize;
        for row in top..bottom {
            let Some(pixels) = self
                .pixels
                .get_mut((row * width + left) * 4..(row * width + right) * 4)
            else {
                continue;
            };
            for pixel in pixels.as_chunks_mut::<4>().0 {
                for (channel, source) in pixel.iter_mut().zip([color.r, color.g, color.b]) {
                    *channel =
                        ((u32::from(source) * alpha + u32::from(*channel) * (255 - alpha) + 127)
                            / 255) as u8;
                }
            }
        }
    }

    /// Blends `color` through `mask`, whose origin is at (`x`, `baseline`).
    fn blend(&mut self, mask: &Mask, x: i64, baseline: i64, color: Color) {
        let (width, height) = (i64::from(self.width), i64::from(self.height));
        for row in 0..mask.height {
            let y = baseline + mask.top + row as i64;
            if !(0..height).contains(&y) {
                continue;
            }
            for column in 0..mask.width {
                let px = x + mask.left + column as i64;
                if !(0..width).contains(&px) {
                    continue;
                }
                let coverage = u32::from(mask.coverage[row * mask.width + column]);
                let alpha = (coverage * u32::from(color.a) + 127) / 255;
                if alpha == 0 {
                    continue;
                }
                let at = ((y * width + px) * 4) as usize;
                let Some(pixel) = self.pixels.get_mut(at..at + 3) else {
                    continue;
                };
                for (channel, source) in pixel.iter_mut().zip([color.r, color.g, color.b]) {
                    let blended =
                        (u32::from(source) * alpha + u32::from(*channel) * (255 - alpha) + 127)
                            / 255;
                    *channel = blended as u8;
                }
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
    fn rectangles_fill_whole_pixels_and_blend_translucent_colours() {
        let mut picture = Picture::new(4, 4).unwrap();
        let half_red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 128,
        };
        picture.fill_rect(1.0, 1.0, 3.0, 2.0, half_red);
        picture.fill_rect(-5.0, 3.0, 99.0, 99.0, Color::BLACK);
        let pixel = |x: usize, y: usize| &picture.pixels()[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
        assert_eq!(pixel(0, 1), [255, 255, 255, 255]);
        assert_eq!(pixel(1, 1), [255, 127, 127, 255]);
        assert_eq!(pixel(3, 1), [255, 255, 255, 255]);
        assert_eq!(pixel(0, 3), [0, 0, 0, 255]);
    }

    #[test]
    fn polygons_are_cut_to_the_picture_and_smoothed_on_their_slopes() {
        let picture = Picture::new(10, 10).unwrap();
        // A triangle half outside, scrolled up by 5 pixels.
        let points = [(-5.0, 5.0), (5.0, 5.0), (5.0, 15.0)];
        let (mask, left, top) = polygon_mask(&points, 5.0, &picture).unwrap();
        assert_eq!((left, top, mask.width, mask.height), (0, 0, 5, 10));
        assert_eq!(mask.coverage[0], 255);
        assert_eq!(mask.coverage[9 * 5], 0);
        assert_eq!(mask.coverage[9 * 5 + 4], 128);
        assert!(polygon_mask(&[(20.0, 0.0), (30.0, 0.0), (30.0, 5.0)], 0.0, &picture).is_none());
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
