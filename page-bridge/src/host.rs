//! The browser's side of one page process: starts it, sends it the page, the
//! fonts and the size, checks everything it sends back and keeps its own copy
//! of each picture.
//!
//! The thread that calls [`PageProcess`] never waits for the page process
//! (`conversation.rs`). Received messages wait until [`PageProcess::pump`], and `wake`
//! is called so the caller knows to pump. At most 256 wait: a page process
//! that sends more has to wait itself. One pump handles a part of them, and one
//! picture at most, because copying it takes long.
//!
//! A page is sent in pieces, as it arrives, and says which files it needs
//! ([`Change::Wanted`]). Loading takes as long as it takes: only a page that says it can
//! be shown owes a picture, and one that waits for the network is not hung. Once the person
//! has stopped it, it has [`AFTER_STOP`] left ([`PageProcess::limit_loading`]).
//!
//! `wake` is also called once a second. Each pump then asks the page
//! process "are you still there?" (once the last question was answered). A page
//! process that has not started, answered or sent a picture it was asked for
//! within [`HANG`] is hung ([`Change::Hung`]) until it does,
//! [`PageProcess::wait`] gives it another [`HANG`], or
//! [`PageProcess::close_hung`] ends it. Of a time in which nobody pumped at most
//! one [`TICK`] counts.
//!
//! Its memory is not watched here but by the [`Launcher`]'s memory check, on a
//! thread of its own that ends a page process itself; this side then only reads
//! why ([`Stop::OverMemory`], [`Stop::LowMemory`]).

#[cfg(feature = "misbehave")]
use crate::windows::ContainerDetails;
use crate::{
    conversation::{Conversation, Incoming, Wake},
    message::{
        Button, FONT_FILES, FilePart, Found, KEPT, Key, MAX_PIECE, Modifiers, Notice, Opening,
        Opens, Reader, Sent, SheetProblem, Size, ToBrowser, ToPage, Writer,
    },
    outgoing::{Message, Waiting},
    session::{Fault, Outcome, Session, TooLong},
    windows::{Child, Ending, Launcher, LockdownError, OUT_OF_MEMORY, Program, SharedMemory},
};

use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

pub use crate::conversation::{HANG, TICK};
pub use crate::session::{COPY_WAIT, FileId, MenuAbout, Wanted};

/// The largest page area side, in screen pixels.
pub const MAX_SIDE: u32 = 16_384;
/// How long a page that the person stopped may go on loading what it has.
pub const AFTER_STOP: Duration = Duration::from_secs(5);
/// The most memory one picture may take.
pub const MAX_PICTURE_BYTES: usize = 256 << 20;

/// The fonts of [`FONT_FILES`], in memory each page process can read but not change.
pub struct SharedFonts {
    memory: SharedMemory,
    lengths: [u32; FONT_FILES.len()],
}

impl SharedFonts {
    pub fn new(files: [&[u8]; FONT_FILES.len()]) -> std::io::Result<SharedFonts> {
        let total: usize = files.iter().map(|font| font.len()).sum();
        let mut memory = SharedMemory::new(total.max(1))?;
        let mut offset = 0;
        let mut lengths = [0; FONT_FILES.len()];
        for (font, length) in files.into_iter().zip(&mut lengths) {
            memory.write(offset, font);
            offset += font.len();
            *length = u32::try_from(font.len()).map_err(|_| std::io::ErrorKind::InvalidInput)?;
        }
        Ok(SharedFonts { memory, lengths })
    }
}

/// The browser's own copy of a picture the page process drew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// The number of the size it was drawn for.
    pub size: u32,
    pub width: u32,
    pub height: u32,
    /// RGBA, four bytes a pixel, row by row from the top-left corner.
    pub pixels: Vec<u8>,
    /// False if the page needed more than the drawing limit.
    pub complete: bool,
    /// The page's background (red, green, blue), for what the picture does
    /// not cover.
    pub background: [u8; 3],
}

/// Why a page process is no longer running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The lockdown could not be set up, or its effect not confirmed.
    Lockdown(String),
    /// It sent something no correct page process could send.
    BadMessage(String),
    /// The engine stopped the page itself, because the page's structure broke.
    BrokenStructure,
    /// It used more than its hard limit
    /// ([`Program::memory_limit`]), shared memory included, or
    /// could not get the memory it asked for.
    OverMemory,
    /// Windows reported that memory was running low, and this page process was
    /// the first to go: the one that used the most, hidden ones before shown ones.
    LowMemory,
    /// The browser closed it after it stopped answering, or because too much of what it
    /// was sent waited for it to read.
    Hung,
    /// It ended by itself, with this exit code.
    Crashed { code: Option<u32> },
    /// The browser closed it.
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Started; its lockdown is not yet confirmed and it has been sent nothing.
    Starting,
    Running,
    Stopped(Stop),
}

