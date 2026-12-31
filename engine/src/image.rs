//! Pictures on a page: PNG, JPEG and GIF files, decoded into pixels and scaled to the size
//! they are shown at.
//!
//! A page's pictures are files someone else made. What a file says of itself is read
//! first ([`Header`]), and its pixels only if that fits the limits and the memory that is
//! left; what it says besides (text, colour profiles) is not used. A decoder that fails
//! or panics loses only that picture, which then shows as broken. Which pixels are there at
//! a time is up to [`decoded`].
//!
//! Scaling uses only `+ - * /` and `floor`, which IEEE 754 defines exactly, and the
//! decoders only whole numbers, so the same picture gives the same pixels on every system.

pub mod data;
pub mod decoded;
mod gif;
mod jpeg;
mod orientation;
mod png;

use crate::address::Base;
use crate::dom::NodeId;
use decoded::{Decoded, Key, MAX_DECODED};
use orientation::Orientation;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};

/// The longest side of a picture in a file, in its own pixels.
pub const MAX_SIDE: u32 = 16_384;
/// The most pixels of a picture in a file.
pub const MAX_PIXELS: u32 = 64 * 1024 * 1024;
/// How many bytes of pixels are decoded to find out which pictures of a page are damaged: it
/// can have very many that take long. Any others are taken to be good, and stay empty if they
/// are not.
const MAX_TRIED: usize = 2 * MAX_DECODED;
/// How many of those are decoded before the page is complete, which is about what a screen
/// shows. The others are tried after that, and the page changes if one is damaged.
const MAX_TRIED_FIRST: usize = 8 * 1024 * 1024;
/// What decoding the first picture may take for that to be done before the page has boxes.
const MAX_DECODED_EARLY: usize = 64 * 1024 * 1024;
/// One with fewer bytes of pixels is not worth a second thread.
const LEAST_DECODED_EARLY: usize = 1024 * 1024;
/// What the addresses of one page's pictures may take together, in bytes: a page
/// can name very many, each as long as an address may be. `data:` addresses do not count:
/// they are part of the page or style sheet, which has a limit of its own.
const MAX_ADDRESSES: usize = 32 * 1024 * 1024;

/// What stands for a picture that is not there.
static BROKEN: LazyLock<Option<(Arc<File>, Header)>> = LazyLock::new(|| {
    let file = include_bytes!("broken.png");
    Some((File::new(file.to_vec()), Header::read(file)?))
});

/// How the address of a picture of a kind that we do not support can end.
const OTHER_KINDS: [&str; 11] = [
    "svg", "svgz", "webp", "avif", "jxl", "bmp", "ico", "cur", "tif", "tiff", "heic",
];

/// Which picture, in the page's [`Images`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageId(u32);

impl ImageId {
    /// What stands for a picture that is not there.
    pub const BROKEN: ImageId = ImageId(0);

    #[cfg(test)]
    pub fn numbered(number: u32) -> ImageId {
        ImageId(number)
    }

    /// A picture that cannot be had whatever is handed in, and shows as broken.
    pub const NONE: ImageId = ImageId(1);

    /// A number for keys of styles.
    pub fn number(self) -> u32 {
        self.0
    }
}

/// The bytes that the decoded pixels of a picture of this size take. A file can say any
/// size.
fn bytes_of(width: u32, height: u32) -> usize {
    (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Png,
    Jpeg,
    Gif,
}

/// What a picture's file says of itself, read before there is any room made for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header {
    kind: Kind,
    /// Of the pixels in the file. Neither is 0.
    width: u32,
    height: u32,
    orientation: Orientation,
    /// The most memory that decoding it takes at once, in bytes, its pixels included.
    working: usize,
    /// How many coefficients decoding goes through, if the file has it go through them more
    /// than once.
    coefficients: usize,
}

impl Header {
    /// `None` for a file of another kind, or without a header that can be read.
    fn read(file: &[u8]) -> Option<Header> {
        let starts = |start: &[u8]| file.starts_with(start);
        let header = if starts(png::START) {
            png::header(file)
        } else if starts(jpeg::START) {
            jpeg::header(file)
        } else if gif::STARTS.into_iter().any(starts) {
            gif::header(file)
        } else {
            None
        };
        header.filter(|header| header.width > 0 && header.height > 0)
    }

    /// Width and height of the picture as it shows.
    fn size(&self) -> (u32, u32) {
        if self.orientation.swaps_sides() {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    fn bytes(&self) -> usize {
        bytes_of(self.width, self.height)
    }

    /// How long decoding it takes, in bytes of pixels that take as long. Files as programs
    /// make them go by their size alone: with three colours in ten scans, a pixel has 7.6
    /// coefficients to go through, and four bytes.
    fn time(&self) -> usize {
        self.bytes().max(self.coefficients / 2)
    }

    /// The most memory that decoding and halving it takes at once.
    fn takes(&self) -> usize {
        self.working.max(self.bytes() + self.bytes() / 4)
    }

    fn within_limits(&self) -> bool {
        self.width.max(self.height) <= MAX_SIDE && self.bytes() <= MAX_PIXELS as usize * 4
    }
}

/// A decoded picture: red, green, blue and opacity for each pixel, row by row
/// from the top-left corner. The colours are not multiplied by the opacity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Bitmap {
    fn row(&self, y: usize) -> &[u8] {
        let length = self.width as usize * 4;
        let from = y * length;
        self.pixels.get(from..from + length).unwrap_or_default()
    }
}

/// Decodes a file whose header was read.
fn decode(file: &[u8], header: &Header) -> Option<Bitmap> {
    let bitmap = guarded(|| match header.kind {
        Kind::Png => png::decode(file, header),
        Kind::Jpeg => jpeg::decode(file, header),
        Kind::Gif => gif::decode(file, header),
    })?;
    Some(bitmap.turned(header.orientation))
}

/// Runs a decoder that may panic on a file made to break it.
fn guarded<T>(decode: impl FnOnce() -> Option<T> + std::panic::UnwindSafe) -> Option<T> {
    std::panic::catch_unwind(decode).ok().flatten()
}

/// The file of a picture. The drafts of a page and the page itself share it.
#[derive(Debug)]
pub struct File {
    bytes: Vec<u8>,
    /// No other file has it.
    number: u64,
    /// Whether its pixels can be decoded, once that was tried.
    is_good: OnceLock<bool>,
}

impl File {
    pub fn new(mut bytes: Vec<u8>) -> Arc<File> {
        // It came in pieces, and stays for as long as the page does.
        bytes.shrink_to_fit();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Arc::new(File {
            bytes,
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            is_good: OnceLock::new(),
        })
    }

    /// How many bytes it has.
    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    /// Whether it turned out to be damaged.
    fn is_damaged(&self) -> bool {
        self.is_good.get() == Some(&false)
    }

