//! Where floats go, and the room they leave beside them (CSS 2 section 9.5.1).
//! All positions are in one block formatting context, whose floats only matter
//! to what is in it.

use crate::lines::SLACK;
use crate::style::{Clear, ComputedStyle, Float};

/// How wide the floats in a row are, while a box's widest line is worked out.
#[derive(Clone, Copy, Debug, Default)]
pub struct Row {
    left: f32,
    right: f32,
}

impl Row {
    /// What has `clear` goes below the floats on those sides.
    pub fn clear(&mut self, clear: Clear) {
        if clear.left {
            self.left = 0.0;
        }
        if clear.right {
            self.right = 0.0;
        }
    }

    pub fn add(&mut self, style: &ComputedStyle, width: f32) {
        self.clear(style.clear);
        let side = if style.float == Float::Right {
            &mut self.right
        } else {
            &mut self.left
        };
        *side += width.max(0.0);
    }

    pub fn width(self) -> f32 {
        self.left + self.right
    }
}

/// One float's margin box.
#[derive(Clone, Copy, Debug)]
struct Placed {
    /// The edge that faces the text: the right one of a float on the left.
    edge: f32,
    top: f32,
    bottom: f32,
}

/// How many floats, or groups of them, make a group.
const GROUP: usize = 16;

/// One side's floats in the order of the page, which is also that of their tops.
/// The lowest bottom in each group is kept, in each group of groups and so on,
/// so that those that end higher up are skipped together.
#[derive(Debug, Default)]
struct Side {
    floats: Vec<Placed>,
    groups: Vec<Vec<f32>>,
}

impl Side {
    /// `edge` is compared as it faces the text: further in is larger.
    fn push(&mut self, float: Placed, further_in: impl Fn(f32, f32) -> bool) {
        // One behind this one from its top to its bottom makes no difference.
        let hidden = |last: &Placed| {
            last.top == float.top
                && last.bottom <= float.bottom
                && !further_in(last.edge, float.edge)
        };
        while self.floats.last().is_some_and(hidden) {
            self.floats.pop();
        }
        self.floats.push(float);
        let mut count = self.floats.len();
        for level in 0.. {
            let start = (count - 1) / GROUP * GROUP;
            let lowest = if level == 0 {
                let group = self.floats[start..].iter();
                group.map(|f| f.bottom).fold(f32::NEG_INFINITY, f32::max)
            } else {
                let group = self.groups[level - 1][start..].iter();
                group.copied().fold(f32::NEG_INFINITY, f32::max)
            };
            if self.groups.len() == level {
                self.groups.push(Vec::new());
            }
            let groups = &mut self.groups[level];
            groups.truncate(start / GROUP);
            groups.push(lowest);
            count = groups.len();
            if count == 1 {
                self.groups.truncate(level + 1);
                break;
            }
        }
    }

    /// The first float from place `at` on that ends below `y`.
    fn find(&self, mut at: usize, y: f32) -> Option<(usize, Placed)> {
        while at < self.floats.len() {
            // Past the largest group that starts here and ends above `y`.
            let mut size = 1;
            for groups in &self.groups {
                let larger = size * GROUP;
                if !at.is_multiple_of(larger) || groups[at / larger] > y {
                    break;
                }
                size = larger;
            }
            let float = self.floats[at];
            if size == 1 && float.bottom > y {
                return Some((at, float));
            }
            at += size;
        }
        None
    }

    /// The floats that end below `y`, in order.
    fn below(&self, y: f32) -> impl Iterator<Item = Placed> {
        let mut from = 0;
        std::iter::from_fn(move || {
            let (at, float) = self.find(from, y)?;
            from = at + 1;
            Some(float)
        })
    }
}

/// The floats of one block formatting context, by side: left, right.
#[derive(Debug)]
pub struct Floats {
    sides: [Side; 2],
    /// The lowest bottom on each side.
    bottoms: [f32; 2],
    /// No float goes above one that comes before it in the page.
    last_top: f32,
}

impl Default for Floats {
    fn default() -> Self {
        Floats {
            sides: Default::default(),
            bottoms: [f32::NEG_INFINITY; 2],
            last_top: f32::NEG_INFINITY,
        }
    }
}

/// A float laid out on its own, ready to be placed.
#[derive(Clone, Copy, Debug)]
pub struct FloatBox {
    /// In the layout tree.
    pub index: usize,
    pub side: Float,
    pub clear: Clear,
    /// The margin box.
    pub width: f32,
    pub height: f32,
    /// From the margin box to the border box.
    pub left: f32,
    pub top: f32,
}

impl Floats {
    /// What is left between `left` and `right` for something that starts at
    /// `y` and is `height` tall.
    pub fn between(&self, left: f32, right: f32, y: f32, height: f32) -> (f32, f32) {
        let end = y + height;
        let edges = |side: usize| {
            let beside = move |float: &Placed| float.top <= y || float.top < end;
            let floats = self.sides[side].below(y);
            floats.take_while(beside).map(|float| float.edge)
        };
        (
            edges(0).fold(left, f32::max),
            edges(1).fold(right, f32::min),
        )
    }

