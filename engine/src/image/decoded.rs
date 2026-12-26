//! The pixels of a page's pictures, for as long as they are needed: only the pictures near
//! the screen are decoded, near the size they are shown at. The files stay, so that every
//! other one can be decoded again.
//!
//! A picture shown smaller than it is, is halved as often as it stays at least as large as
//! it is shown, which is its *level*; from there it is scaled to the exact size. A level is
//! always made in the same way, so a picture looks the same whatever was shown before.

use super::{Bitmap, File, Header, ImageId, Images, Scaled, ScaledKey, Side, Tile, scale};
use std::collections::{HashMap, HashSet, VecDeque};

/// What the pixels of one page's pictures may take together, in bytes, those included that
/// are scaled to the exact size. Pictures on the screen that do not fit stay empty.
pub const MAX_DECODED: usize = 256 * 1024 * 1024;
/// What pictures may take that are kept from looking whether they are damaged until the page
/// is first drawn, so that those at its beginning are not decoded twice.
const MOST_KEPT_EARLY: usize = 32 * 1024 * 1024;
/// How many bytes of pixels one drawing may decode before it is done. The others that show
/// come after it, for the next drawing.
const MOST_AT_ONCE: usize = 32 * 1024 * 1024;
/// How far from the screen pictures are decoded before they are seen, and how far away they
/// are dropped, in heights of the page area, or sideways in widths of it.
const NEAR: f32 = 1.0;
const FAR: f32 = 2.0;

/// Where a page shows a picture, and how large.
#[derive(Clone, Copy, Debug)]
pub struct Use {
    pub image: ImageId,
    pub level: u8,
    /// How large, exactly.
    pub sides: [Side; 2],
    /// Left, top, right and bottom, in screen pixels.
    pub reach: [f32; 4],
    /// That is in the page area, not on the page.
    pub fixed: bool,
}

/// The part of the page that is on the screen, in screen pixels.
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    /// How far right and down it starts.
    pub scroll: [f32; 2],
    /// Its width and height.
    pub size: [f32; 2],
}

impl Use {
    /// How far it is from being seen, in heights of the page area, or in widths of it if it
    /// is further away sideways; 0 if it is seen.
    fn distance(&self, screen: Screen) -> f32 {
        let scroll = if self.fixed { [0.0; 2] } else { screen.scroll };
        let [left, top, right, bottom] = self.reach;
        let away = |side: usize, start: f32, end: f32| {
            let before = scroll[side] - end;
            let after = start - (scroll[side] + screen.size[side]);
            let away = before.max(after) / screen.size[side].max(1.0);
            // One that only touches the edge is not seen either.
            if away < 0.0 {
                0.0
            } else {
                away.max(f32::MIN_POSITIVE)
            }
        };
        away(0, left, right).max(away(1, top, bottom))
    }
}

/// Half of a side, and at least one pixel.
fn half(side: u32) -> u32 {
    side.div_ceil(2)
}

/// How often a picture of this size is halved to be shown at another.
pub fn level((mut width, mut height): (u32, u32), across: u32, down: u32) -> u8 {
    let mut level = 0;
    while width.max(height) > 1 && half(width) >= across && half(height) >= down {
        (width, height) = (half(width), half(height));
        level += 1;
    }
    level
}

/// The bytes of a picture that was halved this often.
fn bytes_at((width, height): (u32, u32), level: u8) -> usize {
    let halved = |side: u32| (0..level).fold(side, |side, _| half(side));
    super::bytes_of(halved(width), halved(height))
}

impl Bitmap {
    fn halved(&self) -> Bitmap {
        let (width, height) = (half(self.width), half(self.height));
        let pixels = if self.width % 2 == 0 && self.height % 2 == 0 {
            self.squares()
        } else {
            let sides = [width, height].map(|length| Side {
                length,
                repeats: false,
            });
            let all = |side: u32| (0..side).collect::<Vec<u32>>();
            scale(self, sides, &all(width), &all(height))
        };
        Bitmap {
            width,
            height,
            pixels,
        }
    }

