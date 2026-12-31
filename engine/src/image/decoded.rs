//! The pixels of a page's pictures, for as long as they are needed: only the pictures near
//! the screen are decoded, near the size they are shown at. The files stay, so that every
//! other one can be decoded again.
//!
//! A picture shown smaller than it is, is halved as often as it stays at least as large as
//! it is shown, which is its *level*; from there it is scaled to the exact size. A level is
//! always made in the same way, so a picture looks the same whatever was shown before.

use crate::display::Edges;
use crate::planes::{Plane, Positions};
use crate::second_core::Job;

use super::{Bitmap, File, Header, ImageId, Images, Scaled, ScaledKey, Side, Tile, cost, scale};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};

/// What the pixels of one page's pictures may take together, in bytes, those included that
/// are scaled to the exact size. Pictures on the screen that do not fit stay empty.
pub const MAX_DECODED: usize = 256 * 1024 * 1024;
/// How many bytes of pixels are kept for the first drawing from finding out which pictures
/// are damaged, so that those at the beginning of the page are not decoded twice.
const MOST_KEPT_EARLY: usize = 32 * 1024 * 1024;
/// How many bytes of pixels one drawing may decode before it is done. The others that show
/// come after it, for the next drawing.
const MOST_AT_ONCE: usize = 32 * 1024 * 1024;
/// How many bytes a picture counts there at least, as very small ones take their time too.
const LEAST_COUNTED: usize = 16 * 1024;
/// How many pixels one drawing may read and make to scale pictures, as [`cost`]
/// counts them: at least six times all of a 4K screen. The others that show are scaled in the
/// cheapest way, whichever copies are kept, so that a page always looks the same; only
/// one that was scaled before it was seen, and is not there in full any more, stays as it is.
/// Few in tests, which would take minutes.
const MOST_MIXED: usize = if cfg!(test) { 1 } else { 256 } * 1024 * 1024;
/// No side is so long that it can be halved more often.
const MOST_HALVED: u8 = super::MAX_SIDE.ilog2() as u8 + 1;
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
    /// What it scrolls with, which says where on the screen it is.
    pub plane: Plane,
}

/// The part of the page that is on the screen, in screen pixels.
pub struct Screen<'a> {
    /// Where everything is on it.
    pub positions: &'a Positions<'a>,
    /// Its width and height.
    pub size: [f32; 2],
}

impl Use {
    /// How far it is from being seen, in heights of the page area, or in widths of it if it
    /// is further away sideways; 0 if it is seen. In a box that scrolls it is at least as far
    /// away as it is from what shows of the box.
    fn distance(&self, screen: &Screen<'_>) -> f32 {
        let moved = screen.positions.of(self.plane);
        let whole = Edges {
            left: 0.0,
            top: 0.0,
            right: screen.size[0],
            bottom: screen.size[1],
        };
        let cut = moved
            .cut
            .map_or(0.0, |cut| self.away(moved.by, cut, screen));
        self.away(moved.by, whole, screen).max(cut)
    }

