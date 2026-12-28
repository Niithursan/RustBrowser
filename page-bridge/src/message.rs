//! The messages between the browser and a page process, in the format that all
//! locked-down processes share (`frame.rs`), with its checks.
//!
//! Nothing a page process sends carries a handle, a file name or a memory size
//! for the browser to use: pictures go into memory the browser made, at the
//! size the browser chose.
//!
//! A page arrives in pieces: its start ([`ToPage::Open`]), its contents and their end.
//! The page process asks for each style sheet and picture ([`ToBrowser::Wanted`]) and is
//! told what came of it ([`ToPage::File`]), then says that the page can be shown and that
//! it is complete.

use crate::frame::{Fields, MessageKind, Numbered, put_bytes, put_text};
pub use crate::frame::{HEADER, ReadError, Refused, VERSION, send};
pub use request_rules::FileKind;
use std::io::Read;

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

/// The most contents of a page or a file in one message, in bytes.
pub const MAX_PIECE: usize = 64 << 10;
/// The longest name of an encoding, in bytes. The browser shortens longer ones, which
/// name none that exists.
pub const MAX_ENCODING: usize = 64;
/// The longest address of a page, a style sheet, a picture or a followed link,
/// in bytes.
pub const MAX_ADDRESS: usize = 8192;
/// What a page process sends of a link's longer address: too much for the browser
/// to take it for a whole one, which it could open.
const LINK_ADDRESS: usize = MAX_ADDRESS + 4;
/// The longest text the browser takes to the clipboard, in bytes (`own_engine::MAX_COPIED`;
/// the page program's tests check that they agree).
pub const MAX_COPIED: usize = 8 << 20;
/// The most of it in one message, about as long as the longest others.
pub const COPIED_PIECE: usize = 8 << 10;
/// The longest words to look for in a page, in bytes: longer ones are cut. A page process
/// takes them all (`own_engine::MOST_LOOKED_FOR` letters).
pub const MAX_FIND: usize = 4000;
/// The most matches that are counted (`own_engine::MOST_FOUND`; the page program's tests
/// check that they agree).
pub const MOST_FOUND: u32 = 1000;
/// The longest marked line that the find bar takes, in bytes (`own_engine::LONGEST_LINE`,
/// checked in the same way).
pub const MARKED_LINE: usize = 200;
/// The most files one page asks for (`own_engine::MOST_FILES`; the page program's tests
/// check that they agree).
pub const MAX_FILES: usize = 4096;
/// The longest title a page process sends, in bytes. It shortens longer ones.
pub const MAX_TITLE: usize = 2048;
/// The longest text one "text typed" message carries, in bytes. The browser
/// shortens longer text.
pub const MAX_TEXT: usize = 4096;

/// The most room an address and a [`Sent`] take: both texts with their lengths, whether
/// there is an encoding, and whether the contents are packed.
const ADDRESS_AND_SENT: usize = 4 + MAX_ADDRESS + 5 + MAX_ENCODING + 1;

/// What kind a message is. The number is what is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fonts = 1,
    Open = 2,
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
    Contents = 14,
    End = 15,
    SheetStart = 16,
    FileContents = 17,
    FileWhole = 18,
    FileMissing = 19,
    Stopped = 20,
    DropBefore = 21,
    GoBack = 22,
    BrokeOff = 23,
    MenuAsked = 24,
    CopyAsked = 25,
    MarkedLineAsked = 26,
    Find = 27,
    FindNext = 28,
    FindClosed = 29,
    GoTo = 30,
    Started = 101,
    Picture = 102,
    Title = 103,
    Notice = 104,
    StillHere = 105,
    Scrolled = 106,
    MotionHandled = 107,
    PageOpened = 108,
    LinkFollowed = 109,
    Wanted = 110,
    Ready = 111,
    Complete = 112,
    NoText = 113,
    BeforeGone = 114,
    StyleSheetMissing = 115,
    MenuAt = 116,
    CopiedText = 117,
    CopyEnd = 118,
    MarkedLine = 119,
    Found = 120,
    Forwards = 121,
}

impl Kind {
    const ALL: [Kind; 51] = [
        Kind::Fonts,
        Kind::Open,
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
        Kind::Contents,
        Kind::End,
        Kind::SheetStart,
        Kind::FileContents,
        Kind::FileWhole,
        Kind::FileMissing,
        Kind::Stopped,
        Kind::DropBefore,
        Kind::GoBack,
        Kind::BrokeOff,
        Kind::MenuAsked,
        Kind::CopyAsked,
        Kind::MarkedLineAsked,
        Kind::Find,
        Kind::FindNext,
        Kind::FindClosed,
        Kind::GoTo,
        Kind::Started,
        Kind::Picture,
        Kind::Title,
        Kind::Notice,
        Kind::StillHere,
        Kind::Scrolled,
        Kind::MotionHandled,
        Kind::PageOpened,
        Kind::LinkFollowed,
        Kind::Wanted,
        Kind::Ready,
        Kind::Complete,
        Kind::NoText,
        Kind::BeforeGone,
        Kind::StyleSheetMissing,
        Kind::MenuAt,
        Kind::CopiedText,
        Kind::CopyEnd,
        Kind::MarkedLine,
        Kind::Found,
        Kind::Forwards,
    ];

    /// The longest contents of any message to the browser.
    #[cfg(all(test, windows))]
    pub(crate) fn longest_to_browser() -> usize {
        let to_browser = Kind::ALL.into_iter().filter(|kind| !kind.is_from_browser());
        to_browser.map(Kind::limit).max().unwrap_or(0)
    }
}

impl MessageKind for Kind {
    const MAGIC: u32 = u32::from_le_bytes(*b"RBpg");

    fn number(self) -> u16 {
        self as u16
    }

    fn from_number(number: u16) -> Option<Kind> {
        Kind::ALL.into_iter().find(|&kind| kind as u16 == number)
    }

    fn is_from_browser(self) -> bool {
        (self as u16) < 100
    }

