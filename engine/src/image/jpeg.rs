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

/// The most scans of a picture of this size. Each goes through all of it: 20 are far more
/// than programs write. One with more is broken. It does not bound the time well: the
/// largest took 6.4 seconds with that many (#298).
fn most_scans(width: u32, height: u32) -> usize {
    let largest = bytes_of(width, height).max(1);
    (20 * (MAX_PIXELS as usize * 4) / largest).clamp(20, 100)
}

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
    if !(info.sof.is_sequential_dct() && in_one_scan(&mut decoder, file, components)) {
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
    })
}

/// Whether the scan that the decoder is at the start of holds all components.
fn in_one_scan(decoder: &mut Decoder<'_>, file: &[u8], components: usize) -> bool {
    let read = decoder.inner_reader().position();
    let read = read.ok().and_then(|at| usize::try_from(at).ok());
    let header = read.and_then(|at| file.get(..at)).unwrap_or_default();
    // The marker, the length, how many components there are, two bytes for each, and three.
    let length = 6 + 2 * components;
    let start = header.len().checked_sub(2 + length);
    let scan = start.and_then(|at| header.get(at..)).unwrap_or_default();
    scan.starts_with(&[0xff, 0xda, 0, length as u8, components as u8])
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
    decoder.set_options(options.jpeg_set_max_scans(most_scans(width, height)));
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
mod tests {
    use super::most_scans;

    #[test]
    fn a_large_picture_may_have_fewer_scans() {
        assert_eq!(most_scans(1000, 1000), 100);
        assert_eq!(most_scans(4096, 4096), 80);
        assert_eq!(most_scans(8192, 8192), 20);
    }
}