    /// One pixel of every four in a square.
    fn squares(&self) -> Vec<u8> {
        let mut pixels = Vec::with_capacity(self.pixels.len() / 4);
        for y in (0..self.height as usize).step_by(2) {
            let [above, below] = [y, y + 1].map(|y| self.row(y).as_chunks::<8>().0);
            for (above, below) in above.iter().zip(below) {
                let of = |at: usize| [above[at], above[at + 4], below[at], below[at + 4]];
                let alpha = of(3).map(u32::from);
                let opaque: u32 = alpha.iter().sum();
                for channel in 0..3 {
                    // By how opaque each is, as in `scale`.
                    let parts = of(channel).into_iter().zip(alpha);
                    let sum: u32 = parts.map(|(value, alpha)| u32::from(value) * alpha).sum();
                    pixels.push((sum + opaque / 2).checked_div(opaque).unwrap_or(0) as u8);
                }
                pixels.push(((opaque + 2) / 4) as u8);
            }
        }
        pixels
    }

    fn halved_times(mut self, times: u8) -> Bitmap {
        for _ in 0..times {
            self = self.halved();
        }
        self
    }
}

/// A picture at one level, by the number of its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub file: u64,
    pub level: u8,
}

/// A picture that is to be decoded.
#[derive(Clone, Copy, Debug)]
struct Awaited {
    image: ImageId,
    key: Key,
    distance: f32,
}

/// The decoded pictures of a page.
#[derive(Debug, Default)]
pub struct Decoded {
    held: HashMap<Key, Bitmap>,
    /// What those take.
    bytes: usize,
    scaled: Scaled,
    /// The pictures that are not too far away from what was drawn last, and how far.
    needed: HashMap<Key, f32>,
    /// Those of them that are to be decoded, the nearest first.
    awaited: VecDeque<Awaited>,
    /// The exact sizes of those that are needed.
    sizes: HashSet<ScaledKey>,
    /// Those that are to be scaled to them once all are decoded, so that no drawing has to.
    to_scale: Vec<ScaledKey>,
    /// What there is for pixels, with what decoding takes.
    memory: usize,
    /// The same as long as the page loads.
    room: Option<usize>,
}

impl Decoded {
    /// The bytes that all of them take.
    pub fn bytes(&self) -> usize {
        self.bytes + self.scaled.used
    }

    /// Whether there is still something to do for [`Decoded::go_on`], or something that is
    /// missing on the screen.
    pub fn awaits(&self, on_screen: bool) -> bool {
        match self.awaited.front() {
            Some(next) => !on_screen || next.distance == 0.0,
            None => !on_screen && !self.to_scale.is_empty(),
        }
    }

    /// Lets go of all pixels.
    pub fn clear(&mut self) {
        *self = Decoded {
            room: self.room,
            ..Decoded::default()
        };
    }

    /// Decodes no more for what was drawn last: something else will be.
    pub fn stop(&mut self) {
        self.awaited.clear();
        self.to_scale.clear();
    }

    /// Finds out what is to be decoded for a drawing, and decodes what it shows: all of it,
    /// or as much as can be done at once.
    pub fn prepare(&mut self, images: &Images, uses: &[Use], screen: Screen, all: bool) {
        self.memory = images.memory();
        self.needed.clear();
        self.sizes.clear();
        self.stop();
        for shown in uses {
            let distance = shown.distance(screen);
            if distance > FAR {
                continue;
            }
            let Some((file, _)) = images.file(shown.image) else {
                continue;
            };
            let key = Key {
                file: file.number,
                level: shown.level,
            };
            let size = (key, shown.sides);
            if self.sizes.insert(size) && distance <= NEAR && !self.scaled.has(size) {
                self.to_scale.push(size);
            }
            let nearest = self.needed.entry(key).or_insert(f32::INFINITY);
            if distance < *nearest {
                if distance <= NEAR && !self.held.contains_key(&key) && !file.is_damaged() {
                    self.awaited.push_back(Awaited {
                        image: shown.image,
                        key,
                        distance,
                    });
                }
                *nearest = distance;
            }
        }
        // Only the nearest place of each counts.
        let needed = &self.needed;
        self.awaited
            .retain(|next| needed.get(&next.key) == Some(&next.distance));
        let nearest_first = |a: &Awaited, b: &Awaited| a.distance.total_cmp(&b.distance);
        self.awaited.make_contiguous().sort_by(nearest_first);
        self.drop_the_rest();

        let mut left = if all { usize::MAX } else { MOST_AT_ONCE };
        while self.awaits(true)
            && let Some(next) = self.awaited.front()
        {
            let cost = match images.file(next.image) {
                Some((_, header)) if self.larger(next.key).is_none() => header.bytes(),
                _ => 0,
            };
            let Some(after) = left.checked_sub(cost) else {
                break;
            };
            left = after;
            self.go_on(images);
        }
        if all {
            // Nobody works on such a page between two drawings.
            self.stop();
            self.drop_the_rest();
        }
    }