/// Why nothing was copied although the person asked for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotCopied {
    /// The page process did not give the text within [`COPY_WAIT`].
    NoAnswer,
    /// It is longer than [`MAX_COPIED`](crate::message::MAX_COPIED).
    TooLong,
}

/// What changed in one [`PageProcess::pump`].
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Picture,
    /// The page is scrolled this many CSS pixels to the right and down.
    Scrolled([f32; 2]),
    /// A place of the page that was left with a later jump was scrolled to here: the one that
    /// the jump with this number ([`PageProcess::jump`]) had led to.
    ScrolledBefore {
        jump: u32,
        to: [f32; 2],
    },
    Title(String),
    /// A link to this address was clicked. Only a request: whoever shows the
    /// page checks the address and decides what opens.
    LinkFollowed {
        address: String,
        opens: Opens,
    },
    /// The menu asked for last ([`PageProcess::ask_menu`]) can open, and is about this. As
    /// with a link that is only what the page process says.
    MenuAt(MenuAbout),
    /// The text to copy, never empty ([`PageProcess::copy`]). It may hold any characters.
    Copied(String),
    NotCopied(NotCopied),
    /// What is marked, to look for it ([`PageProcess::ask_marked_line`]): one line without
    /// control characters, empty if there is none.
    MarkedLine(String),
    /// How often the words looked for are in the page now ([`PageProcess::find`]).
    Found(Found),
    /// The page needs this file: [`PageProcess::tell`] it what comes of it. Only a
    /// request, too; all that is checked is that the address is `https`, or belongs to
    /// the browser and is asked for by a page of the browser.
    Wanted(Wanted),
    /// The page can be shown; its first picture follows if it has a page area.
    Ready,
    /// The page has all its contents and files, but for those that are missing, and its
    /// latest picture shows them if it has a page area.
    Complete,
    /// The page was stopped before it showed ([`PageProcess::stop_page`]), or broke off
    /// ([`PageProcess::break_off`], [`Notice::Incomplete`]), and has no text, so it is not shown. If this page process showed a page before it, it shows that again,
    /// scrolled as it was; nothing more of it is loaded.
    NoText,
    /// The page process has given up the page before to make room, so that there is no way
    /// back to it.
    BeforeGone,
    /// A page too large to read whole ([`Notice::TooLarge`]); a broken
    /// structure stops the page process instead.
    Notice(Notice),
    /// The page does without this style sheet, named at its top; it is none that the browser
    /// was asked for if there is no file.
    StyleSheetMissing {
        file: Option<FileId>,
        problem: SheetProblem,
    },
    /// The page would go to this address by itself, which it never does. Whoever shows the
    /// page checks the address and asks the person. Comes once for a page at most.
    Forwards(String),
    /// The page may not be complete although the person stopped it [`AFTER_STOP`] ago
    /// ([`PageProcess::limit_loading`]).
    LoadsTooLong,
    /// It has not answered within [`HANG`].
    Hung,
    /// It answers again, or the browser chose to wait for it.
    Responding,
    Stopped(Stop),
}

impl Message for ToPage {
    fn holds(&self) -> usize {
        let sent = |sent: &Sent| sent.encoding.as_ref().map_or(0, String::capacity);
        match self {
            ToPage::Contents(bytes)
            | ToPage::File {
                part: FilePart::Contents(bytes),
                ..
            } => bytes.capacity(),
            ToPage::Open { opening, .. } => opening.address.capacity() + sent(&opening.sent),
            ToPage::File {
                part: FilePart::StyleSheet { address, sent: how },
                ..
            } => address.capacity() + sent(how),
            ToPage::Text(text) => text.capacity(),
            _ => 0,
        }
    }

    /// Contents that follow each other are one piece, as long as that may be.
    fn join(&mut self, next: ToPage) -> Option<ToPage> {
        let (bytes, more) = match (&mut *self, &next) {
            (ToPage::Contents(bytes), ToPage::Contents(more)) => (bytes, more),
            (
                ToPage::File {
                    number,
                    part: FilePart::Contents(bytes),
                },
                ToPage::File {
                    number: same,
                    part: FilePart::Contents(more),
                },
            ) if number == same => (bytes, more),
            _ => return Some(next),
        };
        if bytes.len() + more.len() > MAX_PIECE {
            bytes.shrink_to_fit();
            return Some(next);
        }
        bytes.extend(more);
        None
    }

    fn gives_back(&self) -> Option<u32> {
        match self {
            ToPage::BufferBack { size } => Some(*size),
            _ => None,
        }
    }
}

/// The memory of the current size.
struct Area {
    size: Size,
    memory: SharedMemory,
    /// The page process has it already.
    is_given: bool,
}

impl Area {
    /// Whether the picture of another size goes into this memory too, without wasting most
    /// of it. Making and filling new memory takes longer than drawing many a page, and
    /// pictures of the size before are ignored, so nothing is read that is half written.
    /// Not before the page process has it: it takes the first size it gets with it for all
    /// the room there is.
    fn holds(&self, bytes: usize) -> bool {
        self.is_given && (self.memory.len() / 2..=self.memory.len()).contains(&bytes)
    }

