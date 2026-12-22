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
/// The fonts a page process gets, by file name, in the order they are sent.
pub const FONT_FILES: [&str; 12] = [
    "LiberationSerif-Regular.ttf",
    "LiberationSerif-Italic.ttf",
    "LiberationSerif-Bold.ttf",
    "LiberationSerif-BoldItalic.ttf",
    "LiberationSans-Regular.ttf",
    "LiberationSans-Italic.ttf",
    "LiberationSans-Bold.ttf",
    "LiberationSans-BoldItalic.ttf",
    "LiberationMono-Regular.ttf",
    "LiberationMono-Italic.ttf",
    "LiberationMono-Bold.ttf",
    "LiberationMono-BoldItalic.ttf",
];
pub const HEADER: usize = 20;

/// The most content (page, style sheets, pictures and addresses together) one
/// page can have.
pub const MAX_CONTENT: usize = 32 << 20;
/// The longest address of a page, a style sheet, a picture or a followed link,
/// in bytes.
pub const MAX_ADDRESS: usize = 8192;
/// What a page process sends of a link's longer address: too much for the browser
/// to take it for a whole one, which it could open.
const LINK_ADDRESS: usize = MAX_ADDRESS + 4;
/// The most style sheets a page is given. The engine reads no more than this.
pub const MAX_STYLE_SHEETS: usize = 256;
/// The most pictures a page is given.
pub const MAX_IMAGES: usize = 256;
/// The longest title a page process sends, in bytes. It shortens longer ones.
pub const MAX_TITLE: usize = 2048;
/// The longest text one "text typed" message carries, in bytes. The browser
/// shortens longer text.
pub const MAX_TEXT: usize = 4096;

/// What kind a message is. The number is what is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fonts = 1,
    Content = 2,
    Size = 3,
    BufferBack = 4,
    Close = 5,
    Ping = 6,
    Key = 7,
    Text = 8,
    PointerMoved = 9,
    Wheel = 10,
    Focus = 11,
    PointerButton = 12,
    Hidden = 13,
    Started = 101,
    Picture = 102,
    Title = 103,
    Notice = 104,
    StillHere = 105,
    Scrolled = 106,
    MotionHandled = 107,
    PageOpened = 108,
    LinkFollowed = 109,
}

impl Kind {
    const ALL: [Kind; 22] = [
        Kind::Fonts,
        Kind::Content,
        Kind::Size,
        Kind::BufferBack,
        Kind::Close,
        Kind::Ping,
        Kind::Key,
        Kind::Text,
        Kind::PointerMoved,
        Kind::Wheel,
        Kind::Focus,
        Kind::PointerButton,
        Kind::Hidden,
        Kind::Started,
        Kind::Picture,
        Kind::Title,
        Kind::Notice,
        Kind::StillHere,
        Kind::Scrolled,
        Kind::MotionHandled,
        Kind::PageOpened,
        Kind::LinkFollowed,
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
            Kind::Fonts => 8 + 4 * FONT_FILES.len(),
            Kind::Content => MAX_CONTENT,
            Kind::Size => 24,
            Kind::BufferBack => 4,
            Kind::Close => 0,
            Kind::Ping => 4,
            Kind::Key => 6,
            Kind::Text => 4 + MAX_TEXT,
            Kind::PointerMoved => 8,
            Kind::Wheel => 4,
            Kind::Focus => 1,
            Kind::PointerButton => 9,
            Kind::Hidden => 0,
            Kind::Started => 4,
            Kind::Picture => 8,
            Kind::Title => 4 + MAX_TITLE,
            Kind::Notice => 1,
            Kind::StillHere => 4,
            Kind::Scrolled => 4,
            Kind::MotionHandled => 0,
            Kind::PageOpened => 4,
            Kind::LinkFollowed => 4 + LINK_ADDRESS,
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

/// A style sheet or a picture a page uses, by its address. Pictures are sent as
/// the files they are: only the page process decodes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageFile {
    pub address: String,
    pub bytes: Vec<u8>,
}

/// A page to show: its address, its bytes, its style sheets and its pictures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    pub address: String,
    pub html: Vec<u8>,
    pub style_sheets: Vec<PageFile>,
    pub images: Vec<PageFile>,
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

/// A key, by what it does rather than where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// The character the key gives without modifiers, in lower case.
    Character(char),
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Tab,
    Escape,
    Backspace,
    Insert,
    Delete,
}