    /// Decodes the next one, if there is memory for it, or scales one when all are decoded.
    /// Whether the screen looks different with it.
    pub fn go_on(&mut self, images: &Images) -> bool {
        let Some(next) = self.awaited.pop_front() else {
            if let Some(size) = self.to_scale.pop()
                && let Some(bitmap) = self.held.get(&size.0)
            {
                let most = MAX_DECODED.min(self.memory()).saturating_sub(self.bytes);
                self.scaled.make_early(size, bitmap, most);
            }
            return false;
        };
        let bitmap = self.make(images, &next);
        let is_seen = bitmap.is_some() && next.distance == 0.0;
        if let Some(bitmap) = bitmap {
            self.hold(next.key, bitmap);
        }
        if self.awaited.is_empty() {
            self.drop_the_rest();
        }
        is_seen
    }

    fn make(&mut self, images: &Images, next: &Awaited) -> Option<Bitmap> {
        let (file, header) = images.file(next.image)?;
        let level = next.key.level;
        let bytes = bytes_at(header.size(), level);
        if let Some(from) = self.larger(next.key) {
            let halved = self.held.get(&from)?.halved();
            let halved = halved.halved_times(level - from.level - 1);
            return self
                .make_room(bytes, bytes, next.distance)
                .then_some(halved);
        }
        if !self.make_room(bytes, header.takes(), next.distance) {
            return None;
        }
        Some(file.decode(header)?.halved_times(level))
    }

    /// The smallest one that is larger than this one and here.
    fn larger(&self, key: Key) -> Option<Key> {
        let larger = (0..key.level).rev().map(|level| Key { level, ..key });
        larger
            .into_iter()
            .find(|larger| self.held.contains_key(larger))
    }

    fn hold(&mut self, key: Key, bitmap: Bitmap) {
        self.bytes += bitmap.pixels.len();
        if let Some(before) = self.held.insert(key, bitmap) {
            self.bytes -= before.pixels.len();
        }
    }

    /// Makes room for `bytes` more that take `working` until they are there: pictures that
    /// are further away give way. Whether there is that much; if not, none are dropped.
    fn make_room(&mut self, bytes: usize, working: usize, distance: f32) -> bool {
        let (Some(most), Some(memory)) = (
            MAX_DECODED.checked_sub(bytes),
            self.memory().checked_sub(working),
        ) else {
            return false;
        };
        let most = most.min(memory);
        let stays = |key: &&Key| self.distance(key) <= distance;
        let near = self.held.iter().filter(|(key, _)| stays(key));
        if near.map(|(_, bitmap)| bitmap.pixels.len()).sum::<usize>() > most {
            return false;
        }
        self.shrink_to(most);
        true
    }

    /// What there is for pixels now, with what decoding takes.
    fn memory(&self) -> usize {
        self.memory.min(self.room.unwrap_or(usize::MAX))
    }

    /// While a page loads, it has less memory for what a draft of it shows: `None` for no
    /// such limit. Pictures that do not fit go, also those on the screen.
    pub fn set_room(&mut self, room: Option<usize>) {
        self.room = room;
        self.shrink_to(room.unwrap_or(usize::MAX));
    }

