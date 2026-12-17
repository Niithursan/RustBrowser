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

/// One float's margin box, or several as one.
#[derive(Clone, Copy, Debug)]
struct Placed {
    /// The edge that faces the text, further in being larger: the right one of a
    /// float on the left, and minus the left one of a float on the right.
    inward: f32,
    /// Where the first of them ends, and the last.
    first_end: f32,
    last_end: f32,
}

impl Placed {
    fn with(self, other: Placed) -> Placed {
        Placed {
            inward: self.inward.max(other.inward),
            first_end: self.first_end.min(other.first_end),
            last_end: self.last_end.max(other.last_end),
        }
    }
}

/// How many floats, or groups of them, make a group.
const GROUP: usize = 16;

/// One side's floats in the order of the page, which is also that of their tops.
/// They are kept in groups too, in groups of groups and so on, so that a search
/// looks at many of them at once.
#[derive(Clone, Debug, Default)]
struct Side {
    tops: Vec<f32>,
    /// The floats themselves, then the groups of them, the largest last.
    levels: Vec<Vec<Placed>>,
}

impl Side {
    fn push(&mut self, top: f32, float: Placed) {
        self.tops.push(top);
        let mut whole = float;
        for level in 0.. {
            if self.levels.len() == level {
                self.levels.push(Vec::new());
            }
            let at = (self.tops.len() - 1) / GROUP.pow(level as u32);
            let groups = &mut self.levels[level];
            if let Some(group) = groups.get_mut(at) {
                *group = group.with(float);
            } else {
                // A new largest group takes in all that came before.
                groups.push(if at == 0 { whole } else { float });
            }
            if groups.len() == 1 {
                break;
            }
            if at < GROUP {
                whole = groups.iter().copied().fold(float, Placed::with);
            }
        }
    }

    /// Shows `look` the first `count` floats, last first, in groups as large as
    /// it settles with one look. It returns whether it did; for one float alone
    /// it always does.
    fn search(&self, count: usize, mut look: impl FnMut(Placed) -> bool) {
        let mut end = count.min(self.tops.len());
        while end > 0 {
            let mut size = 1;
            while end.is_multiple_of(size * GROUP) && size * GROUP <= end {
                size *= GROUP;
            }
            loop {
                let level = size.ilog(GROUP) as usize;
                let group = self.levels.get(level).and_then(|l| l.get(end / size - 1));
                if group.is_some_and(|&group| look(group)) || size == 1 {
                    end -= size;
                    break;
                }
                size /= GROUP;
            }
        }
    }

    /// How far in the first `count` floats reach between `y` and `end`, if that
    /// is further than `from`.
    fn furthest(&self, count: usize, from: f32, y: f32, end: f32) -> f32 {
        let beside = |top: &f32| *top <= y || *top < end;
        let mut furthest = from;
        self.search(count.min(self.tops.partition_point(beside)), |floats| {
            let counts = floats.last_end > y && floats.inward > furthest;
            if counts && floats.first_end > y {
                furthest = floats.inward;
            }
            !counts || floats.first_end > y
        });
        furthest
    }
}

/// The floats of one block formatting context, by side: left, right.
#[derive(Clone, Debug)]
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
        let furthest = |side: &Side, from: f32| side.furthest(usize::MAX, from, y, y + height);
        (
            furthest(&self.sides[0], left),
            -furthest(&self.sides[1], -right),
        )
    }

    /// Whether even a line without a width has no place between `left` and
    /// `right` when it starts at `y` and is `height` tall. Where floats on one
    /// side cover all of that it has, unless one on the other side reaches past
    /// them there or anywhere further down. CSS 2 leaves this open; it is what
    /// Chromium does.
    pub fn closed(&self, left: f32, right: f32, y: f32, height: f32) -> bool {
        let past = |(from, to): (f32, f32)| from > to + SLACK;
        let everywhere = (f32::NEG_INFINITY, f32::INFINITY);
        past(self.between(left, right, y, height))
            && past(self.between(everywhere.0, everywhere.1, y, f32::INFINITY))
    }

    /// How many floats on the left there are so far.
    pub fn on_left(&self) -> usize {
        self.sides[0].tops.len()
    }

    /// Where the room from `left` on starts at `y`, beside the first `count`
    /// floats on the left.
    pub fn start(&self, count: usize, left: f32, y: f32) -> f32 {
        self.sides[0].furthest(count, left, y, y)
    }

    /// Where the first float to end below `y` ends.
    pub fn next(&self, y: f32) -> Option<f32> {
        let mut next = f32::INFINITY;
        for side in &self.sides {
            side.search(side.tops.len(), |floats| {
                let counts = floats.last_end > y && floats.first_end < next;
                if counts && floats.first_end > y {
                    next = floats.first_end;
                }
                !counts || floats.first_end > y
            });
        }
        next.is_finite().then_some(next)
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
        let (side, x, inward) = match float.side {
            Float::Right => (1, to - float.width, float.width - to),
            Float::Left | Float::None => (0, from, from + float.width),
        };
        let bottom = y + float.height;
        self.bottoms[side] = self.bottoms[side].max(bottom);
        // One without a width keeps nothing away.
        if float.width <= 0.0 {
            return (x + float.left, y + float.top);
        }
        let placed = Placed {
            inward,
            first_end: bottom,
            last_end: bottom,
        };
        self.sides[side].push(y, placed);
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
            let few = floats.on_left() / 2;
            let lefts = all.iter().filter(|f| f.0 == 0).take(few);
            let there = lefts.filter(|f| f.2 <= y && f.3 > y).map(|f| f.1);
            assert_eq!(
                floats.start(few, 5.0, y),
                there.fold(5.0, f32::max),
                "{count}"
            );
            let ends = all.iter().map(|f| f.3).filter(|&end| end > y);
            assert_eq!(floats.next(y), ends.reduce(f32::min), "{count}");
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
