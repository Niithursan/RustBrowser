//! GIF files: their headers, and the pixels of their first picture through the `gif`
//! crate. An animation stands still on that.

use super::{Bitmap, Header, Kind, Orientation, pixels_of};
use gif::{DecodeOptions, Decoder};

/// How GIF files start.
pub const STARTS: [&[u8]; 2] = [b"GIF87a", b"GIF89a"];

/// What the decoder may take, in bytes: its tables, and what a file says besides its
/// pixels.
const TABLES: usize = 1 << 20;

/// Where the first picture is on the area that all pictures of the file share.
struct Frame {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    interlaced: bool,
    transparent: Option<u8>,
}

/// A decoder that is at the pixels of the first picture.
fn decoder(file: &[u8]) -> Option<(Decoder<&[u8]>, Frame)> {
    let mut options = DecodeOptions::new();
    options.set_memory_limit(gif::MemoryLimit::Bytes((TABLES as u64).try_into().ok()?));
    options.allow_unknown_blocks(true);
    let mut decoder = options.read_info(file).ok()?;
    let frame = decoder.next_frame_info().ok()??;
    let frame = Frame {
        left: frame.left.into(),
        top: frame.top.into(),
        width: frame.width.into(),
        height: frame.height.into(),
        interlaced: frame.interlaced,
        transparent: frame.transparent,
    };
    Some((decoder, frame))
}

pub fn header(file: &[u8]) -> Option<Header> {
    let (decoder, frame) = decoder(file)?;
    // The area grows to hold the first picture, as in other browsers.
    let width = u32::from(decoder.width()).max(frame.left + frame.width);
    let height = u32::from(decoder.height()).max(frame.top + frame.height);
    if width == 0 || height == 0 {
        return None;
    }
    Some(Header {
        kind: Kind::Gif,
        width,
        height,
        orientation: Orientation::default(),
        working: pixels_of(width, height)?.checked_add(2 * TABLES)?,
    })
}

/// The rows of an interlaced picture come in four passes: the first row of each, how far
/// apart they are, and how many rows each stands for until the next passes fill those in.
const PASSES: [(usize, usize, usize); 4] = [(0, 8, 8), (4, 8, 4), (2, 4, 2), (1, 2, 1)];

pub fn decode(file: &[u8], header: &Header) -> Option<Bitmap> {
    let (mut decoder, frame) = decoder(file)?;
    // It is `None` only if there is no picture, not without a palette.
    let palette = decoder.palette().ok()?.to_vec();
    let colour = |index: u8| -> [u8; 4] {
        let at = usize::from(index) * 3;
        match palette.get(at..at + 3) {
            Some(&[red, green, blue]) if frame.transparent != Some(index) => {
                [red, green, blue, 255]
            }
            _ => [0; 4],
        }
    };
    let colours: Vec<[u8; 4]> = (0..=255).map(colour).collect();

    let mut pixels = vec![0; pixels_of(header.width, header.height)?];
    let stride = header.width as usize * 4;
    let (left, top) = (frame.left as usize * 4, frame.top as usize);
    let (width, height) = (frame.width as usize, frame.height as usize);
    let across = left..left + width * 4;
    let passes: &[_] = if frame.interlaced {
        &PASSES
    } else {
        &[(0, 1, 1)]
    };
    let rows = passes.iter().flat_map(|&(first, apart, stands_for)| {
        (first..height).step_by(apart).map(move |y| (y, stands_for))
    });
    let mut indices = vec![0; width];
    for (y, stands_for) in rows {
        // A file that ends early, or is damaged, shows as far as it goes.
        if width == 0 || !decoder.fill_buffer(&mut indices).unwrap_or(false) {
            break;
        }
        for y in y..(y + stands_for).min(height) {
            let row = pixels.get_mut((top + y) * stride..)?;
            let row = row.get_mut(across.clone())?;
            for (pixel, &index) in row.as_chunks_mut().0.iter_mut().zip(&indices) {
                *pixel = colours[usize::from(index)];
            }
        }
    }
    Some(Bitmap {
        width: header.width,
        height: header.height,
        pixels,
    })
}