    fn limit(self) -> usize {
        match self {
            Kind::Fonts => 8 + 4 * FONT_FILES.len(),
            // A page number, whether the page before is kept, whether this one was left and
            // where it was scrolled to, and how it was sent.
            Kind::Open => 14 + ADDRESS_AND_SENT,
            Kind::Size => 28,
            Kind::BufferBack => 4,
            Kind::Close => 0,
            Kind::Ping => 4,
            Kind::Key => 6,
            Kind::Text => 4 + MAX_TEXT,
            Kind::PointerMoved => 9,
            Kind::Wheel => 8,
            Kind::Focus => 1,
            Kind::PointerButton => 10,
            Kind::Hidden => 0,
            Kind::Contents => 4 + MAX_PIECE,
            Kind::End => 0,
            Kind::SheetStart => 4 + ADDRESS_AND_SENT,
            Kind::FileContents => 8 + MAX_PIECE,
            Kind::FileWhole | Kind::FileMissing | Kind::GoBack => 4,
            Kind::Stopped | Kind::DropBefore | Kind::BrokeOff => 0,
            Kind::MenuAsked => 12,
            Kind::CopyAsked | Kind::MarkedLineAsked => 4,
            Kind::Find => 8 + MAX_FIND,
            Kind::FindNext => 5,
            Kind::FindClosed => 0,
            // Its number, whether it was left and where it was scrolled to, and the address.
            Kind::GoTo => 17 + MAX_ADDRESS,
            Kind::Started => 4,
            Kind::Picture => 8,
            Kind::Title => 4 + MAX_TITLE,
            Kind::Notice => 1,
            Kind::StillHere => 4,
            Kind::Scrolled => 12,
            Kind::MotionHandled => 0,
            Kind::PageOpened => 4,
            // How it opens, and its address.
            Kind::LinkFollowed => 5 + LINK_ADDRESS,
            // A file's number, what it is for, and its address.
            Kind::Wanted => 9 + MAX_ADDRESS,
            Kind::Ready | Kind::Complete | Kind::NoText | Kind::BeforeGone => 0,
            Kind::StyleSheetMissing => 5,
            // A question's number, whether it is on marked text, whether there is a link, and
            // its address.
            Kind::MenuAt => 10 + LINK_ADDRESS,
            Kind::CopiedText => 8 + COPIED_PIECE,
            Kind::CopyEnd => 5,
            Kind::MarkedLine => 8 + MARKED_LINE,
            Kind::Found => 13,
            Kind::Forwards => 4 + MAX_ADDRESS,
        }
    }
}

/// How a server sent a page or style sheet. Only the page process unpacks and decodes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// The encoding the server declared.
    pub encoding: Option<String>,
    /// Whether the contents are packed with gzip.
    pub gzip: bool,
}

/// How a page starts, before its contents.
#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    /// The address it came from in the end.
    pub address: String,
    pub sent: Sent,
    /// How far to the right and down the page was left, in CSS pixels. One that is new
    /// starts at its top, or at the section that its address names.
    pub scroll: Option<[f32; 2]>,
}

/// What a page process is told of a file it asked for, in this order. Pictures are sent
/// as the files they are: only the page process decodes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilePart {
    /// Comes first of a style sheet, with the address it came from in the end. A picture
    /// starts with its contents.
    StyleSheet { address: String, sent: Sent },
    /// The next piece of it, at most [`MAX_PIECE`] in one message.
    Contents(Vec<u8>),
    /// That was all of it.
    Whole,
    /// It could not be loaded, and what came of it already is of no use. The page process
    /// is not told why.
    Missing,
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
    /// How wide the page's scrollbars are, in screen pixels.
    pub scrollbar: u32,
    /// The page process's handle to memory of `width * height * 4` bytes, or [`KEPT`].
    pub buffer: u64,
}

/// In place of a handle: the picture of a new size goes into the memory of the size before,
/// which is large enough for it.
pub const KEPT: u64 = 0;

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

/// How the pointer's main button went down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    /// For how many times there in a short time: 1 to [`Press::MOST_CLICKS`].
    pub clicks: u8,
    /// Shift was held.
    pub shift: bool,
}

impl Press {
    /// More clicks do what this many do.
    pub const MOST_CLICKS: u8 = 3;
}

/// What a button of the pointer did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// The main button went down.
    Down(Press),
    /// It came up. With Ctrl held (`control`) a link opens [`Opens::Behind`].
    Up {
        control: bool,
    },
    MiddleDown,
    MiddleUp,
}

impl Button {
    /// Whether it ends a click, which may follow a link.
    pub fn ends_click(self) -> bool {
        matches!(self, Button::Up { .. } | Button::MiddleUp)
    }

    /// Whether a link followed with that click opens [`Opens::Behind`], and no other does.
    pub fn opens_behind(self) -> bool {
        matches!(self, Button::Up { control: true } | Button::MiddleUp)
    }

    /// The numbers it is sent as.
    fn numbers(self) -> (u8, bool) {
        match self {
            Button::Up { control } => (0, control),
            Button::Down(Press { clicks, shift }) => (clicks, shift),
            Button::MiddleDown => (4, false),
            Button::MiddleUp => (5, false),
        }
    }

    fn from_numbers(what: u8, held: bool) -> Option<Button> {
        Some(match (what, held) {
            (0, control) => Button::Up { control },
            (clicks @ 1..=Press::MOST_CLICKS, shift) => Button::Down(Press { clicks, shift }),
            (4, false) => Button::MiddleDown,
            (5, false) => Button::MiddleUp,
            _ => return None,
        })
    }
}

