//! JPEG files: their headers, and their pixels through the `zune-jpeg` crate.

use super::orientation::{self, Orientation};
use super::{Bitmap, Header, Kind, MAX_PIXELS, bytes_of};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// How every JPEG file starts.
pub const START: &[u8] = b"\xff\xd8\xff";

/// What an Exif segment holds before the Exif data.
const EXIF: &[u8] = b"Exif\0\0";
/// The decoder's small tables and rows, in bytes.
const TABLES: usize = 2 << 20;

type Decoder<'a> = JpegDecoder<ZCursor<&'a [u8]>>;

/// The most scans of a file: far more than programs write. One with more is broken.
const MOST_SCANS: usize = 100;
/// The most coefficients that all scans of a file may go through together, [`BESIDE`]
/// included. Without any data they go through all of them, so a few bytes can ask for much.
/// The largest picture that is made as programs make them, with three colours and ten scans,
/// takes 489 for each block of the largest colour. One with more is broken: with four colours
/// (836) past about 40 megapixels, with red, green and blue as they are (627) past about 53. The worst file
/// within it takes 3.6 seconds on a PC of 2026, and nothing can stop between two scans.
const MOST_WORK: usize = 500 * (MAX_PIXELS as usize / 64);
/// How many coefficients a block counts more than a scan has of it: passing over it takes
/// time too.
const BESIDE: usize = 3;

/// A decoder that has read the headers, up to the start of the first scan.
fn decoder(file: &[u8]) -> Option<Decoder<'_>> {
    let side = usize::from(u16::MAX);
    let options = DecoderOptions::default()
        .set_max_width(side)
        .set_max_height(side)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(file), options);
    decoder.decode_headers().ok()?;
    if decoder.input_colorspace()? == ColorSpace::RGB {
        // The decoder has no way from these to RGBA.
        decoder.set_options(options.jpeg_set_out_colorspace(ColorSpace::RGB));
    }
    Some(decoder)
}

pub fn header(file: &[u8]) -> Option<Header> {
    let mut decoder = decoder(file)?;
    let info = decoder.info()?;
    let components = usize::from(info.components);
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    // A height of zero stands for one that follows after the first scan.
    if !matches!(components, 1 | 3 | 4) || width == 0 || height == 0 {
        return None;
    }
    let pixels = bytes_of(width, height);
    let mut working = pixels;
    let scans = from_first_scan(&mut decoder, file, components);
    let mut coefficients = 0;
    if !(info.sof.is_sequential_dct() && in_one_scan(scans, components)) {
        coefficients = work(&mut decoder, scans)?;
        if coefficients > MOST_WORK {
            return None;
        }
        // Every scan adds to the coefficients, so all of them are kept until the last one.
        // They come in groups of blocks, up to 32 samples a side.
        let each = if info.sof.is_sequential_dct() { 4 } else { 2 };
        for plane in decoder.raw_output().layout()?.iter().take(components) {
            let samples = (plane.stride + 32) * (plane.allocated_height + 32);
            working = working.checked_add(samples.checked_mul(each)?)?;
        }
    }
    let orientation = orientation(file);
    // Turning one on its side needs a second picture, when the decoder is done.
    if orientation.swaps_sides() {
        working = working.max(pixels.checked_mul(2)?);
    }
    // The decoder copies what a file says besides its pixels.
    let working = working.checked_add(file.len())?.checked_add(TABLES)?;
    Some(Header {
        kind: Kind::Jpeg,
        width,
        height,
        orientation,
        working,
        coefficients,
    })
}

/// The length of what comes after the marker of a scan of so many components: this length,
/// how many there are, two bytes for each, and three.
fn scan_length(components: usize) -> usize {
    6 + 2 * components
}

/// The file from the marker of the first scan on, which the decoder is at the start of.
fn from_first_scan<'a>(decoder: &mut Decoder<'_>, file: &'a [u8], components: usize) -> &'a [u8] {
    let read = decoder.inner_reader().position();
    let read = read.ok().and_then(|at| usize::try_from(at).ok());
    // It can have fewer components than the picture.
    let mut starts = (1..=components).filter_map(|components| {
        let start = read?.checked_sub(2 + scan_length(components))?;
        let scan = file.get(start..)?;
        (scan_components(scan) == Some(components)).then_some(scan)
    });
    // All of it has every scan too.
    starts.next().unwrap_or(file)
}