    /// Its pixels, after its header was read.
    fn decode(&self, header: &Header) -> Option<Bitmap> {
        let bitmap = decode(&self.bytes, header);
        // The first time counts, and it is the same every time.
        let _ = self.is_good.set(bitmap.is_some());
        bitmap
    }
}

#[derive(Clone, Debug)]
enum Image {
    /// At this address. Nothing that shows needed it yet.
    Named(Arc<str>),
    /// Asked for.
    Wanted {
        other_kind: bool,
    },
    /// Not here in time for the draft that these are the pictures of.
    Awaited,
    /// Here, and its header not read yet.
    File {
        file: Arc<File>,
        other_kind: bool,
    },
    /// Its header is read, so its pixels can be decoded whenever they are needed.
    Sized(Arc<File>, Header),
    Missing(Missing),
}

/// How a picture that is not there shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// As broken: it could not be had, or is damaged.
    Broken,
    /// It keeps the space it would have, of this size if that is known: we do not support
    /// its kind, it is too large, or there is no memory left for it.
    Space(Option<(u32, u32)>),
}

/// What an `<img>` shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// A picture of this width and height.
    Picture(ImageId, (u32, u32)),
    /// It may still come.
    Awaited,
    Missing(Missing),
}

/// What pictures are looked at for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckedFor {
    Draft,
    Page,
    /// Nobody works on the page any more once it is complete.
    LastPage,
}

/// A page's pictures, by the addresses the page names them with.
#[derive(Clone, Debug)]
pub struct Images {
    ids: HashMap<Arc<str>, ImageId>,
    images: Vec<Image>,
    /// What each `<img>` names.
    elements: HashMap<NodeId, ImageId>,
    /// The bytes of pixels that may still be decoded to find the damaged ones.
    to_try: usize,
    /// The same before the page is complete.
    to_try_first: usize,
    /// The bytes that the files take.
    held: usize,
    /// The most that any of them takes with decoding.
    largest: usize,
    /// What is left of the page's memory for pixels, with what decoding takes.
    memory: usize,
    /// The most that decoding one of them takes.
    working: usize,
    /// The bytes that further addresses may still take.
    address_room: usize,
    /// Those asked for since [`Images::take_wanted`] was last called.
    wanted: Vec<(ImageId, String)>,
    /// All that were asked for and whose headers are not read yet, in the order that the
    /// page shows them.
    to_read: VecDeque<ImageId>,
    /// The same for those that are not looked at for damage yet.
    to_check: VecDeque<ImageId>,
    /// Those that are taken to be good until the page is complete.
    untried: VecDeque<ImageId>,
    /// Those whose header was good and that turned out to be missing after all.
    lost: Vec<ImageId>,
}

impl Default for Images {
    fn default() -> Self {
        let missing = || Image::Missing(Missing::Broken);
        Images {
            ids: HashMap::new(),
            images: vec![
                BROKEN
                    .clone()
                    .map_or_else(missing, |(file, header)| Image::Sized(file, header)),
                missing(),
            ],
            elements: HashMap::new(),
            to_try: MAX_TRIED,
            to_try_first: MAX_TRIED_FIRST,
            held: 0,
            largest: 0,
            memory: usize::MAX,
            working: 0,
            address_room: MAX_ADDRESSES,
            wanted: Vec::new(),
            to_read: VecDeque::new(),
            to_check: VecDeque::new(),
            untried: VecDeque::new(),
            lost: Vec::new(),
        }
    }
}

impl Images {
    /// How many different ones were named so far.
    pub fn count(&self) -> usize {
        self.images.len()
    }

    /// The first so many of them, as they were when they were named and nothing that shows
    /// needed them yet.
    pub fn first_again(&self, count: usize) -> Images {
        let mut again = Images::default();
        let missing = Image::Missing(Missing::Broken);
        again.images.resize(count.max(again.images.len()), missing);
        for (address, &id) in &self.ids {
            let at = id.0 as usize;
            if at < count
                && let Some(image) = again.images.get_mut(at)
            {
                *image = Image::Named(Arc::clone(address));
                again.ids.insert(Arc::clone(address), id);
                if data::of(address).is_none() {
                    again.address_room = again.address_room.saturating_sub(address.len());
                }
            }
        }
        again
    }

    /// The picture a page or style sheet names.
    pub fn written(&mut self, base: &Base, written: &str) -> ImageId {
        if data::of(written).is_some() {
            return self.add(written, 0);
        }
        match base.file(written) {
            Some(address) => self.at(&address),
            None => ImageId::NONE,
        }
    }

    fn at(&mut self, address: &str) -> ImageId {
        self.add(address, address.len())
    }

    /// The picture at an address that takes so many bytes of what there is for addresses.
    fn add(&mut self, address: &str, cost: usize) -> ImageId {
        if let Some(&id) = self.ids.get(address) {
            return id;
        }
        let (Ok(number), Some(room)) = (
            u32::try_from(self.images.len()),
            self.address_room.checked_sub(cost),
        ) else {
            return ImageId::NONE;
        };
        self.address_room = room;
        let id = ImageId(number);
        let address: Arc<str> = address.into();
        self.images.push(Image::Named(Arc::clone(&address)));
        self.ids.insert(address, id);
        id
    }

    /// Asks for a picture that will show, unless that is done already. One in a `data:`
    /// address is there at once.
    pub fn want(&mut self, id: ImageId) {
        let Some(image) = self.images.get_mut(id.0 as usize) else {
            return;
        };
        let Image::Named(address) = image else {
            return;
        };
        *image = match data::of(address) {
            Some(data) => match data::contents(data) {
                Some(file) => {
                    self.held += file.len();
                    let other_kind = is_other_type(&data::kind(data));
                    let file = File::new(file);
                    Image::File { file, other_kind }
                }
                None => Image::Missing(Missing::Broken),
            },
            None => {
                self.wanted.push((id, address.as_ref().to_owned()));
                let other_kind = has_other_ending(address);
                Image::Wanted { other_kind }
            }
        };
        self.to_read.push_back(id);
    }

    /// Asks for the picture that an `<img>` names.
    pub fn want_for(&mut self, node: NodeId, base: &Base, written: &str) {
        let id = self.written(base, written);
        self.want(id);
        self.elements.insert(node, id);
    }

    /// What was asked for since this was last called, with the addresses.
    pub fn take_wanted(&mut self) -> Vec<(ImageId, String)> {
        std::mem::take(&mut self.wanted)
    }

    /// Takes the file of a picture that was asked for, `None` if it cannot be had.
    pub fn deliver(&mut self, id: ImageId, file: Option<Arc<File>>) {
        if let Some(image) = self.images.get_mut(id.0 as usize)
            && let Image::Wanted { other_kind } = *image
        {
            *image = match file {
                Some(file) => {
                    self.held += file.bytes.len();
                    Image::File { file, other_kind }
                }
                None => Image::Missing(Missing::unread(other_kind)),
            };
        }
    }