    /// How far away a picture that is here was in the last drawing.
    fn distance(&self, key: &Key) -> f32 {
        self.needed.get(key).copied().unwrap_or(f32::INFINITY)
    }

    /// Drops pixels until the rest takes at most so many bytes: first those that are quickly
    /// made again, then the pictures that are furthest away.
    fn shrink_to(&mut self, most: usize) {
        if self.bytes() <= most {
            return;
        }
        self.scaled = Scaled::default();
        let mut keys: Vec<Key> = self.held.keys().copied().collect();
        keys.sort_by(|a, b| self.distance(a).total_cmp(&self.distance(b)));
        while self.bytes > most
            && let Some(key) = keys.pop()
        {
            if let Some(gone) = self.held.remove(&key) {
                self.bytes -= gone.pixels.len();
            }
        }
    }

    /// Drops what is not needed. The other sizes of a picture stay until those that are
    /// needed are there: they can be made from them, or stand for them meanwhile.
    fn drop_the_rest(&mut self) {
        let awaited: HashSet<u64> = self.awaited.iter().map(|next| next.key.file).collect();
        let needed = &self.needed;
        let mut bytes = 0;
        self.held.retain(|key, bitmap| {
            let stays = needed.contains_key(key) || awaited.contains(&key.file);
            bytes += if stays { bitmap.pixels.len() } else { 0 };
            stays
        });
        self.bytes = bytes;
        let (held, sizes) = (&self.held, &self.sizes);
        self.scaled
            .retain(|size| sizes.contains(size) && held.contains_key(&size.0));
    }

    /// Whether the pixels of a file can be decoded. They are kept for the first drawing if
    /// they are not many, for a page area that is this wide.
    pub(super) fn check(&mut self, file: &File, header: &Header, width: Option<u32>) -> bool {
        if let Some(is_good) = file.is_good.get() {
            return *is_good;
        }
        let Some(bitmap) = file.decode(header) else {
            return false;
        };
        if let Some(width) = width {
            // Most are shown at most that wide.
            let level = level(header.size(), width, 1);
            let most = MOST_KEPT_EARLY.min(self.room.unwrap_or(usize::MAX));
            if self.bytes() + bytes_at(header.size(), level) <= most {
                let file = file.number;
                self.hold(Key { file, level }, bitmap.halved_times(level));
            }
        }
        true
    }

    /// The pixels of a picture scaled to `sides` that are in these columns and rows of it,
    /// or of another level of it as long as the right one is still to be decoded. `None` if
    /// there are none.
    pub fn tile(
        &mut self,
        (images, image): (&Images, ImageId),
        sides: [Side; 2],
        columns: Vec<u32>,
        rows: Vec<u32>,
    ) -> Option<Tile<'_>> {
        let (file, header) = images.file(image)?;
        let [across, down] = sides;
        let level = level(header.size(), across.length, down.length);
        let file = file.number;
        let exact = Key { file, level };
        let key = if self.held.contains_key(&exact) {
            exact
        } else {
            let smaller = (level..32).map(|level| Key { file, level });
            let mut smaller = smaller.filter(|key| self.held.contains_key(key));
            self.larger(exact).or_else(|| smaller.next())?
        };
        let most = MAX_DECODED.min(self.memory()).saturating_sub(self.bytes);
        let bitmap = self.held.get(&key)?;
        Some(self.scaled.tile(key, bitmap, sides, (columns, rows), most))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_halved_as_often_as_it_stays_as_large_as_it_shows() {
        for (own, shown, times) in [
            ((1000, 800), (1000, 800), 0),
            ((1000, 800), (3000, 2400), 0),
            ((1000, 800), (501, 400), 0),
            ((1000, 800), (500, 400), 1),
            ((1000, 800), (250, 200), 2),
            // One side alone does not decide.
            ((1000, 800), (100, 800), 0),
            // 1001, 501, 251.
            ((1001, 1), (251, 1), 2),
            ((1, 1), (0, 0), 0),
        ] {
            assert_eq!(level(own, shown.0, shown.1), times, "{own:?} {shown:?}");
        }
    }