    fn picture_bytes(&self) -> usize {
        self.size.width as usize * self.size.height as usize * 4
    }
}

pub struct PageProcess {
    number: u32,
    child: Arc<Child>,
    conversation: Conversation<ToBrowser, ToPage>,
    session: Session,
    status: Status,
    fonts: Option<(u64, [u32; FONT_FILES.len()])>,
    /// Pages and their contents, waiting for the lockdown to be confirmed, as is the area.
    pending: Waiting<ToPage>,
    pending_area: bool,
    area: Option<Area>,
    picture: Option<Picture>,
    /// Whether the page area has the keyboard.
    focused: bool,
    /// How far to the right and down the page is scrolled, in CSS pixels, as last reported.
    scroll: [f32; 2],
    /// The same of the page shown until the latest is ready.
    scroll_before: [f32; 2],
    /// What the page still asks for is missing.
    cut_off: bool,
    /// Not yet handed out by [`PageProcess::pump`].
    changes: Vec<Change>,
    /// When the next "are you still there?" is due.
    next_tick: Instant,
    /// When [`PageProcess::pump`] last looked.
    last_look: Instant,
    /// Since when each thing the page process owes the browser is awaited:
    /// its start, an answer, the picture for the latest size of a page that is ready.
    since_start: Option<Instant>,
    since_question: Option<Instant>,
    since_picture: Option<Instant>,
    /// Since when the latest page is stopped, until [`Change::LoadsTooLong`]. That is no hang.
    since_stop: Option<Instant>,
    hung: bool,
}

impl PageProcess {
    /// Starts a page process. Nothing is sent to it until it has confirmed its
    /// lockdown; `wake` is called from another thread whenever it sent something.
    pub fn start(
        launcher: &Launcher,
        fonts: &SharedFonts,
        wake: Wake,
    ) -> Result<PageProcess, LockdownError> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let started = launcher.start(Program::Page, number)?;
        let font_handle = started
            .child
            .give(&fonts.memory, false)
            .map_err(|e| LockdownError {
                step: "give the page process its fonts",
                code: e.raw_os_error().unwrap_or(0) as u32,
            })?;
        let mut reader = Reader::new(number);
        let read = move |from: &mut std::fs::File| reader.from_page(from);
        let mut writer = Writer::new(number);
        let written = move |message: &ToPage| Some(writer.to_page(message));
        let (child, conversation) = Conversation::start(started, wake, read, written)?;

        Ok(PageProcess {
            number,
            child,
            conversation,
            session: Session::new(),
            status: Status::Starting,
            fonts: Some((font_handle, fonts.lengths)),
            pending: Waiting::new(),
            pending_area: false,
            area: None,
            picture: None,
            focused: false,
            scroll: [0.0; 2],
            scroll_before: [0.0; 2],
            cut_off: false,
            changes: Vec::new(),
            next_tick: Instant::now() + TICK,
            last_look: Instant::now(),
            since_start: Some(Instant::now()),
            since_question: None,
            since_picture: None,
            since_stop: None,
            hung: false,
        })
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The number the browser gave this page process; each one started gets a
    /// new one.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// Ends the page process as a crash would, for tests: the browser finds
    /// out only from its pipe closing.
    #[cfg(feature = "misbehave")]
    pub fn kill_for_tests(&self) {
        self.child.kill();
    }

    /// Stops (`true`) or restarts every thread of the page process, so it stops
    /// answering, for tests.
    #[cfg(feature = "misbehave")]
    pub fn suspend_for_tests(&self, suspend: bool) -> std::io::Result<()> {
        self.child.suspend_for_tests(suspend)
    }

    /// The most memory the page process has used so far, shared memory included, in bytes.
    /// `None` once it has ended. Only the check of the saved pages asks this: the browser
    /// never does, and no budget ends a page.
    pub fn most_memory(&self) -> Option<u64> {
        self.child.most_memory()
    }

    /// How many processor cycles the page process has used so far: it is at rest for as long
    /// as that stays the same. The browser never asks this: only the timing of the saved
    /// pages does.
    pub fn cycles(&self) -> Option<u64> {
        self.child.cycles()
    }

    /// The memory the page process uses, shared memory included, for tests.
    #[cfg(feature = "misbehave")]
    pub fn memory_for_tests(&self) -> Option<u64> {
        self.child.memory_for_tests()
    }

    /// Whether the memory check still holds the page process, for tests.
    #[cfg(feature = "misbehave")]
    pub fn is_watched_for_tests(&self) -> bool {
        self.child.is_watched_for_tests()
    }

    /// The page process's container, as it was before it was deleted, for tests.
    #[cfg(feature = "misbehave")]
    pub fn container_for_tests(&self) -> &ContainerDetails {
        self.child.container_for_tests()
    }