    /// The same by its address, if it was asked for at all.
    pub fn deliver_at(&mut self, address: &str, file: Option<Arc<File>>) {
        if let Some(&id) = self.ids.get(address) {
            self.deliver(id, file);
        }
    }

    /// A picture that was asked for did not come: it is broken even if its name says that
    /// it is of a kind we do not support.
    #[cfg(feature = "layout-tests")]
    pub fn fail(&mut self, address: &str) {
        if let Some(image) = self.ids.get(address).copied()
            && let Some(image @ Image::Wanted { .. }) = self.images.get_mut(image.0 as usize)
        {
            *image = Image::Missing(Missing::Broken);
        }
    }

    /// Goes on without the pictures that are not here yet, for a draft.
    pub fn go_without_the_rest(&mut self) {
        for image in &mut self.images {
            if let Image::Wanted { .. } = image {
                *image = Image::Awaited;
            }
        }
    }

    /// Reads the header of the next picture that the page shows. Every one asked for has
    /// to be here, or known to be missing. Returns false when there is none left.
    pub fn read_next(&mut self) -> bool {
        let Some(id) = self.to_read.pop_front() else {
            return false;
        };
        if let Some(image) = self.images.get_mut(id.0 as usize)
            && let Image::File { file, other_kind } = image
        {
            let bytes = file.bytes.as_slice();
            let header = guarded(|| Header::read(bytes));
            *image = match header {
                Some(header) if header.within_limits() => {
                    self.to_check.push_back(id);
                    self.largest = self.largest.max(header.takes());
                    Image::Sized(Arc::clone(file), header)
                }
                header => {
                    self.held -= bytes.len();
                    let too_large = header.map(|header| Missing::Space(Some(header.size())));
                    Image::Missing(too_large.unwrap_or(Missing::unread(*other_kind)))
                }
            };
        }
        true
    }

    /// Finds out whether the next picture that the page shows can be had, after all headers
    /// were read. `memory` is what all pictures may take together, with what decoding takes
    /// and their files. Pixels are kept in `decoded` for a page area that is this `width`.
    /// Unless `checked_for` a page that nobody works on after this, those past the first are
    /// left to [`Images::try_next`]. Returns false when there is none left.
    pub fn check_next(
        &mut self,
        memory: usize,
        decoded: &mut Decoded,
        width: Option<u32>,
        checked_for: CheckedFor,
    ) -> bool {
        let Some(id) = self.to_check.pop_front() else {
            return false;
        };
        if let Some(image) = self.images.get_mut(id.0 as usize)
            && let Image::Sized(file, header) = image
        {
            // The others can always be dropped for it.
            let lost = if header.takes() > memory.saturating_sub(self.held) {
                Some(Missing::Space(Some(header.size())))
            } else if header.bytes() > self.to_try {
                None
            } else {
                self.to_try -= header.bytes();
                let first = self.to_try_first.checked_sub(header.bytes());
                // Later there has to be room for it beside all that shows by then. There has
                // to be enough for any other as well: whether one has room must not go by
                // which damaged ones were found before.
                let can_wait = match checked_for {
                    // The page itself does not go by what a draft found missing.
                    CheckedFor::Draft => true,
                    CheckedFor::Page => self.held + self.largest + MAX_DECODED <= memory,
                    CheckedFor::LastPage => false,
                };
                if file.is_good.get().is_none() && first.is_none() && can_wait {
                    self.untried.push_back(id);
                    None
                } else {
                    self.to_try_first = first.unwrap_or(0);
                    let shown = width.map(|width| [width, 1]);
                    let is_good = decoded.check(file, header, shown);
                    (!is_good).then_some(Missing::Broken)
                }
            };
            match lost {
                Some(missing) => {
                    self.held -= file.size();
                    self.lost.push(id);
                    *image = Image::Missing(missing);
                }
                None => self.working = self.working.max(header.takes()),
            }
        }
        true
    }

    /// Finds out early whether the picture of this `<img>` can be decoded, and keeps its
    /// pixels for how large its style says that it shows, in screen pixels, if it says so.
    pub fn check_early(
        &self,
        node: NodeId,
        decoded: &mut Decoded,
        sides: [Option<f32>; 2],
        width: u32,
    ) {
        let id = self.elements.get(&node).copied().unwrap_or(ImageId::NONE);
        let Some((file, header)) = self.file(id) else {
            return;
        };
        if header.takes() <= MAX_DECODED_EARLY {
            let shown = match sides {
                [None, None] => [width, 1],
                sides => sides.map(|side| side.map_or(1, |side| side.round().max(1.0) as u32)),
            };
            if !decoded.start_early(file, header, Some(shown)) {
                decoded.check(file, header, Some(shown));
            }
        }
    }

    /// Has the second core decode what is probably the page's first picture as soon as its
    /// file is here, if it is large enough for that to matter.
    pub fn start_early(file: &Arc<File>, decoded: &mut Decoded) {
        let header = guarded(|| Header::read(&file.bytes));
        if let Some(header) = header
            && header.within_limits()
            && header.bytes() >= LEAST_DECODED_EARLY
            && header.takes() <= MAX_DECODED_EARLY
        {
            decoded.start_early(file, &header, None);
        }
    }

    /// Whether there are pictures left for [`Images::try_next`].
    pub fn has_untried(&self) -> bool {
        !self.untried.is_empty()
    }

    /// Finds out whether the next picture is damaged that nobody tried before the page was
    /// complete. If it is, it has to be checked again, which takes no time then.
    pub fn try_next(&mut self) {
        if let Some(id) = self.untried.pop_front()
            && let Some((file, header)) = self.file(id)
            && file.is_good.get().is_none_or(|is_good| !is_good)
            && file.decode(header).is_none()
        {
            // It is not counted twice.
            self.to_try += header.bytes();
            self.to_check.push_back(id);
        }
    }

    /// Whether some have to be checked again.
    pub fn has_damaged(&self) -> bool {
        !self.to_check.is_empty()
    }

    /// The bytes that their files take, with what decoding the next one does.
    pub fn takes(&self) -> usize {
        let next = self.to_check.front();
        let working = match next.and_then(|id| self.images.get(id.0 as usize)) {
            Some(Image::Sized(_, header)) => header.takes(),
            _ => 0,
        };
        self.held.saturating_add(working)
    }

    /// The bytes that their files take.
    pub fn held(&self) -> usize {
        self.held
    }

    /// The most that decoding one of them takes.
    pub fn working(&self) -> usize {
        self.working
    }

    /// What there is for pixels, with what decoding takes.
    pub fn memory(&self) -> usize {
        self.memory
    }

    pub fn set_memory(&mut self, memory: usize) {
        self.memory = memory;
    }

    /// The `<img>`s whose picture was lost since its header was read.
    pub fn take_lost(&mut self) -> HashSet<NodeId> {
        let lost: HashSet<ImageId> = self.lost.drain(..).collect();
        let elements = self.elements.iter();
        let elements = elements.filter(|(_, id)| lost.contains(id));
        elements.map(|(&node, _)| node).collect()
    }