/// How many components the scan has whose marker is here, if that is one.
fn scan_components(at: &[u8]) -> Option<usize> {
    let &[0xff, 0xda, 0, length, components, ..] = at else {
        return None;
    };
    let components = usize::from(components);
    let is_scan = (1..=4).contains(&components) && usize::from(length) == scan_length(components);
    is_scan.then_some(components)
}

/// Whether the first scan holds all components.
fn in_one_scan(scans: &[u8], components: usize) -> bool {
    scan_components(scans) == Some(components)
}

/// How many coefficients the scans go through together. Everything that looks like the start
/// of one counts, so there are never more than that. What programs add between scans can look
/// like it, and those of a second picture behind this one count as if they were of this one.
fn work(decoder: &mut Decoder<'_>, scans: &[u8]) -> Option<usize> {
    let is_sequential = decoder.info()?.sof.is_sequential_dct();
    let layout = decoder.raw_output().layout()?;
    let blocks = layout.iter();
    let blocks = blocks.map(|plane| plane.stride.div_ceil(8) * plane.allocated_height.div_ceil(8));
    let blocks = blocks.max()?;
    let mut each = 0;
    for (at, _) in scans.iter().enumerate().filter(|(_, byte)| **byte == 0xff) {
        let Some(components) = scan_components(&scans[at..]) else {
            continue;
        };
        let band = scans.get(at + 5 + 2 * components..).unwrap_or_default();
        let coefficients = match *band {
            _ if is_sequential => 64,
            [first, last, ..] => usize::from(last.saturating_sub(first)) + 1,
            _ => 0,
        };
        each += components * (coefficients + BESIDE);
    }
    blocks.checked_mul(each)
}

/// The orientation that the first Exif segment before the pixels asks for.
fn orientation(file: &[u8]) -> Orientation {
    let mut at = 2;
    while let Some(&[0xff, marker, high, low]) = file.get(at..at + 4) {
        if marker == 0xff {
            // Any marker can have more of these before it.
            at += 1;
            continue;
        }
        let length = usize::from(u16::from_be_bytes([high, low]));
        let segment = file.get(at + 4..at + 2 + length).unwrap_or_default();
        match (marker, segment.strip_prefix(EXIF)) {
            (0xda, _) => break,
            (0xe1, Some(exif)) => return orientation::in_exif(exif),
            _ => at += 2 + length,
        }
    }
    Orientation::default()
}

pub fn decode(file: &[u8], header: &Header) -> Option<Bitmap> {
    let mut decoder = decoder(file)?;
    let (width, height) = (header.width, header.height);
    let info = decoder.info()?;
    if (u32::from(info.width), u32::from(info.height)) != (width, height) {
        return None;
    }
    let mut pixels = vec![0; bytes_of(width, height)];
    let options = decoder.options();
    decoder.set_options(options.jpeg_set_max_scans(MOST_SCANS));
    let needed = decoder.output_buffer_size()?;
    decoder.decode_into(pixels.get_mut(..needed)?).ok()?;
    if decoder.output_colorspace()? == ColorSpace::RGB {
        add_opacity(&mut pixels);
    }
    Some(Bitmap {
        width,
        height,
        pixels,
    })
}

