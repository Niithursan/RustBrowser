//! The letter shapes a page has drawn, kept so that the same letter is filled
//! only once. They take a limited amount of memory for each page; the shape not
//! used for longest goes first.

use crate::font::Face;
use crate::raster::Mask;
use skrifa::GlyphId;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher, RandomState};

/// What one page's shapes may take, in bytes.
const LIMIT: usize = 8 * 1024 * 1024;
/// What keeping a shape takes besides its pixels: its slot, its place in the
/// index and what the allocator adds, rounded up.
const OVERHEAD: usize = 160;
/// Marks the end of the list.
const NONE: usize = usize::MAX;

/// A letter shape as drawn: its font, its size in screen pixels (as bits) and
/// how many quarters of a pixel it is moved right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub face: Face,
    pub glyph: GlyphId,
    pub size: u32,
    pub quarter: u8,
}

/// Hashes small keys, such as letter shapes and places in a tree, faster than the
/// standard library, which takes longer than drawing a small letter. Each map
/// starts from a random number, so that a page cannot choose keys that all have
/// the same hash.
#[derive(Clone, Copy, Debug)]
pub struct Quick(u64);

impl Quick {
    pub fn new() -> Quick {
        Quick(RandomState::new().hash_one(0))
    }

    /// One that gives the same numbers every time.
    pub const fn known() -> Quick {
        Quick(0x5851_F42D_4C95_7F2D)
    }
}

impl Default for Quick {
    fn default() -> Quick {
        Quick::new()
    }
}

impl BuildHasher for Quick {
    type Hasher = Quick;

    fn build_hasher(&self) -> Quick {
        *self
    }
}

impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(byte.into());
        }
    }

    fn write_u8(&mut self, number: u8) {
        self.write_u64(number.into());
    }

    fn write_u32(&mut self, number: u32) {
        self.write_u64(number.into());
    }

    fn write_u64(&mut self, number: u64) {
        // An odd number with no pattern in its bits, here the golden ratio's.
        let product = u128::from(self.0 ^ number) * 0x9E37_79B9_7F4A_7C15;
        self.0 = (product as u64) ^ ((product >> 64) as u64);
    }

    fn write_usize(&mut self, number: usize) {
        self.write_u64(number as u64);
    }

    fn write_isize(&mut self, number: isize) {
        self.write_u64(number as u64);
    }
}

#[derive(Debug)]
struct Slot {
    key: Key,
    /// `None` for a letter that shows nothing, such as a space.
    mask: Option<Mask>,
    newer: usize,
    older: usize,
}

impl Slot {
    fn cost(&self) -> usize {
        OVERHEAD + self.mask.as_ref().map_or(0, |mask| mask.coverage.len())
    }
}

#[derive(Debug)]
pub struct Shapes {
    limit: usize,
    used: usize,
    index: HashMap<Key, usize, Quick>,
    slots: Vec<Slot>,
    /// The ends of the list through the slots, by last use.
    newest: usize,
    oldest: usize,
    /// A shape larger than the limit, only for the letter being drawn.
    spare: Option<Mask>,
}

impl Default for Shapes {
    fn default() -> Self {
        Shapes::with_limit(LIMIT)
    }
}

impl Shapes {
    fn with_limit(limit: usize) -> Shapes {
        Shapes {
            limit,
            used: 0,
            index: HashMap::with_hasher(Quick::new()),
            slots: Vec::new(),
            newest: NONE,
            oldest: NONE,
            spare: None,
        }
    }

    /// The shape for `key`, which `fill` makes unless it is kept already.
    pub fn get(&mut self, key: Key, fill: impl FnOnce() -> Option<Mask>) -> Option<&Mask> {
        if let Some(&at) = self.index.get(&key) {
            if at != self.newest {
                self.unlink(at);
                self.link(at);
            }
            return self.slots.get(at)?.mask.as_ref();
        }
        let slot = Slot {
            key,
            mask: fill(),
            newer: NONE,
            older: NONE,
        };
        let cost = slot.cost();
        if cost > self.limit {
            self.spare = slot.mask;
            return self.spare.as_ref();
        }
        while self.used + cost > self.limit {
            self.drop_oldest();
        }
        self.used += cost;
        let at = self.slots.len();
        self.slots.push(slot);
        self.index.insert(key, at);
        self.link(at);
        self.slots.get(at)?.mask.as_ref()
    }