    /// The file of a picture; `None` for a missing one.
    fn file(&self, id: ImageId) -> Option<(&Arc<File>, &Header)> {
        match self.images.get(id.0 as usize)? {
            Image::Sized(file, header) => Some((file, header)),
            _ => None,
        }
    }

    /// Its own width and height: one pixel of the file is one CSS pixel.
    pub fn size(&self, id: ImageId) -> Option<(u32, u32)> {
        self.file(id).map(|(_, header)| header.size())
    }

    /// What an `<img>` shows, once the headers were read.
    pub fn of_element(&self, node: NodeId) -> Seen {
        let id = self.elements.get(&node).copied().unwrap_or(ImageId::NONE);
        match self.images.get(id.0 as usize) {
            Some(Image::Sized(_, header)) => Seen::Picture(id, header.size()),
            Some(Image::Missing(missing)) => Seen::Missing(*missing),
            Some(Image::Awaited) => Seen::Awaited,
            _ => Seen::Missing(Missing::Broken),
        }
    }
}

impl Missing {
    /// How one shows that did not come or whose header cannot be read.
    fn unread(other_kind: bool) -> Missing {
        if other_kind {
            Missing::Space(None)
        } else {
            Missing::Broken
        }
    }
}

/// Whether the file at this address is a picture of a kind we do not support, by how its
/// name ends. The browser only says that such a file is missing, never why.
fn has_other_ending(address: &str) -> bool {
    let path = address.split(['?', '#']).next().unwrap_or_default();
    let ending = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'));
    ending.is_some_and(|(_, ending)| {
        let is = |kind: &str| ending.eq_ignore_ascii_case(kind);
        OTHER_KINDS.into_iter().any(is)
    })
}

/// The same for a file that says itself which type it is.
fn is_other_type(kind: &str) -> bool {
    kind.starts_with("image/") && !is_our_type(kind)
}

/// Whether a type, in small letters, is that of pictures we support.
pub fn is_our_type(kind: &str) -> bool {
    let picture = kind.strip_prefix("image/");
    picture.is_some_and(|kind| matches!(kind, "png" | "jpeg" | "jpg" | "gif" | "apng"))
}

/// How a picture is scaled along one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Side {
    /// How many screen pixels it goes over.
    pub length: u32,
    /// It repeats: its last pixels are beside its first ones.
    pub repeats: bool,
}

/// The pixels of a picture that make up one pixel of a scaled one, and how much
/// of it each one is.
struct Mix {
    from: usize,
    shares: Vec<f32>,
}

/// What makes up pixel `at` of `from` pixels scaled to `side`: the pixels under
/// it when the picture shrinks, and a mix of the nearest two when it grows.
/// `from` can be -1 or end past the last pixel.
fn mix(at: u32, from: u32, side: Side) -> Mix {
    let ratio = f64::from(from) / f64::from(side.length.max(1));
    let (first, shares) = if from > side.length {
        let (start, end) = (f64::from(at) * ratio, (f64::from(at) + 1.0) * ratio);
        let first = start.floor();
        let mut shares = Vec::new();
        let mut pixel = first;
        while pixel < end && pixel < f64::from(from) {
            let covered = end.min(pixel + 1.0) - start.max(pixel);
            shares.push((covered / ratio) as f32);
            pixel += 1.0;
        }
        (first as i64, shares)
    } else {
        let centre = (f64::from(at) + 0.5) * ratio - 0.5;
        let first = centre.floor();
        let second = (centre - first) as f32;
        (first as i64, vec![1.0 - second, second])
    };
    let last = i64::from(from) - 1;
    let held = |pixel: i64| {
        let pixel = if side.repeats {
            pixel.rem_euclid(last + 1)
        } else {
            pixel.clamp(0, last)
        };
        pixel as usize
    };
    // Two pixels that are not beside each other in the picture, or the same one
    // twice, become one range of the whole side.
    let places = (0..shares.len() as i64).map(|offset| held(first + offset));
    let places: Vec<usize> = places.collect();
    if places.windows(2).all(|pair| pair[0] + 1 == pair[1]) {
        let from = places.first().copied().unwrap_or(0);
        return Mix { from, shares };
    }
    let (low, high) = places.iter().fold((usize::MAX, 0), |(low, high), &at| {
        (low.min(at), high.max(at))
    });
    let mut spread = vec![0.0; high + 1 - low];
    for (at, share) in places.iter().zip(&shares) {
        spread[at - low] += share;
    }
    Mix {
        from: low,
        shares: spread,
    }
}

/// The pixels of `bitmap`, scaled to `across` by `down`, in these columns and
/// rows of the scaled picture: however large that is, it costs no more than what
/// is asked for.
fn scale(bitmap: &Bitmap, [across, down]: [Side; 2], columns: &[u32], rows: &[u32]) -> Vec<u8> {
    let mixes: Vec<Mix> = columns
        .iter()
        .map(|&column| mix(column, bitmap.width, across))
        .collect();
    // Colours are mixed by how opaque they are, so that what is under a
    // transparent pixel does not show.
    let scaled_row = |y: usize| -> Vec<[f32; 4]> {
        let row = bitmap.row(y);
        let pixel = |mix: &Mix| {
            let mut sum = [0.0f32; 4];
            let pixels = row.get(mix.from * 4..).unwrap_or_default().as_chunks().0;
            for (&[red, green, blue, alpha], share) in pixels.iter().zip(&mix.shares) {
                let alpha = f32::from(alpha) * share;
                for (sum, channel) in sum.iter_mut().zip([red, green, blue]) {
                    *sum += f32::from(channel) * alpha;
                }
                sum[3] += alpha;
            }
            sum
        };
        mixes.iter().map(pixel).collect()
    };
    let mut scaled = Vec::with_capacity(columns.len() * rows.len() * 4);
    // The rows of the picture used last, as the next row often needs them again.
    let mut kept: [(usize, Vec<[f32; 4]>); 2] =
        [(usize::MAX, Vec::new()), (usize::MAX, Vec::new())];
    let mut sums = vec![[0.0f32; 4]; columns.len()];
    for &row in rows {
        sums.fill([0.0; 4]);
        let mix = mix(row, bitmap.height, down);
        for (y, &share) in (mix.from..).zip(&mix.shares) {
            if share == 0.0 {
                continue;
            }
            if kept[1].0 != y {
                kept.swap(0, 1);
            }
            if kept[1].0 != y {
                kept[1] = (y, scaled_row(y));
            }
            for (sum, pixel) in sums.iter_mut().zip(&kept[1].1) {
                for (sum, channel) in sum.iter_mut().zip(pixel) {
                    *sum += channel * share;
                }
            }
        }
        let whole = |value: f32| (value + 0.5).floor() as u8;
        scaled.extend(sums.iter().flat_map(|&[r, g, b, alpha]| {
            if alpha < 0.5 {
                return [0; 4];
            }
            [
                whole(r / alpha),
                whole(g / alpha),
                whole(b / alpha),
                whole(alpha),
            ]
        }));
    }
    scaled
}

