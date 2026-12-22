//! Pictures on a page: PNG files decoded into pixels, kept once each, and scaled
//! to the size they are shown at.
//!
//! A page's pictures are files someone else made. A file's own idea of its size
//! is checked before there is room made for it, what it says besides its pixels
//! (text, colour profiles) is not read, and a decoder that fails or panics loses
//! only that picture, which then shows as broken.
//!
//! Scaling uses only `+ - * /` and `floor`, which IEEE 754 defines exactly, so
//! the same picture gives the same pixels on every system.

use crate::address::Base;
use crate::dom::NodeId;
use std::collections::{HashMap, VecDeque};
use std::io::Cursor;

/// The longest side of a picture in a file, in its own pixels.
pub const MAX_SIDE: u32 = 16_384;
/// What the pixels of one page's pictures may take together, in bytes. Those
/// that come after show as broken.
pub const MAX_DECODED: usize = 256 * 1024 * 1024;
/// What the addresses of one page's pictures may take together, in bytes: a page
/// can name very many, each as long as an address may be.
const MAX_ADDRESSES: usize = 32 * 1024 * 1024;
/// What the decoder may take besides the pixels it gives, in bytes.
const DECODER_ROOM: usize = 8 * 1024 * 1024;

/// What stands for a picture that is not there.
const BROKEN: &[u8] = include_bytes!("broken.png");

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
    const NONE: ImageId = ImageId(1);

    /// A number for keys of styles.
    pub fn number(self) -> u32 {
        self.0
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
    /// One pixel of the file is one CSS pixel.
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    fn row(&self, y: usize) -> &[u8] {
        let length = self.width as usize * 4;
        let from = y * length;
        self.pixels.get(from..from + length).unwrap_or_default()
    }
}

/// Decodes a PNG file whose pixels take at most `room` bytes. `None` for a file
/// that is something else, larger or damaged.
fn decode(file: &[u8], room: usize) -> Option<Bitmap> {
    guarded(|| decode_png(file, room))
}

/// Runs a decoder that may panic on a file made to break it.
fn guarded(decode: impl FnOnce() -> Option<Bitmap> + std::panic::UnwindSafe) -> Option<Bitmap> {
    std::panic::catch_unwind(decode).ok().flatten()
}

fn decode_png(file: &[u8], room: usize) -> Option<Bitmap> {
    let limits = png::Limits {
        bytes: DECODER_ROOM,
    };
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(file), limits);
    // Compressed text in the file could grow without a limit.
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let header = decoder.read_header_info().ok()?;
    let (width, height) = (header.width, header.height);
    // Before anything is worked out from them: a file can say any size.
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return None;
    }
    let size = width as usize * height as usize * 4;
    if size > room {
        return None;
    }
    let mut reader = decoder.read_info().ok()?;
    let needed = reader.output_buffer_size()?;
    if needed > size {
        return None;
    }
    let mut pixels = vec![0; needed];
    // An animation's first picture.
    let shown = reader.next_frame(&mut pixels).ok()?;
    if (shown.width, shown.height) != (width, height) {
        return None;
    }
    match shown.color_type {
        png::ColorType::Rgba if needed == size => {}
        png::ColorType::GrayscaleAlpha if needed * 2 == size => {
            let (grey, _) = pixels.as_chunks();
            let colours = grey.iter().flat_map(|&[g, alpha]| [g, g, g, alpha]);
            pixels = colours.collect();
        }
        _ => return None,
    }
    Some(Bitmap {
        width,
        height,
        pixels,
    })
}

#[derive(Debug)]
enum Image {
    /// At this address. Nothing that shows needed it yet.
    Named(String),
    /// Asked for.
    Wanted,
    /// Here, and not decoded yet.
    File(Vec<u8>),
    Shown(Bitmap),
    Broken,
}

/// A page's pictures, by the addresses the page names them with.
#[derive(Debug)]
pub struct Images {
    ids: HashMap<String, ImageId>,
    images: Vec<Image>,
    /// What each `<img>` names.
    elements: HashMap<NodeId, ImageId>,
    /// The bytes that decoded pictures may still take.
    room: usize,
    /// The bytes that further addresses may still take.
    address_room: usize,
    /// Those asked for since [`Images::take_wanted`] was last called.
    wanted: Vec<(ImageId, String)>,
    /// All that were asked for and are not decoded yet, in the order that the page
    /// shows them.
    to_decode: VecDeque<ImageId>,
}

impl Default for Images {
    fn default() -> Self {
        Images::with_room(MAX_DECODED)
    }
}

