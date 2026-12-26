//! Rectangles with round corners: how large the corners are, what is in the shape, and
//! its outline. Drawing uses them in screen pixels and lookups in CSS pixels.
//!
//! Corners go round from the top left one to the bottom left one. Only `+ - * /`
//! and `sqrt` are used, as in the rasteriser, so every system finds the same points.

use crate::display::Edges;
use crate::style::{BOTTOM, LEFT, RIGHT, Size, TOP};

/// `border-radius` as computed: how far each corner goes across and down. At least one
/// is not 0.
#[derive(Clone, Debug)]
pub struct Corners(pub [[Size; 2]; 4]);

/// The most points on one corner's curve.
const MOST_POINTS: usize = 64;

impl Corners {
    /// Tells them apart once their sizes are kept ([`crate::style::Styles`]).
    pub fn key(&self) -> [[[u32; 2]; 2]; 4] {
        self.0
            .each_ref()
            .map(|corner| corner.each_ref().map(Size::bits))
    }

    /// The shape of a box of this size in CSS pixels whose edges are `edges`, `scale` times
    /// as large. The corners on the left and right are square where the box does not end
    /// there. `None` if no corner is round.
    pub fn round(
        &self,
        size: (f32, f32),
        edges: Edges,
        scale: f32,
        ends: [bool; 2],
    ) -> Option<Rounded> {
        let mut radii = self.0.each_ref().map(|[across, down]| {
            [
                across.resolve(size.0).max(0.0) * scale,
                down.resolve(size.1).max(0.0) * scale,
            ]
        });
        for (corner, radius) in radii.iter_mut().enumerate() {
            if !ends[usize::from(sides(corner)[0] == RIGHT)] {
                *radius = [0.0; 2];
            }
        }
        Rounded { edges, radii }.checked()
    }
}

/// A rectangle and how far each of its corners goes across and down. Both are 0 for a
/// square one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rounded {
    pub edges: Edges,
    pub radii: [[f32; 2]; 4],
}

impl Rounded {
    /// Makes corners smaller that do not fit beside each other, all by the same factor
    /// (CSS Backgrounds 3, 4.5). `None` if none is round then.
    fn checked(mut self) -> Option<Rounded> {
        let (width, height) = self.size();
        if !(width > 0.0 && height > 0.0) {
            return None;
        }
        let mut factor = 1.0f32;
        let [a, b, c, d] = self.radii;
        for (side, sum) in [
            (width, a[0] + b[0]),
            (width, d[0] + c[0]),
            (height, a[1] + d[1]),
            (height, b[1] + c[1]),
        ] {
            if sum > side {
                factor = factor.min(side / sum);
            }
        }
        for corner in &mut self.radii {
            *corner = corner.map(|radius| radius * factor);
        }
        self.square_flat_ones();
        self.is_round().then_some(self)
    }

    /// A corner that goes no way at all in one direction is square.
    fn square_flat_ones(&mut self) {
        for corner in &mut self.radii {
            if corner.iter().any(|&radius| radius <= 0.0) {
                *corner = [0.0; 2];
            }
        }
    }

    pub fn is_round(&self) -> bool {
        self.radii.iter().any(|corner| corner[0] > 0.0)
    }

    fn size(&self) -> (f32, f32) {
        let Edges {
            left,
            top,
            right,
            bottom,
        } = self.edges;
        (right - left, bottom - top)
    }

    /// The shape `by` further in on each side, whose corners are that much smaller.
    pub fn inset(self, by: [f32; 4]) -> Rounded {
        let edges = self.edges.inset(by);
        self.inside(edges, by)
    }

    /// The same for a shape that ends at `edges`. A corner beside a square one can be
    /// larger than all of it, and is cut off then, as in Edge.
    pub fn inside(self, edges: Edges, by: [f32; 4]) -> Rounded {
        let mut radii = self.radii;
        for (corner, radius) in radii.iter_mut().enumerate() {
            let [across, down] = sides(corner);
            radius[0] = (radius[0] - by[across]).max(0.0);
            radius[1] = (radius[1] - by[down]).max(0.0);
        }
        let mut inner = Rounded { edges, radii };
        inner.square_flat_ones();
        inner
    }