/// What one page's scaled pictures may take, in bytes, and how many there are at
/// most. One that takes more than half of that, which a 4K screen does not, or of which
/// little shows and that was not made early, is made again for each drawing, only as far as it shows.
const MAX_SCALED: usize = 64 * 1024 * 1024;
const MOST_SCALED: usize = 256;

type ScaledKey = (Key, [Side; 2]);

/// Whether the whole of a scaled picture of so many bytes is worth making, which is when most
/// of it is drawn anyway, if all that are kept take at most `most`.
fn is_made_whole(whole: usize, shown: usize, most: usize) -> bool {
    whole <= most / 2 && whole / 4 <= shown
}

/// What finding out which pixels make up one column or row takes, in pixels.
const EACH_LINE: usize = 16;

/// How many pixels are read and made at most to scale a picture of this size to `sides` for a
/// tile of so many columns and rows. It does not go by which copies are kept.
fn cost(own: (u32, u32), [across, down]: [Side; 2], columns: usize, rows: usize) -> usize {
    if (across.length, down.length) == own {
        return 0;
    }
    let whole = bytes_of(across.length, down.length);
    let shown = columns.saturating_mul(rows).saturating_mul(4);
    let is_whole = is_made_whole(whole, shown, MAX_SCALED);
    let side = |of: Side, own: u32, asked: usize| {
        let length = of.length as usize;
        let made = if is_whole { length } else { asked.min(length) };
        // Those under them.
        let read = made.saturating_mul(own as usize).div_ceil(length.max(1));
        [made, read.max(made)]
    };
    let [wide, wide_read] = side(across, own.0, columns);
    let [high, high_read] = side(down, own.1, rows);
    let read = wide_read.saturating_mul(high_read);
    let lines = wide.saturating_add(high).saturating_mul(EACH_LINE);
    read.saturating_add(wide.saturating_mul(high))
        .saturating_add(lines)
}

/// The scaled pictures a page has drawn, kept for the next drawing. The ones not
/// used for longest go first.
#[derive(Debug, Default)]
pub struct Scaled {
    /// The one used last is the last.
    kept: Vec<(ScaledKey, Vec<u8>)>,
    used: usize,
}

/// The pixels of a scaled picture that a drawing needs.
pub struct Tile<'a> {
    pixels: std::borrow::Cow<'a, [u8]>,
    /// How many pixels are in a row of `pixels`.
    stride: usize,
    /// For each column and row asked for, where it is in `pixels`.
    columns: Vec<u32>,
    rows: Vec<u32>,
}

impl Tile<'_> {
    /// The pixel in the column and row that were asked for at these places.
    pub fn row(&self, row: usize) -> impl Iterator<Item = [u8; 4]> + '_ {
        let row = self.rows.get(row).map_or(0, |&row| row as usize);
        let from = row * self.stride * 4;
        let pixels = self.pixels.get(from..from + self.stride * 4);
        let pixels = pixels.unwrap_or_default();
        self.columns.iter().map(move |&column| {
            let at = column as usize * 4;
            match pixels.get(at..at + 4) {
                Some(&[r, g, b, a]) => [r, g, b, a],
                _ => [0; 4],
            }
        })
    }
}

impl Bitmap {
    /// These columns and rows of it as it is.
    fn whole(&self, (columns, rows): (Vec<u32>, Vec<u32>)) -> Tile<'_> {
        Tile {
            pixels: self.pixels.as_slice().into(),
            stride: self.width as usize,
            columns,
            rows,
        }
    }

    /// The same as [`Scaled::tile`] in the cheapest way: for each pixel the nearest one of
    /// this picture.
    fn nearest(&self, sides: [Side; 2], (columns, rows): (Vec<u32>, Vec<u32>)) -> Tile<'_> {
        let [across, down] = sides;
        let nearest = |mut places: Vec<u32>, own: u32, length: u32| {
            for place in &mut places {
                let middle = (2 * u64::from(*place) + 1) * u64::from(own);
                *place = (middle / (2 * u64::from(length.max(1)))) as u32;
            }
            places
        };
        let columns = nearest(columns, self.width, across.length);
        let rows = nearest(rows, self.height, down.length);
        self.whole((columns, rows))
    }
}

impl Scaled {
    /// Drops those that are not to stay.
    fn retain(&mut self, stays: impl Fn(&ScaledKey) -> bool) {
        self.kept.retain(|(key, _)| stays(key));
        self.used = self.kept.iter().map(|(_, pixels)| pixels.len()).sum();
    }

    fn has(&self, key: ScaledKey) -> bool {
        self.kept.iter().any(|(kept, _)| *kept == key)
    }

    /// Gives one away, if it is there.
    fn take(&mut self, key: ScaledKey) -> Option<Vec<u8>> {
        let at = self.kept.iter().position(|(kept, _)| *kept == key)?;
        let (_, pixels) = self.kept.remove(at);
        self.used -= pixels.len();
        Some(pixels)
    }

    /// Whether one is worth making before it is drawn, and there is room for it beside the
    /// others: all that are kept take at most `most` bytes.
    fn has_use_for(&self, key: ScaledKey, bitmap: &Bitmap, most: usize) -> bool {
        let [width, height] = key.1.map(|side| side.length);
        let cost = bytes_of(width, height);
        let most = most.min(MAX_SCALED);
        let is_exact = (width, height) == (bitmap.width, bitmap.height);
        let fits = cost <= most / 2 && cost <= most.saturating_sub(self.used);
        !is_exact && fits && self.kept.len() < MOST_SCALED && !self.has(key)
    }

    /// Makes one before it is drawn, if there is [a use for it](Scaled::has_use_for).
    fn make_early(&mut self, key: ScaledKey, bitmap: &Bitmap, most: usize) {
        if self.has_use_for(key, bitmap, most) {
            let (_, sides) = key;
            let [width, height] = sides.map(|side| side.length);
            let [columns, rows] = sides.map(|side| (0..side.length).collect::<Vec<u32>>());
            self.used += bytes_of(width, height);
            self.kept.push((key, scale(bitmap, sides, &columns, &rows)));
        }
    }