    /// The same from an area of the screen, for one that is scrolled `by`.
    fn away(&self, by: [f32; 2], area: Edges, screen: &Screen<'_>) -> f32 {
        let [left, top, right, bottom] = self.reach;
        let from = [area.left, area.top];
        let to = [area.right, area.bottom];
        let away = |side: usize, start: f32, end: f32| {
            let before = from[side] - (end - by[side]);
            let after = start - by[side] - to[side];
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

/// Which pictures come first when there is not room for all: the nearer ones, and of those
/// on the screen the ones that are drawn first. So what shows goes by the position alone.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rank {
    distance: f32,
    /// Its place among those that the page draws.
    place: usize,
}

impl Rank {
    const LAST: Rank = Rank {
        distance: f32::INFINITY,
        place: usize::MAX,
    };

    fn order(&self, other: &Rank) -> Ordering {
        let nearer = self.distance.total_cmp(&other.distance);
        nearer.then(self.place.cmp(&other.place))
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

/// The size of a picture that was halved this often.
fn size_at((width, height): (u32, u32), level: u8) -> (u32, u32) {
    let halved = |side: u32| (0..level).fold(side, |side, _| half(side));
    (halved(width), halved(height))
}

/// The bytes that it takes.
fn bytes_at(size: (u32, u32), level: u8) -> usize {
    let (width, height) = size_at(size, level);
    super::bytes_of(width, height)
}

impl Bitmap {
    fn halved(&self) -> Bitmap {
        let (width, height) = (half(self.width), half(self.height));
        let pixels = if self.width.is_multiple_of(2) && self.height.is_multiple_of(2) {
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
    rank: Rank,
}

/// All that is left of a picture past the edge of the screen: its pixels at the one size that
/// the page shows it at, which mostly take much less than what they were made from.
#[derive(Debug)]
struct Settled {
    sides: [Side; 2],
    bitmap: Bitmap,
    /// The page shows it at another size by now. It only stands for the right one.
    is_old: bool,
}

/// The page's first picture, which is often large, while the second core decodes it.
#[derive(Debug)]
struct Early {
    file: Arc<File>,
    header: Header,
    /// How large it shows at most, once that is known: mostly while it is being decoded.
    shown: Arc<OnceLock<[u32; 2]>>,
    /// Its pixels, and how often they were halved already.
    job: Job<Option<(Bitmap, u8)>>,
}

/// The decoded pictures of a page.
#[derive(Debug, Default)]
pub struct Decoded {
    early: Option<Early>,
    held: HashMap<Key, Bitmap>,
    /// Those of which only one size is left. None of them is held too.
    settled: HashMap<Key, Settled>,
    /// What both take.
    bytes: usize,
    scaled: Scaled,
    /// The pictures that are not too far away from what was drawn last.
    needed: HashMap<Key, Rank>,
    /// Those of them that are to be decoded, the nearest first.
    awaited: VecDeque<Awaited>,
    /// The exact sizes of those that are needed.
    sizes: HashSet<ScaledKey>,
    /// Those that are needed at more than one.
    mixed: HashSet<Key>,
    /// Those that are to be scaled to them once all are decoded, so that no drawing has to.
    to_scale: Vec<ScaledKey>,
    /// What is left of [`MOST_MIXED`] for the drawing.
    mixing_left: usize,
    /// One past the edge of the screen that was just decoded. It settles before the next one
    /// is, so that they are never all there in full.
    fresh: Option<Key>,
    /// What there is for pixels, with what decoding takes.
    memory: usize,
    /// The same as long as the page loads.
    room: Option<usize>,
    /// Nobody saw the page since they were given up for that: what shows comes back at once.
    was_hidden: bool,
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
            Some(next) => !on_screen || next.rank.distance == 0.0,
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

    /// The same because nobody sees the page any more.
    pub fn hide(&mut self) {
        self.clear();
        self.was_hidden = true;
    }

    /// Decodes no more for what was drawn last: something else will be.
    pub fn stop(&mut self) {
        self.awaited.clear();
        self.to_scale.clear();
        self.fresh = None;
    }

    /// Finds out what is to be decoded for a drawing, and decodes what it shows: all of it,
    /// or as much as can be done at once.
    pub fn prepare(&mut self, images: &Images, uses: &[Use], screen: &Screen<'_>, all: bool) {
        self.memory = images.memory();
        self.needed.clear();
        self.sizes.clear();
        self.mixed.clear();
        self.stop();
        self.mixing_left = MOST_MIXED;
        for (place, shown) in uses.iter().enumerate() {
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
            if self.sizes.insert(size) {
                if self.needed.contains_key(&key) {
                    self.mixed.insert(key);
                }
                if distance <= NEAR && (distance > 0.0 || !self.scaled.has(size)) {
                    self.to_scale.push(size);
                }
            }
            let rank = Rank { distance, place };
            let first = self.needed.entry(key).or_insert(Rank::LAST);
            if rank.order(first).is_lt() {
                if distance <= NEAR && !self.held.contains_key(&key) && !file.is_damaged() {
                    self.awaited.push_back(Awaited {
                        image: shown.image,
                        key,
                        rank,
                    });
                }
                *first = rank;
            }
        }
        for (key, settled) in &mut self.settled {
            let size = (*key, settled.sides);
            settled.is_old = self.mixed.contains(key) || !self.sizes.contains(&size);
        }
        let (needed, settled) = (&self.needed, &self.settled);
        let is_settled = |key: &Key| settled.get(key).is_some_and(|settled| !settled.is_old);
        // Only the nearest place of each counts.
        self.awaited
            .retain(|next| needed.get(&next.key) == Some(&next.rank) && !is_settled(&next.key));
        self.to_scale.retain(|(key, _)| !is_settled(key));
        let awaited = self.awaited.make_contiguous();
        awaited.sort_by(|a, b| a.rank.order(&b.rank));
        self.drop_the_rest();
        let mut to_scale = std::mem::take(&mut self.to_scale);
        let awaited: HashSet<Key> = self.awaited.iter().map(|next| next.key).collect();
        to_scale.retain(|size| awaited.contains(&size.0) || self.is_to_scale(size));
        self.to_scale = to_scale;

        let mut left = match std::mem::take(&mut self.was_hidden) {
            _ if all => usize::MAX,
            true => MAX_DECODED,
            false => MOST_AT_ONCE,
        };
        while self.awaits(true)
            && let Some(next) = self.awaited.front()
        {
            let cost = match images.file(next.image) {
                Some((_, header)) if self.larger(next.key).is_none() => header.time(),
                _ => 0,
            };
            let Some(after) = left.checked_sub(cost.max(LEAST_COUNTED)) else {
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
        if let Some(fresh) = self.fresh.take()
            && let Some(at) = self.to_scale.iter().position(|(key, _)| *key == fresh)
        {
            let size = self.to_scale.swap_remove(at);
            self.scale(size);
            return false;
        }
        let Some(next) = self.awaited.pop_front() else {
            if let Some(size) = self.to_scale.pop() {
                self.scale(size);
            }
            return false;
        };
        let bitmap = self.make(images, &next);
        let is_seen = bitmap.is_some() && next.rank.distance == 0.0;
        if let Some(bitmap) = bitmap {
            self.hold(next.key, bitmap);
            self.fresh = (next.rank.distance > 0.0).then_some(next.key);
        }
        if self.awaited.is_empty() {
            self.drop_the_rest();
        }
        is_seen
    }

    /// Whether the copy at the exact size of a picture that is here is still to be made.
    /// Otherwise every drawing would list it again.
    fn is_to_scale(&self, size: &ScaledKey) -> bool {
        self.held.get(&size.0).is_some_and(|bitmap| {
            self.is_to_settle(size, bitmap)
                || self.scaled.has_use_for(*size, bitmap, self.most_scaled())
        })
    }

    /// Whether the copy at the exact size is all that is to be kept of a picture: past the
    /// edge of the screen, if it takes less.
    fn is_to_settle(&self, (key, sides): &ScaledKey, bitmap: &Bitmap) -> bool {
        let [width, height] = sides.map(|side| side.length);
        let is_smaller = super::bytes_of(width, height) < bitmap.pixels.len();
        is_smaller && !self.mixed.contains(key) && self.rank(key).distance > 0.0
    }

    /// Makes the copy of a picture at the exact size. Past the edge of the screen that is all
    /// that is kept of it, if it takes less.
    fn scale(&mut self, size: ScaledKey) {
        let (key, sides) = size;
        let Some(bitmap) = self.held.get(&key) else {
            return;
        };
        if !self.is_to_settle(&size, bitmap) {
            let most = self.most_scaled();
            self.scaled.make_early(size, bitmap, most);
            return;
        }
        let pixels = self.scaled.take(size).unwrap_or_else(|| {
            let [columns, rows] = sides.map(|side| (0..side.length).collect::<Vec<u32>>());
            scale(bitmap, sides, &columns, &rows)
        });
        let [width, height] = sides.map(|side| side.length);
        self.let_go(&key);
        self.bytes += pixels.len();
        let bitmap = Bitmap {
            width,
            height,
            pixels,
        };
        let is_old = false;
        let settled = Settled {
            sides,
            bitmap,
            is_old,
        };
        self.settled.insert(key, settled);
    }

    /// Lets go of the pixels of one picture.
    fn let_go(&mut self, key: &Key) {
        let held = self.held.remove(key);
        let settled = self.settled.remove(key).map(|settled| settled.bitmap);
        for gone in held.into_iter().chain(settled) {
            self.bytes -= gone.pixels.len();
        }
    }

    /// All that are there, with what they take.
    fn all(&self) -> impl Iterator<Item = (&Key, usize)> {
        let settled = self.settled.iter();
        let settled = settled.map(|(key, settled)| (key, settled.bitmap.pixels.len()));
        let held = self.held.iter();
        held.map(|(key, bitmap)| (key, bitmap.pixels.len()))
            .chain(settled)
    }

    fn make(&mut self, images: &Images, next: &Awaited) -> Option<Bitmap> {
        let (file, header) = images.file(next.image)?;
        let level = next.key.level;
        let bytes = bytes_at(header.size(), level);
        let from = self.larger(next.key);
        // What the larger one takes is there already.
        let working = from.map_or(header.takes(), |_| bytes);
        let most = self.most_beside(bytes, working, next.rank)?;
        let Some(from) = from else {
            self.shrink_to(most);
            return Some(file.decode(header)?.halved_times(level));
        };
        let halved = self.held.get(&from)?.halved();
        // The larger one may go now.
        self.shrink_to(most);
        Some(halved.halved_times(level - from.level - 1))
    }

    /// The smallest one that is larger than this one and here.
    fn larger(&self, key: Key) -> Option<Key> {
        let larger = (0..key.level).rev().map(|level| Key { level, ..key });
        larger
            .into_iter()
            .find(|larger| self.held.contains_key(larger))
    }

    fn hold(&mut self, key: Key, bitmap: Bitmap) {
        self.let_go(&key);
        self.bytes += bitmap.pixels.len();
        self.held.insert(key, bitmap);
    }

    /// How much the others may take beside `bytes` more that take `working` until they are
    /// there. `None` if that is not even enough when all that come after it give way.
    fn most_beside(&self, bytes: usize, working: usize, rank: Rank) -> Option<usize> {
        let memory = self.memory_now().checked_sub(working)?;
        let most = MAX_DECODED.checked_sub(bytes)?.min(memory);
        // Not to go through all of very many small ones for each.
        if self.bytes() <= most {
            return Some(most);
        }
        let first = self.all();
        let first = first.filter(|(key, _)| self.rank(key).order(&rank).is_le());
        let first: usize = first.map(|(_, bytes)| bytes).sum();
        (first <= most).then_some(most)
    }

    /// What there is for pixels now, with what decoding takes.
    fn memory_now(&self) -> usize {
        self.memory.min(self.room.unwrap_or(usize::MAX))
    }

    /// While a page loads, it has less memory for what a draft of it shows: `None` for no
    /// such limit. Pictures that do not fit go, also those on the screen.
    pub fn set_room(&mut self, room: Option<usize>) {
        self.room = room;
        self.shrink_to(room.unwrap_or(usize::MAX));
    }

    /// What the copies at the exact size may take beside the pictures they are made from.
    fn most_scaled(&self) -> usize {
        MAX_DECODED
            .min(self.memory_now())
            .saturating_sub(self.bytes)
    }

    /// Where a picture that is here came in the last drawing.
    fn rank(&self, key: &Key) -> Rank {
        self.needed.get(key).copied().unwrap_or(Rank::LAST)
    }

    /// Drops pixels until the rest takes at most so many bytes: first those that are quickly
    /// made again, then the pictures that come last.
    fn shrink_to(&mut self, most: usize) {
        if self.bytes() <= most {
            return;
        }
        self.scaled = Scaled::default();
        let mut keys: Vec<Key> = self.all().map(|(key, _)| *key).collect();
        keys.sort_by(|a, b| self.rank(a).order(&self.rank(b)));
        while self.bytes > most
            && let Some(key) = keys.pop()
        {
            self.let_go(&key);
        }
    }

    /// Drops what is not needed. The other sizes of a picture stay until those that are
    /// needed are there: they can be made from them, or stand for them meanwhile.
    fn drop_the_rest(&mut self) {
        let awaited: HashSet<u64> = self.awaited.iter().map(|next| next.key.file).collect();
        let needed = &self.needed;
        let stays = |key: &Key| needed.contains_key(key) || awaited.contains(&key.file);
        self.held.retain(|key, _| stays(key));
        self.settled.retain(|key, _| stays(key));
        self.bytes = self.all().map(|(_, bytes)| bytes).sum();
        let (held, sizes) = (&self.held, &self.sizes);
        self.scaled
            .retain(|size| sizes.contains(size) && held.contains_key(&size.0));
    }

    /// Has the second core decode this picture, if it is free and that was not done yet.
    /// Returns false if it will not.
    pub(super) fn start_early(
        &mut self,
        file: &Arc<File>,
        header: &Header,
        at_most: Option<[u32; 2]>,
    ) -> bool {
        let is_other = |early: &Early| early.file.number != file.number;
        if self.early.as_ref().is_none_or(is_other) {
            if file.is_good.get().is_some() {
                return false;
            }
            let (of, header) = (Arc::clone(file), *header);
            let shown = Arc::new(OnceLock::<[u32; 2]>::new());
            let known = Arc::clone(&shown);
            let work = move || {
                let bitmap = super::decode(&of.bytes, &header)?;
                let level = known
                    .get()
                    .map_or(0, |&[across, down]| level(header.size(), across, down));
                Some((bitmap.halved_times(level), level))
            };
            let Some(job) = Job::start(work) else {
                return false;
            };
            self.early = Some(Early {
                file: Arc::clone(file),
                header,
                shown,
                job,
            });
        }
        if let (Some(early), Some(shown)) = (&self.early, at_most) {
            // It is said once.
            let _ = early.shown.set(shown);
        }
        true
    }

    /// Takes over the pixels that the second core decoded, once it is known how large they
    /// show, and waits for them if it `must`.
    pub fn take_early(&mut self, must: bool) {
        let is_there =
            |early: &mut Early| must || early.shown.get().is_some() && early.job.is_done();
        let Some(early) = self.early.take_if(is_there) else {
            return;
        };
        let bitmap = early.job.wait();
        // The first time counts, and it is the same every time.
        let _ = early.file.is_good.set(bitmap.is_some());
        if let Some(bitmap) = bitmap {
            let shown = early.shown.get().copied();
            self.keep_early(&early.file, &early.header, shown, bitmap);
        }
    }

    /// Drops what the second core decodes for a page that turned out not to show it.
    pub fn drop_early(&mut self) {
        self.early = None;
    }

    /// Keeps pixels for the first drawing if they are not many, for one that shows at most
    /// this large.
    fn keep_early(
        &mut self,
        file: &File,
        header: &Header,
        shown: Option<[u32; 2]>,
        (bitmap, halved): (Bitmap, u8),
    ) {
        if let Some([across, down]) = shown {
            let level = level(header.size(), across, down);
            let most = MOST_KEPT_EARLY.min(self.room.unwrap_or(usize::MAX));
            if self.bytes() + bytes_at(header.size(), level) <= most {
                let file = file.number;
                let bitmap = bitmap.halved_times(level.saturating_sub(halved));
                self.hold(Key { file, level }, bitmap);
            }
        }
    }

    /// Whether the pixels of a file can be decoded. They are kept for the first drawing if
    /// they are not many, for one that shows at most this large.
    pub(super) fn check(
        &mut self,
        file: &Arc<File>,
        header: &Header,
        shown: Option<[u32; 2]>,
    ) -> bool {
        let number = file.number;
        if let Some(early) = self.early.as_ref().filter(|e| e.file.number == number) {
            if let Some(shown) = shown {
                let _ = early.shown.set(shown);
            }
            self.take_early(true);
        }
        if let Some(is_good) = file.is_good.get() {
            return *is_good;
        }
        let Some(bitmap) = file.decode(header) else {
            return false;
        };
        self.keep_early(file, header, shown, (bitmap, 0));
        true
    }

    /// The pixels of a picture scaled to `sides` that are in these columns and rows of it,
    /// or of another level of it as long as the right one is still to be decoded. `None` if
    /// there are none. A drawing that asks for too much gets the rest in the cheapest way.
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
        let settled = self.settled.get(&exact);
        if let Some(settled) = settled.filter(|settled| settled.sides == sides) {
            // It costs what it would if it were made now, so that what is left for the others
            // does not go by what was drawn before.
            let cost = cost(
                size_at(header.size(), level),
                sides,
                columns.len(),
                rows.len(),
            );
            spend(&mut self.mixing_left, cost);
            return Some(settled.bitmap.whole((columns, rows)));
        }
        let smaller = (level..=MOST_HALVED).map(|level| Key { file, level });
        let held = (self.held.contains_key(&exact).then_some(exact))
            .or_else(|| self.larger(exact))
            .or_else(|| smaller.into_iter().find(|key| self.held.contains_key(key)));
        let (key, bitmap, most) = match held {
            Some(key) => (key, self.held.get(&key)?, self.most_scaled()),
            None => {
                // What is left of it at another size stands for it, but is not kept.
                let mut levels = (0..=MOST_HALVED).map(|level| Key { file, level });
                let (key, settled) = levels.find_map(|key| Some((key, self.settled.get(&key)?)))?;
                (key, &settled.bitmap, 0)
            }
        };
        let size = (bitmap.width, bitmap.height);
        let cost = cost(size, sides, columns.len(), rows.len());
        if !spend(&mut self.mixing_left, cost) {
            // The next drawing would not use copies that are made early, and list them again.
            self.to_scale.clear();
            return Some(bitmap.nearest(sides, (columns, rows)));
        }
        Some(self.scaled.tile(key, bitmap, sides, (columns, rows), most))
    }
}

/// Takes a cost from what is left, and says whether there was enough. Otherwise nothing is
/// left for what comes after it either.
fn spend(left: &mut usize, cost: usize) -> bool {
    let after = left.checked_sub(cost);
    *left = after.unwrap_or(0);
    after.is_some()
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
        let rank = |distance: f32| Rank { distance, place: 0 };
        // 16 bytes each, and one that was not in the last drawing.
        for (file, distance) in [(1, 0.0), (2, 0.5), (3, 1.5), (4, f32::INFINITY)] {
            decoded.hold(key(file), bitmap(2, &[[file as u8; 4]; 4]));
            decoded.needed.insert(key(file), rank(distance));
        }
        let files = |decoded: &Decoded| {
            let mut files: Vec<u64> = decoded.held.keys().map(|key| key.file).collect();
            files.sort();
            files
        };
        assert_eq!(decoded.most_beside(16, 36, rank(0.0)), Some(64));
        // Without those further away there would still not be enough.
        assert_eq!(decoded.most_beside(16, 80, rank(0.5)), None);
        let most = decoded.most_beside(16, 60, rank(0.5)).unwrap();
        decoded.shrink_to(most);
        assert_eq!(files(&decoded), [1, 2]);
        // The page needs the memory itself.
        decoded.set_room(Some(20));
        assert_eq!((files(&decoded), decoded.bytes()), (vec![1], 16));
        decoded.clear();
        assert_eq!(decoded.memory_now(), 0);
    }

    #[test]
    fn a_picture_is_as_far_away_as_its_nearest_side() {
        let positions = Positions::new([100.0, 1000.0], (&[], &[]), 1.0, None);
        let screen = Screen {
            positions: &positions,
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
                plane: if fixed { Plane::FIXED } else { Plane::PAGE },
            };
            shown.distance(&screen)
        };
        assert_eq!(distance([0.0, 900.0, 101.0, 1001.0], false), 0.0);
        assert_eq!(distance([100.0, 2000.0, 200.0, 2100.0], false), 1.0);
        assert_eq!(distance([100.0, 0.0, 200.0, 750.0], false), 0.5);
        assert_eq!(distance([500.0, 1000.0, 600.0, 1100.0], false), 1.0);
        assert!(distance([0.0, 0.0, 200.0, 1000.0], false) > 0.0);
        assert_eq!(distance([0.0, 0.0, 10.0, 10.0], true), 0.0);
    }

    #[test]
    fn a_drawing_scales_only_so_much_and_the_same_every_time() {
        let page = |width: u32| {
            let sides = [width, 100].map(|length| Side {
                length,
                repeats: false,
            });
            (sides, (0..width).collect::<Vec<_>>())
        };
        let mut images = Images::default();
        let id = images.at("a");
        images.want(id);
        images.deliver(id, Some(File::new(crate::image::tests::opaque(200, 100))));
        while images.read_next() {}
        let (file, _) = images.file(id).unwrap();
        let key = Key {
            file: file.number,
            level: 0,
        };
        let mut decoded = Decoded {
            memory: usize::MAX,
            ..Decoded::default()
        };
        decoded.hold(key, bitmap(200, &vec![[200; 4]; 20_000]));
        // Each reads 20,000 pixels and makes at least 10,100. One that has the size of the
        // picture already costs nothing.
        const LEFT: usize = 1_000_000;
        let mut drawing = |widths: &[u32]| -> Vec<bool> {
            decoded.mixing_left = LEFT;
            decoded.to_scale = vec![(key, page(199).0)];
            let mixed = widths.iter().map(|&width| {
                let (sides, columns) = page(width);
                let rows = (0..100).collect();
                let tile = decoded.tile((&images, id), sides, columns, rows).unwrap();
                assert_eq!(tile.row(99).last(), Some([200; 4]));
                // The cheap ones are read from the picture itself.
                tile.stride != 200
            });
            let mixed = mixed.collect();
            // No copies are made for a drawing that would not use them.
            assert_eq!(decoded.to_scale.is_empty(), decoded.mixing_left == 0);
            mixed
        };
        let widths: Vec<u32> = (101..200).collect();
        let first = drawing(&widths);
        let count = first.iter().filter(|mixed| **mixed).count();
        assert!((25..=LEFT / 30_100).contains(&count), "{count}");
        assert!(
            first.is_sorted_by(|a, b| a >= b),
            "the first ones look best"
        );
        assert_eq!(drawing(&widths), first);
        assert_eq!(drawing(&widths[89..]), [true; 10]);
        assert_eq!(drawing(&widths), first);
        drawing(&[200; 200]);
        assert_eq!((decoded.mixing_left, decoded.to_scale.len()), (LEFT, 1));
    }

    #[test]
    fn a_drawing_decodes_fewer_pictures_that_take_long() {
        let mut images = Images::default();
        let uses: Vec<Use> = (0..6)
            .map(|name| {
                let image = images.at(&name.to_string());
                images.want(image);
                let file = File::new(crate::image::jpeg::tests::slow(1024));
                images.deliver(image, Some(file));
                Use {
                    image,
                    level: 0,
                    sides: [1024; 2].map(|length| Side {
                        length,
                        repeats: false,
                    }),
                    reach: [0.0, 0.0, 1024.0, 1024.0],
                    plane: Plane::PAGE,
                }
            })
            .collect();
        while images.read_next() {}
        let positions = Positions::new([0.0; 2], (&[], &[]), 1.0, None);
        let screen = Screen {
            positions: &positions,
            size: [1000.0; 2],
        };
        let mut decoded = Decoded::default();
        decoded.prepare(&images, &uses, &screen, false);
        assert_eq!((decoded.held.len(), decoded.awaited.len()), (0, 6));
        // One step of work is one of them.
        decoded.go_on(&images);
        assert_eq!((decoded.held.len(), decoded.awaited.len()), (1, 5));
        // Many more are decoded at once for a page that nobody saw meanwhile, but not all.
        decoded.hide();
        decoded.prepare(&images, &uses, &screen, false);
        let left = decoded.awaited.len();
        assert_eq!((decoded.held.len(), left), (5, 1));
    }

    #[test]
    fn a_picture_that_was_scaled_early_leaves_as_much_for_the_others() {
        let mut images = Images::default();
        let id = images.at("a");
        images.want(id);
        images.deliver(id, Some(File::new(crate::image::tests::opaque(200, 100))));
        while images.read_next() {}
        let file = images.file(id).unwrap().0.number;
        let key = Key { file, level: 0 };
        let sides = [150, 90].map(|length| Side {
            length,
            repeats: false,
        });
        let left = |settles: bool| {
            let mut decoded = Decoded {
                memory: usize::MAX,
                mixing_left: MOST_MIXED,
                ..Decoded::default()
            };
            decoded.hold(key, bitmap(200, &vec![[200; 4]; 20_000]));
            if settles {
                let rank = Rank {
                    distance: 0.5,
                    place: 0,
                };
                decoded.needed.insert(key, rank);
                decoded.scale((key, sides));
                assert!(decoded.settled.contains_key(&key));
            }
            let (columns, rows) = ((0..150).collect(), (0..90).collect());
            assert!(decoded.tile((&images, id), sides, columns, rows).is_some());
            decoded.mixing_left
        };
        assert!(left(true) < MOST_MIXED);
        assert_eq!(left(true), left(false));
    }

    /// More sizes of one picture than copies are kept of, and than one drawing scales well.
    #[test]
    fn a_page_of_countless_sizes_looks_the_same_every_time_and_comes_to_rest() {
        use crate::{Delivery, Event, Fonts, Input, Page, Picture, Sent, Viewport};
        let sizes = (0..300).map(|at| {
            let [width, height] = [61 + at % 30, 51 + at / 30];
            let [left, top] = [at * 7 % 100, at % 90];
            format!("<img src=a.png style='left:{left}px;top:{top}px;width:{width}px;height:{height}px'>")
        });
        let style = "body { margin: 0; height: 900px } img { position: absolute }";
        let html = format!("<!DOCTYPE html><style>{style}</style>");
        let html = html + &sizes.collect::<String>();
        let mut page = Page::open("https://a.example/", Sent::default(), Fonts::default());
        assert!(page.set_viewport(Viewport {
            width: 160,
            height: 120,
            scale: 1.0,
            scrollbar: 0,
        }));
        page.add(html.as_bytes());
        page.end();
        let pixels: Vec<u8> = (0..120 * 100 * 3).map(|at| (at * 31 % 251) as u8).collect();
        let file = crate::image::tests::coloured(120, 100, &pixels);
        let rest = |page: &mut Page| {
            for _ in 0..100_000 {
                let more = page.work(std::time::Duration::ZERO);
                while let Some(event) = page.next_event() {
                    if let Event::Wanted(wanted) = event {
                        page.deliver(wanted.file, Delivery::Picture(file.clone()));
                    }
                }
                if !more && page.resumes_in().is_none() {
                    return;
                }
            }
            panic!("there is always something to do");
        };
        let look = |page: &mut Page, scrolled: f32| {
            page.input(Input::Wheel {
                x: 0.0,
                y: scrolled,
            });
            // Whoever shows a page draws after every piece of work.
            let mut picture = Picture::new(160, 120).unwrap();
            for _ in 0..2 {
                rest(page);
                assert!(page.draw(&mut picture).is_some());
            }
            assert!(page.resumes_in().is_none());
            assert_eq!(page.decoded.mixing_left, 0, "it asks for too much");
            picture.pixels().to_vec()
        };
        let first = look(&mut page, 0.0);
        assert!(look(&mut page, 0.0) == first);
        assert!(look(&mut page, 20.0) != first);
        assert!(look(&mut page, -20.0) == first);
    }
}