    /// Puts a slot at the new end of the list.
    fn link(&mut self, at: usize) {
        let before = std::mem::replace(&mut self.newest, at);
        if let Some(slot) = self.slots.get_mut(at) {
            (slot.newer, slot.older) = (NONE, before);
        }
        match self.slots.get_mut(before) {
            Some(slot) => slot.newer = at,
            None => self.oldest = at,
        }
    }

    /// Takes a slot out of the list.
    fn unlink(&mut self, at: usize) {
        let Some(&Slot { newer, older, .. }) = self.slots.get(at) else {
            return;
        };
        self.join(older, newer);
    }

    /// Makes two slots neighbours in the list, where either can be its end.
    fn join(&mut self, older: usize, newer: usize) {
        match self.slots.get_mut(older) {
            Some(slot) => slot.newer = newer,
            None => self.oldest = newer,
        }
        match self.slots.get_mut(newer) {
            Some(slot) => slot.older = older,
            None => self.newest = older,
        }
    }

    fn drop_oldest(&mut self) {
        let at = self.oldest;
        if at >= self.slots.len() {
            // Nothing is kept, so nothing is used.
            self.used = 0;
            return;
        }
        self.unlink(at);
        // The last slot moves into the hole.
        let gone = self.slots.swap_remove(at);
        self.used -= gone.cost();
        self.index.remove(&gone.key);
        if let Some(moved) = self.slots.get(at) {
            let (key, newer, older) = (moved.key, moved.newer, moved.older);
            self.index.insert(key, at);
            match self.slots.get_mut(older) {
                Some(slot) => slot.newer = at,
                None => self.oldest = at,
            }
            match self.slots.get_mut(newer) {
                Some(slot) => slot.older = at,
                None => self.newest = at,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Family;

    fn key(glyph: u32) -> Key {
        Key {
            face: Face {
                family: Family::Serif,
                bold: false,
                italic: false,
            },
            glyph: GlyphId::new(glyph),
            size: 16f32.to_bits(),
            quarter: 0,
        }
    }

    fn mask(bytes: usize) -> Option<Mask> {
        Some(Mask {
            left: 0,
            top: 0,
            width: bytes,
            height: 1,
            coverage: vec![1; bytes],
        })
    }

    /// Whether the shape was kept, without keeping it now.
    fn kept(shapes: &Shapes, glyph: u32) -> bool {
        shapes.index.contains_key(&key(glyph))
    }

    #[test]
    fn the_shape_not_used_for_longest_goes_first() {
        let mut shapes = Shapes::with_limit(3 * (OVERHEAD + 100));
        for glyph in [1, 2, 3] {
            assert!(shapes.get(key(glyph), || mask(100)).is_some());
        }
        // Using the first again makes the second the oldest.
        let again = shapes.get(key(1), || panic!("it is kept"));
        assert_eq!(again.unwrap().coverage.len(), 100);
        shapes.get(key(4), || mask(100));
        assert_eq!(
            [1, 2, 3, 4].map(|g| kept(&shapes, g)),
            [true, false, true, true]
        );
        shapes.get(key(5), || mask(100));
        assert_eq!(
            [1, 3, 4, 5].map(|g| kept(&shapes, g)),
            [true, false, true, true]
        );
        // A large one takes the room of several.
        shapes.get(key(6), || mask(2 * 100 + OVERHEAD));
        assert_eq!(
            [1, 4, 5, 6].map(|g| kept(&shapes, g)),
            [false, false, true, true]
        );
    }

    #[test]
    fn the_limit_holds_whatever_is_drawn() {
        let mut shapes = Shapes::with_limit(10_000);
        for n in 0..5_000u32 {
            let glyph = (n * n) % 97;
            let bytes = (glyph as usize * 31) % 700;
            let shape = shapes.get(key(glyph), || mask(bytes));
            assert_eq!(shape.unwrap().coverage.len(), bytes);
            let used: usize = shapes.slots.iter().map(Slot::cost).sum();
            assert_eq!(shapes.used, used);
            assert!(used <= 10_000);
            assert_eq!(shapes.index.len(), shapes.slots.len());
        }
    }

    #[test]
    fn a_shape_larger_than_the_limit_is_drawn_but_not_kept() {
        let mut shapes = Shapes::with_limit(1_000);
        shapes.get(key(1), || mask(10));
        assert_eq!(
            shapes.get(key(2), || mask(5_000)).unwrap().coverage.len(),
            5_000
        );
        assert!(kept(&shapes, 1) && !kept(&shapes, 2));
    }

    #[test]
    fn a_page_keeps_at_most_8_mebibytes() {
        assert_eq!(Shapes::default().limit, 8 * 1024 * 1024);
    }
}