    /// Whether a point is in it.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let Edges {
            left,
            top,
            right,
            bottom,
        } = self.edges;
        let inside = (left..right).contains(&x) && (top..bottom).contains(&y);
        inside
            && (0..4).all(|corner| {
                let [across, down] = self.radii[corner];
                let centre = self.centre(corner);
                let [side, end] = sides(corner);
                // How far out from the corner's centre, towards the corner.
                let out = |at: f32, centre: f32, before: bool| {
                    if before { centre - at } else { at - centre }
                };
                let x = out(x, centre.0, side == LEFT);
                let y = out(y, centre.1, end == TOP);
                let round = across > 0.0 && x > 0.0 && y > 0.0;
                !round || (x / across) * (x / across) + (y / down) * (y / down) <= 1.0
            })
    }

    /// The centre of a corner's curve.
    fn centre(&self, corner: usize) -> (f32, f32) {
        let [across, down] = self.radii[corner];
        let at = self.corner(corner);
        let [side, end] = sides(corner);
        (
            if side == LEFT {
                at.0 + across
            } else {
                at.0 - across
            },
            if end == TOP { at.1 + down } else { at.1 - down },
        )
    }

    /// Where a corner would be if it were square.
    pub fn corner(&self, corner: usize) -> (f32, f32) {
        let [side, end] = sides(corner);
        let edges = &self.edges;
        (
            if side == LEFT {
                edges.left
            } else {
                edges.right
            },
            if end == TOP { edges.top } else { edges.bottom },
        )
    }

    /// The rectangle that a corner's curve goes through, if it is round.
    pub fn corner_area(&self, corner: usize) -> Option<Edges> {
        if self.radii[corner][0] <= 0.0 {
            return None;
        }
        let (a, b) = (self.corner(corner), self.centre(corner));
        Some(Edges {
            left: a.0.min(b.0),
            top: a.1.min(b.1),
            right: a.0.max(b.0),
            bottom: a.1.max(b.1),
        })
    }

    /// How many points the curve of each corner needs for no more than about a twentieth
    /// of a pixel to be missing. Corners of more than about 600 pixels miss a little more.
    pub fn fineness(&self) -> usize {
        let largest = self.radii.iter().flatten().fold(0.0f32, |a, b| a.max(*b));
        let mut points = 4;
        // The error grows with the radius, and is a quarter with twice as many points.
        while points < MOST_POINTS && largest > 0.15 * (points * points) as f32 {
            points *= 2;
        }
        points
    }

    /// Its outline, clockwise from where the top right corner starts, with
    /// `fineness + 1` points for each corner: that of another shape with as many has the
    /// matching point at the same place in the list.
    pub fn outline(&self, fineness: usize) -> Vec<(f32, f32)> {
        let quarter = quarter(fineness);
        let mut points = Vec::with_capacity(4 * quarter.len());
        for corner in [1, 2, 3, 0] {
            let [across, down] = self.radii[corner];
            let (x, y) = self.centre(corner);
            // `(1, 0)` to `(0, 1)`, turned to where this corner starts.
            points.extend(quarter.iter().map(|&(along, away)| match corner {
                1 => (x + away * across, y - along * down),
                2 => (x + along * across, y + away * down),
                3 => (x - away * across, y + along * down),
                _ => (x - along * across, y - away * down),
            }));
        }
        let Edges {
            left,
            top,
            right,
            bottom,
        } = self.edges;
        for (x, y) in &mut points {
            (*x, *y) = (x.max(left).min(right), y.max(top).min(bottom));
        }
        points
    }
}

/// The side beside a corner, and the one above or below it.
pub fn sides(corner: usize) -> [usize; 2] {
    match corner {
        0 => [LEFT, TOP],
        1 => [RIGHT, TOP],
        2 => [RIGHT, BOTTOM],
        _ => [LEFT, BOTTOM],
    }
}