    /// The page process's number in Windows, for tests.
    #[cfg(feature = "misbehave")]
    pub fn id_for_tests(&self) -> u32 {
        self.child.id_for_tests()
    }

    /// Whether the person sees the page. When memory runs low, page processes
    /// of hidden pages are ended first; one starts out hidden.
    pub fn set_shown(&self, shown: bool) {
        self.child.set_shown(shown);
    }

    /// Whether it has not answered within [`HANG`].
    pub fn hung(&self) -> bool {
        self.hung
    }

    /// Gives a hung page process another [`HANG`] to answer.
    pub fn wait(&mut self) {
        let now = Instant::now();
        for since in self.awaited().into_iter().flatten() {
            *since = now;
        }
        if std::mem::take(&mut self.hung) {
            self.changes.push(Change::Responding);
        }
    }

    /// Since when each thing it owes the browser is awaited.
    fn awaited(&mut self) -> [Option<&mut Instant>; 3] {
        [
            self.since_start.as_mut(),
            self.since_question.as_mut(),
            self.since_picture.as_mut(),
        ]
    }

    /// Ends a hung page process.
    pub fn close_hung(&mut self) {
        if !matches!(self.status, Status::Stopped(_)) {
            self.stop(Stop::Hung);
        }
    }

    /// Ends the page process for something that only shows once the rules for real sites
    /// judge what it said (`request_rules::Impossible`). The next [`PageProcess::pump`]
    /// says so, for which `wake` is not called.
    pub fn impossible(&mut self, what: &str) {
        if !matches!(self.status, Status::Stopped(_)) {
            self.stop(Stop::BadMessage(what.to_owned()));
        }
    }

    /// The latest picture for the current size, copied out of shared memory.
    pub fn picture(&self) -> Option<&Picture> {
        self.picture.as_ref()
    }

    /// How far to the right and down the page is scrolled, in CSS pixels.
    pub fn scroll(&self) -> [f32; 2] {
        self.scroll
    }

    /// Opens a page in place of the page before; [`PageProcess::add`] its contents. The
    /// page before stays, and is drawn for a new size too, until the new one is ready; but
    /// nothing else of it is reported any more, and nothing more of it is loaded.
    pub fn open(&mut self, opening: Opening) {
        let scroll = self.scroll;
        let has_way_back = self.session.keeps_before();
        self.close_find();
        self.scroll = opening.scroll.unwrap_or_default();
        self.cut_off = false;
        self.since_picture = None;
        self.since_stop = None;
        let number = self.session.next_page(&opening.address);
        if !has_way_back {
            self.scroll_before = scroll;
        }
        self.drop_unsent();
        self.send_or_keep(ToPage::Open {
            number,
            keeps_before: self.session.keeps_before(),
            opening,
        });
    }

    /// Goes to another part of the latest page, without loading anything: to what `address`
    /// names after a `#`, or its top without that, or back to `scroll` where it was left.
    /// [`Change::Scrolled`] follows; what is heard later of where it was before is
    /// [`Change::ScrolledBefore`].
    pub fn go_to(&mut self, address: String, scroll: Option<[f32; 2]>) {
        // What the person did before was about the place that is left.
        if self.takes_input() {
            for message in self.session.motion_now() {
                self.send(message);
            }
        }
        let number = self.session.next_jump();
        self.send_or_keep(ToPage::GoTo {
            number,
            address,
            scroll,
        });
    }

    /// The number of the latest jump, 0 before the first.
    pub fn jump(&self) -> u32 {
        self.session.jump()
    }

    /// Drops what was not sent yet of the pages so far.
    fn drop_unsent(&mut self) {
        // Every page is opened, in order, but nothing more of an earlier one is of use.
        // Jumps stay, as positions on later pages come with the number of the latest.
        let of_use = |message: &ToPage| {
            let of_a_page = matches!(
                message,
                ToPage::Contents(_)
                    | ToPage::End
                    | ToPage::File { .. }
                    | ToPage::Stopped
                    | ToPage::BrokeOff
            );
            !of_a_page
        };
        self.pending.keep_only(of_use);
        self.conversation.keep_only(of_use);
    }

    /// Shows the page before again, scrolled as it was, in place of the latest, which has not
    /// shown yet; nothing more of either is loaded. Returns false if there is none.
    pub fn go_back(&mut self) -> bool {
        self.close_find();
        let Some(number) = self.session.go_back() else {
            return false;
        };
        self.is_back();
        self.drop_unsent();
        self.send_or_keep(ToPage::GoBack { number });
        true
    }

    /// The page before is the latest again, and drawn once more.
    fn is_back(&mut self) {
        self.scroll = self.scroll_before;
        self.since_stop = None;
        let owed = self.session.ready() && self.area.is_some();
        self.since_picture = owed.then(Instant::now);
    }

    /// Nothing more comes of the page: neither contents nor files, also ones that it asks
    /// for later.
    pub fn cut_off(&mut self) {
        self.cut_off = true;
        self.end();
        for file in self.session.open_files() {
            self.tell(file, FilePart::Missing);
        }
    }

