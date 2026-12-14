//! The messages between the browser and a page process.
//!
//! Each message is a 20-byte header followed by its contents, all numbers
//! little-endian:
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 4 | [`MAGIC`] |
//! | 2 | [`VERSION`] |
//! | 2 | kind |
//! | 4 | process number, chosen by the browser for each page process |
//! | 4 | message number, 1 for each side's first message, then one more each time |
//! | 4 | length of the contents |
//!
//! There is a fixed list of kinds, each with its direction and a largest
//! length, checked before the contents are read. A message that fails any
//! check is [`Refused`]; the browser ends a page process that sends one.
//!
//! Nothing a page process sends carries a handle, a file name or a memory size
//! for the browser to use: pictures go into memory the browser made, at the
//! size the browser chose.

use std::io::{self, Read, Write};

pub const MAGIC: u32 = u32::from_le_bytes(*b"RBpg");
pub const VERSION: u16 = 1;
pub const HEADER: usize = 20;

/// The most content (page, style sheets and addresses together) one page can have.
pub const MAX_CONTENT: usize = 32 << 20;
/// The longest address of a page or a style sheet, in bytes.
pub const MAX_ADDRESS: usize = 8192;
/// The most style sheets a page is given. The engine reads no more than this.
pub const MAX_STYLE_SHEETS: usize = 256;
/// The longest title a page process sends, in bytes. It shortens longer ones.
pub const MAX_TITLE: usize = 2048;

/// What kind a message is. The number is what is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fonts = 1,
    Content = 2,
    Size = 3,
    BufferBack = 4,
    Close = 5,
    Ping = 6,
    Started = 101,
    Picture = 102,
    Title = 103,
    Notice = 104,
    StillHere = 105,
}

impl Kind {
    const ALL: [Kind; 11] = [
        Kind::Fonts,
        Kind::Content,
        Kind::Size,
        Kind::BufferBack,
        Kind::Close,
        Kind::Ping,
        Kind::Started,
        Kind::Picture,
        Kind::Title,
        Kind::Notice,
        Kind::StillHere,
    ];

    fn from_number(number: u16) -> Option<Kind> {
        Kind::ALL.into_iter().find(|&kind| kind as u16 == number)
    }

    fn to_page(self) -> bool {
        (self as u16) < 100
    }

    /// The longest contents this kind may have.
    fn limit(self) -> usize {
        match self {
            Kind::Fonts => 20,
            Kind::Content => MAX_CONTENT,
            Kind::Size => 24,
            Kind::BufferBack => 4,
            Kind::Close => 0,
            Kind::Ping => 4,
            Kind::Started => 4,
            Kind::Picture => 5,
            Kind::Title => 4 + MAX_TITLE,
            Kind::Notice => 1,
            Kind::StillHere => 4,
        }
    }
}

/// Why a message was refused. A correct page process never sends one of these.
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

/// A style sheet a page links to or imports, by its address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleSheet {
    pub address: String,
    pub bytes: Vec<u8>,
}

/// A page to show: its address, its bytes and its style sheets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    pub address: String,
    pub html: Vec<u8>,
    pub style_sheets: Vec<StyleSheet>,
}

/// A new size for the page area, with the memory its pictures go into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    /// One more than the size before; a picture names the size it was drawn for.
    pub number: u32,
    /// In screen pixels.
    pub width: u32,
    pub height: u32,
    /// Screen pixels per CSS pixel.
    pub scale: f32,
    /// The page process's handle to memory of `width * height * 4` bytes.
    pub buffer: u64,
}

/// From the browser to a page process.
#[derive(Clone, Debug, PartialEq)]
pub enum ToPage {
    /// The page process's handle to read-only memory holding the three fonts,
    /// one after the other, and the length of each.
    Fonts {
        memory: u64,
        serif: u32,
        sans: u32,
        mono: u32,
    },
    Content(Content),
    Size(Size),
    /// The browser has copied the picture for this size; the page process may
    /// draw into its memory again.
    BufferBack {
        size: u32,
    },
    /// "Are you still there?": answered with [`ToBrowser::StillHere`] and the
    /// same number.
    Ping {
        number: u32,
    },
    Close,
}