/// Where a clicked link asks to be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opens {
    /// In place of the page it is on.
    Here = 1,
    /// In a new tab that is shown at once: the page wants a window of its own for it.
    InFront = 2,
    /// In a new tab, while this page goes on being shown: the person asked for that.
    Behind = 3,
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
    /// A page to open in place of the one before. Everything about a page or its files
    /// that follows is about this one.
    Open {
        /// One more than the page before; [`ToBrowser::PageOpened`] repeats it.
        number: u32,
        /// The page shown until now stays, and is drawn, until [`ToPage::DropBefore`]. If
        /// one is kept already, it is that one, and the page before this one never showed.
        keeps_before: bool,
        opening: Opening,
    },
    /// The next piece of the page's contents, at most [`MAX_PIECE`].
    Contents(Vec<u8>),
    /// That was all of the page's contents.
    End,
    /// What came of the file that the page asked for with this number.
    File {
        number: u32,
        part: FilePart,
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
        /// The main button is down, and went down in the page area.
        held: bool,
    },
    /// Wheel turns, as how far to the right and down they ask to go: the page, or a box of it
    /// where the pointer is.
    Wheel {
        x: f32,
        y: f32,
    },
    /// The page area gained or lost the keyboard.
    Focus {
        gained: bool,
    },
    /// A button of the pointer went down or came up at this point.
    PointerButton {
        x: f32,
        y: f32,
        button: Button,
    },
    /// The person asked for the menu of what is at this point: answered with
    /// [`ToBrowser::MenuAt`] and the same number. What is marked elsewhere no longer is.
    MenuAsked {
        number: u32,
        x: f32,
        y: f32,
    },
    /// The person asked to copy what is marked: answered with its text in pieces
    /// ([`ToBrowser::CopiedText`]) and [`ToBrowser::CopyEnd`], all with the same number.
    CopyAsked {
        number: u32,
    },
    /// The find bar opens: answered with [`ToBrowser::MarkedLine`], to look for that.
    MarkedLineAsked {
        number: u32,
    },
    /// The person looks for these words, at most [`MAX_FIND`] bytes. Answered with
    /// [`ToBrowser::Found`], as is [`ToPage::FindNext`].
    Find {
        number: u32,
        words: String,
    },
    /// On to the next match, or back to the one before.
    FindNext {
        number: u32,
        forward: bool,
    },
    /// The find bar was closed: the page process forgets the words.
    FindClosed,
    /// The latest page goes to another part of itself, without loading anything: to what
    /// its address names, or back to `scroll`. It is answered with
    /// [`ToBrowser::Scrolled`], also if the page stays where it is.
    GoTo {
        number: u32,
        address: String,
        scroll: Option<[f32; 2]>,
    },
    /// The page area is hidden: the page process gives up the latest size's
    /// memory and its own picture, and draws nothing until the next
    /// [`ToPage::Size`], which is sent when the page is shown again.
    Hidden,
    /// The person stopped the page, of which nothing more comes, before it showed: if it
    /// turns out to have no text, it is not shown but answered with [`ToBrowser::NoText`].
    Stopped,
    /// The page's contents end too early, which [`ToPage::End`] follows: if what came of them
    /// has no text, the page is not shown but answered with [`ToBrowser::NoText`].
    BrokeOff,
    /// The browser shows the page, so the page before is not needed any more.
    DropBefore,
    /// The latest page is of no use any more, whether or not it is ready: the page before
    /// takes its place, under this number, which [`ToBrowser::PageOpened`] repeats.
    GoBack {
        number: u32,
    },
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
    /// The page is packed, and was damaged or cut off on its way.
    Incomplete = 3,
    /// Some files are missing because the page uses more than it may.
    FilesLeftOut = 4,
}

/// Why a page cannot use a style sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetProblem {
    /// The browser said so, or was not asked because no page may have it.
    Missing = 1,
    /// It is packed, and was damaged or cut off on its way.
    Damaged = 2,
    /// Unpacked it is larger than one may be.
    TooLarge = 3,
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
    /// The page is now scrolled this many CSS pixels to the right and down. `after` is the
    /// number of the latest [`ToPage::GoTo`] handled, 0 before the first.
    Scrolled {
        after: u32,
        x: f32,
        y: f32,
    },
    /// The answer to one [`ToPage::PointerMoved`] or [`ToPage::Wheel`].
    MotionHandled,
    /// The page with this number is open: whatever follows is about it, but for pictures
    /// before [`ToBrowser::Ready`], which are of the page before. Whatever came earlier is
    /// about the page before.
    PageOpened {
        number: u32,
    },
    /// A link to this address was clicked. Only a request: the browser decides.
    LinkFollowed {
        address: String,
        opens: Opens,
    },
    /// The page needs the file at this address. Only a request, too. A page numbers its
    /// files from 1 on.
    Wanted {
        number: u32,
        kind: FileKind,
        address: String,
    },
    /// The page can be shown for the first time; its pictures follow.
    Ready,
    /// The page has all its contents and files, but for those that are missing, and drew a
    /// picture with them if it has a page area.
    Complete,
    /// The page was stopped ([`ToPage::Stopped`]) or broke off and has no text, so it is gone:
    /// whatever follows is about the page before, if that was kept.
    NoText,
    /// The page before was given up to make room for the latest: there is no way back to it.
    BeforeGone,
    /// The page does without this style sheet, named at its top. The number is the one it was
    /// wanted with, or 0 if the browser was not asked for it.
    StyleSheetMissing {
        number: u32,
        problem: SheetProblem,
    },
    /// The page would go to this address by itself. It says so once, and goes nowhere: the
    /// browser asks the person.
    Forwards {
        address: String,
    },
    /// The answer to [`ToPage::MenuAsked`] with this number: whether that point is on marked
    /// text, and where the link there leads, if there is one.
    MenuAt {
        number: u32,
        marked: bool,
        link: Option<String>,
    },
    /// The next piece of the text asked for with [`ToPage::CopyAsked`] and this number, at
    /// most [`COPIED_PIECE`] bytes and never empty.
    CopiedText {
        number: u32,
        text: String,
    },
    /// That was all of it, which is nothing if nothing is marked. If it is not `whole` it is
    /// longer than [`MAX_COPIED`] and no piece of it was sent.
    CopyEnd {
        number: u32,
        whole: bool,
    },
    /// The answer to [`ToPage::MarkedLineAsked`] with this number: what is marked, if that is
    /// a short text in one line, or else nothing.
    MarkedLine {
        number: u32,
        text: String,
    },
    /// How often the words looked for are in what there is of the page. The answer to the
    /// question with this number, and again when it changes because more of the page came.
    Found {
        number: u32,
        found: Found,
    },
}

/// How often words were found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Which of them is the current match, counted from 1, or 0 if there is none or it
    /// comes after those that are counted.
    pub current: u32,
    /// At most [`MOST_FOUND`].
    pub count: u32,
    /// There are more than that.
    pub more: bool,
}