    /// The person stopped the page before it showed. It is cut off, and shows with what it
    /// has if there is any text in that; otherwise it does not show ([`Change::NoText`]).
    pub fn stop_page(&mut self) {
        // First, so that a page without text is not shown because it has all that comes.
        if self.session.stop_page() {
            self.send_or_keep(ToPage::Stopped);
        }
        self.cut_off();
    }

    /// The person stopped the page, so it has only [`AFTER_STOP`] left to load what it has:
    /// then [`Change::LoadsTooLong`] follows, unless another page is opened or shown again
    /// before. Asked for again, it is still that long after the first time.
    pub fn limit_loading(&mut self) {
        self.since_stop.get_or_insert_with(Instant::now);
    }

    /// Adds the next contents of the page, however many. After their end none are sent.
    pub fn add(&mut self, contents: &[u8]) {
        if self.session.takes_contents() {
            for piece in contents.chunks(MAX_PIECE) {
                self.send_or_keep(ToPage::Contents(piece.to_vec()));
            }
        }
    }

    /// Says that the page's contents are all there, or that no more will come.
    pub fn end(&mut self) {
        if self.session.end() {
            self.send_or_keep(ToPage::End);
        }
    }

    /// Says that no more of the page's contents will come although that was not all. It shows
    /// with what it has if there is any text in that; otherwise it does not show
    /// ([`Change::NoText`]).
    pub fn break_off(&mut self) {
        if self.session.break_off() {
            self.send_or_keep(ToPage::BrokeOff);
        }
        self.end();
    }

    /// Tells the page what came of a file it asked for, in the order of [`FilePart`];
    /// contents may be of any length. Nothing is sent about a file of a page before this
    /// one, or after the file's end.
    pub fn tell(&mut self, file: FileId, part: FilePart) {
        if !self.session.may_tell(file, &part) {
            return;
        }
        let number = file.number();
        let mut send = |part| self.send_or_keep(ToPage::File { number, part });
        match part {
            FilePart::Contents(contents) => {
                for piece in contents.chunks(MAX_PIECE) {
                    send(FilePart::Contents(piece.to_vec()));
                }
            }
            part => send(part),
        }
    }

    /// Sends it now, or once the lockdown is confirmed.
    fn send_or_keep(&mut self, message: ToPage) {
        if self.session.confirmed() {
            self.send(message);
        } else if !matches!(self.status, Status::Stopped(_)) {
            self.pending.add(message);
            if self.pending.is_too_much() {
                self.child.kill();
            }
        }
    }