impl Images {
    fn with_room(room: usize) -> Images {
        let broken = decode(BROKEN, MAX_DECODED).map_or(Image::Broken, Image::Shown);
        Images {
            ids: HashMap::new(),
            images: vec![broken, Image::Broken],
            elements: HashMap::new(),
            room,
            address_room: MAX_ADDRESSES,
            wanted: Vec::new(),
            to_decode: VecDeque::new(),
        }
    }

    /// The picture a page or style sheet names, which is not decoded yet.
    pub fn written(&mut self, base: &Base, written: &str) -> ImageId {
        match base.file(written) {
            Some(address) => self.at(address),
            None => ImageId::NONE,
        }
    }

    fn at(&mut self, address: String) -> ImageId {
        if let Some(&id) = self.ids.get(&address) {
            return id;
        }
        let (Ok(number), Some(room)) = (
            u32::try_from(self.images.len()),
            self.address_room.checked_sub(address.len()),
        ) else {
            return ImageId::NONE;
        };
        self.address_room = room;
        let id = ImageId(number);
        self.images.push(Image::Named(address.clone()));
        self.ids.insert(address, id);
        id
    }

    /// Asks for a picture that will show, unless that is done already.
    pub fn want(&mut self, id: ImageId) {
        if let Some(image) = self.images.get_mut(id.0 as usize)
            && let Image::Named(address) = image
        {
            self.wanted.push((id, std::mem::take(address)));
            self.to_decode.push_back(id);
            *image = Image::Wanted;
        }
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
    pub fn deliver(&mut self, id: ImageId, file: Option<Vec<u8>>) {
        if let Some(image) = self.images.get_mut(id.0 as usize)
            && matches!(image, Image::Wanted)
        {
            *image = file.map_or(Image::Broken, Image::File);
        }
    }

    /// Decodes the next picture that the page shows. Every one asked for has to be
    /// here, or known to be missing, as how much room there is for one depends on
    /// those before it. Returns false when there is none left.
    pub fn decode_next(&mut self) -> bool {
        let Some(id) = self.to_decode.pop_front() else {
            return false;
        };
        if let Some(image) = self.images.get_mut(id.0 as usize)
            && let Image::File(file) = image
        {
            *image = match decode(file, self.room) {
                Some(bitmap) => {
                    self.room -= bitmap.pixels.len();
                    Image::Shown(bitmap)
                }
                None => Image::Broken,
            };
        }
        true
    }

    /// A picture that is decoded; `None` for a broken one.
    pub fn get(&self, id: ImageId) -> Option<&Bitmap> {
        match self.images.get(id.0 as usize)? {
            Image::Shown(bitmap) => Some(bitmap),
            Image::Named(_) | Image::Wanted | Image::File(_) | Image::Broken => None,
        }
    }

    /// The picture an `<img>` shows, if that is not broken.
    pub fn of_element(&self, node: NodeId) -> Option<(ImageId, &Bitmap)> {
        let id = *self.elements.get(&node)?;
        Some((id, self.get(id)?))
    }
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
/// most. One that takes more than half of that, which a 4K screen does not, or of which little shows,
/// is made again for each drawing, only as far as it shows.
const MAX_SCALED: usize = 64 * 1024 * 1024;
const MOST_SCALED: usize = 256;

type ScaledKey = (ImageId, [Side; 2]);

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

impl Scaled {
    /// The pixels of a picture scaled to `sides` that are in these columns and
    /// rows of it. The same one can be asked for more than once.
    pub fn tile<'a>(
        &'a mut self,
        id: ImageId,
        bitmap: &'a Bitmap,
        sides: [Side; 2],
        columns: Vec<u32>,
        rows: Vec<u32>,
    ) -> Tile<'a> {
        let [across, down] = sides;
        let (width, height) = (across.length as usize, down.length as usize);
        if (across.length, down.length) == (bitmap.width, bitmap.height) {
            return Tile {
                pixels: bitmap.pixels().into(),
                stride: width,
                columns,
                rows,
            };
        }
        let cost = width.saturating_mul(height).saturating_mul(4);
        // The whole is worth making when most of it is drawn anyway.
        let shown = columns.len().saturating_mul(rows.len()).saturating_mul(4);
        if cost > MAX_SCALED / 2 || cost / 4 > shown {
            let (wide, columns) = distinct(columns);
            let (high, rows) = distinct(rows);
            return Tile {
                pixels: scale(bitmap, sides, &wide, &high).into(),
                stride: wide.len(),
                columns,
                rows,
            };
        }
        let key = (id, sides);
        let made = match self.kept.iter().position(|(kept, _)| *kept == key) {
            Some(at) => self.kept.remove(at).1,
            None => {
                while self.used + cost > MAX_SCALED || self.kept.len() >= MOST_SCALED {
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

    /// A PNG file of this size, all in one opaque colour.
    pub fn opaque(width: u32, height: u32) -> Vec<u8> {
        let pixels = vec![200; (width * height * 3) as usize];
        let size = (width, height);
        png(size, png::ColorType::Rgb, png::BitDepth::Eight, &pixels)
    }

    /// A PNG file of `pixels`, whose colour type and depth are given.
    fn png(size: (u32, u32), color: png::ColorType, depth: png::BitDepth, data: &[u8]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, size.0, size.1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if color == png::ColorType::Indexed {
            encoder.set_palette(vec![255, 0, 0, 0, 0, 255]);
            encoder.set_trns(vec![255, 128]);
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        file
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
        use png::{BitDepth, ColorType};
        let decoded = |size, color, depth, data: &[u8]| {
            decode(&png(size, color, depth, data), MAX_DECODED).unwrap()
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
        assert!(decode_png(&header(MAX_SIDE + 1, 1), usize::MAX).is_none());
        assert!(decode_png(&header(u32::MAX >> 1, u32::MAX >> 1), usize::MAX).is_none());
        let small = png((2, 2), png::ColorType::Rgba, png::BitDepth::Eight, &[7; 16]);
        assert!(decode(&small, 16).is_some());
        assert!(decode(&small, 15).is_none());
    }

    #[test]
    fn a_damaged_file_is_broken_and_never_more_than_that() {
        let pixels: Vec<u8> = (0..64u8).collect();
        let whole = png((4, 4), png::ColorType::Rgba, png::BitDepth::Eight, &pixels);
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
        assert_eq!(guarded(|| panic!("a decoder's own mistake")), None);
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
        let plain = png(
            (1, 1),
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            &[1, 2, 3, 4],
        );
        file.extend(&plain[header(1, 1).len()..]);
        assert_eq!(
            decode(&file, MAX_DECODED),
            Some(rgba(1, 1, &[[1, 2, 3, 4]]))
        );
    }

    #[test]
    fn pictures_are_decoded_once_and_within_one_limit() {
        let file = |side: u32| {
            png(
                (side, side),
                png::ColorType::Rgba,
                png::BitDepth::Eight,
                &vec![9; (side * side * 4) as usize],
            )
        };
        let mut images = Images::with_room(40);
        let [a, b, c, gone] = ["a", "b", "c", "gone"].map(|name| images.at(name.into()));
        assert_eq!(images.at("a".into()), a);
        assert!(images.get(a).is_none(), "nothing showed it yet");
        for id in [a, a, b, c, gone] {
            images.want(id);
        }
        let wanted = [(a, "a"), (b, "b"), (c, "c"), (gone, "gone")];
        assert_eq!(images.take_wanted(), wanted.map(|(id, at)| (id, at.into())));
        // However they arrive, they are decoded as the page shows them.
        for (id, file) in [(c, Some(file(2))), (gone, None), (b, Some(file(3)))] {
            images.deliver(id, file);
        }
        images.deliver(a, Some(file(2)));
        images.deliver(a, Some(Vec::new()));
        while images.decode_next() {}
        // 16 bytes, then 36 that do not fit, then 16 that do.
        let shown = [a, b, c, gone].map(|id| images.get(id).is_some());
        assert_eq!(shown, [true, false, true, false]);
        assert!(images.get(ImageId::BROKEN).is_some());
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
        assert_eq!(images.get(ImageId::NONE), None);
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
    fn a_huge_scaled_picture_costs_only_what_shows() {
        let two = rgba(2, 1, &[[0, 0, 0, 255], [255, 255, 255, 255]]);
        let side = |length| Side {
            length,
            repeats: false,
        };
        let sides = [side(u32::MAX), side(u32::MAX)];
        let mut scaled = Scaled::default();
        let columns = vec![0, u32::MAX - 1, 0];
        let tile = scaled.tile(ImageId(1), &two, sides, columns, vec![5, 5]);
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
            let [columns, rows] = [width, height / 2].map(|length| (0..length).collect());
            scaled.tile(ImageId(1), &two, sides, columns, rows);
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
        scaled.tile(ImageId(1), &two, sides, vec![0], vec![0]);
        assert_eq!(scaled.used, before);
    }
}