impl Key {
    /// The named keys; each is sent as its place here, counted from 1. 0 is a
    /// character, which follows it.
    const NAMED: [Key; 14] = [
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::PageUp,
        Key::PageDown,
        Key::Home,
        Key::End,
        Key::Enter,
        Key::Tab,
        Key::Escape,
        Key::Backspace,
        Key::Insert,
        Key::Delete,
    ];

    fn numbers(self) -> (u8, u32) {
        match self {
            Key::Character(character) => (0, character.into()),
            named => {
                let place = Key::NAMED.iter().position(|&key| key == named);
                (place.map_or(0, |at| at as u8 + 1), 0)
            }
        }
    }

    fn from_numbers(name: u8, character: u32) -> Option<Key> {
        match (name, character) {
            (0, character) => char::from_u32(character).map(Key::Character),
            (name, 0) => Key::NAMED.get(usize::from(name) - 1).copied(),
            _ => None,
        }
    }
}

/// The modifier keys held down with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

/// From the browser to a page process. Positions and distances in the page
/// area are in CSS pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum ToPage {
    /// The page process's handle to read-only memory holding the fonts of
    /// [`FONT_FILES`], one after the other, and the length of each.
    Fonts {
        memory: u64,
        lengths: [u32; FONT_FILES.len()],
    },
    /// A page to open in place of the one before.
    Content {
        /// One more than the page before; [`ToBrowser::PageOpened`] repeats it.
        number: u32,
        /// How far down the page starts, in CSS pixels.
        scroll: f32,
        content: Content,
    },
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
    /// A key went down that is not one of the browser's shortcuts.
    Key {
        key: Key,
        modifiers: Modifiers,
    },
    /// Text typed; a separate message, as one key may type nothing or several
    /// characters and an input method types without keys.
    Text(String),
    /// The pointer moved in the page area. The browser merges moves and wheel
    /// turns until the last ones were answered with [`ToBrowser::MotionHandled`].
    PointerMoved {
        x: f32,
        y: f32,
    },
    /// Wheel turns, as how far down the page they ask to go.
    Wheel {
        y: f32,
    },
    /// The page area gained or lost the keyboard.
    Focus {
        gained: bool,
    },
    /// The pointer's main button went down, or came up, at this point.
    PointerButton {
        x: f32,
        y: f32,
        pressed: bool,
    },
    /// The page area is hidden: the page process gives up the latest size's
    /// memory and its own picture, and draws nothing until the next
    /// [`ToPage::Size`], which is sent when the page is shown again.
    Hidden,
    Close,
}

/// The engine's drawing limit: a picture that is not `complete` stopped at this
/// many steps (`own_engine::MAX_DRAWING_STEPS`; the page program's tests check
/// that they agree).
pub const MAX_DRAWING_STEPS: usize = 1_000_000;

/// A problem with the page, from the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    TooLarge = 1,
    BrokenStructure = 2,
}