    /// The pixels of a picture scaled to `sides` that are in these columns and
    /// rows of it. The same one can be asked for more than once. All that are kept take
    /// at most `most` bytes.
    pub fn tile<'a>(
        &'a mut self,
        key: Key,
        bitmap: &'a Bitmap,
        sides: [Side; 2],
        (columns, rows): (Vec<u32>, Vec<u32>),
        most: usize,
    ) -> Tile<'a> {
        let [across, down] = sides;
        let (width, height) = (across.length as usize, down.length as usize);
        if (across.length, down.length) == (bitmap.width, bitmap.height) {
            return bitmap.whole((columns, rows));
        }
        let cost = width.saturating_mul(height).saturating_mul(4);
        let shown = columns.len().saturating_mul(rows.len()).saturating_mul(4);
        let most = most.min(MAX_SCALED);
        let key = (key, sides);
        if !is_made_whole(cost, shown, most) && !(cost <= most / 2 && self.has(key)) {
            let (wide, columns) = distinct(columns);
            let (high, rows) = distinct(rows);
            return Tile {
                pixels: scale(bitmap, sides, &wide, &high).into(),
                stride: wide.len(),
                columns,
                rows,
            };
        }
        let made = match self.kept.iter().position(|(kept, _)| *kept == key) {
            Some(at) => self.kept.remove(at).1,
            None => {
                while self.used + cost > most || self.kept.len() >= MOST_SCALED {
                    self.used -= self.kept.remove(0).1.len();
                }
                self.used += cost;
                let all = |side: Side| (0..side.length).collect::<Vec<u32>>();
                scale(bitmap, sides, &all(across), &all(down))
            }
        };
        self.kept.push((key, made));
        let pixels = self.kept.last().map_or(&[][..], |(_, pixels)| pixels);
        Tile {
            pixels: pixels.into(),
            stride: width,
            columns,
            rows,
        }
    }
}