/// A problem with the page, from the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    TooLarge = 1,
    BrokenStructure = 2,
}

/// From a page process to the browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToBrowser {
    /// The first message. `refused` is the Windows error the page process got
    /// opening the file it must not open, or 0 if it opened it.
    Started {
        refused: u32,
    },
    /// The picture for this size is in its memory.
    Picture {
        size: u32,
        complete: bool,
    },
    Title(String),
    Notice(Notice),
    /// The answer to [`ToPage::Ping`] with this number.
    StillHere {
        number: u32,
    },
}

/// Writes messages from one side, numbering them.
#[derive(Debug)]
pub struct Writer {
    process: u32,
    next: u32,
}

impl Writer {
    pub fn new(process: u32) -> Writer {
        Writer { process, next: 1 }
    }

    /// The bytes of the next message to the page process.
    pub fn to_page(&mut self, message: &ToPage) -> Vec<u8> {
        let mut out = Vec::new();
        let kind = match message {
            ToPage::Fonts {
                memory,
                serif,
                sans,
                mono,
            } => {
                out.extend(memory.to_le_bytes());
                for length in [serif, sans, mono] {
                    out.extend(length.to_le_bytes());
                }
                Kind::Fonts
            }
            ToPage::Content(content) => {
                put_text(&mut out, &content.address);
                put_bytes(&mut out, &content.html);
                out.extend((content.style_sheets.len() as u32).to_le_bytes());
                for sheet in &content.style_sheets {
                    put_text(&mut out, &sheet.address);
                    put_bytes(&mut out, &sheet.bytes);
                }
                Kind::Content
            }
            ToPage::Size(size) => {
                out.extend(size.number.to_le_bytes());
                out.extend(size.width.to_le_bytes());
                out.extend(size.height.to_le_bytes());
                out.extend(size.scale.to_le_bytes());
                out.extend(size.buffer.to_le_bytes());
                Kind::Size
            }
            ToPage::BufferBack { size } => {
                out.extend(size.to_le_bytes());
                Kind::BufferBack
            }
            ToPage::Ping { number } => {
                out.extend(number.to_le_bytes());
                Kind::Ping
            }
            ToPage::Close => Kind::Close,
        };
        self.frame(kind, out)
    }

    /// The bytes of the next message to the browser. A title past
    /// [`MAX_TITLE`] is shortened at a character boundary.
    pub fn to_browser(&mut self, message: &ToBrowser) -> Vec<u8> {
        let mut out = Vec::new();
        let kind = match message {
            ToBrowser::Started { refused } => {
                out.extend(refused.to_le_bytes());
                Kind::Started
            }
            ToBrowser::Picture { size, complete } => {
                out.extend(size.to_le_bytes());
                out.push(u8::from(*complete));
                Kind::Picture
            }
            ToBrowser::Title(title) => {
                let mut end = title.len().min(MAX_TITLE);
                while !title.is_char_boundary(end) {
                    end -= 1;
                }
                put_text(&mut out, &title[..end]);
                Kind::Title
            }
            ToBrowser::Notice(notice) => {
                out.push(*notice as u8);
                Kind::Notice
            }
            ToBrowser::StillHere { number } => {
                out.extend(number.to_le_bytes());
                Kind::StillHere
            }
        };
        self.frame(kind, out)
    }

    fn frame(&mut self, kind: Kind, contents: Vec<u8>) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + contents.len());
        out.extend(MAGIC.to_le_bytes());
        out.extend(VERSION.to_le_bytes());
        out.extend((kind as u16).to_le_bytes());
        out.extend(self.process.to_le_bytes());
        out.extend(self.next.to_le_bytes());
        out.extend((contents.len() as u32).to_le_bytes());
        out.extend(contents);
        self.next = self.next.wrapping_add(1);
        out
    }
}

/// Messages no correct page process sends, for the page program's misbehaving
/// mode. Only test builds have it.
#[cfg(feature = "misbehave")]
impl Writer {
    /// A title whose text is not UTF-8.
    pub fn title_not_utf8(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        put_bytes(&mut out, &[b'T', 0xFF, 0xFE]);
        self.frame(Kind::Title, out)
    }