    fn bitmap(width: u32, pixels: &[[u8; 4]]) -> Bitmap {
        Bitmap {
            width,
            height: pixels.len() as u32 / width,
            pixels: pixels.concat(),
        }
    }

    #[test]
    fn halving_mixes_colours_by_how_opaque_they_are() {
        let grey = |value: u8, alpha: u8| [value, value, value, alpha];
        // 10, 20, 30 and 41 are 25.25 together; then a clear one that has no colour, and
        // one that counts for half of the others.
        let two = bitmap(
            4,
            &[
                [grey(10, 255), grey(20, 255), grey(0, 0), grey(100, 200)],
                [grey(30, 255), grey(41, 255), grey(0, 0), grey(10, 100)],
            ]
            .concat(),
        );
        assert_eq!(two.halved(), bitmap(2, &[grey(25, 255), grey(70, 75)]));
        assert_eq!(bitmap(2, &[grey(9, 0); 4]).halved(), bitmap(1, &[[0; 4]]));
        // Three pixels become two of one and a half each.
        let three = [grey(0, 255), grey(90, 255), grey(30, 255)];
        let halved = bitmap(3, &three).halved();
        assert_eq!(halved, bitmap(2, &[grey(30, 255), grey(50, 255)]));
        assert_eq!(bitmap(1, &three).halved().height, 2);
    }

    #[test]
    fn far_pictures_give_way_to_near_ones_and_never_for_nothing() {
        let key = |file: u64| Key { file, level: 0 };
        let mut decoded = Decoded {
            memory: 100,
            ..Decoded::default()
        };
        // 16 bytes each, and one that was not in the last drawing.
        for (file, distance) in [(1, 0.0), (2, 0.5), (3, 1.5), (4, f32::INFINITY)] {
            decoded.hold(key(file), bitmap(2, &[[file as u8; 4]; 4]));
            decoded.needed.insert(key(file), distance);
        }
        let files = |decoded: &Decoded| {
            let mut files: Vec<u64> = decoded.held.keys().map(|key| key.file).collect();
            files.sort();
            files
        };
        assert!(decoded.make_room(16, 36, 0.0));
        assert_eq!(files(&decoded), [1, 2, 3, 4]);
        // Without those further away there would still not be enough.
        assert!(!decoded.make_room(16, 80, 0.5));
        assert_eq!(files(&decoded), [1, 2, 3, 4]);
        assert!(decoded.make_room(16, 60, 0.5));
        assert_eq!(files(&decoded), [1, 2]);
        // The page needs the memory itself.
        decoded.set_room(Some(20));
        assert_eq!((files(&decoded), decoded.bytes()), (vec![1], 16));
        decoded.clear();
        assert_eq!(decoded.memory(), 0);
    }

    #[test]
    fn a_picture_is_as_far_away_as_its_nearest_side() {
        let screen = Screen {
            scroll: [100.0, 1000.0],
            size: [200.0, 500.0],
        };
        let distance = |reach: [f32; 4], fixed: bool| {
            let shown = Use {
                image: ImageId::BROKEN,
                level: 0,
                sides: [Side {
                    length: 1,
                    repeats: false,
                }; 2],
                reach,
                fixed,
            };
            shown.distance(screen)
        };
        assert_eq!(distance([0.0, 900.0, 101.0, 1001.0], false), 0.0);
        assert_eq!(distance([100.0, 2000.0, 200.0, 2100.0], false), 1.0);
        assert_eq!(distance([100.0, 0.0, 200.0, 750.0], false), 0.5);
        assert_eq!(distance([500.0, 1000.0, 600.0, 1100.0], false), 1.0);
        assert!(distance([0.0, 0.0, 200.0, 1000.0], false) > 0.0);
        assert_eq!(distance([0.0, 0.0, 10.0, 10.0], true), 0.0);
    }
}