/// From a page process to the browser.
#[derive(Clone, Debug, PartialEq)]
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
        /// The page's background (red, green, blue), shown around the picture
        /// while the page area is larger than it.
        background: [u8; 3],
    },
    Title(String),
    Notice(Notice),
    /// The answer to [`ToPage::Ping`] with this number.
    StillHere {
        number: u32,
    },
    /// The page is now scrolled this many CSS pixels down.
    Scrolled {
        y: f32,
    },
    /// The answer to one [`ToPage::PointerMoved`] or [`ToPage::Wheel`].
    MotionHandled,
    /// The page with this number is open: whatever follows is about it, and
    /// whatever came before about the page before.
    PageOpened {
        number: u32,
    },
    /// A link to this address was clicked. Only a request: the browser decides.
    LinkFollowed(String),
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

    /// The bytes of the next message to the page process. Text past
    /// [`MAX_TEXT`] is shortened at a character boundary.
    pub fn to_page(&mut self, message: &ToPage) -> Vec<u8> {
        let mut out = Vec::new();
        let kind = match message {
            ToPage::Fonts { memory, lengths } => {
                out.extend(memory.to_le_bytes());
                for length in lengths {
                    out.extend(length.to_le_bytes());
                }
                Kind::Fonts
            }
            ToPage::Content {
                number,
                scroll,
                content,
            } => {
                out.extend(number.to_le_bytes());
                out.extend(scroll.to_le_bytes());
                put_text(&mut out, &content.address);
                put_bytes(&mut out, &content.html);
                for files in [&content.style_sheets, &content.images] {
                    out.extend((files.len() as u32).to_le_bytes());
                    for file in files {
                        put_text(&mut out, &file.address);
                        put_bytes(&mut out, &file.bytes);
                    }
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
            ToPage::Key { key, modifiers } => {
                let (name, character) = key.numbers();
                out.push(name);
                out.extend(character.to_le_bytes());
                out.push(
                    u8::from(modifiers.shift)
                        | u8::from(modifiers.control) << 1
                        | u8::from(modifiers.alt) << 2,
                );
                Kind::Key
            }
            ToPage::Text(text) => {
                put_text(&mut out, shortened(text, MAX_TEXT));
                Kind::Text
            }
            ToPage::PointerMoved { x, y } => {
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
                Kind::PointerMoved
            }
            ToPage::Wheel { y } => {
                out.extend(y.to_le_bytes());
                Kind::Wheel
            }
            ToPage::Focus { gained } => {
                out.push(u8::from(*gained));
                Kind::Focus
            }
            ToPage::PointerButton { x, y, pressed } => {
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
                out.push(u8::from(*pressed));
                Kind::PointerButton
            }
            ToPage::Hidden => Kind::Hidden,
            ToPage::Close => Kind::Close,
        };
        self.frame(kind, out)
    }

    /// The bytes of the next message to the browser. A title past
    /// [`MAX_TITLE`] and an address past [`MAX_ADDRESS`] are shortened at a
    /// character boundary, the address to one that is still too long.
    pub fn to_browser(&mut self, message: &ToBrowser) -> Vec<u8> {
        let mut out = Vec::new();
        let kind = match message {
            ToBrowser::Started { refused } => {
                out.extend(refused.to_le_bytes());
                Kind::Started
            }
            ToBrowser::Picture {
                size,
                complete,
                background,
            } => {
                out.extend(size.to_le_bytes());
                out.push(u8::from(*complete));
                out.extend(background);
                Kind::Picture
            }
            ToBrowser::Title(title) => {
                put_text(&mut out, shortened(title, MAX_TITLE));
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
            ToBrowser::Scrolled { y } => {
                out.extend(y.to_le_bytes());
                Kind::Scrolled
            }
            ToBrowser::MotionHandled => Kind::MotionHandled,
            ToBrowser::PageOpened { number } => {
                out.extend(number.to_le_bytes());
                Kind::PageOpened
            }
            ToBrowser::LinkFollowed(address) => {
                put_text(&mut out, shortened(address, LINK_ADDRESS));
                Kind::LinkFollowed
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

/// The start of `text` that fits in `limit` bytes, whole characters only.
fn shortened(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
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

    fn flag(&mut self) -> Result<bool, Refused> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Refused::BadValue),
        }
    }

    /// A position or distance: never infinite or not a number.
    fn length(&mut self) -> Result<f32, Refused> {
        let value = f32::from_bits(self.word()?);
        value.is_finite().then_some(value).ok_or(Refused::BadValue)
    }

    /// How far down a page is scrolled: never above its top.
    fn scroll(&mut self) -> Result<f32, Refused> {
        self.length()
            .and_then(|y| (y >= 0.0).then_some(y).ok_or(Refused::BadValue))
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

    /// At most `limit` files with their addresses.
    fn files(&mut self, limit: usize) -> Result<Vec<PageFile>, Refused> {
        let count = self.word()? as usize;
        if count > limit {
            return Err(Refused::BadValue);
        }
        let mut files = Vec::with_capacity(count);
        for _ in 0..count {
            files.push(PageFile {
                address: self.text(MAX_ADDRESS)?,
                bytes: self.bytes()?.to_vec(),
            });
        }
        Ok(files)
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
            lengths: {
                let mut lengths = [0; FONT_FILES.len()];
                for length in &mut lengths {
                    *length = fields.word()?;
                }
                lengths
            },
        },
        Kind::Content => {
            let number = fields.word()?;
            let scroll = fields.scroll()?;
            let address = fields.text(MAX_ADDRESS)?;
            let html = fields.bytes()?.to_vec();
            let style_sheets = fields.files(MAX_STYLE_SHEETS)?;
            let images = fields.files(MAX_IMAGES)?;
            ToPage::Content {
                number,
                scroll,
                content: Content {
                    address,
                    html,
                    style_sheets,
                    images,
                },
            }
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
        Kind::Key => {
            let key = Key::from_numbers(fields.byte()?, fields.word()?).ok_or(Refused::BadValue)?;
            let held = fields.byte()?;
            if held > 0b111 {
                return Err(Refused::BadValue);
            }
            ToPage::Key {
                key,
                modifiers: Modifiers {
                    shift: held & 1 != 0,
                    control: held & 2 != 0,
                    alt: held & 4 != 0,
                },
            }
        }
        Kind::Text => ToPage::Text(fields.text(MAX_TEXT)?),
        Kind::PointerMoved => ToPage::PointerMoved {
            x: fields.length()?,
            y: fields.length()?,
        },
        Kind::Wheel => ToPage::Wheel {
            y: fields.length()?,
        },
        Kind::Focus => ToPage::Focus {
            gained: fields.flag()?,
        },
        Kind::PointerButton => ToPage::PointerButton {
            x: fields.length()?,
            y: fields.length()?,
            pressed: fields.flag()?,
        },
        Kind::Hidden => ToPage::Hidden,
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
            complete: fields.flag()?,
            background: [fields.byte()?, fields.byte()?, fields.byte()?],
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
        Kind::Scrolled => ToBrowser::Scrolled {
            y: fields.scroll()?,
        },
        Kind::MotionHandled => ToBrowser::MotionHandled,
        Kind::PageOpened => ToBrowser::PageOpened {
            number: fields.word()?,
        },
        Kind::LinkFollowed => ToBrowser::LinkFollowed(fields.text(LINK_ADDRESS)?),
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
            style_sheets: vec![PageFile {
                address: "rust-browser:test/start.css".into(),
                bytes: b"p { color: green }".to_vec(),
            }],
            images: vec![PageFile {
                address: "rust-browser:test/start.png".into(),
                bytes: vec![0x89, b'P', b'N', b'G', 0, 0xFF],
            }],
        }
    }

    fn opening(content: Content) -> ToPage {
        ToPage::Content {
            number: 3,
            scroll: 120.5,
            content,
        }
    }

    fn key(key: Key, control: bool) -> ToPage {
        ToPage::Key {
            key,
            modifiers: Modifiers {
                shift: true,
                control,
                alt: false,
            },
        }
    }

    fn button(pressed: bool) -> ToPage {
        ToPage::PointerButton {
            x: -2.5,
            y: 40.0,
            pressed,
        }
    }

    fn every_message_to_the_page() -> Vec<ToPage> {
        vec![
            ToPage::Fonts {
                memory: 0x1234_5678_9abc,
                lengths: std::array::from_fn(|at| at as u32 + 1),
            },
            opening(content()),
            ToPage::Size(Size {
                number: 7,
                width: 1200,
                height: 820,
                scale: 1.25,
                buffer: 0x404,
            }),
            ToPage::BufferBack { size: 7 },
            ToPage::Ping { number: 12 },
            key(Key::Character('é'), false),
            key(Key::PageDown, true),
            ToPage::Text("ñ 漢字 🦀".into()),
            ToPage::PointerMoved { x: 12.5, y: 0.0 },
            ToPage::Wheel { y: -100.0 },
            ToPage::Focus { gained: true },
            ToPage::Focus { gained: false },
            button(true),
            button(false),
            ToPage::Hidden,
            ToPage::Close,
        ]
    }

    fn every_message_to_the_browser() -> Vec<ToBrowser> {
        vec![
            ToBrowser::Started { refused: 5 },
            ToBrowser::Picture {
                size: 3,
                complete: true,
                background: [1, 2, 3],
            },
            ToBrowser::Picture {
                size: 4,
                complete: false,
                background: [255; 3],
            },
            ToBrowser::Title("Début ünïcode".into()),
            ToBrowser::Notice(Notice::TooLarge),
            ToBrowser::Notice(Notice::BrokenStructure),
            ToBrowser::StillHere { number: 12 },
            ToBrowser::Scrolled { y: 1234.5 },
            ToBrowser::MotionHandled,
            ToBrowser::PageOpened { number: 3 },
            ToBrowser::LinkFollowed("rust-browser:test/boxes".into()),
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
            background: [0; 3],
        };
        assert_eq!(
            refused(read_changed(&picture, |b| {
                set_word(b, 16, 7);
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
            background: [0; 3],
        };
        assert_eq!(
            refused(read_changed(&picture, |b| b[HEADER + 4] = 2)),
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

    /// One message to the page process, changed by `change`, read by a fresh reader.
    fn read_input(message: &ToPage, change: impl FnOnce(&mut Vec<u8>)) -> Result<ToPage, Refused> {
        let mut bytes = Writer::new(9).to_page(message);
        change(&mut bytes);
        match Reader::new(9).from_browser(&mut bytes.as_slice()) {
            Ok(message) => Ok(message),
            Err(ReadError::Refused(refused)) => Err(refused),
            Err(error) => panic!("{error:?}"),
        }
    }

    #[test]
    fn a_key_must_be_one_that_exists_with_modifiers_that_exist() {
        for named in Key::NAMED {
            assert_eq!(read_input(&key(named, true), |_| {}), Ok(key(named, true)));
        }
        let down = key(Key::Down, false);
        let letter = key(Key::Character('a'), false);
        for (message, at, value) in [
            // A name past the last, and a named key that also has a character.
            (&down, HEADER, 15),
            (&down, HEADER + 1, b'a'),
            // Not a character: past the last one.
            (&letter, HEADER + 4, 1),
            // A fourth modifier.
            (&letter, HEADER + 5, 8),
        ] {
            assert_eq!(
                read_input(message, |b| b[at] = value),
                Err(Refused::BadValue),
                "{message:?}"
            );
        }
    }

    #[test]
    fn typed_text_is_utf8_and_length_limited() {
        let text = ToPage::Text("tea".into());
        assert_eq!(
            read_input(&text, |b| *b.last_mut().unwrap() = 0xFF),
            Err(Refused::BadText)
        );
        assert_eq!(
            read_input(&text, |b| set_word(b, 16, 5 + MAX_TEXT as u32)),
            Err(Refused::TooLong)
        );
        let Ok(ToPage::Text(read)) = read_input(&ToPage::Text("é".repeat(MAX_TEXT)), |_| {})
        else {
            panic!("long text was refused")
        };
        assert_eq!(read, "é".repeat(MAX_TEXT / 2));
    }

    #[test]
    fn positions_are_numbers_and_flags_are_flags() {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for message in [
                ToPage::Wheel { y: value },
                ToPage::PointerMoved { x: value, y: 0.0 },
                ToPage::PointerMoved { x: 0.0, y: value },
                ToPage::PointerButton {
                    x: value,
                    y: 0.0,
                    pressed: true,
                },
                ToPage::Content {
                    number: 1,
                    scroll: value,
                    content: content(),
                },
            ] {
                assert_eq!(read_input(&message, |_| {}), Err(Refused::BadValue));
            }
            let scrolled = ToBrowser::Scrolled { y: value };
            assert_eq!(refused(read_changed(&scrolled, |_| {})), Refused::BadValue);
        }
        let above = ToBrowser::Scrolled { y: -1.0 };
        assert_eq!(refused(read_changed(&above, |_| {})), Refused::BadValue);
        let above = ToPage::Content {
            number: 1,
            scroll: -1.0,
            content: content(),
        };
        assert_eq!(read_input(&above, |_| {}), Err(Refused::BadValue));
        assert_eq!(
            read_input(&button(true), |b| b[HEADER + 8] = 2),
            Err(Refused::BadValue)
        );
        let focus = ToPage::Focus { gained: true };
        assert_eq!(
            read_input(&focus, |b| b[HEADER] = 2),
            Err(Refused::BadValue)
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
    fn a_links_address_is_utf8_and_length_limited() {
        let link = |address: String| ToBrowser::LinkFollowed(address);
        assert_eq!(
            refused(read_changed(&link("a:b".into()), |b| {
                *b.last_mut().unwrap() = 0xFF
            })),
            Refused::BadText
        );
        assert_eq!(
            refused(read_changed(&link("a:b".into()), |b| {
                set_word(b, 16, 5 + LINK_ADDRESS as u32)
            })),
            Refused::TooLong
        );
        // The longest address arrives whole; a longer one is still too long, also
        // when a character has to be left out whole.
        let longest = link("a".repeat(MAX_ADDRESS));
        assert_eq!(read_changed(&longest, |_| {}).unwrap(), longest);
        for letter in ["a", "é", "€", "😀"] {
            for before in 0..letter.len() {
                let long = "a".repeat(before) + &letter.repeat(2 * MAX_ADDRESS);
                let read = read_changed(&link(long), |_| {}).unwrap();
                let ToBrowser::LinkFollowed(read) = read else {
                    panic!("{read:?}")
                };
                assert!((MAX_ADDRESS + 1..=LINK_ADDRESS).contains(&read.len()));
            }
        }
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
    fn too_many_style_sheets_or_pictures_are_refused() {
        let read = |sheets: usize, images: usize| {
            let mut content = content();
            content.style_sheets = vec![content.style_sheets[0].clone(); sheets];
            content.images = vec![content.images[0].clone(); images];
            let bytes = Writer::new(1).to_page(&opening(content));
            Reader::new(1).from_browser(&mut bytes.as_slice())
        };
        assert!(read(MAX_STYLE_SHEETS, MAX_IMAGES).is_ok());
        for (sheets, images) in [(MAX_STYLE_SHEETS + 1, 0), (0, MAX_IMAGES + 1)] {
            let result = read(sheets, images);
            assert!(matches!(result, Err(ReadError::Refused(Refused::BadValue))));
        }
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
