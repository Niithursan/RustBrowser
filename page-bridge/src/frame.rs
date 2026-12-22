//! The format of every message between the browser and a locked-down process of its
//! own, whichever program that runs.
//!
//! Each message is a 20-byte header followed by its contents, all numbers
//! little-endian:
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 4 | the program the messages are for ([`MessageKind::MAGIC`]) |
//! | 2 | [`VERSION`] |
//! | 2 | kind |
//! | 4 | process number, chosen by the browser for each process it starts |
//! | 4 | message number, 1 for each side's first message, then one more each time |
//! | 4 | length of the contents |
//!
//! Each program has a fixed list of kinds, each with its direction and a largest
//! length, checked before the contents are read. A message that fails any check is
//! [`Refused`]; the browser ends a process that sends one.

use std::io::{self, Read, Write};
use std::marker::PhantomData;

pub const VERSION: u16 = 1;
pub const HEADER: usize = 20;

/// The kinds of message between the browser and one program.
pub(crate) trait MessageKind: Copy {
    /// How each message starts. Another program has another.
    const MAGIC: u32;
    fn number(self) -> u16;
    fn from_number(number: u16) -> Option<Self>;
    /// Whether the browser sends it. The other side sends the rest.
    fn is_from_browser(self) -> bool;
    /// The longest contents this kind may have.
    fn limit(self) -> usize;
}

/// Why a message was refused. A correct process never sends one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Magic,
    Version,
    UnknownKind,
    WrongDirection,
    TooLong,
    WrongProcess,
    OutOfOrder,
    /// Shorter or longer than its kind's contents.
    Malformed,
    /// Text that is not UTF-8, or longer than allowed.
    BadText,
    /// A value outside what its field may hold.
    BadValue,
}

/// Why a message could not be read.
#[derive(Debug)]
pub enum ReadError {
    /// The other side closed its end between two messages.
    Closed,
    /// The other side closed its end in the middle of a message, or reading failed.
    Io(io::Error),
    Refused(Refused),
}

impl From<Refused> for ReadError {
    fn from(refused: Refused) -> Self {
        ReadError::Refused(refused)
    }
}

/// One direction of the messages with one process, numbered in order.
#[derive(Debug)]
pub(crate) struct Numbered<K> {
    process: u32,
    next: u32,
    kind: PhantomData<K>,
}

impl<K: MessageKind> Numbered<K> {
    pub(crate) fn new(process: u32) -> Numbered<K> {
        Numbered {
            process,
            next: 1,
            kind: PhantomData,
        }
    }

    /// The bytes of the next message.
    pub(crate) fn write(&mut self, kind: K, contents: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + contents.len());
        out.extend(K::MAGIC.to_le_bytes());
        out.extend(VERSION.to_le_bytes());
        out.extend(kind.number().to_le_bytes());
        out.extend(self.process.to_le_bytes());
        out.extend(self.next.to_le_bytes());
        out.extend((contents.len() as u32).to_le_bytes());
        out.extend(contents);
        self.skip();
        out
    }

    /// Leaves a message number out.
    pub(crate) fn skip(&mut self) {
        self.next = self.next.wrapping_add(1);
    }

    /// Reads the next message, which has to come from the browser or, unless
    /// `from_browser`, from the other side.
    pub(crate) fn read(
        &mut self,
        input: &mut impl Read,
        from_browser: bool,
    ) -> Result<(K, Vec<u8>), ReadError> {
        let mut header = [0; HEADER];
        let first = loop {
            match input.read(&mut header) {
                Ok(0) => return Err(ReadError::Closed),
                Ok(n) => break n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(closed_or(error)),
            }
        };
        input
            .read_exact(&mut header[first..])
            .map_err(ReadError::Io)?;
        let word = |at: usize| {
            u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        let half = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
        if word(0) != K::MAGIC {
            return Err(Refused::Magic.into());
        }
        if half(4) != VERSION {
            return Err(Refused::Version.into());
        }
        let kind = K::from_number(half(6)).ok_or(Refused::UnknownKind)?;
        if kind.is_from_browser() != from_browser {
            return Err(Refused::WrongDirection.into());
        }
        if word(8) != self.process {
            return Err(Refused::WrongProcess.into());
        }
        if word(12) != self.next {
            return Err(Refused::OutOfOrder.into());
        }
        let length = word(16) as usize;
        if length > kind.limit() {
            return Err(Refused::TooLong.into());
        }
        let mut contents = vec![0; length];
        input.read_exact(&mut contents).map_err(ReadError::Io)?;
        self.skip();
        Ok((kind, contents))
    }
}

/// A broken pipe at a message boundary is the other side closing its end.
fn closed_or(error: io::Error) -> ReadError {
    if error.kind() == io::ErrorKind::BrokenPipe {
        ReadError::Closed
    } else {
        ReadError::Io(error)
    }
}

/// Writes a whole message.
pub fn send(output: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    output.write_all(bytes)?;
    output.flush()
}

pub(crate) fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
}

pub(crate) fn put_text(out: &mut Vec<u8>, text: &str) {
    put_bytes(out, text.as_bytes());
}

/// Reads the fields of one message's contents, front to back.
pub(crate) struct Fields<'a> {
    rest: &'a [u8],
}

impl<'a> Fields<'a> {
    pub(crate) fn new(contents: &'a [u8]) -> Fields<'a> {
        Fields { rest: contents }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Refused> {
        if self.rest.len() < n {
            return Err(Refused::Malformed);
        }
        let (taken, rest) = self.rest.split_at(n);
        self.rest = rest;
        Ok(taken)
    }

    pub(crate) fn byte(&mut self) -> Result<u8, Refused> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn half(&mut self) -> Result<u16, Refused> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn word(&mut self) -> Result<u32, Refused> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn long(&mut self) -> Result<u64, Refused> {
        Ok(u64::from(self.word()?) | u64::from(self.word()?) << 32)
    }

    pub(crate) fn flag(&mut self) -> Result<bool, Refused> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Refused::BadValue),
        }
    }

    pub(crate) fn bytes(&mut self) -> Result<&'a [u8], Refused> {
        let length = self.word()? as usize;
        self.take(length)
    }

    pub(crate) fn text(&mut self, limit: usize) -> Result<String, Refused> {
        let bytes = self.bytes()?;
        if bytes.len() > limit {
            return Err(Refused::BadText);
        }
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| Refused::BadText)
    }

    pub(crate) fn end(self) -> Result<(), Refused> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(Refused::Malformed)
        }
    }
}
