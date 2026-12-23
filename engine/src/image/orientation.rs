//! Which way up a picture is, by what a camera noted in its file.

use super::Bitmap;

/// How the pixels of a file have to be turned and mirrored to show upright: the number
/// that Exif data has for it, from 1 to 8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Orientation(u8);

impl Default for Orientation {
    fn default() -> Self {
        Orientation(1)
    }
}

impl Orientation {
    pub fn swaps_sides(self) -> bool {
        self.0 >= 5
    }
}

/// The orientation in Exif data, which is laid out as a TIFF file: in its first list of
/// entries, each of 12 bytes, the one with the number 0x112. It counts only as one whole
/// number of two bytes, as in other browsers.
pub fn in_exif(exif: &[u8]) -> Orientation {
    let read = || {
        let little = match exif.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        let short = |at: usize| {
            let bytes = *exif.get(at..)?.first_chunk::<2>()?;
            Some(if little {
                u16::from_le_bytes(bytes)
            } else {
                u16::from_be_bytes(bytes)
            })
        };
        let long = |at: usize| {
            let bytes = *exif.get(at..)?.first_chunk::<4>()?;
            Some(if little {
                u32::from_le_bytes(bytes)
            } else {
                u32::from_be_bytes(bytes)
            })
        };
        let list = usize::try_from(long(4)?).ok()?;
        for entry in 0..usize::from(short(list)?) {
            let at = list + 2 + entry * 12;
            if short(at)? == 0x112 {
                let whole = short(at + 2)? == 3 && long(at + 4)? == 1;
                return short(at + 8).filter(|_| whole);
            }
        }
        None
    };
    match read() {
        Some(value @ 1..=8) => Orientation(value as u8),
        _ => Orientation::default(),
    }
}

impl Bitmap {
    /// The picture upright.
    pub fn turned(mut self, orientation: Orientation) -> Bitmap {
        let (width, height) = (self.width as usize, self.height as usize);
        let (pixels, _) = self.pixels.as_chunks_mut::<4>();
        match orientation.0 {
            2 => pixels.chunks_mut(width).for_each(<[_]>::reverse),
            3 => pixels.reverse(),
            4 => {
                for y in 0..height / 2 {
                    let (above, below) = pixels.split_at_mut((height - 1 - y) * width);
                    above[y * width..][..width].swap_with_slice(&mut below[..width]);
                }
            }
            5..=8 => {
                // The first row shows as the first column, or as the last one, and is
                // read from its start, or from its end.
                let last_first = matches!(orientation.0, 6 | 7);
                let from_end = matches!(orientation.0, 7 | 8);
                let mut turned = vec![0; self.pixels.len()];
                let (upright, _) = turned.as_chunks_mut::<4>();
                let (pixels, _) = self.pixels.as_chunks::<4>();
                // In squares, because going down a column of a large picture is slow.
                const SQUARE: usize = 64;
                for top in (0..height).step_by(SQUARE) {
                    for left in (0..width).step_by(SQUARE) {
                        for y in top..(top + SQUARE).min(height) {
                            let column = if last_first { height - 1 - y } else { y };
                            for x in left..(left + SQUARE).min(width) {
                                let row = if from_end { width - 1 - x } else { x };
                                upright[row * height + column] = pixels[y * width + x];
                            }
                        }
                    }
                }
                return Bitmap {
                    width: self.height,
                    height: self.width,
                    pixels: turned,
                };
            }
            _ => {}
        }
        self
    }
}
