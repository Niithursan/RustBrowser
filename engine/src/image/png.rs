//! PNG files: their headers, and their pixels through the `png` crate.

use super::orientation::{self, Orientation};
use super::{Bitmap, Header, Kind, bytes_of};
use std::io::Cursor;

/// How every PNG file starts.
pub const START: &[u8] = b"\x89PNG\r\n\x1a\n";

/// What the decoder may take besides the pixels it gives, in bytes.
const DECODER_ROOM: usize = 8 * 1024 * 1024;

fn decoder(file: &[u8]) -> png::Decoder<Cursor<&[u8]>> {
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
    decoder
}

pub fn header(file: &[u8]) -> Option<Header> {
    let mut decoder = decoder(file);
    let info = decoder.read_header_info().ok()?;
    let (width, height) = (info.width, info.height);
    // The standard ends there.
    if width.max(height) > i32::MAX as u32 {
        return None;
    }
    let mut header = Header {
        kind: Kind::Png,
        width,
        height,
        orientation: Orientation::default(),
        working: usize::MAX,
        coefficients: 0,
    };
    if width.max(height) > u32::from(u16::MAX) {
        // Far past the limits. The decoder is not made to work anything out from that.
        return Some(header);
    }
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    let pixels = header.bytes();
    // The decoder gives grey pixels in two bytes, from which those of four are made.
    let mut second = match reader.output_color_type().0 {
        png::ColorType::GrayscaleAlpha => pixels / 2,
        _ => 0,
    };
    let exif = info.exif_metadata.as_deref();
    header.orientation = exif.map_or(Orientation::default(), orientation::in_exif);
    if header.orientation.swaps_sides() {
        second = pixels;
    }
    header.working = pixels.checked_add(second)?.checked_add(DECODER_ROOM)?;
    Some(header)
}

pub fn decode(file: &[u8], header: &Header) -> Option<Bitmap> {
    let mut reader = decoder(file).read_info().ok()?;
    let (width, height) = (header.width, header.height);
    let size = bytes_of(width, height);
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