    /// Sets the page area's size in screen pixels, its scale and how wide the page's
    /// scrollbars are, in screen pixels too: with 0 it has none. The page process draws a
    /// new picture for it; pictures for earlier sizes are ignored.
    pub fn resize(
        &mut self,
        width: u32,
        height: u32,
        scale: f32,
        scrollbar: u32,
    ) -> std::io::Result<()> {
        let bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|&n| n <= MAX_PICTURE_BYTES);
        let usable = (1..=MAX_SIDE).contains(&width)
            && (1..=MAX_SIDE).contains(&height)
            && scale.is_finite()
            && scale > 0.0
            && scrollbar <= MAX_SIDE;
        let Some(bytes) = bytes.filter(|_| usable) else {
            return Err(std::io::ErrorKind::InvalidInput.into());
        };
        if matches!(self.status, Status::Stopped(_)) {
            return Ok(());
        }
        let kept = self.area.take_if(|area| area.holds(bytes));
        let is_given = kept.is_some();
        let memory = match kept {
            Some(area) => area.memory,
            None => SharedMemory::new(bytes)?,
        };
        let size = Size {
            number: self.session.next_size(),
            width,
            height,
            scale,
            scrollbar,
            buffer: 0,
        };
        self.area = Some(Area {
            size,
            memory,
            is_given,
        });
        if self.session.confirmed() {
            self.send_area();
        } else {
            self.pending_area = true;
        }
        Ok(())
    }

    /// The page area is hidden: gives up its picture memory, here and in the
    /// page process, which goes on running. [`PageProcess::resize`] brings a
    /// picture again.
    pub fn hide(&mut self) {
        self.picture = None;
        self.pending_area = false;
        self.since_picture = None;
        self.session.hidden();
        if self.area.take().is_some() && self.session.confirmed() {
            self.send(ToPage::Hidden);
        }
    }

    /// Whether input can go to the page: not before it was sent its content,
    /// and not while it does not answer, so none piles up.
    fn takes_input(&self) -> bool {
        self.session.confirmed() && !self.hung && !matches!(self.status, Status::Stopped(_))
    }

    /// The pointer moved to this point of the page area, in CSS pixels, or outside it with
    /// its main button `held` down.
    pub fn pointer_moved(&mut self, x: f32, y: f32, held: bool) {
        if self.takes_input() {
            self.session.pointer_moved(x, y, held);
            self.send_motion();
        }
    }

    /// The wheel turned, asking to go `x` CSS pixels to the right and `y` down the page.
    pub fn wheel(&mut self, x: f32, y: f32) {
        if self.takes_input() {
            self.session.wheel(x, y);
            self.send_motion();
        }
    }

    fn send_motion(&mut self) {
        for message in self.session.motion_due() {
            self.send(message);
        }
    }

    /// A key went down that is not one of the browser's shortcuts.
    pub fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.session.forget_menu();
        self.send_in_order(ToPage::Key { key, modifiers });
    }

    /// Marks all text of the page.
    pub fn select_all(&mut self) {
        let control = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        self.key(Key::Character('a'), control);
    }

    /// Text was typed.
    pub fn text(&mut self, text: String) {
        self.send_in_order(ToPage::Text(text));
    }

    /// A button of the pointer went down or came up at this point of the page area, in
    /// CSS pixels.
    pub fn pointer_button(&mut self, x: f32, y: f32, button: Button) {
        if self.takes_input() {
            self.session.forget_menu();
            if button.opens_behind() {
                self.session.clicked_beside(Instant::now());
            } else if button.ends_click() {
                self.session.clicked(Instant::now());
            }
            self.send_in_order(ToPage::PointerButton { x, y, button });
        }
    }

    /// The person asked for the menu of what is at this point of the page area, in CSS
    /// pixels: [`Change::MenuAt`] follows, unless they do something else first or it
    /// takes too long. Whether the page could be asked.
    pub fn ask_menu(&mut self, x: f32, y: f32) -> bool {
        if !self.takes_input() {
            return false;
        }
        let number = self.session.ask_menu(Instant::now());
        self.send_in_order(ToPage::MenuAsked { number, x, y });
        true
    }

    /// A menu opened that the page process was not asked about: no answer opens another.
    pub fn forget_menu(&mut self) {
        self.session.forget_menu();
    }

    /// The person asked to copy what is marked: [`Change::Copied`] or [`Change::NotCopied`]
    /// follows, unless nothing is marked or the page is hidden or another by then.
    pub fn copy(&mut self) {
        if !self.session.confirmed() || matches!(self.status, Status::Stopped(_)) {
            return;
        }
        let now = Instant::now();
        if self.hung {
            // Input would only pile up there.
            self.session.await_copy(now);
        } else {
            let number = self.session.ask_copy(now);
            self.send_in_order(ToPage::CopyAsked { number });
        }
        self.conversation.wake_in(COPY_WAIT);
    }

    /// Asks what is marked, for the find bar: [`Change::MarkedLine`] follows, unless the page
    /// is hidden or another by then. Whether the page could be asked.
    pub fn ask_marked_line(&mut self) -> bool {
        if !self.takes_input() {
            return false;
        }
        let number = self.session.ask_marked_line(Instant::now());
        self.send_in_order(ToPage::MarkedLineAsked { number });
        true
    }

    /// Looks for words in the latest page and marks them: [`Change::Found`] follows, and again
    /// whenever that changes, until [`PageProcess::close_find`] or another page is opened.
    pub fn find(&mut self, words: String) {
        self.session.find(words);
        self.send_find();
    }

    /// Goes to the next match, or the one before.
    pub fn find_next(&mut self, forward: bool) {
        self.session.find_next(forward);
        self.send_find();
    }

    fn send_find(&mut self) {
        if let Some(question) = self.session.find_due() {
            self.send_or_keep(question);
        }
    }

    /// The person looks for nothing any more; the page process forgets the words.
    pub fn close_find(&mut self) {
        if self.session.close_find() {
            self.send_or_keep(ToPage::FindClosed);
        }
    }

    /// Sends input after the moves and turns that came before it.
    fn send_in_order(&mut self, input: ToPage) {
        if self.takes_input() {
            for message in self.session.motion_now() {
                self.send(message);
            }
            self.send(input);
        }
    }

    /// The page area gained or lost the keyboard. Told to the page process
    /// now, or once it has its content.
    pub fn set_focused(&mut self, focused: bool) {
        if std::mem::replace(&mut self.focused, focused) != focused && self.session.confirmed() {
            self.send(ToPage::Focus { gained: focused });
        }
    }

    /// Handles what the page process sent since the last call. If that is more than one
    /// call handles, `wake` is called for the rest.
    pub fn pump(&mut self) -> Vec<Change> {
        self.allow_for_absence(Instant::now());
        self.conversation.look();
        while !matches!(self.status, Status::Stopped(_)) {
            let Some(incoming) = self.conversation.next() else {
                break;
            };
            match incoming {
                Incoming::Message(message) => self.handle(message),
                Incoming::Refused(refused) => self.stop(Stop::BadMessage(format!("{refused:?}"))),
                Incoming::Ended => self.stop(self.why_it_ended()),
            }
        }
        self.check(Instant::now());
        std::mem::take(&mut self.changes)
    }

    /// Puts [`PageProcess::pump`] off: `wake` is called again in a moment.
    pub fn wake_later(&self) {
        self.conversation.wake_later();
    }

    /// Why a page process that is gone, or going, ended.
    fn why_it_ended(&self) -> Stop {
        if self.conversation.reads_too_little() || self.pending.is_too_much() {
            return Stop::Hung;
        }
        match self.child.ended_by_check() {
            Some(Ending::OverLimit) => Stop::OverMemory,
            Some(Ending::LowMemory) => Stop::LowMemory,
            None => match self.child.exit_code(0) {
                Some(OUT_OF_MEMORY) => Stop::OverMemory,
                code => Stop::Crashed { code },
            },
        }
    }

    /// Time in which the browser did not look is not held against the page process: its
    /// answer may wait, or it may have to wait itself until the browser takes its messages.
    fn allow_for_absence(&mut self, now: Instant) {
        let not_looked = now.saturating_duration_since(self.last_look);
        let not_looked = not_looked.saturating_sub(TICK);
        self.last_look = now;
        let later = |since: &mut Instant| *since = (*since + not_looked).min(now);
        self.awaited().into_iter().flatten().for_each(later);
        self.since_stop.iter_mut().for_each(later);
        self.session.not_looked(not_looked, now);
    }

    /// Once a [`TICK`]: asks "are you still there?". Then decides whether the
    /// page process is hung. One the memory check ended is stopped here if its
    /// pipe has not told so yet.
    fn check(&mut self, now: Instant) {
        if matches!(self.status, Status::Stopped(_)) {
            return;
        }
        if self.child.ended_by_check().is_some() {
            self.stop(self.why_it_ended());
            return;
        }
        if now >= self.next_tick {
            self.next_tick = now + TICK;
            if self.session.confirmed() && !self.session.waiting_for_answer() {
                let number = self.session.next_ping();
                self.send(ToPage::Ping { number });
                self.since_question = Some(now);
            }
        }
        if self.session.copy_is_over(now) {
            self.changes.push(Change::NotCopied(NotCopied::NoAnswer));
        } else if let Some(left) = self.session.copy_wait(now) {
            self.conversation.wake_in(left);
        }
        let is_over = |since: &mut Instant| now.saturating_duration_since(*since) >= AFTER_STOP;
        if self.since_stop.take_if(is_over).is_some() {
            self.changes.push(Change::LoadsTooLong);
        }
        let hung = [self.since_start, self.since_question, self.since_picture]
            .into_iter()
            .flatten()
            .min()
            .is_some_and(|since| now.saturating_duration_since(since) >= HANG);
        if hung != self.hung {
            self.hung = hung;
            self.changes.push(if hung {
                Change::Hung
            } else {
                Change::Responding
            });
        }
    }

    fn handle(&mut self, message: ToBrowser) {
        match self.session.receive(message) {
            Outcome::Confirmed => {
                self.status = Status::Running;
                self.since_start = None;
                if let Some((memory, lengths)) = self.fonts.take() {
                    self.send(ToPage::Fonts { memory, lengths });
                }
                if std::mem::take(&mut self.pending_area) {
                    self.send_area();
                }
                for message in self.pending.take() {
                    self.send(message);
                }
                if self.focused {
                    self.send(ToPage::Focus { gained: true });
                }
            }
            Outcome::Copy {
                size,
                complete,
                background,
            } => {
                // The session only lets through the latest size, which `area`
                // holds unless the page was hidden since.
                let Some(area) = self.area.as_ref().filter(|a| a.size.number == size) else {
                    return;
                };
                let picture = self.picture.get_or_insert_with(|| Picture {
                    size: 0,
                    width: 0,
                    height: 0,
                    pixels: Vec::new(),
                    complete: true,
                    background,
                });
                picture.pixels.resize(area.picture_bytes(), 0);
                area.memory.copy_to(&mut picture.pixels);
                picture.size = size;
                picture.width = area.size.width;
                picture.height = area.size.height;
                picture.complete = complete;
                picture.background = background;
                self.since_picture = None;
                self.give_back(size);
                if self.session.ready() && self.session.drop_before() {
                    self.send(ToPage::DropBefore);
                }
                self.changes.push(Change::Picture);
                self.conversation.leave_the_rest();
            }
            // It may have been the answer that the next question waits for.
            Outcome::Late => self.send_find(),
            Outcome::Opened | Outcome::MoreText => {}
            Outcome::Ready => {
                self.since_picture = self.area.is_some().then(Instant::now);
                self.changes.push(Change::Ready);
            }
            Outcome::Complete => self.changes.push(Change::Complete),
            Outcome::NoText => {
                self.close_find();
                self.is_back();
                self.changes.push(Change::NoText);
            }
            Outcome::BeforeGone => {
                self.changes.push(Change::BeforeGone);
            }
            // The page made room for one that needed too much.
            Outcome::PageGone => self.stop(Stop::OverMemory),
            Outcome::Wanted(wanted) if self.cut_off => self.tell(wanted.file, FilePart::Missing),
            Outcome::Wanted(wanted) => self.changes.push(Change::Wanted(wanted)),
            Outcome::GiveBack { size } => self.give_back(size),
            Outcome::LinkFollowed { address, opens } => {
                let is_good = match opens {
                    Opens::Behind => self.session.take_click_beside(Instant::now()),
                    Opens::Here | Opens::InFront => self.session.take_click(Instant::now()),
                };
                if is_good {
                    self.changes.push(Change::LinkFollowed { address, opens });
                }
            }
            Outcome::MenuAt(about) => {
                if self.session.take_menu(Instant::now()) {
                    self.changes.push(Change::MenuAt(about));
                }
            }
            Outcome::Copied(copied) => {
                let in_time = self.session.take_copy(Instant::now());
                self.changes.extend(match copied {
                    _ if !in_time => Some(Change::NotCopied(NotCopied::NoAnswer)),
                    Ok(text) if text.is_empty() => None,
                    Ok(text) => Some(Change::Copied(text)),
                    Err(TooLong) => Some(Change::NotCopied(NotCopied::TooLong)),
                });
            }
            Outcome::MarkedLine(line) => self.changes.push(Change::MarkedLine(line)),
            Outcome::Found(found) => {
                self.changes.push(Change::Found(found));
                self.send_find();
            }
            Outcome::StillHere => self.since_question = None,
            Outcome::Scrolled(to) => {
                self.scroll = to;
                self.changes.push(Change::Scrolled(to));
            }
            Outcome::ScrolledBefore { jump, to } => {
                self.changes.push(Change::ScrolledBefore { jump, to });
            }
            Outcome::MotionHandled => self.send_motion(),
            Outcome::Title(title) => self.changes.push(Change::Title(title)),
            // The engine stopped the page: it will draw nothing more.
            Outcome::Notice(Notice::BrokenStructure) => self.stop(Stop::BrokenStructure),
            Outcome::Notice(notice) => self.changes.push(Change::Notice(notice)),
            Outcome::Forwards(address) => self.changes.push(Change::Forwards(address)),
            Outcome::StyleSheetMissing { file, problem } => {
                let missing = Change::StyleSheetMissing { file, problem };
                self.changes.push(missing);
            }
            Outcome::Stop(Fault::LockdownNotConfirmed { error }) => self.stop(
                Stop::Lockdown(format!(
                    "the page process was not refused the file it must not open (Windows error {error})"
                )),
            ),
            Outcome::Stop(Fault::BadMessage(what)) => {
                self.stop(Stop::BadMessage(what.to_owned()))
            }
        }
    }

    fn send_area(&mut self) {
        let Some(area) = &mut self.area else { return };
        let buffer = if area.is_given {
            Ok(KEPT)
        } else {
            self.child.give(&area.memory, true)
        };
        match buffer {
            Ok(buffer) => {
                area.is_given = true;
                let size = Size {
                    buffer,
                    ..area.size
                };
                if self.session.ready() {
                    self.since_picture.get_or_insert_with(Instant::now);
                }
                self.send(ToPage::Size(size));
            }
            // Mostly because the page process is gone.
            Err(_) => self.stop(self.why_it_ended()),
        }
    }

    /// Lets the page process draw into its memory again.
    fn give_back(&mut self, size: u32) {
        self.conversation.give_back(ToPage::BufferBack { size });
    }

    fn send(&self, message: ToPage) {
        self.conversation.send(message);
    }

    fn stop(&mut self, stop: Stop) {
        self.child.kill();
        self.conversation.end();
        self.hung = false;
        self.since_stop = None;
        self.area = None;
        self.pending = Waiting::new();
        self.status = Status::Stopped(stop.clone());
        self.changes.push(Change::Stopped(stop));
    }

    /// True once the page process has ended, waiting at most `wait`.
    pub fn has_ended(&self, wait: std::time::Duration) -> bool {
        let wait = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
        self.child.exit_code(wait).is_some()
    }

    /// Asks the page process to end, then ends it.
    pub fn close(&mut self) {
        if !matches!(self.status, Status::Stopped(_)) {
            self.send(ToPage::Close);
            self.stop(Stop::Closed);
        }
    }
}

impl Drop for PageProcess {
    fn drop(&mut self) {
        // The reader thread holds the process too; ending it ends that thread.
        self.child.kill();
    }
}

#[cfg(test)]
mod tests {
    use crate::{conversation::MOST_WAITING, frame::HEADER, message::Kind};

    #[test]
    fn what_waits_from_one_page_process_is_about_2_mib_of_the_longest_messages() {
        let longest = Kind::longest_to_browser() + HEADER;
        assert!(MOST_WAITING * longest < 2200 << 10, "{longest}");
    }
}