    /// Skips a message number, so the next message arrives out of order.
    pub fn skip(&mut self) {
        self.next = self.next.wrapping_add(1);
    }
}

/// Reads and checks the messages from the other side, in order.
#[derive(Debug)]
pub struct Reader {
    process: u32,
    next: u32,
}

impl Reader {
    pub fn new(process: u32) -> Reader {
        Reader { process, next: 1 }
    }

    /// Reads the next message from the browser.
    pub fn from_browser(&mut self, input: &mut impl Read) -> Result<ToPage, ReadError> {
        let (kind, contents) = self.frame(input, true)?;
        Ok(read_to_page(kind, &contents)?)
    }

    /// Reads the next message from the page process.
    pub fn from_page(&mut self, input: &mut impl Read) -> Result<ToBrowser, ReadError> {
        let (kind, contents) = self.frame(input, false)?;
        Ok(read_to_browser(kind, &contents)?)
    }

    fn frame(
        &mut self,
        input: &mut impl Read,
        to_page: bool,
    ) -> Result<(Kind, Vec<u8>), ReadError> {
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
        if word(0) != MAGIC {
            return Err(Refused::Magic.into());
        }
        if half(4) != VERSION {
            return Err(Refused::Version.into());
        }
        let kind = Kind::from_number(half(6)).ok_or(Refused::UnknownKind)?;
        if kind.to_page() != to_page {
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
        self.next = self.next.wrapping_add(1);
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

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    put_bytes(out, text.as_bytes());
}

/// Reads the fields of one message's contents, front to back.
struct Fields<'a> {
    rest: &'a [u8],
}

impl<'a> Fields<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Refused> {
        if self.rest.len() < n {
            return Err(Refused::Malformed);
        }
        let (taken, rest) = self.rest.split_at(n);
        self.rest = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, Refused> {
        Ok(self.take(1)?[0])
    }

    fn word(&mut self) -> Result<u32, Refused> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn long(&mut self) -> Result<u64, Refused> {
        Ok(u64::from(self.word()?) | u64::from(self.word()?) << 32)
    }

    fn bytes(&mut self) -> Result<&'a [u8], Refused> {
        let length = self.word()? as usize;
        self.take(length)
    }

    fn text(&mut self, limit: usize) -> Result<String, Refused> {
        let bytes = self.bytes()?;
        if bytes.len() > limit {
            return Err(Refused::BadText);
        }
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| Refused::BadText)
    }

    fn end(self) -> Result<(), Refused> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(Refused::Malformed)
        }
    }
}

fn read_to_page(kind: Kind, contents: &[u8]) -> Result<ToPage, Refused> {
    let mut fields = Fields { rest: contents };
    let message = match kind {
        Kind::Fonts => ToPage::Fonts {
            memory: fields.long()?,
            serif: fields.word()?,
            sans: fields.word()?,
            mono: fields.word()?,
        },
        Kind::Content => {
            let address = fields.text(MAX_ADDRESS)?;
            let html = fields.bytes()?.to_vec();
            let count = fields.word()? as usize;
            if count > MAX_STYLE_SHEETS {
                return Err(Refused::BadValue);
            }
            let mut style_sheets = Vec::with_capacity(count);
            for _ in 0..count {
                style_sheets.push(StyleSheet {
                    address: fields.text(MAX_ADDRESS)?,
                    bytes: fields.bytes()?.to_vec(),
                });
            }
            ToPage::Content(Content {
                address,
                html,
                style_sheets,
            })
        }
        Kind::Size => ToPage::Size(Size {
            number: fields.word()?,
            width: fields.word()?,
            height: fields.word()?,
            scale: f32::from_bits(fields.word()?),
            buffer: fields.long()?,
        }),
        Kind::BufferBack => ToPage::BufferBack {
            size: fields.word()?,
        },
        Kind::Ping => ToPage::Ping {
            number: fields.word()?,
        },
        Kind::Close => ToPage::Close,
        _ => return Err(Refused::WrongDirection),
    };
    fields.end()?;
    Ok(message)
}