impl Found {
    fn is_possible(self) -> bool {
        let is_full = self.count == MOST_FOUND;
        self.count <= MOST_FOUND && self.current <= self.count && (is_full || !self.more)
    }
}

/// Writes messages from one side, numbering them.
#[derive(Debug)]
pub struct Writer(Numbered<Kind>);

impl Writer {
    pub fn new(process: u32) -> Writer {
        Writer(Numbered::new(process))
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
            ToPage::Open {
                number,
                keeps_before,
                opening,
            } => {
                out.extend(number.to_le_bytes());
                out.push(u8::from(*keeps_before));
                put_scroll(&mut out, opening.scroll);
                put_text(&mut out, &opening.address);
                put_sent(&mut out, &opening.sent);
                Kind::Open
            }
            ToPage::Contents(bytes) => {
                put_bytes(&mut out, bytes);
                Kind::Contents
            }
            ToPage::End => Kind::End,
            ToPage::File { number, part } => {
                out.extend(number.to_le_bytes());
                match part {
                    FilePart::StyleSheet { address, sent } => {
                        put_text(&mut out, address);
                        put_sent(&mut out, sent);
                        Kind::SheetStart
                    }
                    FilePart::Contents(bytes) => {
                        put_bytes(&mut out, bytes);
                        Kind::FileContents
                    }
                    FilePart::Whole => Kind::FileWhole,
                    FilePart::Missing => Kind::FileMissing,
                }
            }
            ToPage::Size(size) => {
                out.extend(size.number.to_le_bytes());
                out.extend(size.width.to_le_bytes());
                out.extend(size.height.to_le_bytes());
                out.extend(size.scale.to_le_bytes());
                out.extend(size.scrollbar.to_le_bytes());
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
            ToPage::PointerMoved { x, y, held } => {
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
                out.push(u8::from(*held));
                Kind::PointerMoved
            }
            ToPage::Wheel { x, y } => {
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
                Kind::Wheel
            }
            ToPage::Focus { gained } => {
                out.push(u8::from(*gained));
                Kind::Focus
            }
            ToPage::PointerButton { x, y, button } => {
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
                let (what, held) = button.numbers();
                out.push(what);
                out.push(u8::from(held));
                Kind::PointerButton
            }
            ToPage::MenuAsked { number, x, y } => {
                out.extend(number.to_le_bytes());
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
                Kind::MenuAsked
            }
            ToPage::CopyAsked { number } => {
                out.extend(number.to_le_bytes());
                Kind::CopyAsked
            }
            ToPage::MarkedLineAsked { number } => {
                out.extend(number.to_le_bytes());
                Kind::MarkedLineAsked
            }
            ToPage::Find { number, words } => {
                out.extend(number.to_le_bytes());
                put_text(&mut out, shortened(words, MAX_FIND));
                Kind::Find
            }
            ToPage::FindNext { number, forward } => {
                out.extend(number.to_le_bytes());
                out.push(u8::from(*forward));
                Kind::FindNext
            }
            ToPage::FindClosed => Kind::FindClosed,
            ToPage::GoTo {
                number,
                address,
                scroll,
            } => {
                out.extend(number.to_le_bytes());
                put_scroll(&mut out, *scroll);
                put_text(&mut out, address);
                Kind::GoTo
            }
            ToPage::Hidden => Kind::Hidden,
            ToPage::Stopped => Kind::Stopped,
            ToPage::BrokeOff => Kind::BrokeOff,
            ToPage::DropBefore => Kind::DropBefore,
            ToPage::GoBack { number } => {
                out.extend(number.to_le_bytes());
                Kind::GoBack
            }
            ToPage::Close => Kind::Close,
        };
        self.0.write(kind, &out)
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
            ToBrowser::Scrolled { after, x, y } => {
                out.extend(after.to_le_bytes());
                out.extend(x.to_le_bytes());
                out.extend(y.to_le_bytes());
                Kind::Scrolled
            }
            ToBrowser::MotionHandled => Kind::MotionHandled,
            ToBrowser::PageOpened { number } => {
                out.extend(number.to_le_bytes());
                Kind::PageOpened
            }
            ToBrowser::LinkFollowed { address, opens } => {
                out.push(*opens as u8);
                put_text(&mut out, shortened(address, LINK_ADDRESS));
                Kind::LinkFollowed
            }
            ToBrowser::Wanted {
                number,
                kind,
                address,
            } => {
                out.extend(number.to_le_bytes());
                out.push(match kind {
                    FileKind::StyleSheet => 1,
                    FileKind::Picture => 2,
                });
                put_text(&mut out, address);
                Kind::Wanted
            }
            ToBrowser::Ready => Kind::Ready,
            ToBrowser::Complete => Kind::Complete,
            ToBrowser::NoText => Kind::NoText,
            ToBrowser::BeforeGone => Kind::BeforeGone,
            ToBrowser::StyleSheetMissing { number, problem } => {
                out.extend(number.to_le_bytes());
                out.push(*problem as u8);
                Kind::StyleSheetMissing
            }
            ToBrowser::Forwards { address } => {
                put_text(&mut out, address);
                Kind::Forwards
            }
            ToBrowser::MenuAt {
                number,
                marked,
                link,
            } => {
                out.extend(number.to_le_bytes());
                out.push(u8::from(*marked));
                out.push(u8::from(link.is_some()));
                if let Some(address) = link {
                    put_text(&mut out, shortened(address, LINK_ADDRESS));
                }
                Kind::MenuAt
            }
            ToBrowser::CopiedText { number, text } => {
                out.extend(number.to_le_bytes());
                put_text(&mut out, shortened(text, COPIED_PIECE));
                Kind::CopiedText
            }
            ToBrowser::CopyEnd { number, whole } => {
                out.extend(number.to_le_bytes());
                out.push(u8::from(*whole));
                Kind::CopyEnd
            }
            ToBrowser::MarkedLine { number, text } => {
                out.extend(number.to_le_bytes());
                put_text(&mut out, shortened(text, MARKED_LINE));
                Kind::MarkedLine
            }
            ToBrowser::Found { number, found } => {
                for word in [*number, found.current, found.count] {
                    out.extend(word.to_le_bytes());
                }
                out.push(u8::from(found.more));
                Kind::Found
            }
        };
        self.0.write(kind, &out)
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
        self.0.write(Kind::Title, &out)
    }

    /// A piece of text to copy that is not UTF-8.
    pub fn copied_not_utf8(&mut self, number: u32) -> Vec<u8> {
        let mut out = number.to_le_bytes().to_vec();
        put_bytes(&mut out, &[b'T', 0xFF, 0xFE]);
        self.0.write(Kind::CopiedText, &out)
    }

    /// Skips a message number, so the next message arrives out of order.
    pub fn skip(&mut self) {
        self.0.skip();
    }
}