/// Makes red, green, blue and opacity of the red, green and blue that fill the first
/// three quarters.
fn add_opacity(pixels: &mut [u8]) {
    for pixel in (0..pixels.len() / 4).rev() {
        let (from, to) = (pixel * 3, pixel * 4);
        pixels.copy_within(from..from + 3, to);
        pixels[to + 3] = 255;
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A scan of all colours, or of the first one alone when it is not of the averages of
    /// the blocks (0): the first and the last coefficient, and how exact they were and are.
    type Scan = (u8, u8, u8, u8);

    const AVERAGES: Scan = (0, 0, 0, 1);
    /// All others of a block, which takes longest.
    const ALL: Scan = (1, 63, 0, 1);

    /// A file with these scans, of which nearly all data is left out: a decoder goes through
    /// all blocks all the same.
    fn file(frame: u8, side: u16, colours: u8, scans: &[Scan]) -> Vec<u8> {
        let mut file = vec![0xff, 0xd8, 0xff, 0xdb, 0, 67, 0];
        file.extend([1; 64]);
        file.extend([0xff, frame, 0, 8 + 3 * colours, 8]);
        file.extend([side.to_be_bytes(), side.to_be_bytes()].concat());
        file.push(colours);
        file.extend((1..=colours).flat_map(|colour| [colour, 0x11, 0]));
        for class in [0, 0x10] {
            // One symbol: a number of one bit.
            file.extend([0xff, 0xc4, 0, 20, class, 1]);
            file.extend([0; 15]);
            file.push(1);
        }
        for &(first, last, high, low) in scans {
            let of = if first == 0 { colours } else { 1 };
            file.extend([0xff, 0xda, 0, 6 + 2 * of, of]);
            file.extend((1..=of).flat_map(|colour| [colour, 0]));
            file.extend([first, last, high << 4 | low]);
            file.extend([0; 16]);
        }
        file.extend([0xff, 0xd9]);
        file
    }

    /// A small file that takes as long as one with thirteen times its pixels.
    pub fn slow(side: u16) -> Vec<u8> {
        file(0xc2, side, 1, &[&[AVERAGES][..], &[ALL; 98]].concat())
    }

    /// The scans that programs write, for three colours. The last two are taken for the first
    /// one here, which makes no difference: a scan counts by the largest colour.
    const USUAL: [Scan; 10] = [
        AVERAGES,
        (1, 5, 0, 2),
        (1, 63, 0, 1),
        (1, 63, 0, 1),
        (6, 63, 0, 2),
        (1, 63, 2, 1),
        (0, 0, 1, 0),
        (1, 63, 1, 0),
        (1, 63, 1, 0),
        (1, 63, 1, 0),
    ];

    #[test]
    fn the_work_for_a_file_goes_by_what_its_scans_go_through() {
        let work = |frame, side, colours, scans: &[Scan]| {
            let file = file(frame, side, colours, scans);
            let mut decoder = decoder(&file).unwrap();
            let scans = from_first_scan(&mut decoder, &file, usize::from(colours));
            work(&mut decoder, scans).unwrap()
        };
        // 64 blocks.
        assert_eq!(work(0xc2, 64, 1, &[AVERAGES]), 64 * 4);
        assert_eq!(work(0xc2, 64, 3, &[AVERAGES]), 64 * 4 * 3);
        assert_eq!(work(0xc2, 64, 1, &[AVERAGES, ALL]), 64 * (4 + 66));
        assert_eq!(work(0xc2, 64, 1, &[AVERAGES, (3, 3, 0, 0)]), 64 * (4 + 4));
        // One that is not progressive goes through whole blocks, whatever it says.
        assert_eq!(work(0xc0, 64, 1, &[AVERAGES, ALL]), 64 * 2 * 67);
    }

    #[test]
    fn a_small_file_cannot_ask_for_work_without_end() {
        let is_read = |side, colours, scans: &[Scan]| {
            let file = file(0xc2, side, colours, scans);
            assert!(file.len() < 4096);
            header(&file).is_some()
        };
        let grey = |all: usize| [&[AVERAGES][..], &vec![ALL; all]].concat();
        // The largest there may be, as programs write them.
        assert!(is_read(8192, 3, &USUAL));
        // The file of #298, which took 6.4 seconds.
        assert!(!is_read(8192, 1, &grey(18)));
        assert!(is_read(8192, 1, &grey(7)) && !is_read(8192, 1, &grey(8)));
        // A smaller one may have more of them.
        assert!(is_read(2048, 1, &grey(99)));
        assert!(!is_read(16_384, 3, &[AVERAGES; 100]));
    }

    #[test]
    fn decoding_a_file_as_programs_make_it_counts_by_its_pixels() {
        let header = |colours, scans: &[Scan]| header(&file(0xc2, 2048, colours, scans)).unwrap();
        let usual = header(3, &USUAL);
        assert_eq!(usual.time(), usual.bytes());
        // More than one drawing decodes at once.
        let slow = super::header(&slow(2048)).unwrap();
        assert!(slow.time() > 12 * slow.bytes());
    }

    #[test]
    fn a_small_picture_has_at_most_100_scans() {
        let is_decoded = |scans: usize| {
            let file = file(0xc2, 64, 1, &vec![(1, 1, 0, 0); scans]);
            decode(&file, &header(&file).unwrap()).is_some()
        };
        assert!(is_decoded(100) && !is_decoded(101));
    }

    #[test]
    fn a_picture_inside_the_exif_data_is_no_work() {
        let mut file = file(0xc2, 8192, 3, &USUAL);
        let small = [
            &b"\xff\xe1\x00\x2aExif\0\0"[..],
            &[0xff, 0xda, 0, 8, 1, 1, 0, 0].repeat(4),
        ];
        let small = [&small.concat()[..], &[0; 4]].concat();
        file.splice(2..2, small);
        assert!(header(&file).is_some());
    }
}