    /// Where the first float to end below `y` ends.
    pub fn next(&self, y: f32) -> Option<f32> {
        let mut next: Option<f32> = None;
        for side in &self.sides {
            for float in side.below(y) {
                // Nor does any after it end sooner.
                if next.is_some_and(|next| float.top >= next) {
                    break;
                }
                next = Some(next.map_or(float.bottom, |next| next.min(float.bottom)));
            }
        }
        next
    }

    /// The lowest edge of the floats `clear` names; minus infinity for none.
    pub fn bottom(&self, clear: Clear) -> f32 {
        let of = |side: usize, asked: bool| {
            if asked {
                self.bottoms[side]
            } else {
                f32::NEG_INFINITY
            }
        };
        of(0, clear.left).max(of(1, clear.right))
    }

    /// The highest place for the next float, if it has `clear`.
    pub fn highest(&self, clear: Clear) -> f32 {
        self.last_top.max(self.bottom(clear))
    }

    /// Places a float as high as it goes from `y` down, and then as far to its
    /// side between `left` and `right`. Returns its border box's corner.
    pub fn add(&mut self, float: &FloatBox, left: f32, right: f32, y: f32) -> (f32, f32) {
        let mut y = y.max(self.highest(float.clear));
        let (from, to) = loop {
            let (from, to) = self.between(left, right, y, 0.0);
            let alone = from <= left && to >= right;
            match self.next(y) {
                Some(next) if !alone && float.width > (to - from).max(0.0) + SLACK => y = next,
                _ => break (from, to),
            }
        };
        self.last_top = y;
        let (side, x, edge) = match float.side {
            Float::Right => (1, to - float.width, to - float.width),
            Float::Left | Float::None => (0, from, from + float.width),
        };
        let bottom = y + float.height;
        self.bottoms[side] = self.bottoms[side].max(bottom);
        // One without a width keeps nothing away.
        if float.width <= 0.0 {
            return (x + float.left, y + float.top);
        }
        let placed = Placed {
            edge,
            top: y,
            bottom,
        };
        self.sides[side].push(placed, |a, b| if side == 0 { a > b } else { a < b });
        (x + float.left, y + float.top)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn float(side: Float, width: f32, height: f32) -> FloatBox {
        FloatBox {
            index: 0,
            side,
            clear: Clear::default(),
            width,
            height,
            left: 0.0,
            top: 0.0,
        }
    }

    /// Sizes that look random and are always the same.
    fn sizes() -> impl Iterator<Item = f32> {
        let mut state = 7u32;
        std::iter::repeat_with(move || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            ((state >> 16) % 40) as f32
        })
    }

    #[test]
    fn the_index_finds_what_looking_at_every_float_finds() {
        let mut sizes = sizes();
        let mut next = || sizes.next().unwrap();
        let mut floats = Floats::default();
        // Every float's side, edge, top and bottom.
        let mut all: Vec<(usize, f32, f32, f32)> = Vec::new();
        for count in 0..1500 {
            let side = usize::from(next() > 20.0);
            let (width, mut height) = (next() + 1.0, next());
            if count % 200 == 3 {
                height = 2000.0;
            }
            let of = [Float::Left, Float::Right][side];
            let (x, top) = floats.add(&float(of, width, height), 0.0, 300.0, 0.0);
            let edge = if side == 0 { x + width } else { x };
            all.push((side, edge, top, top + height));
            let (y, tall) = (top - next() * 4.0, next());
            let beside = |of: usize| {
                let floats = all.iter().filter(move |f| f.0 == of && f.3 > y);
                floats
                    .filter(move |f| f.2 <= y || f.2 < y + tall)
                    .map(|f| f.1)
            };
            let expected = (
                beside(0).fold(0.0, f32::max),
                beside(1).fold(300.0, f32::min),
            );
            assert_eq!(floats.between(0.0, 300.0, y, tall), expected, "{count}");
        }
    }

    #[test]
    fn the_next_place_is_where_the_first_float_ends() {
        let mut floats = Floats::default();
        assert_eq!(floats.next(0.0), None);
        floats.add(&float(Float::Left, 10.0, 50.0), 0.0, 100.0, 0.0);
        floats.add(&float(Float::Right, 10.0, 20.0), 0.0, 100.0, 0.0);
        floats.add(&float(Float::Left, 10.0, 10.0), 0.0, 100.0, 15.0);
        assert_eq!(floats.next(0.0), Some(20.0));
        assert_eq!(floats.next(20.0), Some(25.0));
        assert_eq!(floats.next(25.0), Some(50.0));
        assert_eq!(floats.next(50.0), None);
    }
}