/// Reads and checks the messages from the other side, in order.
#[derive(Debug)]
pub struct Reader(Numbered<Kind>);

impl Reader {
    pub fn new(process: u32) -> Reader {
        Reader(Numbered::new(process))
    }

    /// Reads the next message from the browser.
    pub fn from_browser(&mut self, input: &mut impl Read) -> Result<ToPage, ReadError> {
        let (kind, contents) = self.0.read(input, true)?;
        Ok(read_to_page(kind, &contents)?)
    }

    /// Reads the next message from the page process.
    pub fn from_page(&mut self, input: &mut impl Read) -> Result<ToBrowser, ReadError> {
        let (kind, contents) = self.0.read(input, false)?;
        Ok(read_to_browser(kind, &contents)?)
    }
}

fn put_scroll(out: &mut Vec<u8>, scroll: Option<[f32; 2]>) {
    out.push(u8::from(scroll.is_some()));
    for at in scroll.unwrap_or_default() {
        out.extend(at.to_le_bytes());
    }
}

fn put_sent(out: &mut Vec<u8>, sent: &Sent) {
    out.push(u8::from(sent.encoding.is_some()));
    if let Some(encoding) = &sent.encoding {
        put_text(out, shortened(encoding, MAX_ENCODING));
    }
    out.push(u8::from(sent.gzip));
}

/// The answer to [`ToPage::CopyAsked`] that gives this text.
pub fn copied(number: u32, text: &str) -> impl Iterator<Item = ToBrowser> + '_ {
    let mut rest = text;
    let pieces = std::iter::from_fn(move || {
        let piece = shortened(rest, COPIED_PIECE);
        rest = &rest[piece.len()..];
        let text = piece.to_owned();
        (!text.is_empty()).then_some(ToBrowser::CopiedText { number, text })
    });
    let whole = true;
    pieces.chain(std::iter::once(ToBrowser::CopyEnd { number, whole }))
}

/// The start of `text` that fits in `limit` bytes, whole characters only.
fn shortened(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Fields that only messages of a page have.
impl Fields<'_> {
    /// A position or distance: never infinite or not a number.
    fn length(&mut self) -> Result<f32, Refused> {
        let value = f32::from_bits(self.word()?);
        value.is_finite().then_some(value).ok_or(Refused::BadValue)
    }

    /// How far to the right and down a page is scrolled: never above its top or left of
    /// its start.
    fn scroll(&mut self) -> Result<[f32; 2], Refused> {
        let to = [self.length()?, self.length()?];
        let is_on_page = to.iter().all(|&at| at >= 0.0);
        is_on_page.then_some(to).ok_or(Refused::BadValue)
    }

    fn sent(&mut self) -> Result<Sent, Refused> {
        Ok(Sent {
            encoding: self.flag()?.then(|| self.text(MAX_ENCODING)).transpose()?,
            gzip: self.flag()?,
        })
    }

    /// The next piece of something, never empty.
    fn piece(&mut self) -> Result<Vec<u8>, Refused> {
        let bytes = self.bytes()?;
        if bytes.is_empty() || bytes.len() > MAX_PIECE {
            return Err(Refused::BadValue);
        }
        Ok(bytes.to_vec())
    }
}

fn read_to_page(kind: Kind, contents: &[u8]) -> Result<ToPage, Refused> {
    let mut fields = Fields::new(contents);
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
        Kind::Open => {
            let number = fields.word()?;
            let keeps_before = fields.flag()?;
            let was_left = fields.flag()?;
            let to = fields.scroll()?;
            let scroll = was_left.then_some(to);
            let opening = Opening {
                address: fields.text(MAX_ADDRESS)?,
                sent: fields.sent()?,
                scroll,
            };
            ToPage::Open {
                number,
                keeps_before,
                opening,
            }
        }
        Kind::Contents => ToPage::Contents(fields.piece()?),
        Kind::End => ToPage::End,
        Kind::SheetStart | Kind::FileContents | Kind::FileWhole | Kind::FileMissing => {
            ToPage::File {
                number: fields.word()?,
                part: match kind {
                    Kind::SheetStart => FilePart::StyleSheet {
                        address: fields.text(MAX_ADDRESS)?,
                        sent: fields.sent()?,
                    },
                    Kind::FileContents => FilePart::Contents(fields.piece()?),
                    Kind::FileWhole => FilePart::Whole,
                    _ => FilePart::Missing,
                },
            }
        }
        Kind::Size => ToPage::Size(Size {
            number: fields.word()?,
            width: fields.word()?,
            height: fields.word()?,
            scale: f32::from_bits(fields.word()?),
            scrollbar: fields.word()?,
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
            held: fields.flag()?,
        },
        Kind::Wheel => ToPage::Wheel {
            x: fields.length()?,
            y: fields.length()?,
        },
        Kind::Focus => ToPage::Focus {
            gained: fields.flag()?,
        },
        Kind::PointerButton => ToPage::PointerButton {
            x: fields.length()?,
            y: fields.length()?,
            button: Button::from_numbers(fields.byte()?, fields.flag()?)
                .ok_or(Refused::BadValue)?,
        },
        Kind::MenuAsked => ToPage::MenuAsked {
            number: fields.word()?,
            x: fields.length()?,
            y: fields.length()?,
        },
        Kind::CopyAsked => ToPage::CopyAsked {
            number: fields.word()?,
        },
        Kind::MarkedLineAsked => ToPage::MarkedLineAsked {
            number: fields.word()?,
        },
        Kind::Find => ToPage::Find {
            number: fields.word()?,
            words: fields.text(MAX_FIND)?,
        },
        Kind::FindNext => ToPage::FindNext {
            number: fields.word()?,
            forward: fields.flag()?,
        },
        Kind::FindClosed => ToPage::FindClosed,
        Kind::GoTo => {
            let number = fields.word()?;
            let was_left = fields.flag()?;
            let to = fields.scroll()?;
            ToPage::GoTo {
                number,
                address: fields.text(MAX_ADDRESS)?,
                scroll: was_left.then_some(to),
            }
        }
        Kind::Hidden => ToPage::Hidden,
        Kind::Stopped => ToPage::Stopped,
        Kind::BrokeOff => ToPage::BrokeOff,
        Kind::DropBefore => ToPage::DropBefore,
        Kind::GoBack => ToPage::GoBack {
            number: fields.word()?,
        },
        Kind::Close => ToPage::Close,
        _ => return Err(Refused::WrongDirection),
    };
    fields.end()?;
    Ok(message)
}