/// The different numbers in `places`, in order, and where each place is among
/// them.
fn distinct(places: Vec<u32>) -> (Vec<u32>, Vec<u32>) {
    let mut different = places.clone();
    different.sort_unstable();
    different.dedup();
    let at = |place: &u32| different.partition_point(|other| other < place) as u32;
    let among = places.iter().map(at).collect();
    (different, among)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::dom::{NodeData, NodeTable};
    use std::path::Path;

    /// A PNG file of this size, all in one opaque colour.
    pub fn opaque(width: u32, height: u32) -> Vec<u8> {
        coloured(width, height, &vec![200; (width * height * 3) as usize])
    }

    /// A PNG file of this size with the red, green and blue of each pixel.
    pub fn coloured(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
        let size = (width, height);
        png_file(size, ::png::ColorType::Rgb, ::png::BitDepth::Eight, pixels)
    }

    /// A PNG file of `pixels`, whose colour type and depth are given.
    fn png_file(
        size: (u32, u32),
        color: ::png::ColorType,
        depth: ::png::BitDepth,
        data: &[u8],
    ) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = ::png::Encoder::new(&mut file, size.0, size.1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if color == ::png::ColorType::Indexed {
            encoder.set_palette(vec![255, 0, 0, 0, 0, 255]);
            encoder.set_trns(vec![255, 128]);
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        file
    }

    /// Decodes a file whose pixels take at most `room` bytes.
    fn decode(file: &[u8], room: usize) -> Option<Bitmap> {
        let header = Header::read(file)?;
        let fits = header.within_limits() && header.bytes() <= room;
        fits.then(|| super::decode(file, &header)).flatten()
    }

    fn rgba(width: u32, height: u32, pixels: &[[u8; 4]]) -> Bitmap {
        Bitmap {
            width,
            height,
            pixels: pixels.concat(),
        }
    }

    /// The bytes of one chunk with its checksum.
    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut crc = !0u32;
        for byte in kind.iter().chain(data) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xEDB8_8320 & (!(crc & 1)).wrapping_add(1));
            }
        }
        let length = (data.len() as u32).to_be_bytes();
        [&length[..], kind, data, &(!crc).to_be_bytes()].concat()
    }

    fn header(width: u32, height: u32) -> Vec<u8> {
        let mut data = [width.to_be_bytes(), height.to_be_bytes()].concat();
        data.extend([8, 6, 0, 0, 0]);
        [b"\x89PNG\r\n\x1a\n".to_vec(), chunk(b"IHDR", &data)].concat()
    }

    #[test]
    fn every_colour_type_becomes_red_green_blue_and_opacity() {
        use ::png::{BitDepth, ColorType};
        let decoded = |size, color, depth, data: &[u8]| {
            decode(&png_file(size, color, depth, data), MAX_DECODED).unwrap()
        };
        let two = |a: [u8; 4], b: [u8; 4]| rgba(2, 1, &[a, b]);
        let eight = BitDepth::Eight;
        assert_eq!(
            decoded((2, 1), ColorType::Rgba, eight, &[1, 2, 3, 4, 5, 6, 7, 8]),
            two([1, 2, 3, 4], [5, 6, 7, 8])
        );
        assert_eq!(
            decoded((2, 1), ColorType::Rgb, eight, &[1, 2, 3, 5, 6, 7]),
            two([1, 2, 3, 255], [5, 6, 7, 255])
        );
        assert_eq!(
            decoded((2, 1), ColorType::Grayscale, eight, &[9, 200]),
            two([9, 9, 9, 255], [200, 200, 200, 255])
        );
        assert_eq!(
            decoded((2, 1), ColorType::GrayscaleAlpha, eight, &[9, 10, 200, 0]),
            two([9, 9, 9, 10], [200, 200, 200, 0])
        );
        assert_eq!(
            decoded((2, 1), ColorType::Indexed, BitDepth::One, &[0b0100_0000]),
            two([255, 0, 0, 255], [0, 0, 255, 128])
        );
        assert_eq!(
            decoded(
                (2, 1),
                ColorType::Grayscale,
                BitDepth::Sixteen,
                &[128, 7, 0, 0]
            ),
            two([128, 128, 128, 255], [0, 0, 0, 255])
        );
    }

    #[test]
    fn a_size_is_checked_before_there_is_room_made_for_it() {
        // Files that are nothing but a header: only its size can refuse them
        // before the missing pixels do, so each is also tried with room.
        let huge = Header::read(&header(u32::MAX >> 1, u32::MAX >> 1)).unwrap();
        assert!(!huge.within_limits());
        let small = png_file(
            (2, 2),
            ::png::ColorType::Rgba,
            ::png::BitDepth::Eight,
            &[7; 16],
        );
        assert!(decode(&small, 16).is_some());
        assert!(decode(&small, 15).is_none());
    }

    #[test]
    fn a_picture_is_within_the_limits_up_to_their_edge() {
        let within = |width, height| {
            let file = [header(width, height), chunk(b"IDAT", b"")].concat();
            Header::read(&file).unwrap().within_limits()
        };
        assert!(within(16_384, 4096) && within(4096, 16_384) && within(8192, 8192));
        assert!(!within(16_384, 4097) && !within(8193, 8192));
        assert!(within(16_384, 1) && within(1, 16_384));
        assert!(!within(16_385, 1) && !within(1, 16_385));
    }

    #[test]
    fn a_damaged_file_is_broken_and_never_more_than_that() {
        let pixels: Vec<u8> = (0..64u8).collect();
        let whole = png_file(
            (4, 4),
            ::png::ColorType::Rgba,
            ::png::BitDepth::Eight,
            &pixels,
        );
        assert!(decode(&whole, MAX_DECODED).is_some());
        assert!(decode(b"", MAX_DECODED).is_none());
        assert!(decode(b"GIF89a", MAX_DECODED).is_none());
        // The end of the last chunk is after the pixels.
        for end in 0..whole.len() - 20 {
            assert!(decode(&whole[..end], MAX_DECODED).is_none(), "{end}");
        }
        for at in 0..whole.len() {
            let mut damaged = whole.clone();
            damaged[at] ^= 0x55;
            let _ = decode(&damaged, MAX_DECODED);
        }
    }

    #[test]
    fn a_decoder_that_panics_loses_only_its_picture() {
        assert_eq!(guarded::<()>(|| panic!("a decoder's own mistake")), None);
        let bitmap = rgba(1, 1, &[[1, 2, 3, 4]]);
        let same = bitmap.clone();
        assert_eq!(guarded(move || Some(same)), Some(bitmap));
    }

    #[test]
    fn text_in_a_file_is_not_read() {
        let mut file = header(1, 1);
        // Compressed text that is not even that would be an error if read.
        file.extend(chunk(b"zTXt", b"name\0\0nonsense"));
        file.extend(chunk(b"iCCP", b"name\0\0nonsense"));
        let plain = png_file(
            (1, 1),
            ::png::ColorType::Rgba,
            ::png::BitDepth::Eight,
            &[1, 2, 3, 4],
        );
        file.extend(&plain[header(1, 1).len()..]);
        assert_eq!(
            decode(&file, MAX_DECODED),
            Some(rgba(1, 1, &[[1, 2, 3, 4]]))
        );
    }

    fn check(images: &mut Images, memory: usize) -> bool {
        images.check_next(memory, &mut Decoded::default(), None, CheckedFor::LastPage)
    }

    #[test]
    fn a_picture_is_known_by_its_address_however_it_arrives() {
        let file = |side: u32| {
            File::new(png_file(
                (side, side),
                ::png::ColorType::Rgba,
                ::png::BitDepth::Eight,
                &vec![9; (side * side * 4) as usize],
            ))
        };
        let mut images = Images::default();
        let [a, b, c, gone] = ["a", "b", "c", "gone"].map(|name| images.at(name));
        assert_eq!(images.at("a"), a);
        assert!(images.file(a).is_none(), "nothing showed it yet");
        for id in [a, a, b, c, gone] {
            images.want(id);
        }
        let wanted = [(a, "a"), (b, "b"), (c, "c"), (gone, "gone")];
        assert_eq!(images.take_wanted(), wanted.map(|(id, at)| (id, at.into())));
        for (id, file) in [(c, Some(file(2))), (gone, None), (b, Some(file(3)))] {
            images.deliver(id, file);
        }
        images.deliver(a, Some(file(2)));
        images.deliver(a, Some(File::new(Vec::new())));
        while images.read_next() {}
        while check(&mut images, usize::MAX) {}
        let sizes = [a, b, c, gone].map(|id| images.size(id).map(|(width, _)| width));
        assert_eq!(sizes, [Some(2), Some(3), Some(2), None]);
        assert!(images.size(ImageId::BROKEN).is_some());
    }

    #[test]
    fn a_picture_is_missing_if_there_is_no_memory_to_decode_it_alone() {
        let edge = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/edge-pictures");
        let file = |name: &str| std::fs::read(edge.join(name)).unwrap();
        let (progressive, plain) = (file("o6prog.jpg"), file("plain.jpg"));
        let need = |file: &[u8]| Header::read(file).unwrap().working;
        // 24 by 16 pixels, and for each coefficient of three colours two bytes more.
        assert!(need(&progressive) >= need(&plain) + 24 * 16 * 3 * 2);
        // Four, when a file that is not progressive has its colours one after another.
        let mut apart = file("444.jpg");
        let scan = apart
            .windows(2)
            .position(|two| two == [0xff, 0xda])
            .unwrap();
        let (component, tables) = (apart[scan + 5], apart[scan + 6]);
        let first = [0xff, 0xda, 0, 8, 1, component, tables, 0, 63, 0];
        apart.splice(scan..scan + 14, first);
        let size = apart
            .windows(2)
            .position(|two| two == [0xff, 0xc0])
            .unwrap()
            + 5;
        apart[size..size + 4].copy_from_slice(&[32, 0, 32, 0]);
        assert!(need(&apart) >= (256 + 768) << 20);
        // One turned on its side is there twice for a moment.
        let turned = file("o6.jpg");
        assert_eq!(
            need(&turned) - turned.len(),
            need(&plain) - plain.len() + 24 * 16 * 4
        );

        let mut nodes = NodeTable::default();
        let mut node = || nodes.add(NodeData::Comment(String::new())).unwrap();
        let nodes = [node(), node()];
        // The files take their part, as they stay, and pixels do not.
        let shown = |memory: usize| {
            let mut images = Images::default();
            let ids = ["a", "b"].map(|name| images.at(name));
            for (id, file) in ids.into_iter().zip([&plain, &progressive]) {
                images.want(id);
                images.deliver(id, Some(File::new(file.clone())));
            }
            while images.read_next() {}
            images.elements = nodes.into_iter().zip(ids).collect();
            let sizes = nodes.map(|node| images.of_element(node));
            assert_eq!(
                sizes,
                [
                    Seen::Picture(ids[0], (24, 16)),
                    Seen::Picture(ids[1], (16, 24))
                ]
            );
            while check(&mut images, memory) {}
            let lost = images.take_lost().len();
            let seen = nodes.map(|node| images.of_element(node));
            let missing = seen.iter().filter(|seen| matches!(seen, Seen::Missing(_)));
            assert_eq!(missing.count(), lost);
            seen.map(|seen| matches!(seen, Seen::Picture(..)))
        };
        let files = plain.len() + progressive.len();
        assert!(need(&progressive) > need(&plain));
        assert_eq!(shown(files + need(&progressive)), [true, true]);
        assert_eq!(shown(files + need(&progressive) - 1), [true, false]);
        assert_eq!(shown(files + need(&plain)), [true, false]);
        // Without the first one there is still not enough for the second.
        assert_eq!(shown(files + need(&plain) - 1), [false, false]);
        assert_eq!(shown(0), [false, false]);
    }

    #[test]
    fn damaged_pictures_are_not_decoded_without_an_end() {
        // Each says that it has 64 megapixels and has none. The third is believed.
        let file = [header(8192, 8192), chunk(b"IDAT", b"")].concat();
        let mut images = Images::default();
        let mut seen = Vec::new();
        for name in ["a", "b", "c"] {
            let id = images.at(name);
            images.want(id);
            images.deliver(id, Some(File::new(file.clone())));
            while images.read_next() || check(&mut images, usize::MAX) {}
            seen.push(match &images.images[id.0 as usize] {
                Image::Missing(missing) => Some(*missing),
                _ => None,
            });
        }
        let broken = Some(Missing::Broken);
        assert_eq!(seen, [broken, broken, None]);
    }

    #[test]
    fn the_addresses_of_pictures_have_a_limit_together() {
        let mut images = Images::default();
        let base = Base::at("https://a.example/");
        let mut long = |n: usize| images.written(&base, &format!("{n:08000}"));
        let most = MAX_ADDRESSES / ("https://a.example/".len() + 8000);
        let last = (0..most).map(&mut long).last();
        assert_ne!(last, Some(ImageId::NONE));
        assert_eq!(long(most), ImageId::NONE);
        // Those before it are still found.
        assert_eq!(Some(long(most - 1)), last);
        assert_eq!(images.size(ImageId::NONE), None);
    }

    fn scaled(bitmap: &Bitmap, (width, height): (u32, u32), repeats: bool) -> Vec<[u8; 4]> {
        let sides = [width, height].map(|length| Side { length, repeats });
        let all = [width, height].map(|length| (0..length).collect::<Vec<_>>());
        let pixels = scale(bitmap, sides, &all[0], &all[1]);
        pixels.as_chunks().0.to_vec()
    }

    #[test]
    fn a_growing_picture_is_mixed_from_the_nearest_pixels() {
        let (black, white) = ([0, 0, 0, 255], [255, 255, 255, 255]);
        let two = rgba(2, 1, &[black, white]);
        let reds = |repeats| -> Vec<u8> {
            let scaled = scaled(&two, (8, 1), repeats);
            scaled.iter().map(|pixel| pixel[0]).collect()
        };
        assert_eq!(reds(false), [0, 0, 32, 96, 159, 223, 255, 255]);
        // The last pixel is beside the first one.
        assert_eq!(reds(true), [96, 32, 32, 96, 159, 223, 223, 159]);
        assert_eq!(scaled(&two, (2, 1), false), [black, white]);
    }

    #[test]
    fn a_shrinking_picture_is_averaged_and_transparent_pixels_have_no_colour() {
        let four = rgba(
            4,
            1,
            &[
                [0, 0, 0, 255],
                [100, 0, 0, 255],
                [8, 8, 8, 255],
                [8, 8, 8, 0],
            ],
        );
        assert_eq!(
            scaled(&four, (2, 1), false),
            [[50, 0, 0, 255], [8, 8, 8, 128]]
        );
        let three = rgba(3, 1, &[[0, 0, 0, 255], [90, 0, 0, 255], [30, 0, 0, 255]]);
        assert_eq!(
            scaled(&three, (2, 1), true),
            [[30, 0, 0, 255], [50, 0, 0, 255]]
        );
        let clear = rgba(2, 1, &[[255, 0, 0, 0], [0, 0, 255, 255]]);
        assert_eq!(scaled(&clear, (1, 1), false), [[0, 0, 255, 128]]);
    }

    #[test]
    fn what_a_scaled_picture_costs_goes_by_what_is_read_and_made() {
        let cost = |[width, height]: [u32; 2], columns, rows| {
            let sides = [width, height].map(|length| Side {
                length,
                repeats: false,
            });
            cost((100, 100), sides, columns, rows)
        };
        let lines = |lines: usize| EACH_LINE * lines;
        assert_eq!(cost([100, 100], 100, 100), 0);
        assert_eq!(cost([50, 50], 50, 50), 100 * 100 + 50 * 50 + lines(100));
        // All of it is read for one row.
        assert_eq!(cost([100, 1], 100, 1), 100 * 100 + 100 + lines(101));
        let twice = 2 * 200 * 200 + lines(400);
        assert_eq!(cost([200, 200], 200, 200), twice);
        // The whole is made when at least a quarter shows, and otherwise only that.
        assert_eq!(cost([200, 200], 200, 50), twice);
        assert_eq!(cost([200, 200], 200, 49), 2 * 200 * 49 + lines(249));
        // One that repeats does not cost more for that.
        assert_eq!(cost([200, 200], 5000, 5000), twice);
        assert_eq!(cost([u32::MAX; 2], 1000, 1000), 2_000_000 + lines(2000));
    }

    #[test]
    fn the_cheapest_way_of_scaling_takes_the_nearest_pixel() {
        let four = [10, 20, 30, 40].map(|grey| [grey, grey, grey, 255]);
        let four = rgba(4, 1, &four);
        let greys = |width: u32| -> Vec<u8> {
            let columns = (0..width).collect();
            let sides = [width, u32::MAX].map(|length| Side {
                length,
                repeats: false,
            });
            let tile = four.nearest(sides, (columns, vec![0, u32::MAX - 1]));
            tile.row(1).map(|pixel| pixel[0]).collect()
        };
        assert_eq!(greys(2), [20, 40]);
        assert_eq!(greys(4), [10, 20, 30, 40]);
        assert_eq!(greys(8), [10, 10, 20, 20, 30, 30, 40, 40]);
    }

    const ANY: Key = Key { file: 0, level: 0 };

    #[test]
    fn a_huge_scaled_picture_costs_only_what_shows() {
        let two = rgba(2, 1, &[[0, 0, 0, 255], [255, 255, 255, 255]]);
        let side = |length| Side {
            length,
            repeats: false,
        };
        let sides = [side(u32::MAX), side(u32::MAX)];
        let mut scaled = Scaled::default();
        let columns = vec![0, u32::MAX - 1, 0];
        let tile = scaled.tile(ANY, &two, sides, (columns, vec![5, 5]), MAX_SCALED);
        for row in 0..2 {
            let reds: Vec<u8> = tile.row(row).map(|pixel| pixel[0]).collect();
            assert_eq!(reds, [0, 255, 0]);
        }
        assert_eq!(scaled.used, 0);
    }

    #[test]
    fn scaled_pictures_are_kept_within_their_limit() {
        let two = rgba(2, 1, &[[0, 0, 0, 255], [255, 255, 255, 255]]);
        let mut scaled = Scaled::default();
        // A few large ones reach the limit in bytes, many small ones the other.
        let large = (2000..2008).map(|length| (length, 2000));
        let small = (3..400).map(|length| (length, 2));
        for (width, height) in large.chain(small) {
            let sides = [width, height].map(|length| Side {
                length,
                repeats: false,
            });
            let places = ((0..width).collect(), (0..height / 2).collect());
            scaled.tile(ANY, &two, sides, places, MAX_SCALED);
            let used: usize = scaled.kept.iter().map(|(_, pixels)| pixels.len()).sum();
            assert_eq!(used, scaled.used);
            assert!(used <= MAX_SCALED && scaled.kept.len() <= MOST_SCALED);
            assert!(!scaled.kept.is_empty());
        }
        // Little of this one is asked for, so it is not made.
        let before = scaled.used;
        let sides = [1000; 2].map(|length| Side {
            length,
            repeats: false,
        });
        scaled.tile(ANY, &two, sides, (vec![0], vec![0]), MAX_SCALED);
        assert_eq!(scaled.used, before);
    }
}
