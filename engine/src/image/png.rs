//! PNG files: their headers, and their pixels through the `png` crate.

use super::{Bitmap, Header, Kind, Orientation, orientation_in_exif, pixels_of};
use std::io::Cursor;

/// How every PNG file starts.
pub const START: &[u8] = b"\x89PNG\r\n\x1a\n";

/// What the decoder may take besides the pixels it gives, in bytes.
const DECODER_ROOM: usize = 8 * 1024 * 1024;

/// A decoder that is at the pixels.
fn reader(file: &[u8]) -> Option<png::Reader<Cursor<&[u8]>>> {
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
    // Before anything is worked out from them: a file can say any size.
    pixels_of(header.width, header.height)?;
    decoder.read_info().ok()
}

pub fn header(file: &[u8]) -> Option<Header> {
    let reader = reader(file)?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    let pixels = pixels_of(width, height)?;
    // The decoder gives grey pixels in two bytes, from which those of four are made.
    let mut second = match reader.output_color_type().0 {
        png::ColorType::GrayscaleAlpha => pixels / 2,
        _ => 0,
    };
    let exif = info.exif_metadata.as_deref();
    let orientation = exif.map_or(Orientation::default(), orientation_in_exif);
    if orientation.swaps_sides() {
        second = pixels;
    }
    Some(Header {
        kind: Kind::Png,
        width,
        height,
        orientation,
        working: pixels.checked_add(second)?.checked_add(DECODER_ROOM)?,
    })
}

pub fn decode(file: &[u8], header: &Header) -> Option<Bitmap> {
    let mut reader = reader(file)?;
    let (width, height) = (header.width, header.height);
    let size = pixels_of(width, height)?;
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
