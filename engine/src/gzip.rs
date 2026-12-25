//! Unpacking gzip (RFC 1952) in pieces. What is inside is unpacked by `miniz_oxide`; the
//! header and the sums at the end are read here.

use crate::SheetProblem;
use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::inflate_flags::TINFL_FLAG_HAS_MORE_INPUT;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress};

/// What was unpacked last, which later parts repeat pieces of: at most 32 KiB back. The
/// library needs a power of two.
const WINDOW: usize = 64 * 1024;

/// Unpacks one file.
pub struct Unpacker {
    stage: Stage,
    inflater: Box<DecompressorOxide>,
    window: Vec<u8>,
    /// Where in the window the next byte goes.
    at: usize,
    sum: crc32fast::Hasher,
    /// Of what was unpacked, cut off at 32 bits as gzip has it.
    length: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// The next byte of the header's fixed start, and the flags in it.
    Start {
        at: u8,
        flags: u8,
    },
    /// Extra data: its length, of which there may be one byte, then what is left.
    ExtraLength {
        flags: u8,
        low: Option<u8>,
    },
    Extra {
        flags: u8,
        left: u16,
    },
    Name {
        flags: u8,
    },
    Comment {
        flags: u8,
    },
    /// A sum of the header, which nobody checks.
    HeaderSum {
        left: u8,
    },
    Contents,
    /// The sum and the length of the contents, eight bytes, lowest first.
    End {
        read: u8,
        value: u64,
    },
    Whole,
    Damaged,
}

const HAS_HEADER_SUM: u8 = 2;
const HAS_EXTRA: u8 = 4;
const HAS_NAME: u8 = 8;
const HAS_COMMENT: u8 = 16;
/// Of a flag that there is not, nobody knows what it adds to the header.
const UNKNOWN: u8 = 0b1110_0000;

impl std::fmt::Debug for Unpacker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut unpacker = f.debug_struct("Unpacker");
        unpacker.field("stage", &self.stage).finish_non_exhaustive()
    }
}

/// What the header goes on with, by the flags whose parts have not come yet.
fn after_start(flags: u8) -> Stage {
    if flags & HAS_EXTRA != 0 {
        let flags = flags & !HAS_EXTRA;
        Stage::ExtraLength { flags, low: None }
    } else if flags & HAS_NAME != 0 {
        let flags = flags & !HAS_NAME;
        Stage::Name { flags }
    } else if flags & HAS_COMMENT != 0 {
        let flags = flags & !HAS_COMMENT;
        Stage::Comment { flags }
    } else if flags & HAS_HEADER_SUM != 0 {
        Stage::HeaderSum { left: 2 }
    } else {
        Stage::Contents
    }
}

impl Unpacker {
    pub fn new() -> Unpacker {
        Unpacker {
            stage: Stage::Start { at: 0, flags: 0 },
            inflater: Box::default(),
            window: vec![0; WINDOW],
            at: 0,
            sum: crc32fast::Hasher::new(),
            length: 0,
        }
    }

    /// Whether nothing more comes of it: it is whole, or damaged from here on.
    pub fn is_over(&self) -> bool {
        matches!(self.stage, Stage::Whole | Stage::Damaged)
    }

    /// Whether all of it came, undamaged. Nothing at all is an empty file.
    pub fn is_whole(&self) -> bool {
        matches!(self.stage, Stage::Whole | Stage::Start { at: 0, .. })
    }

    /// Unpacks some of the next bytes, adding at most [`WINDOW`] to `out`, and returns how
    /// many it took. When it takes none and adds none it needs more, or is over.
    pub fn unpack(&mut self, packed: &[u8], out: &mut Vec<u8>) -> usize {
        let mut taken = 0;
        while self.stage != Stage::Contents && !self.is_over() {
            let Some(&byte) = packed.get(taken) else {
                return taken;
            };
            self.stage = self.after(byte);
            taken += 1;
        }
        if self.is_over() {
            return taken;
        }
        let packed = packed.get(taken..).unwrap_or_default();
        let flags = TINFL_FLAG_HAS_MORE_INPUT;
        let (status, read, made) =
            decompress(&mut self.inflater, packed, &mut self.window, self.at, flags);
        let made = self.window.get(self.at..self.at + made).unwrap_or_default();
        out.extend(made);
        self.sum.update(made);
        self.length = self.length.wrapping_add(made.len() as u32);
        self.at = (self.at + made.len()) % WINDOW;
        match status {
            TINFLStatus::Done => self.stage = Stage::End { read: 0, value: 0 },
            TINFLStatus::NeedsMoreInput | TINFLStatus::HasMoreOutput => {}
            _ => self.stage = Stage::Damaged,
        }
        taken + read
    }

    /// The stage after this byte of the header or of the end.
    fn after(&self, byte: u8) -> Stage {
        match self.stage {
            Stage::Start { at, flags } => {
                let next = |flags| Stage::Start { at: at + 1, flags };
                match (at, byte) {
                    // The two bytes every such file starts with, and the only way of
                    // packing there is.
                    (0, 0x1F) | (1, 0x8B) | (2, 8) => next(0),
                    (3, flags) if flags & UNKNOWN == 0 => next(flags),
                    // When and where it was packed.
                    (4..=8, _) => next(flags),
                    (9, _) => after_start(flags),
                    _ => Stage::Damaged,
                }
            }
            Stage::ExtraLength { flags, low: None } => Stage::ExtraLength {
                flags,
                low: Some(byte),
            },
            Stage::ExtraLength {
                flags,
                low: Some(low),
            } => match u16::from_le_bytes([low, byte]) {
                0 => after_start(flags),
                left => Stage::Extra { flags, left },
            },
            Stage::Extra { flags, left: 1 } => after_start(flags),
            Stage::Extra { flags, left } => Stage::Extra {
                flags,
                left: left - 1,
            },
            Stage::Name { flags } | Stage::Comment { flags } if byte == 0 => after_start(flags),
            Stage::HeaderSum { left: 1 } => Stage::Contents,
            Stage::HeaderSum { left } => Stage::HeaderSum { left: left - 1 },
            Stage::End { read, value } => {
                let value = value | u64::from(byte) << (8 * read);
                let right = u64::from(self.length) << 32 | u64::from(self.sum.clone().finalize());
                match read {
                    7 if value == right => Stage::Whole,
                    7 => Stage::Damaged,
                    _ => Stage::End {
                        read: read + 1,
                        value,
                    },
                }
            }
            stage => stage,
        }
    }
}

/// Unpacks a whole file, unless it is damaged or cut off, or larger than `most`.
pub fn whole(packed: &[u8], most: usize) -> Result<Vec<u8>, SheetProblem> {
    let (unpacker, bytes) = up_to(packed, most);
    if bytes.len() > most {
        Err(SheetProblem::TooLarge)
    } else if unpacker.stage != Stage::Whole {
        Err(SheetProblem::Damaged)
    } else {
        Ok(bytes)
    }
}

/// The first bytes of a file, about as many as this or as far as it is right.
pub fn start(packed: &[u8], about: usize) -> Vec<u8> {
    up_to(packed, about).1
}

/// Unpacks a file until it is over or larger than this.
fn up_to(mut packed: &[u8], most: usize) -> (Unpacker, Vec<u8>) {
    let mut unpacker = Unpacker::new();
    let mut out = Vec::new();
    while out.len() <= most {
        let before = out.len();
        let taken = unpacker.unpack(packed, &mut out);
        packed = packed.get(taken..).unwrap_or_default();
        if taken == 0 && out.len() == before {
            break;
        }
    }
    (unpacker, out)
}