fn read_to_browser(kind: Kind, contents: &[u8]) -> Result<ToBrowser, Refused> {
    let mut fields = Fields::new(contents);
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
            3 => Notice::Incomplete,
            4 => Notice::FilesLeftOut,
            _ => return Err(Refused::BadValue),
        }),
        Kind::StillHere => ToBrowser::StillHere {
            number: fields.word()?,
        },
        Kind::Scrolled => {
            let after = fields.word()?;
            let [x, y] = fields.scroll()?;
            ToBrowser::Scrolled { after, x, y }
        }
        Kind::MotionHandled => ToBrowser::MotionHandled,
        Kind::PageOpened => ToBrowser::PageOpened {
            number: fields.word()?,
        },
        Kind::LinkFollowed => ToBrowser::LinkFollowed {
            opens: match fields.byte()? {
                1 => Opens::Here,
                2 => Opens::InFront,
                3 => Opens::Behind,
                _ => return Err(Refused::BadValue),
            },
            address: fields.text(LINK_ADDRESS)?,
        },
        Kind::Wanted => ToBrowser::Wanted {
            number: fields.word()?,
            kind: match fields.byte()? {
                1 => FileKind::StyleSheet,
                2 => FileKind::Picture,
                _ => return Err(Refused::BadValue),
            },
            address: fields.text(MAX_ADDRESS)?,
        },
        Kind::Ready => ToBrowser::Ready,
        Kind::Complete => ToBrowser::Complete,
        Kind::NoText => ToBrowser::NoText,
        Kind::BeforeGone => ToBrowser::BeforeGone,
        Kind::StyleSheetMissing => ToBrowser::StyleSheetMissing {
            number: fields.word()?,
            problem: match fields.byte()? {
                1 => SheetProblem::Missing,
                2 => SheetProblem::Damaged,
                3 => SheetProblem::TooLarge,
                _ => return Err(Refused::BadValue),
            },
        },
        Kind::Forwards => ToBrowser::Forwards {
            address: fields.text(MAX_ADDRESS)?,
        },
        Kind::MenuAt => ToBrowser::MenuAt {
            number: fields.word()?,
            marked: fields.flag()?,
            link: fields
                .flag()?
                .then(|| fields.text(LINK_ADDRESS))
                .transpose()?,
        },
        Kind::CopiedText => ToBrowser::CopiedText {
            number: fields.word()?,
            text: Some(fields.text(COPIED_PIECE)?)
                .filter(|text| !text.is_empty())
                .ok_or(Refused::BadValue)?,
        },
        Kind::CopyEnd => ToBrowser::CopyEnd {
            number: fields.word()?,
            whole: fields.flag()?,
        },
        Kind::MarkedLine => ToBrowser::MarkedLine {
            number: fields.word()?,
            text: Some(fields.text(MARKED_LINE)?)
                .filter(|text| !text.chars().any(char::is_control))
                .ok_or(Refused::BadValue)?,
        },
        Kind::Found => ToBrowser::Found {
            number: fields.word()?,
            found: Some(Found {
                current: fields.word()?,
                count: fields.word()?,
                more: fields.flag()?,
            })
            .filter(|found| found.is_possible())
            .ok_or(Refused::BadValue)?,
        },
        _ => return Err(Refused::WrongDirection),
    };
    fields.end()?;
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opening(scroll: Option<[f32; 2]>) -> ToPage {
        ToPage::Open {
            number: 3,
            keeps_before: scroll.is_some(),
            opening: Opening {
                address: "https://a.example/page".into(),
                sent: Sent {
                    encoding: Some("windows-1252".into()),
                    gzip: true,
                },
                scroll,
            },
        }
    }

    fn go_to(scroll: Option<[f32; 2]>) -> ToPage {
        ToPage::GoTo {
            number: 9,
            address: "https://a.example/page#%C3%BC".into(),
            scroll,
        }
    }

    fn file(part: FilePart) -> ToPage {
        ToPage::File { number: 8, part }
    }

    fn sheet(encoding: Option<&str>) -> ToPage {
        file(FilePart::StyleSheet {
            address: "https://b.example/ü.css".into(),
            sent: Sent {
                encoding: encoding.map(str::to_owned),
                gzip: encoding.is_none(),
            },
        })
    }

    fn wanted(kind: FileKind) -> ToBrowser {
        ToBrowser::Wanted {
            number: 8,
            kind,
            address: "https://b.example/file".into(),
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

    fn button(button: Button) -> ToPage {
        ToPage::PointerButton {
            x: -2.5,
            y: 40.0,
            button,
        }
    }

    fn down(clicks: u8, shift: bool) -> ToPage {
        button(Button::Down(Press { clicks, shift }))
    }

    fn link(address: String, opens: Opens) -> ToBrowser {
        ToBrowser::LinkFollowed { address, opens }
    }

    fn menu_at(link: Option<String>) -> ToBrowser {
        ToBrowser::MenuAt {
            number: 7,
            marked: true,
            link,
        }
    }

    fn moved(x: f32, y: f32) -> ToPage {
        ToPage::PointerMoved { x, y, held: true }
    }

    fn every_message_to_the_page() -> Vec<ToPage> {
        vec![
            ToPage::Fonts {
                memory: 0x1234_5678_9abc,
                lengths: std::array::from_fn(|at| at as u32 + 1),
            },
            opening(Some([30.5, 120.5])),
            ToPage::Contents(b"<title>Start</title><p>Hello".to_vec()),
            ToPage::End,
            sheet(None),
            sheet(Some("utf-8")),
            file(FilePart::Contents(vec![0x89, b'P', b'N', b'G', 0, 0xFF])),
            file(FilePart::Whole),
            file(FilePart::Missing),
            ToPage::Size(Size {
                number: 7,
                width: 1200,
                height: 820,
                scale: 1.25,
                scrollbar: 19,
                buffer: 0x404,
            }),
            ToPage::BufferBack { size: 7 },
            ToPage::Ping { number: 12 },
            key(Key::Character('é'), false),
            key(Key::PageDown, true),
            ToPage::Text("ñ 漢字 🦀".into()),
            moved(12.5, 0.0),
            ToPage::Wheel { x: 40.0, y: -100.0 },
            ToPage::Focus { gained: true },
            ToPage::Focus { gained: false },
            down(1, false),
            down(3, true),
            button(Button::Up { control: false }),
            button(Button::Up { control: true }),
            button(Button::MiddleDown),
            button(Button::MiddleUp),
            ToPage::MenuAsked {
                number: 7,
                x: 3.0,
                y: 40.5,
            },
            ToPage::CopyAsked { number: 7 },
            ToPage::MarkedLineAsked { number: 7 },
            ToPage::Find {
                number: 7,
                words: "straße".into(),
            },
            ToPage::FindNext {
                number: 8,
                forward: false,
            },
            ToPage::FindClosed,
            go_to(None),
            go_to(Some([5.0, 600.25])),
            ToPage::Hidden,
            ToPage::Stopped,
            ToPage::BrokeOff,
            ToPage::DropBefore,
            ToPage::GoBack { number: 4 },
            ToPage::Close,
        ]
    }

    fn sheet_missing(problem: SheetProblem) -> ToBrowser {
        ToBrowser::StyleSheetMissing { number: 7, problem }
    }

    fn every_message_to_the_browser() -> Vec<ToBrowser> {
        vec![
            ToBrowser::Started { refused: 5 },
            ToBrowser::Forwards {
                address: "mailto:é@a.example".into(),
            },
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
            ToBrowser::Notice(Notice::Incomplete),
            ToBrowser::Notice(Notice::FilesLeftOut),
            ToBrowser::StillHere { number: 12 },
            ToBrowser::Scrolled {
                after: 2,
                x: 56.5,
                y: 1234.5,
            },
            ToBrowser::MotionHandled,
            ToBrowser::PageOpened { number: 3 },
            link("rust-browser:test/boxes".into(), Opens::Here),
            link("https://a.example/".into(), Opens::InFront),
            link("https://a.example/".into(), Opens::Behind),
            menu_at(Some("https://a.example/".into())),
            menu_at(None),
            wanted(FileKind::StyleSheet),
            wanted(FileKind::Picture),
            ToBrowser::Ready,
            ToBrowser::Complete,
            ToBrowser::NoText,
            ToBrowser::BeforeGone,
            sheet_missing(SheetProblem::Missing),
            sheet_missing(SheetProblem::Damaged),
            sheet_missing(SheetProblem::TooLarge),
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
            refused(read_changed(&title, |b| b[6] = Kind::Open as u8)),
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
                ToPage::Wheel { x: 0.0, y: value },
                ToPage::Wheel { x: value, y: 0.0 },
                moved(value, 0.0),
                moved(0.0, value),
                ToPage::PointerButton {
                    x: value,
                    y: 0.0,
                    button: Button::MiddleDown,
                },
                ToPage::MenuAsked {
                    number: 1,
                    x: 0.0,
                    y: value,
                },
                opening(Some([0.0, value])),
                opening(Some([value, 0.0])),
            ] {
                assert_eq!(read_input(&message, |_| {}), Err(Refused::BadValue));
            }
            for (x, y) in [(value, 0.0), (0.0, value)] {
                let scrolled = ToBrowser::Scrolled { after: 0, x, y };
                assert_eq!(refused(read_changed(&scrolled, |_| {})), Refused::BadValue);
            }
        }
        for [x, y] in [[0.0, -1.0], [-1.0, 0.0]] {
            let outside = ToBrowser::Scrolled { after: 0, x, y };
            assert_eq!(refused(read_changed(&outside, |_| {})), Refused::BadValue);
            assert_eq!(
                read_input(&opening(Some([x, y])), |_| {}),
                Err(Refused::BadValue)
            );
            assert_eq!(
                read_input(&go_to(Some([x, y])), |_| {}),
                Err(Refused::BadValue)
            );
        }
        // The middle button goes down and comes up without Shift or Ctrl.
        let pressed = down(1, true);
        for (at, value) in [(8, 4), (8, 5), (8, 6), (9, 2)] {
            let read = read_input(&pressed, |b| b[HEADER + at] = value);
            assert_eq!(read, Err(Refused::BadValue), "{at} {value}");
        }
        assert_eq!(
            read_input(&moved(0.0, 0.0), |b| b[HEADER + 8] = 2),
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
        let followed = |address| link(address, Opens::Here);
        let menu = |address| menu_at(Some(address));
        let makes: [(&dyn Fn(String) -> ToBrowser, u32); 2] = [(&followed, 5), (&menu, 10)];
        for (link, before) in makes {
            assert_eq!(
                refused(read_changed(&link("a:b".into()), |b| {
                    *b.last_mut().unwrap() = 0xFF
                })),
                Refused::BadText
            );
            assert_eq!(
                refused(read_changed(&link("a:b".into()), |b| {
                    set_word(b, 16, before + 1 + LINK_ADDRESS as u32)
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
                    let read = match read_changed(&link(long), |_| {}).unwrap() {
                        ToBrowser::LinkFollowed { address, .. } => address,
                        ToBrowser::MenuAt { link, .. } => link.unwrap(),
                        other => panic!("{other:?}"),
                    };
                    assert!((MAX_ADDRESS + 1..=LINK_ADDRESS).contains(&read.len()));
                }
            }
        }
    }

    #[test]
    fn an_impossible_answer_to_finding_is_refused() {
        let found = |current, count, more| {
            let found = Found {
                current,
                count,
                more,
            };
            read_changed(&ToBrowser::Found { number: 1, found }, |_| {})
        };
        for (current, count, more) in [(0, 0, false), (3, 3, false), (0, MOST_FOUND, true)] {
            assert!(found(current, count, more).is_ok());
        }
        for (current, count, more) in [
            (4, 3, false),
            (1, 3, true),
            (0, MOST_FOUND + 1, true),
            (u32::MAX, u32::MAX, false),
        ] {
            assert_eq!(refused(found(current, count, more)), Refused::BadValue);
        }

        let line = |text: &str| ToBrowser::MarkedLine {
            number: 1,
            text: text.into(),
        };
        assert!(read_changed(&line(""), |_| {}).is_ok());
        for text in ["two\nlines", "a\tb", "\0"] {
            assert_eq!(
                refused(read_changed(&line(text), |_| {})),
                Refused::BadValue
            );
        }
        let too_long = |b: &mut Vec<u8>| set_word(b, 16, 9 + MARKED_LINE as u32);
        assert_eq!(
            refused(read_changed(&line("ab"), too_long)),
            Refused::TooLong
        );
    }

    #[test]
    fn text_to_copy_comes_in_pieces_of_whole_letters() {
        for letter in ["a", "é", "€", "😀"] {
            let text = format!("x{}", letter.repeat(COPIED_PIECE));
            let mut read = String::new();
            let mut messages: Vec<_> = copied(3, &text).collect();
            let whole = true;
            let end = ToBrowser::CopyEnd { number: 3, whole };
            assert_eq!(messages.pop(), Some(end));
            for message in messages {
                let ToBrowser::CopiedText { number: 3, text } =
                    read_changed(&message, |_| {}).unwrap()
                else {
                    panic!("{message:?}");
                };
                assert!(text.len() <= COPIED_PIECE);
                read += &text;
            }
            assert_eq!(read, text);
        }
        assert_eq!(copied(3, "").count(), 1);

        let piece = |text: &str| ToBrowser::CopiedText {
            number: 3,
            text: text.into(),
        };
        let not_text = read_changed(&piece("ab"), |b| *b.last_mut().unwrap() = 0xFF);
        assert_eq!(refused(not_text), Refused::BadText);
        assert_eq!(refused(read_changed(&piece(""), |_| {})), Refused::BadValue);
        let too_long = |b: &mut Vec<u8>| set_word(b, 16, 9 + COPIED_PIECE as u32);
        assert_eq!(
            refused(read_changed(&piece("ab"), too_long)),
            Refused::TooLong
        );
    }

    #[test]
    fn a_link_opens_in_one_of_three_ways() {
        let followed = link("a:b".into(), Opens::Behind);
        for wrong in [0, 4] {
            let read = read_changed(&followed, |b| b[HEADER] = wrong);
            assert_eq!(refused(read), Refused::BadValue);
        }
        let menu = menu_at(None);
        let read = read_changed(&menu, |b| b[HEADER + 5] = 2);
        assert_eq!(refused(read), Refused::BadValue);
        let read = read_changed(&menu, |b| b[HEADER + 4] = 2);
        assert_eq!(refused(read), Refused::BadValue);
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
    fn contents_come_in_pieces_of_limited_size_and_never_empty() {
        type Make = fn(Vec<u8>) -> ToPage;
        let kinds: [Make; 2] = [ToPage::Contents, |bytes| file(FilePart::Contents(bytes))];
        for make in kinds {
            let most = make(vec![7; MAX_PIECE]);
            assert_eq!(read_input(&most, |_| {}), Ok(most));
            let more = make(vec![7; MAX_PIECE + 1]);
            assert_eq!(read_input(&more, |_| {}), Err(Refused::TooLong));
            assert_eq!(read_input(&make(vec![]), |_| {}), Err(Refused::BadValue));
        }
    }

    /// A server chooses how long the name of its encoding is.
    #[test]
    fn the_longest_address_and_encoding_fit_in_a_message() {
        let address = "a".repeat(MAX_ADDRESS);
        let encoding = Some("é".repeat(MAX_ENCODING));
        let shortened = Some("é".repeat(MAX_ENCODING / 2));
        let open = |encoding| ToPage::Open {
            number: 1,
            keeps_before: false,
            opening: Opening {
                address: address.clone(),
                sent: Sent {
                    encoding,
                    gzip: true,
                },
                scroll: None,
            },
        };
        let read = read_input(&open(encoding.clone()), |_| {});
        assert_eq!(read, Ok(open(shortened.clone())));
        let sheet = |encoding| {
            file(FilePart::StyleSheet {
                address: address.clone(),
                sent: Sent {
                    encoding,
                    gzip: true,
                },
            })
        };
        assert_eq!(read_input(&sheet(encoding), |_| {}), Ok(sheet(shortened)));
        let wanted = ToBrowser::Wanted {
            number: 1,
            kind: FileKind::Picture,
            address,
        };
        assert_eq!(read_changed(&wanted, |_| {}).unwrap(), wanted);
    }

    #[test]
    fn a_text_is_packed_or_it_is_not() {
        for message in [opening(None), sheet(None)] {
            let read = read_input(&message, |b| *b.last_mut().unwrap() = 2);
            assert_eq!(read, Err(Refused::BadValue));
        }
    }

    #[test]
    fn a_file_is_wanted_for_a_purpose_that_exists_and_by_a_short_address() {
        for purpose in [0, 3, 255] {
            let read = read_changed(&wanted(FileKind::Picture), |b| b[HEADER + 4] = purpose);
            assert_eq!(refused(read), Refused::BadValue);
        }
        let long = ToBrowser::Wanted {
            number: 1,
            kind: FileKind::Picture,
            address: "a".repeat(MAX_ADDRESS + 1),
        };
        assert_eq!(refused(read_changed(&long, |_| {})), Refused::TooLong);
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