fn read_to_browser(kind: Kind, contents: &[u8]) -> Result<ToBrowser, Refused> {
    let mut fields = Fields { rest: contents };
    let message = match kind {
        Kind::Started => ToBrowser::Started {
            refused: fields.word()?,
        },
        Kind::Picture => ToBrowser::Picture {
            size: fields.word()?,
            complete: match fields.byte()? {
                0 => false,
                1 => true,
                _ => return Err(Refused::BadValue),
            },
        },
        Kind::Title => ToBrowser::Title(fields.text(MAX_TITLE)?),
        Kind::Notice => ToBrowser::Notice(match fields.byte()? {
            1 => Notice::TooLarge,
            2 => Notice::BrokenStructure,
            _ => return Err(Refused::BadValue),
        }),
        Kind::StillHere => ToBrowser::StillHere {
            number: fields.word()?,
        },
        _ => return Err(Refused::WrongDirection),
    };
    fields.end()?;
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content() -> Content {
        Content {
            address: "rust-browser:test/start".into(),
            html: b"<title>Start</title><p>Hello".to_vec(),
            style_sheets: vec![StyleSheet {
                address: "rust-browser:test/start.css".into(),
                bytes: b"p { color: green }".to_vec(),
            }],
        }
    }

    fn every_message_to_the_page() -> Vec<ToPage> {
        vec![
            ToPage::Fonts {
                memory: 0x1234_5678_9abc,
                serif: 1,
                sans: 2,
                mono: 3,
            },
            ToPage::Content(content()),
            ToPage::Size(Size {
                number: 7,
                width: 1200,
                height: 820,
                scale: 1.25,
                buffer: 0x404,
            }),
            ToPage::BufferBack { size: 7 },
            ToPage::Ping { number: 12 },
            ToPage::Close,
        ]
    }

    fn every_message_to_the_browser() -> Vec<ToBrowser> {
        vec![
            ToBrowser::Started { refused: 5 },
            ToBrowser::Picture {
                size: 3,
                complete: true,
            },
            ToBrowser::Picture {
                size: 4,
                complete: false,
            },
            ToBrowser::Title("Début ünïcode".into()),
            ToBrowser::Notice(Notice::TooLarge),
            ToBrowser::Notice(Notice::BrokenStructure),
            ToBrowser::StillHere { number: 12 },
        ]
    }

    #[test]
    fn every_message_reads_back_as_written() {
        let mut writer = Writer::new(9);
        let bytes: Vec<u8> = every_message_to_the_page()
            .iter()
            .flat_map(|m| writer.to_page(m))
            .collect();
        let mut reader = Reader::new(9);
        let mut input = bytes.as_slice();
        for expected in every_message_to_the_page() {
            assert_eq!(reader.from_browser(&mut input).unwrap(), expected);
        }
        assert!(matches!(
            reader.from_browser(&mut input),
            Err(ReadError::Closed)
        ));

        let mut writer = Writer::new(9);
        let bytes: Vec<u8> = every_message_to_the_browser()
            .iter()
            .flat_map(|m| writer.to_browser(m))
            .collect();
        let mut reader = Reader::new(9);
        let mut input = bytes.as_slice();
        for expected in every_message_to_the_browser() {
            assert_eq!(reader.from_page(&mut input).unwrap(), expected);
        }
        assert!(matches!(
            reader.from_page(&mut input),
            Err(ReadError::Closed)
        ));
    }

    /// One message from the page process, changed by `change`, read by a fresh reader.
    fn read_changed(
        message: &ToBrowser,
        change: impl FnOnce(&mut Vec<u8>),
    ) -> Result<ToBrowser, ReadError> {
        let mut bytes = Writer::new(9).to_browser(message);
        change(&mut bytes);
        Reader::new(9).from_page(&mut bytes.as_slice())
    }

    fn refused(result: Result<ToBrowser, ReadError>) -> Refused {
        match result {
            Err(ReadError::Refused(refused)) => refused,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn set_word(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn a_broken_header_is_refused() {
        let title = ToBrowser::Title("T".into());
        assert_eq!(refused(read_changed(&title, |b| b[0] ^= 1)), Refused::Magic);
        assert_eq!(
            refused(read_changed(&title, |b| b[4] = 2)),
            Refused::Version
        );
        assert_eq!(
            refused(read_changed(&title, |b| b[6] = 77)),
            Refused::UnknownKind
        );
        assert_eq!(
            refused(read_changed(&title, |b| b[6] = Kind::Content as u8)),
            Refused::WrongDirection
        );
        assert_eq!(
            refused(read_changed(&title, |b| set_word(b, 8, 10))),
            Refused::WrongProcess
        );
        assert_eq!(
            refused(read_changed(&title, |b| set_word(b, 12, 2))),
            Refused::OutOfOrder
        );
    }

    #[test]
    fn each_kind_has_its_own_largest_length() {
        let notice = ToBrowser::Notice(Notice::TooLarge);
        assert_eq!(
            refused(read_changed(&notice, |b| {
                set_word(b, 16, 2);
                b.push(0);
            })),
            Refused::TooLong
        );
        // A huge length is refused before anything is read or allocated.
        let title = ToBrowser::Title("T".into());
        assert_eq!(
            refused(read_changed(&title, |b| set_word(b, 16, u32::MAX))),
            Refused::TooLong
        );
        let picture = ToBrowser::Picture {
            size: 1,
            complete: true,
        };
        assert_eq!(
            refused(read_changed(&picture, |b| {
                set_word(b, 16, 4);
                b.pop();
            })),
            Refused::Malformed
        );
    }

    #[test]
    fn contents_must_match_their_kind() {
        let picture = ToBrowser::Picture {
            size: 1,
            complete: true,
        };
        assert_eq!(
            refused(read_changed(&picture, |b| *b.last_mut().unwrap() = 2)),
            Refused::BadValue
        );
        let notice = ToBrowser::Notice(Notice::TooLarge);
        assert_eq!(
            refused(read_changed(&notice, |b| *b.last_mut().unwrap() = 0)),
            Refused::BadValue
        );
        // A title whose own length runs past the message.
        let title = ToBrowser::Title("Tea".into());
        assert_eq!(
            refused(read_changed(&title, |b| set_word(b, HEADER, 4))),
            Refused::Malformed
        );
        // A title with bytes left over after it.
        assert_eq!(
            refused(read_changed(&title, |b| {
                set_word(b, HEADER, 2);
            })),
            Refused::Malformed
        );
        assert_eq!(
            refused(read_changed(&title, |b| *b.last_mut().unwrap() = 0xFF)),
            Refused::BadText
        );
    }

    #[test]
    fn a_long_title_is_shortened_at_a_character_and_still_read() {
        let title = "é".repeat(MAX_TITLE);
        let read = read_changed(&ToBrowser::Title(title), |_| {}).unwrap();
        let ToBrowser::Title(read) = read else {
            panic!("{read:?}")
        };
        assert!(read.len() <= MAX_TITLE && read.len() > MAX_TITLE - 2);
        assert!(read.chars().all(|c| c == 'é'));
    }

    #[test]
    fn a_message_cut_short_is_not_a_clean_close() {
        let bytes = Writer::new(1).to_browser(&ToBrowser::Title("Title".into()));
        for cut in 1..bytes.len() {
            let result = Reader::new(1).from_page(&mut &bytes[..cut]);
            assert!(matches!(result, Err(ReadError::Io(_))), "{cut}: {result:?}");
        }
    }

    #[test]
    fn too_many_style_sheets_are_refused() {
        let mut content = content();
        content.style_sheets = vec![content.style_sheets[0].clone(); MAX_STYLE_SHEETS + 1];
        let bytes = Writer::new(1).to_page(&ToPage::Content(content));
        let result = Reader::new(1).from_browser(&mut bytes.as_slice());
        assert!(matches!(result, Err(ReadError::Refused(Refused::BadValue))));
    }

    #[test]
    fn a_message_is_never_read_in_the_wrong_direction() {
        let bytes = Writer::new(1).to_page(&ToPage::Close);
        let result = Reader::new(1).from_page(&mut bytes.as_slice());
        assert!(matches!(
            result,
            Err(ReadError::Refused(Refused::WrongDirection))
        ));
    }
}
