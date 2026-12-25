//! A page's contents as its server sent them, in pieces of any size: unpacked, and cut
//! off where a page is too large.

use crate::gzip::Unpacker;
use crate::pace::Progress;
use std::collections::VecDeque;

/// The most of a page that is read, unpacked, in bytes.
pub const LARGEST: usize = 16 << 20;
/// The most bytes taken at once, which is as much as is read between two looks at the
/// clock at the least. Unpacked they can be up to four times as many.
const AT_ONCE: usize = 16 * 1024;

#[derive(Debug)]
pub struct PageContents {
    /// What arrived and is not taken yet.
    pieces: VecDeque<Vec<u8>>,
    /// How much of the first piece is taken.
    taken: usize,
    ended: bool,
    unpacker: Option<Unpacker>,
    /// How much was given out.
    size: usize,
    is_cut: bool,
}

/// What comes next of a page.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// Possibly none, when there may be more right away.
    Bytes(Vec<u8>),
    /// Nothing before more arrives.
    Waiting,
    End,
}

impl PageContents {
    pub fn new(gzip: bool) -> PageContents {
        PageContents {
            pieces: VecDeque::new(),
            taken: 0,
            ended: false,
            unpacker: gzip.then(Unpacker::new),
            size: 0,
            is_cut: false,
        }
    }

    pub fn add(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() && !self.ended && !self.is_over() {
            self.pieces.push_back(bytes.to_vec());
        }
    }

    pub fn end(&mut self) {
        self.ended = true;
    }

    /// How many bytes the page has so far.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Whether the page is larger than what is read of it.
    pub fn is_cut(&self) -> bool {
        self.is_cut
    }

    /// Whether a page that has ended was damaged or cut off on its way, as far as it was
    /// read. Only a packed one can tell.
    pub fn is_damaged(&self) -> bool {
        let whole = self.unpacker.as_ref().is_none_or(Unpacker::is_whole);
        !self.is_cut && !whole
    }

    /// Whether whatever still arrives is of no use.
    fn is_over(&self) -> bool {
        self.is_cut || self.unpacker.as_ref().is_some_and(Unpacker::is_over)
    }

    /// Drops what is there, for a page that is done with. It still has to end.
    pub fn pass_over(&mut self) -> Progress {
        self.drop_pieces();
        if self.ended {
            Progress::Done
        } else {
            Progress::Waiting
        }
    }

    fn drop_pieces(&mut self) {
        self.pieces.clear();
        self.taken = 0;
    }

    pub fn next(&mut self) -> Next {
        if self.is_over() {
            self.drop_pieces();
        }
        let piece = self.pieces.front().map(Vec::as_slice).unwrap_or_default();
        let piece = piece.get(self.taken..).unwrap_or_default();
        let piece = piece.get(..AT_ONCE).unwrap_or(piece);
        let mut bytes = Vec::new();
        let taken = match &mut self.unpacker {
            // Without a piece too, as it can hold back what did not fit before.
            Some(unpacker) => unpacker.unpack(piece, &mut bytes),
            None => {
                bytes.extend(piece);
                piece.len()
            }
        };
        if taken == 0 && bytes.is_empty() {
            return if self.ended { Next::End } else { Next::Waiting };
        }
        self.taken += taken;
        if self.pieces.front().is_some_and(|p| p.len() == self.taken) {
            self.pieces.pop_front();
            self.taken = 0;
        }
        let left = LARGEST - self.size;
        self.is_cut = bytes.len() > left;
        bytes.truncate(left);
        self.size += bytes.len();
        Next::Bytes(bytes)
    }
}