/// A quarter of a circle of radius 1 from `(1, 0)` to `(0, 1)`: `steps`, a power of two,
/// and one more points.
fn quarter(steps: usize) -> Vec<(f32, f32)> {
    let mut points = vec![(1.0f32, 0.0f32), (0.0, 1.0)];
    while points.len() <= steps {
        let halved = points.windows(2).flat_map(|pair| {
            let (a, b) = (pair[0], pair[1]);
            let (x, y) = (a.0 + b.0, a.1 + b.1);
            let length = (x * x + y * y).sqrt();
            [a, (x / length, y / length)]
        });
        points = halved.chain([(0.0, 1.0)]).collect();
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGES: Edges = Edges {
        left: 10.0,
        top: 20.0,
        right: 110.0,
        bottom: 70.0,
    };

    fn px(radii: [[f32; 2]; 4]) -> Corners {
        Corners(radii.map(|corner| corner.map(Size::Px)))
    }

    fn round(radii: [[f32; 2]; 4]) -> Option<Rounded> {
        px(radii).round((100.0, 50.0), EDGES, 1.0, [true; 2])
    }

    #[test]
    fn corners_that_do_not_fit_are_made_smaller_together() {
        // The standard's factor: the smallest of each side by the corners along it.
        let shape = round([[100.0; 2], [100.0; 2], [0.0; 2], [20.0, 10.0]]).unwrap();
        let factor = 50.0 / 110.0;
        assert_eq!(
            shape.radii,
            [
                [100.0 * factor; 2],
                [100.0 * factor; 2],
                [0.0; 2],
                [20.0 * factor, 10.0 * factor]
            ]
        );
        assert_eq!(round([[5.0, 0.0]; 4]), None);
    }

    #[test]
    fn an_inner_shape_has_smaller_corners_or_square_ones() {
        let shape = round([[20.0; 2]; 4]).unwrap();
        // Top, right, bottom and left.
        let inner = shape.inset([5.0, 20.0, 0.0, 1.0]);
        assert_eq!(
            inner.radii,
            [[19.0, 15.0], [0.0; 2], [0.0; 2], [19.0, 20.0]]
        );
        assert_eq!(inner.edges.right, 90.0);
    }

    #[test]
    fn a_corner_larger_than_the_inside_is_cut_off_at_its_edge() {
        let shape = round([[0.0; 2], [0.0; 2], [0.0; 2], [50.0; 2]]).unwrap();
        let inner = shape.inset([5.0, 60.0, 5.0, 5.0]);
        assert_eq!(inner.radii[3], [45.0; 2]);
        // It is 35 pixels wide and 40 high.
        let points = inner.outline(inner.fineness());
        assert!(points.iter().all(|p| p.0 <= 50.0 && p.1 >= 25.0));
        assert!(!inner.contains(20.0, 60.0) && inner.contains(48.0, 60.0));
    }

    #[test]
    fn a_point_is_in_it_or_cut_off_by_a_corner() {
        let shape = round([[20.0, 10.0], [0.0; 2], [20.0; 2], [0.0; 2]]).unwrap();
        for (point, inside) in [
            ((12.0, 22.0), false),
            ((16.0, 24.0), true),
            ((109.0, 21.0), true),
            ((108.0, 68.0), false),
            ((103.0, 63.0), true),
            ((11.0, 69.0), true),
            ((9.0, 40.0), false),
        ] {
            assert_eq!(shape.contains(point.0, point.1), inside, "{point:?}");
        }
    }

    #[test]
    fn the_outline_is_on_the_curve() {
        let shape = round([[20.0, 10.0]; 4]).unwrap();
        let points = shape.outline(shape.fineness());
        assert_eq!(points.first(), Some(&(90.0, 20.0)));
        assert_eq!(points.last(), Some(&(30.0, 20.0)));
        for (x, y) in points {
            // From the centre of the nearest corner, which is as far in on both sides.
            let across = ((x - 60.0).abs() - 30.0) / 20.0;
            let down = ((y - 45.0).abs() - 15.0) / 10.0;
            assert!((across * across + down * down - 1.0).abs() < 1e-4);
        }
    }
}
