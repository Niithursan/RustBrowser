//! The page program's loop: it receives messages from the browser, calls the
//! own engine and sends back pictures and the engine's events. It is the only
//! translator between the engine's events and messages; the engine never
//! builds a message.
//!
//! A thread of its own reads the browser's messages, so that the loop can work on a page
//! that loads for as long as there is no message, a little at a time, and still answers
//! and takes input meanwhile.
//!
//! The loop knows nothing about Windows: the memory the browser shares comes
//! through [`Memory`], so the loop is tested on every system.

use own_engine::{
    Delivery, Event, FileId, Fonts, Input, Notice as EngineNotice, Page, Picture, TooLong,
    Viewport, Wanted,
};
use page_bridge::message::{
    self, Button, FONT_FILES, FileKind, FilePart, Found, Key, Modifiers, Notice, Opening, Opens,
    Press, ReadError, Reader, SheetProblem, Size, ToBrowser, ToPage, Writer,
};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::Duration,
};
use web_address::WebAddress;

// The engine asks only for files whose addresses fit into a message.
const _: () = assert!(own_engine::MAX_ADDRESS == message::MAX_ADDRESS);
const _: () = assert!(own_engine::MAX_COPIED == message::MAX_COPIED);
const _: () = assert!(own_engine::MOST_FOUND == message::MOST_FOUND as usize);
const _: () = assert!(own_engine::LONGEST_LINE == message::MARKED_LINE);
// A letter takes at most 4 bytes.
const _: () = assert!(own_engine::MOST_LOOKED_FOR * 4 <= message::MAX_FIND);

/// How long the loop works on loading a page before it looks for a message again.
const SLICE: Duration = Duration::from_millis(2);
/// How many messages may wait for the loop. A page's contents are the largest, with at
/// most 64 KiB each.
const WAITING: usize = 16;

/// The memory the browser gives the page process, by the handle numbers it sends.
pub trait Memory {
    type Picture: PictureMemory;
    /// Maps the picture memory of a new size, `length` bytes, for writing.
    fn picture(&mut self, handle: u64, length: usize) -> Option<Self::Picture>;
    /// Reads the twelve fonts, one after the other, from read-only memory.
    fn fonts(&mut self, handle: u64, lengths: [u32; FONT_FILES.len()]) -> Option<Fonts>;
    /// Tries what [`Misbehaviour::Attack`] was told to, and says how it went.
    #[cfg(feature = "misbehave")]
    fn attack(&mut self, order: &str) -> String {
        format!("cannot {order}")
    }
}

/// Picture memory the page process may write while it holds it.
pub trait PictureMemory {
    fn write(&mut self, bytes: &[u8]);
}

/// Why the loop ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Exit {
    /// The browser asked it to close, or closed its end between messages.
    Closed,
    /// The browser sent something this page program cannot act on.
    BadMessage(&'static str),
    /// A pipe failed.
    Broken,
    /// Asked to crash (test builds only); the program then aborts.
    #[cfg(feature = "misbehave")]
    Crash,
    /// Asked to stop answering, to use too much of its own memory or of shared
    /// memory, after its first picture (test builds only); the program does so.
    #[cfg(feature = "misbehave")]
    Then(Misbehaviour),
}

impl Exit {
    pub fn code(&self) -> i32 {
        match self {
            Exit::Closed => 0,
            Exit::BadMessage(_) => 3,
            Exit::Broken => 4,
            #[cfg(feature = "misbehave")]
            Exit::Crash | Exit::Then(_) => 5,
        }
    }
}

/// What the misbehaving mode sends as text to copy and must never reach the clipboard.
#[cfg(feature = "misbehave")]
pub const WRONG_TEXT: &str = "must not be copied";

/// In every page program built with the misbehaving mode, so that the packaging
/// (`packaging/windows/package.ps1`) can refuse to ship one.
#[cfg(feature = "misbehave")]
pub const TEST_ONLY_MODES: &str = "rust-browser-page: built with test-only modes";

/// How the address of a page ends that never shows in [`Misbehaviour::Stall`].
#[cfg(feature = "misbehave")]
pub const NEVER_READY: &str = "/never-ready";
/// The same of one that shows but is never complete.
#[cfg(feature = "misbehave")]
pub const NEVER_COMPLETE: &str = "/never-complete";

/// The misbehaving mode, in test builds only. Each is something no correct
/// page process does, done in place of sending its first picture unless it says
/// otherwise, so tests can see the browser stop the page for the right cause.
#[cfg(feature = "misbehave")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Misbehaviour {
    /// Ends at once, as a crash would.
    Crash,
    /// Sends a title whose text is not UTF-8.
    BadMessage,
    /// Sends a picture for a size the browser never set.
    PictureNotFit,
    /// Skips a message number, so its picture arrives out of order.
    OutOfOrder,
    /// Reports that the engine stopped the page because its structure broke.
    BrokenStructure,
    /// Never sends a picture, but goes on answering.
    NoPicture,
    /// Asks for a file on the computer as soon as its first page is open.
    ImpossibleFile,
    /// Goes on answering, but never says that a page can be shown, or anything else about it,
    /// if its address ends in [`NEVER_READY`], nor that it is complete if that ends in
    /// [`NEVER_COMPLETE`].
    Stall,
    /// Sends its first picture, then stops answering.
    Hang,
    /// Sends its first picture, then takes more memory of its own than its
    /// job allows.
    GrowMemory,
    /// Sends its first picture, then makes shared memory of its own past the
    /// limit, which its job does not count.
    GrowSharedMemory,
    /// Sends its first picture, then goes on answering but takes each typed
    /// text as an order to attack something ([`Memory::attack`]), or to flood the
    /// browser with messages. How that went comes back as a title.
    Attack,
}

#[cfg(feature = "misbehave")]
impl Misbehaviour {
    pub const ALL: [Misbehaviour; 12] = [
        Misbehaviour::Crash,
        Misbehaviour::BadMessage,
        Misbehaviour::PictureNotFit,
        Misbehaviour::OutOfOrder,
        Misbehaviour::BrokenStructure,
        Misbehaviour::NoPicture,
        Misbehaviour::ImpossibleFile,
        Misbehaviour::Stall,
        Misbehaviour::Hang,
        Misbehaviour::GrowMemory,
        Misbehaviour::GrowSharedMemory,
        Misbehaviour::Attack,
    ];

    /// Its name on the page program's command line.
    pub fn name(self) -> &'static str {
        match self {
            Misbehaviour::Crash => "crash",
            Misbehaviour::BadMessage => "bad-message",
            Misbehaviour::PictureNotFit => "picture-not-fit",
            Misbehaviour::OutOfOrder => "out-of-order",
            Misbehaviour::BrokenStructure => "broken-structure",
            Misbehaviour::NoPicture => "no-picture",
            Misbehaviour::ImpossibleFile => "impossible-file",
            Misbehaviour::Stall => "stall",
            Misbehaviour::Hang => "hang",
            Misbehaviour::GrowMemory => "grow-memory",
            Misbehaviour::GrowSharedMemory => "grow-shared-memory",
            Misbehaviour::Attack => "attack",
        }
    }

    pub fn from_name(name: &str) -> Option<Misbehaviour> {
        Misbehaviour::ALL.into_iter().find(|how| how.name() == name)
    }
}

struct Area<P> {
    size: Size,
    memory: P,
    /// How many bytes that has.
    room: usize,
    picture: Picture,
    /// True while the browser has not copied the last picture.
    lent: bool,
}

/// A page that the browser had opened.
struct Opened {
    page: Page,
    /// It is one of the browser's own, which use files of the browser.
    own: bool,
    /// It can be drawn and takes input.
    ready: bool,
    /// All of it is there, but the browser has not heard so yet: it does once that is drawn.
    complete: bool,
    /// The browser stopped it before it was ready: without text it is not shown.
    stopped: bool,
    /// Its contents were damaged or ended too early: without text it is not shown either.
    broke_off: bool,
    /// Another page was opened in its place. If it comes back, it asks for nothing more, and
    /// the browser does not hear when it is complete.
    cut_off: bool,
    /// There may be something to do to load it.
    busy: bool,
    /// What the engine calls each file it asked the browser for; the browser knows them by
    /// their places here, counted from 1.
    files: Vec<FileId>,
    /// What has come of files so far.
    arriving: BTreeMap<u32, Arriving>,
    /// What it never says about this page ([`Misbehaviour::Stall`]).
    #[cfg(feature = "misbehave")]
    stalls: Option<&'static str>,
}

#[derive(Default)]
struct Arriving {
    /// Of a style sheet: its address in the end, and how its server sent it.
    sheet: Option<(String, own_engine::Sent)>,
    bytes: Vec<u8>,
}

struct Loop<'a, W: Write, M: Memory> {
    output: &'a mut W,
    writer: Writer,
    memory: &'a mut M,
    fonts: Option<Fonts>,
    /// The page the browser had opened last.
    opened: Option<Opened>,
    /// The page shown until that one is ready.
    before: Option<Opened>,
    /// The page before was given up early, for its memory: there is no way back to it.
    gave_up_before: bool,
    /// The number of the latest question about words in the latest page, 0 if the person
    /// looks for none.
    looks_for: u32,
    /// The number of the latest jump within a page, 0 before the first.
    jump: u32,
    /// The page area has the keyboard.
    focused: bool,
    area: Option<Area<M::Picture>>,
    /// The page has changed since its last picture.
    dirty: bool,
    /// How to misbehave instead of sending the first picture (test builds).
    #[cfg(feature = "misbehave")]
    misbehave: Option<Misbehaviour>,
    /// How the next text to copy is answered wrongly (test builds).
    #[cfg(feature = "misbehave")]
    miscopies: Option<String>,
    /// Typed text is an order to attack (test builds).
    #[cfg(feature = "misbehave")]
    attacks: bool,
}

/// Runs the page process until the browser closes it. `refused` is the error
/// opening the file it must not open, which the browser checks first.
pub fn serve<M: Memory>(
    process: u32,
    refused: u32,
    input: impl Read + Send + 'static,
    output: &mut impl Write,
    memory: &mut M,
) -> Exit {
    #[cfg(feature = "misbehave")]
    return run(process, refused, input, output, memory, None);
    #[cfg(not(feature = "misbehave"))]
    run(process, refused, input, output, memory)
}

/// Runs the page process as [`serve`] does, but misbehaving as `how` once its
/// first picture is drawn.
#[cfg(feature = "misbehave")]
pub fn serve_misbehaving<M: Memory>(
    process: u32,
    refused: u32,
    input: impl Read + Send + 'static,
    output: &mut impl Write,
    memory: &mut M,
    how: Misbehaviour,
) -> Exit {
    run(process, refused, input, output, memory, Some(how))
}

fn run<M: Memory>(
    process: u32,
    refused: u32,
    input: impl Read + Send + 'static,
    output: &mut impl Write,
    memory: &mut M,
    #[cfg(feature = "misbehave")] misbehave: Option<Misbehaviour>,
) -> Exit {
    let mut state = Loop {
        output,
        writer: Writer::new(process),
        memory,
        fonts: None,
        opened: None,
        before: None,
        gave_up_before: false,
        looks_for: 0,
        jump: 0,
        focused: false,
        area: None,
        dirty: false,
        #[cfg(feature = "misbehave")]
        misbehave,
        #[cfg(feature = "misbehave")]
        attacks: false,
        #[cfg(feature = "misbehave")]
        miscopies: None,
    };
    if !state.send(&ToBrowser::Started { refused }) {
        return Exit::Broken;
    }
    let Some(messages) = listen(process, input) else {
        return Exit::Broken;
    };
    loop {
        match state.step(&messages) {
            Ok(true) => {}
            Ok(false) => return Exit::Closed,
            Err(exit) => return exit,
        }
    }
}

/// Reads the browser's messages on a thread of its own, up to the first that is none.
/// `None` if there is no such thread.
fn listen(
    process: u32,
    mut input: impl Read + Send + 'static,
) -> Option<Receiver<Result<ToPage, ReadError>>> {
    let (tell, messages) = mpsc::sync_channel(WAITING);
    let read = move || {
        let mut reader = Reader::new(process);
        loop {
            let message = reader.from_browser(&mut input);
            let last = message.is_err();
            if tell.send(message).is_err() || last {
                return;
            }
        }
    };
    let thread = std::thread::Builder::new().name("messages".into());
    thread.spawn(read).ok()?;
    Some(messages)
}

impl<W: Write, M: Memory> Loop<'_, W, M> {
    fn send(&mut self, message: &ToBrowser) -> bool {
        let bytes = self.writer.to_browser(message);
        message::send(self.output, &bytes).is_ok()
    }

    #[cfg(feature = "misbehave")]
    fn send_bytes(&mut self, bytes: &[u8]) -> Result<(), Exit> {
        message::send(self.output, bytes).map_err(|_| Exit::Broken)
    }

    fn say(&mut self, message: &ToBrowser) -> Result<(), Exit> {
        self.send(message).then_some(()).ok_or(Exit::Broken)
    }

    /// Whether the latest page is the one to draw, not the page before.
    fn shows_latest(&self) -> bool {
        self.opened.as_ref().is_some_and(|opened| opened.ready)
    }

    /// The page to draw.
    fn shown(&self) -> Option<&Opened> {
        let latest = self.opened.as_ref().filter(|_| self.shows_latest());
        latest.or(self.before.as_ref())
    }

    fn can_draw(&self) -> bool {
        self.dirty && self.shown().is_some() && self.area.as_ref().is_some_and(|area| !area.lent)
    }

    /// Draws if there is something to draw, handles a message if one is there, or works
    /// on loading the page; with nothing to do, waits for a message, or until the page has
    /// something to do by itself. `Ok(false)` to close.
    fn step(&mut self, messages: &Receiver<Result<ToPage, ReadError>>) -> Result<bool, Exit> {
        if self.can_draw() {
            self.draw()?;
            return Ok(true);
        }
        let is_drawn = !self.dirty || self.area.is_none();
        if is_drawn
            && let Some(opened) = &mut self.opened
            && std::mem::take(&mut opened.complete)
        {
            #[cfg(feature = "misbehave")]
            if opened.stalls == Some(NEVER_COMPLETE) {
                return Ok(true);
            }
            let sent = self.send(&ToBrowser::Complete);
            return sent.then_some(true).ok_or(Exit::Broken);
        }
        let wait = match &self.opened {
            Some(opened) if opened.busy => Some(Duration::ZERO),
            Some(opened) => opened.page.resumes_in(),
            None => None,
        };
        let message = match wait {
            Some(wait) => messages.recv_timeout(wait),
            None => messages.recv().map_err(RecvTimeoutError::from),
        };
        let message = match message {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => {
                self.load()?;
                return Ok(true);
            }
            Err(RecvTimeoutError::Disconnected) => return Err(Exit::Broken),
        };
        match message {
            Ok(message) => self.handle(message),
            Err(ReadError::Closed) => Ok(false),
            Err(ReadError::Io(_)) => Err(Exit::Broken),
            Err(ReadError::Refused(_)) => Err(Exit::BadMessage("a message not in the format")),
        }
    }

    /// Works on loading the page and on decoding its pictures for a moment.
    fn load(&mut self) -> Result<(), Exit> {
        #[cfg(feature = "misbehave")]
        if let Some(opened) = &mut self.opened
            && opened.stalls == Some(NEVER_READY)
        {
            opened.busy = false;
            return Ok(());
        }
        if let Some(opened) = &mut self.opened {
            opened.busy = opened.page.work(SLICE);
            // Together they could take more than the page process may.
            if self.before.is_some() && !opened.ready && opened.page.needs_room() {
                self.before = None;
                self.give_up_before()?;
            }
        }
        self.report_events()
    }

    /// Keeps the page shown until now for as long as the next is not ready.
    fn keep_before(&mut self) -> Result<(), Exit> {
        // With one kept already, the latest page never showed.
        let latest = self.opened.take().filter(|latest| latest.ready);
        if self.before.is_some() || self.gave_up_before {
            return Ok(());
        }
        let Some(mut latest) = latest else {
            return Ok(());
        };
        if latest.page.needs_room() {
            return self.give_up_before();
        }
        latest.cut_off();
        self.before = Some(latest);
        Ok(())
    }

    fn give_up_before(&mut self) -> Result<(), Exit> {
        self.gave_up_before = true;
        self.say(&ToBrowser::BeforeGone)
    }

    fn open(&mut self, number: u32, keeps_before: bool, opening: Opening) -> Result<(), Exit> {
        let fonts = self
            .fonts
            .clone()
            .ok_or(Exit::BadMessage("a page before fonts"))?;
        if keeps_before {
            self.keep_before()?;
        } else {
            self.drop_before();
        }
        self.looks_for = 0;
        // A latest page that is not kept gives up its memory first.
        self.opened = None;
        self.say(&ToBrowser::PageOpened { number })?;
        let mut page = Page::open(&opening.address, engine_sent(opening.sent), fonts);
        if let Some([x, y]) = opening.scroll {
            page.start_at(x, y);
        }
        if let Some(area) = &self.area {
            set_viewport(&mut page, area.size)?;
        }
        page.input(Input::Focus(self.focused));
        self.opened = Some(Opened {
            page,
            own: WebAddress::parse(&opening.address).is_ok_and(|address| address.is_own()),
            ready: false,
            complete: false,
            stopped: false,
            broke_off: false,
            cut_off: false,
            busy: false,
            files: Vec::new(),
            arriving: BTreeMap::new(),
            #[cfg(feature = "misbehave")]
            stalls: [NEVER_READY, NEVER_COMPLETE].into_iter().find(|name| {
                self.misbehave == Some(Misbehaviour::Stall) && opening.address.ends_with(name)
            }),
        });
        #[cfg(feature = "misbehave")]
        if self.misbehave == Some(Misbehaviour::ImpossibleFile) {
            self.misbehave = None;
            let wanted = ToBrowser::Wanted {
                number: 1,
                kind: FileKind::Picture,
                address: "file:///C:/Windows/win.ini".into(),
            };
            return self.say(&wanted);
        }
        Ok(())
    }

    fn drop_before(&mut self) {
        self.before = None;
        self.gave_up_before = false;
    }

    /// The latest page was stopped or broke off, and has no text: it goes, and the page
    /// before is back.
    fn give_way(&mut self) -> Result<(), Exit> {
        self.go_back();
        self.say(&ToBrowser::NoText)
    }

    fn go_back(&mut self) {
        self.looks_for = 0;
        self.opened = self.before.take();
        self.gave_up_before = false;
        self.dirty = true;
        if let Some(before) = &mut self.opened {
            before.busy = true;
        }
    }

    /// The latest page can be shown.
    fn ready(&mut self) -> Result<(), Exit> {
        if let Some(opened) = &mut self.opened {
            opened.ready = true;
        }
        self.dirty = true;
        self.say(&ToBrowser::Ready)
    }

    /// Whether the latest page must not show as it is: it was stopped or broke off, and has no
    /// text. Stopped it shows all the same if there is no page before it any more; for one that
    /// broke off the browser has a page of its own.
    fn stays_hidden(&self) -> bool {
        let stopped_counts = !self.gave_up_before;
        self.opened.as_ref().is_some_and(|latest| {
            let must_have_text = latest.broke_off || latest.stopped && stopped_counts;
            !latest.ready && must_have_text && !latest.page.has_text()
        })
    }

    /// The page that contents or files are for.
    fn opened(&mut self) -> Result<&mut Opened, Exit> {
        let none = Exit::BadMessage("contents before a page");
        self.opened.as_mut().ok_or(none)
    }

    /// Asks the browser for a file, or says at once that it is missing if the page may not
    /// have it. The browser would end a page process that asked for that.
    fn want(&mut self, wanted: &Wanted) -> Result<(), Exit> {
        let Some(opened) = &mut self.opened else {
            return Ok(());
        };
        let address = may_ask(&wanted.address, opened.own).filter(|_| !opened.cut_off);
        let Some(address) = address else {
            opened.page.deliver(wanted.file, Delivery::Missing);
            opened.busy = true;
            return Ok(());
        };
        // What it wants once it was complete is for a new size of the page area.
        let was_complete = std::mem::take(&mut opened.complete);
        opened.files.push(wanted.file);
        let message = ToBrowser::Wanted {
            number: opened.files.len() as u32,
            kind: match wanted.kind {
                own_engine::FileKind::StyleSheet => FileKind::StyleSheet,
                own_engine::FileKind::Picture => FileKind::Picture,
            },
            address,
        };
        if was_complete {
            self.say(&ToBrowser::Complete)?;
        }
        self.say(&message)
    }

    /// Handles one message; `Ok(false)` to close.
    fn handle(&mut self, message: ToPage) -> Result<bool, Exit> {
        match message {
            ToPage::Fonts { memory, lengths } => {
                if self.fonts.is_some() {
                    return Err(Exit::BadMessage("fonts twice"));
                }
                let fonts = self
                    .memory
                    .fonts(memory, lengths)
                    .ok_or(Exit::BadMessage("fonts that cannot be read"))?;
                self.fonts = Some(fonts);
            }
            ToPage::Open {
                number,
                keeps_before,
                opening,
            } => self.open(number, keeps_before, opening)?,
            ToPage::Contents(piece) => {
                let opened = self.opened()?;
                opened.page.add(&piece);
                opened.busy = true;
            }
            ToPage::End => {
                let opened = self.opened()?;
                opened.page.end();
                opened.busy = true;
            }
            ToPage::File { number, part } => self.opened()?.file(number, part)?,
            ToPage::Size(size) => {
                let length = (size.width as usize) * (size.height as usize) * 4;
                // Unless it is kept, the old memory is released before the new is mapped.
                let kept = self.area.take().filter(|_| size.buffer == message::KEPT);
                let (mut picture, kept) = match kept {
                    Some(kept) => (kept.picture, Some((kept.memory, kept.room))),
                    None => (Picture::default(), None),
                };
                if !picture.resize(size.width, size.height) {
                    return Err(Exit::BadMessage("a size the engine does not draw"));
                }
                for opened in [&mut self.opened, &mut self.before].into_iter().flatten() {
                    set_viewport(&mut opened.page, size)?;
                    opened.page.set_hidden(false);
                    // Its styles may go by the size.
                    opened.busy = true;
                }
                let (memory, room) = if size.buffer == message::KEPT {
                    kept.filter(|&(_, room)| room >= length)
                        .ok_or(Exit::BadMessage("no picture memory for a size"))?
                } else {
                    let memory = self.memory.picture(size.buffer, length);
                    let cannot = Exit::BadMessage("picture memory that cannot be mapped");
                    (memory.ok_or(cannot)?, length)
                };
                self.area = Some(Area {
                    size,
                    memory,
                    room,
                    picture,
                    lent: false,
                });
                self.dirty = true;
            }
            ToPage::BufferBack { size } => {
                if let Some(area) = self.area.as_mut().filter(|a| a.size.number == size) {
                    area.lent = false;
                }
            }
            ToPage::Ping { number } => {
                if !self.send(&ToBrowser::StillHere { number }) {
                    return Err(Exit::Broken);
                }
            }
            ToPage::Key { key, modifiers } => self.input(Input::Key {
                key: engine_key(key),
                modifiers: engine_modifiers(modifiers),
            })?,
            #[cfg(feature = "misbehave")]
            ToPage::Text(order) if self.attacks => {
                if order.starts_with("copy ") {
                    self.order_copy(&order)?;
                    return Ok(true);
                }
                let went = match order.strip_prefix("flood ") {
                    Some(flood) if self.flood(flood)? => format!("{order}: 0"),
                    Some(_) => format!("{order}: not an order"),
                    None => self.memory.attack(&order),
                };
                if !self.send(&ToBrowser::Title(went)) {
                    return Err(Exit::Broken);
                }
            }
            ToPage::Text(text) => self.input(Input::Text(text))?,
            ToPage::Focus { gained } => {
                self.focused = gained;
                if let Some(before) = &mut self.before {
                    before.page.input(Input::Focus(gained));
                }
                self.input(Input::Focus(gained))?;
            }
            ToPage::PointerMoved { x, y, held } => {
                self.input(Input::PointerMoved { x, y, held })?;
                self.motion_handled()?;
            }
            ToPage::Wheel { x, y } => {
                self.input(Input::Wheel { x, y })?;
                self.motion_handled()?;
            }
            ToPage::PointerButton { x, y, button } => self.input(match button {
                Button::Down(Press { clicks, shift }) => Input::PointerPressed {
                    x,
                    y,
                    clicks,
                    shift,
                },
                Button::Up { control } => Input::PointerReleased { x, y, control },
                Button::MiddleDown => Input::MiddlePressed { x, y },
                Button::MiddleUp => Input::MiddleReleased { x, y },
            })?,
            ToPage::MenuAsked { number, x, y } => {
                let latest = self.opened.as_mut();
                let menu = latest.map(|opened| opened.page.menu_at(x, y));
                let (marked, link) = match menu {
                    None => (false, None),
                    Some(menu) => {
                        if let Some(changed) = menu.changed {
                            self.report(changed)?;
                        }
                        (menu.marked, menu.link)
                    }
                };
                self.say(&ToBrowser::MenuAt {
                    number,
                    marked,
                    link,
                })?;
            }
            #[cfg(feature = "misbehave")]
            ToPage::CopyAsked { number } if self.miscopies.is_some() => self.miscopy(number)?,
            ToPage::CopyAsked { number } => {
                let latest = self.opened.as_mut();
                let text = latest.map_or(Ok(String::new()), |opened| opened.page.selected_text());
                match text {
                    Ok(text) => {
                        for message in message::copied(number, &text) {
                            self.say(&message)?;
                        }
                    }
                    Err(TooLong) => {
                        let whole = false;
                        self.say(&ToBrowser::CopyEnd { number, whole })?;
                    }
                }
            }
            ToPage::MarkedLineAsked { number } => {
                let latest = self.opened.as_mut();
                let line = latest.and_then(|opened| opened.page.marked_line());
                let text = line.unwrap_or_default();
                self.say(&ToBrowser::MarkedLine { number, text })?;
            }
            ToPage::Find { number, words } => {
                self.find(number, |page| page.find_text(&words))?;
            }
            ToPage::FindNext { number, forward } => {
                self.find(number, |page| page.find_next(forward))?;
            }
            ToPage::FindClosed => {
                self.looks_for = 0;
                let latest = self.opened.as_mut();
                let events = latest.map(|opened| opened.page.close_find());
                for event in events.unwrap_or_default() {
                    self.report(event)?;
                }
            }
            ToPage::GoTo {
                number,
                address,
                scroll,
            } => {
                self.jump = number;
                let opened = self.opened()?;
                let to = opened.page.go_to(&address, scroll);
                // What comes near then may have to be made ready.
                opened.busy = true;
                if let Some([x, y]) = to {
                    self.report(Event::Scrolled { x, y })?;
                }
            }
            // Nothing is drawn without an area; the next size brings one.
            ToPage::Hidden => {
                self.area = None;
                for opened in [&mut self.opened, &mut self.before].into_iter().flatten() {
                    opened.page.set_hidden(true);
                }
            }
            ToPage::Stopped => self.opened()?.stopped = true,
            ToPage::BrokeOff => self.opened()?.broke_off = true,
            ToPage::DropBefore => self.drop_before(),
            ToPage::GoBack { number } => {
                if !self.send(&ToBrowser::PageOpened { number }) {
                    return Err(Exit::Broken);
                }
                if self.before.is_some() || self.gave_up_before {
                    self.go_back();
                } else {
                    // It gave way before it heard this, and is there already.
                    self.dirty = true;
                }
            }
            ToPage::Close => return Ok(false),
        }
        Ok(true)
    }

    /// Looks for something in the latest page and answers the question with this number.
    fn find(
        &mut self,
        number: u32,
        look: impl FnOnce(&mut Page) -> Vec<Event>,
    ) -> Result<(), Exit> {
        self.looks_for = number;
        let events = self.opened.as_mut().map(|opened| look(&mut opened.page));
        for event in events.unwrap_or_default() {
            self.report(event)?;
        }
        self.say_found()
    }

    /// Says how often the words looked for last are in the page.
    fn say_found(&mut self) -> Result<(), Exit> {
        let latest = self.opened.as_ref();
        let found = latest.and_then(|opened| opened.page.found());
        let found = found.unwrap_or_default();
        let found = Found {
            current: found.current.map_or(0, |at| at as u32 + 1),
            count: found.count as u32,
            more: found.more,
        };
        let number = self.looks_for;
        self.say(&ToBrowser::Found { number, found })
    }

    /// Gives input to the page, if there is one, and reports what it caused.
    fn input(&mut self, input: Input) -> Result<(), Exit> {
        let events = self.opened.as_mut().map(|opened| opened.page.input(input));
        for event in events.unwrap_or_default() {
            self.report(event)?;
        }
        Ok(())
    }

    /// Lets the browser send the moves and wheel turns it merged meanwhile.
    fn motion_handled(&mut self) -> Result<(), Exit> {
        self.say(&ToBrowser::MotionHandled)
    }

    /// Draws a picture into the shared memory and lends it to the browser.
    fn draw(&mut self) -> Result<(), Exit> {
        self.dirty = false;
        let shown = if self.shows_latest() {
            &mut self.opened
        } else {
            &mut self.before
        };
        let (Some(opened), Some(area)) = (shown, &mut self.area) else {
            return Ok(());
        };
        let page = &mut opened.page;
        // A page that has not shown yet draws nothing, nor does a stopped one, whose notice
        // was sent.
        let Some(drawn) = page.draw(&mut area.picture) else {
            return Ok(());
        };
        area.memory.write(area.picture.pixels());
        area.lent = true;
        let picture = ToBrowser::Picture {
            size: area.size.number,
            complete: drawn == own_engine::Drawn::Complete,
            background: page.background(),
        };
        // Laying the page out again can move the scroll position; this picture
        // already shows it there.
        self.report_events()?;
        self.dirty = false;
        #[cfg(feature = "misbehave")]
        if let Some(how) = self.misbehave.take_if(|how| *how != Misbehaviour::Stall) {
            return self.misbehave(how, picture);
        }
        if self.send(&picture) {
            Ok(())
        } else {
            Err(Exit::Broken)
        }
    }

    /// `copy unasked` sends text to copy at once; `copy twice`, `late`, `too-long` and
    /// `invalid` say how the next question for it is answered.
    #[cfg(feature = "misbehave")]
    fn order_copy(&mut self, order: &str) -> Result<(), Exit> {
        if order == "copy unasked" {
            for message in message::copied(1, WRONG_TEXT) {
                self.say(&message)?;
            }
        } else {
            self.miscopies = Some(order.to_owned());
        }
        self.say(&ToBrowser::Title(order.to_owned()))
    }

    #[cfg(feature = "misbehave")]
    fn miscopy(&mut self, number: u32) -> Result<(), Exit> {
        let text = match self.miscopies.take().as_deref() {
            Some("copy late") => {
                std::thread::sleep(std::time::Duration::from_millis(2500));
                WRONG_TEXT.to_owned()
            }
            Some("copy too-long") => "x".repeat(message::MAX_COPIED + 1),
            Some("copy invalid") => {
                let bytes = self.writer.copied_not_utf8(number);
                return self.send_bytes(&bytes);
            }
            Some("copy twice") => {
                for message in message::copied(number, "once") {
                    self.say(&message)?;
                }
                WRONG_TEXT.to_owned()
            }
            _ => return Ok(()),
        };
        for message in message::copied(number, &text) {
            self.say(&message)?;
        }
        Ok(())
    }

    /// Sends as many messages as `order` says, reading none meanwhile: titles, all
    /// different and as long as may be, scroll positions, which are among the shortest
    /// messages, or pictures for the latest size, whether or not the browser gave their
    /// memory back. `titles-and-grow` also takes a little more memory with each title.
    /// False if that was no order.
    #[cfg(feature = "misbehave")]
    fn flood(&mut self, order: &str) -> Result<bool, Exit> {
        let (what, count) = order.split_once(' ').unwrap_or_default();
        let mut message = match (what, &self.area) {
            ("titles" | "titles-and-grow", _) => ToBrowser::Title("x".repeat(message::MAX_TITLE)),
            ("scrolls", _) => ToBrowser::Scrolled {
                after: self.jump,
                x: 0.0,
                y: 1.0,
            },
            ("pictures", Some(area)) => ToBrowser::Picture {
                size: area.size.number,
                complete: true,
                background: [0; 3],
            },
            _ => return Ok(false),
        };
        let Ok(count) = count.parse::<u32>() else {
            return Ok(false);
        };
        let mut kept = Vec::new();
        for number in 0..count {
            if let ToBrowser::Title(title) = &mut message {
                title.replace_range(..10, &format!("{number:010}"));
            }
            if !self.send(&message) {
                return Err(Exit::Broken);
            }
            if what == "titles-and-grow" {
                kept.push(std::hint::black_box(vec![1_u8; 64 << 10]));
            }
        }
        Ok(true)
    }

    /// Does `how` in place of sending `picture`.
    #[cfg(feature = "misbehave")]
    fn misbehave(&mut self, how: Misbehaviour, picture: ToBrowser) -> Result<(), Exit> {
        let bytes = match how {
            Misbehaviour::Crash => return Err(Exit::Crash),
            Misbehaviour::BadMessage => self.writer.title_not_utf8(),
            Misbehaviour::PictureNotFit => {
                let ToBrowser::Picture {
                    size,
                    complete,
                    background,
                } = picture
                else {
                    return Ok(());
                };
                self.writer.to_browser(&ToBrowser::Picture {
                    size: size.wrapping_add(1),
                    complete,
                    background,
                })
            }
            Misbehaviour::OutOfOrder => {
                self.writer.skip();
                self.writer.to_browser(&picture)
            }
            Misbehaviour::BrokenStructure => self
                .writer
                .to_browser(&ToBrowser::Notice(Notice::BrokenStructure)),
            Misbehaviour::Attack => {
                self.attacks = true;
                self.writer.to_browser(&picture)
            }
            // Done before any picture.
            Misbehaviour::ImpossibleFile => self.writer.to_browser(&picture),
            // Goes by the page, and is never given up.
            Misbehaviour::Stall => self.writer.to_browser(&picture),
            // The memory stays lent, so nothing is drawn after it either.
            Misbehaviour::NoPicture => return Ok(()),
            Misbehaviour::Hang | Misbehaviour::GrowMemory | Misbehaviour::GrowSharedMemory => {
                let bytes = self.writer.to_browser(&picture);
                message::send(self.output, &bytes).map_err(|_| Exit::Broken)?;
                return Err(Exit::Then(how));
            }
        };
        message::send(self.output, &bytes).map_err(|_| Exit::Broken)
    }

    /// Sends what the engine reported, as messages.
    fn report_events(&mut self) -> Result<(), Exit> {
        while let Some(event) = self.opened.as_mut().and_then(|o| o.page.next_event()) {
            self.report(event)?;
        }
        Ok(())
    }

    fn report(&mut self, event: Event) -> Result<(), Exit> {
        let message = match event {
            Event::Title(title) => ToBrowser::Title(title),
            Event::Scrolled { x, y } => {
                self.dirty = true;
                let after = self.jump;
                ToBrowser::Scrolled { after, x, y }
            }
            Event::LinkFollowed { address, opens } => ToBrowser::LinkFollowed {
                address,
                opens: match opens {
                    own_engine::Opens::Here => Opens::Here,
                    own_engine::Opens::InFront => Opens::InFront,
                    own_engine::Opens::Behind => Opens::Behind,
                },
            },
            Event::Notice(EngineNotice::TooLarge) => ToBrowser::Notice(Notice::TooLarge),
            Event::Notice(EngineNotice::BrokenStructure) => {
                ToBrowser::Notice(Notice::BrokenStructure)
            }
            Event::Notice(EngineNotice::Incomplete) => {
                let latest = self.opened()?;
                // One that was stopped ends early for that.
                latest.broke_off |= !latest.stopped;
                ToBrowser::Notice(Notice::Incomplete)
            }
            Event::Notice(EngineNotice::FilesLeftOut) => ToBrowser::Notice(Notice::FilesLeftOut),
            Event::StyleSheetMissing { file, problem } => {
                let files = &self.opened()?.files;
                let at = files.iter().position(|asked| Some(*asked) == file);
                ToBrowser::StyleSheetMissing {
                    number: at.map_or(0, |at| at as u32 + 1),
                    problem: match problem {
                        own_engine::SheetProblem::Missing => SheetProblem::Missing,
                        own_engine::SheetProblem::Damaged => SheetProblem::Damaged,
                        own_engine::SheetProblem::TooLarge => SheetProblem::TooLarge,
                    },
                }
            }
            Event::Forwards(address) => ToBrowser::Forwards { address },
            Event::Wanted(wanted) => return self.want(&wanted),
            Event::Ready if self.stays_hidden() => return Ok(()),
            Event::Ready => return self.ready(),
            Event::Found if self.looks_for > 0 => return self.say_found(),
            Event::Found => return Ok(()),
            Event::Changed => {
                let is_ready = self.opened.as_ref().is_some_and(|opened| opened.ready);
                if !is_ready && !self.stays_hidden() {
                    return self.ready();
                }
                // The next picture shows it.
                self.dirty |= is_ready;
                return Ok(());
            }
            Event::Complete => {
                if self.stays_hidden() {
                    return self.give_way();
                }
                let is_ready = self.opened.as_ref().is_some_and(|opened| opened.ready);
                if let Some(opened) = &mut self.opened {
                    opened.complete = !opened.cut_off;
                }
                return if is_ready { Ok(()) } else { self.ready() };
            }
            // Events added to the engine later have no message yet.
            _ => return Ok(()),
        };
        if self.send(&message) {
            Ok(())
        } else {
            Err(Exit::Broken)
        }
    }
}

fn engine_key(key: Key) -> own_engine::Key {
    use own_engine::Key as Engine;
    match key {
        Key::Character(character) => Engine::Character(character),
        Key::Up => Engine::Up,
        Key::Down => Engine::Down,
        Key::Left => Engine::Left,
        Key::Right => Engine::Right,
        Key::PageUp => Engine::PageUp,
        Key::PageDown => Engine::PageDown,
        Key::Home => Engine::Home,
        Key::End => Engine::End,
        Key::Enter => Engine::Enter,
        Key::Tab => Engine::Tab,
        Key::Escape => Engine::Escape,
        Key::Backspace => Engine::Backspace,
        Key::Insert => Engine::Insert,
        Key::Delete => Engine::Delete,
    }
}

fn engine_sent(sent: message::Sent) -> own_engine::Sent {
    own_engine::Sent {
        encoding: sent.encoding,
        gzip: sent.gzip,
    }
}

fn engine_modifiers(held: Modifiers) -> own_engine::Modifiers {
    own_engine::Modifiers {
        shift: held.shift,
        control: held.control,
        alt: held.alt,
    }
}

impl Opened {
    /// Nothing more comes of it: what it still waits for is missing.
    fn cut_off(&mut self) {
        self.cut_off = true;
        self.complete = false;
        self.page.end();
        self.arriving.clear();
        for file in &self.files {
            self.page.deliver(*file, Delivery::Missing);
        }
    }

    /// Takes what came of a file, and hands it to the engine once it is whole.
    fn file(&mut self, number: u32, part: FilePart) -> Result<(), Exit> {
        let at = (number as usize).checked_sub(1);
        let file = at.and_then(|at| self.files.get(at).copied());
        let file = file.ok_or(Exit::BadMessage("a file never asked for"))?;
        let delivery = match part {
            FilePart::StyleSheet { address, sent } => {
                let sheet = Some((address, engine_sent(sent)));
                self.arriving.entry(number).or_default().sheet = sheet;
                return Ok(());
            }
            FilePart::Contents(piece) => {
                let arriving = self.arriving.entry(number).or_default();
                arriving.bytes.extend(piece);
                return Ok(());
            }
            FilePart::Whole => {
                let Arriving { sheet, bytes } = self.arriving.remove(&number).unwrap_or_default();
                match sheet {
                    Some((address, sent)) => Delivery::StyleSheet {
                        address,
                        sent,
                        bytes,
                    },
                    None => Delivery::Picture(bytes),
                }
            }
            FilePart::Missing => {
                self.arriving.remove(&number);
                Delivery::Missing
            }
        };
        self.busy = true;
        let taken = self.page.deliver(file, delivery);
        taken
            .then_some(())
            .ok_or(Exit::BadMessage("a file twice or of another kind"))
    }
}

/// The address to ask the browser for in place of this one: only `https`, which `http`
/// becomes, and for the browser's own pages also the browser's own.
fn may_ask(address: &str, own: bool) -> Option<String> {
    let address = WebAddress::parse(address).ok()?;
    if own && address.is_own() {
        return Some(address.as_str().to_owned());
    }
    Some(address.over_https()?.as_str().to_owned())
}

fn set_viewport(page: &mut Page, size: Size) -> Result<(), Exit> {
    let viewport = Viewport {
        width: size.width,
        height: size.height,
        scale: size.scale,
        scrollbar: size.scrollbar,
    };
    if page.set_viewport(viewport) {
        Ok(())
    } else {
        Err(Exit::BadMessage("a size the engine does not draw"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use own_engine::{PageFile, Resources};
    use page_bridge::message::Refused;
    use std::{
        collections::HashMap,
        io::PipeWriter,
        sync::{Arc, Mutex, mpsc::RecvTimeoutError},
    };

    /// Memory handed out by number, shared with the test.
    #[derive(Default)]
    struct TestMemory {
        pictures: HashMap<u64, Arc<Mutex<Vec<u8>>>>,
        fonts: Option<Fonts>,
    }

    struct TestPicture(Arc<Mutex<Vec<u8>>>);

    impl PictureMemory for TestPicture {
        fn write(&mut self, bytes: &[u8]) {
            self.0.lock().unwrap()[..bytes.len()].copy_from_slice(bytes);
        }
    }

    impl Memory for TestMemory {
        type Picture = TestPicture;
        fn picture(&mut self, handle: u64, length: usize) -> Option<TestPicture> {
            let memory = self.pictures.get(&handle)?;
            (memory.lock().unwrap().len() == length).then(|| TestPicture(Arc::clone(memory)))
        }
        fn fonts(&mut self, handle: u64, _: [u32; FONT_FILES.len()]) -> Option<Fonts> {
            (handle == 1).then(|| self.fonts.clone()).flatten()
        }
    }

    fn fonts() -> Fonts {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/fonts");
        let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
        Fonts::new(Fonts::NAMES.map(read))
    }

    #[test]
    fn the_browser_sends_the_fonts_in_the_engines_order() {
        assert_eq!(FONT_FILES, Fonts::NAMES);
    }

    /// The browser's warning of a picture cut short names the limit.
    #[test]
    fn the_browser_knows_the_engines_drawing_limit() {
        assert_eq!(
            page_bridge::message::MAX_DRAWING_STEPS,
            own_engine::MAX_DRAWING_STEPS
        );
    }

    #[test]
    fn the_browser_allows_as_many_files_as_the_engine_asks_for() {
        assert_eq!(message::MAX_FILES, own_engine::MOST_FILES);
    }

    /// The picture in the page, by its address.
    const HOUSE: (&str, &[u8]) = (
        "rust-browser:test/pictures-house.png",
        include_bytes!("../../engine/pages/pictures-house.png"),
    );

    const PAGE: &[u8] =
        b"<title>Test page</title><style>p { color: green }</style><p>Hello from the page process\
          <img src=pictures-house.png>";

    /// A page, with the files that the browser has for it.
    #[derive(Clone)]
    struct Content {
        address: &'static str,
        html: Vec<u8>,
        files: Vec<(&'static str, &'static [u8])>,
    }

    fn content() -> Content {
        Content {
            address: "rust-browser:test/start",
            html: PAGE.to_vec(),
            files: vec![HOUSE],
        }
    }

    /// What the browser does in a test.
    #[derive(Clone)]
    enum Does {
        Says(ToPage),
        /// Opens a page this far down, gives it its files and waits until it is complete.
        /// It shows only then, however slow the computer, if it has no pictures.
        Opens(u32, f32, Content),
    }

    impl From<ToPage> for Does {
        fn from(message: ToPage) -> Does {
            Does::Says(message)
        }
    }

    fn open(number: u32, content: Content) -> Does {
        Does::Opens(number, 0.0, content)
    }

    fn start(number: u32, scroll: f32, address: &str) -> ToPage {
        ToPage::Open {
            number,
            keeps_before: true,
            opening: Opening {
                address: address.into(),
                sent: message::Sent {
                    encoding: Some("utf-8".into()),
                    gzip: false,
                },
                scroll: Some([0.0, scroll]),
            },
        }
    }

    fn told(number: u32, part: FilePart) -> ToPage {
        ToPage::File { number, part }
    }

    fn opened(number: u32) -> ToBrowser {
        ToBrowser::PageOpened { number }
    }

    fn size(number: u32, width: u32, height: u32, buffer: u64) -> Does {
        Does::Says(ToPage::Size(Size {
            number,
            width,
            height,
            scale: 1.0,
            scrollbar: 0,
            buffer,
        }))
    }

    fn fonts_message() -> Does {
        Does::Says(ToPage::Fonts {
            memory: 1,
            lengths: [0; FONT_FILES.len()],
        })
    }

    /// The browser's side of a page process that runs in another thread.
    struct Browser {
        writer: Writer,
        input: PipeWriter,
        output: Receiver<Result<ToBrowser, ReadError>>,
        /// Everything it was sent.
        heard: Vec<ToBrowser>,
        /// Why a message was refused, if one was.
        refused: Option<Refused>,
    }

    impl Browser {
        /// A page process that has ended hears nothing.
        fn say(&mut self, message: &ToPage) {
            let _ = message::send(&mut self.input, &self.writer.to_page(message));
        }

        /// The next message. `None` once there are no more.
        fn hear(&mut self) -> Option<ToBrowser> {
            match self.output.recv_timeout(Duration::from_secs(60)) {
                Ok(Ok(message)) => {
                    self.heard.push(message.clone());
                    Some(message)
                }
                Ok(Err(ReadError::Refused(refused))) => {
                    self.refused = Some(refused);
                    None
                }
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => None,
                Err(RecvTimeoutError::Timeout) => {
                    // Lets the page process end, so that the test does.
                    self.input = std::io::pipe().unwrap().1;
                    panic!("nothing more after {:?}", self.heard);
                }
            }
        }

        /// Everything up to this message, or to the last.
        fn hear_until(&mut self, last: &ToBrowser) -> Vec<ToBrowser> {
            let from = self.heard.len();
            while let Some(message) = self.hear()
                && message != *last
            {}
            self.heard[from..].to_vec()
        }

        fn does(&mut self, does: &Does) {
            let (number, scroll, content) = match does {
                Does::Says(message) => return self.say(message),
                Does::Opens(number, scroll, content) => (*number, *scroll, content),
            };
            self.say(&start(number, scroll, content.address));
            // Nothing shows before this style sheet is said to be missing, and then all of
            // the page is there.
            let mut html = content.html.clone();
            let doctype = b"<!DOCTYPE html>";
            let at = if html.starts_with(doctype) {
                doctype.len()
            } else {
                0
            };
            html.splice(at..at, *b"<link rel=stylesheet href=none.css>");
            for piece in html.chunks(message::MAX_PIECE) {
                self.say(&ToPage::Contents(piece.to_vec()));
            }
            self.say(&ToPage::End);
            while let Some(message) = self.hear()
                && message != ToBrowser::Complete
            {
                let ToBrowser::Wanted {
                    number, address, ..
                } = message
                else {
                    continue;
                };
                match content.files.iter().find(|file| file.0 == address) {
                    Some((_, bytes)) => {
                        self.say(&told(number, FilePart::Contents(bytes.to_vec())));
                        self.say(&told(number, FilePart::Whole));
                    }
                    None => self.say(&told(number, FilePart::Missing)),
                }
            }
        }
    }

    /// Runs the loop, misbehaving as `how` if given, while `browse` is its browser.
    /// Returns why it ended, everything it sent and why a message was refused, if one was.
    fn converse(
        memory: &mut TestMemory,
        how: Option<Misbehaviour>,
        browse: impl FnOnce(&mut Browser),
    ) -> (Exit, Vec<ToBrowser>, Option<Refused>) {
        let (from_browser, input) = std::io::pipe().unwrap();
        let (mut output, mut to_browser) = std::io::pipe().unwrap();
        let (tell, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = Reader::new(4);
            loop {
                let message = reader.from_page(&mut output);
                let last = message.is_err();
                if tell.send(message).is_err() || last {
                    return;
                }
            }
        });
        let mut browser = Browser {
            writer: Writer::new(4),
            input,
            output: heard,
            heard: Vec::new(),
            refused: None,
        };
        std::thread::scope(|threads| {
            let program = threads.spawn(move || match how {
                Some(how) => serve_misbehaving(4, 5, from_browser, &mut to_browser, memory, how),
                None => serve(4, 5, from_browser, &mut to_browser, memory),
            });
            browse(&mut browser);
            // Closes the browser's end.
            browser.input = std::io::pipe().unwrap().1;
            while browser.hear().is_some() {}
            (program.join().unwrap(), browser.heard, browser.refused)
        })
    }

    /// Runs the loop while the browser does this. Returns why it ended and what it sent,
    /// but for what pages say while they load, which has tests of its own.
    fn run(memory: &mut TestMemory, does: &[Does]) -> (Exit, Vec<ToBrowser>) {
        let (exit, sent, refused) = run_as(memory, does, None);
        assert_eq!(refused, None);
        (exit, sent)
    }

    fn run_as(
        memory: &mut TestMemory,
        does: &[Does],
        how: Option<Misbehaviour>,
    ) -> (Exit, Vec<ToBrowser>, Option<Refused>) {
        let (exit, mut sent, refused) = converse(memory, how, |browser| {
            does.iter().for_each(|does| browser.does(does));
        });
        sent.retain(|message| {
            !matches!(
                message,
                ToBrowser::Wanted { .. }
                    | ToBrowser::StyleSheetMissing { .. }
                    | ToBrowser::Forwards { .. }
                    | ToBrowser::Ready
                    | ToBrowser::Complete
            )
        });
        (exit, sent, refused)
    }

    fn memory_with(buffers: &[(u64, usize)]) -> TestMemory {
        TestMemory {
            pictures: buffers
                .iter()
                .map(|&(handle, length)| (handle, Arc::new(Mutex::new(vec![0; length]))))
                .collect(),
            fonts: Some(fonts()),
        }
    }

    #[test]
    fn the_picture_of_a_smaller_size_goes_into_the_same_memory() {
        let mut memory = memory_with(&[(7, 60 * 40 * 4)]);
        let shared = Arc::clone(&memory.pictures[&7]);
        let is_picture = |message: &ToBrowser| matches!(message, ToBrowser::Picture { .. });
        let (exit, ..) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 60, 40, 7));
            browser.does(&open(1, content()));
            for (number, width, height) in [(2, 50, 40), (3, 40, 60), (4, 60, 40)] {
                browser.does(&size(number, width, height, message::KEPT));
                while browser.hear().is_some_and(|message| !is_picture(&message)) {}
                let wanted = engine_picture(width, height);
                assert!(shared.lock().unwrap()[..wanted.len()] == wanted);
            }
        });
        assert_eq!(exit, Exit::Closed);
    }

    #[test]
    fn a_size_without_memory_or_with_too_little_ends_the_page_process() {
        let ends = Exit::BadMessage("no picture memory for a size");
        let mut memory = memory_with(&[(7, 20 * 10 * 4)]);
        let first = size(1, 20, 10, message::KEPT);
        assert_eq!(run(&mut memory, &[fonts_message(), first]).0, ends);
        let sizes = [size(1, 20, 10, 7), size(2, 20, 11, message::KEPT)];
        assert_eq!(run(&mut memory, &sizes).0, ends);
        // Hidden, it gave it up.
        let hidden = [
            size(1, 20, 10, 7),
            Does::Says(ToPage::Hidden),
            size(2, 20, 10, message::KEPT),
        ];
        assert_eq!(run(&mut memory, &hidden).0, ends);
    }

    fn engine_picture(width: u32, height: u32) -> Vec<u8> {
        let resources = Resources {
            fonts: fonts(),
            style_sheets: vec![],
            images: vec![PageFile {
                address: HOUSE.0.into(),
                bytes: HOUSE.1.to_vec(),
            }],
        };
        let mut page = Page::load(PAGE, "rust-browser:test/start", resources);
        assert!(page.set_viewport(Viewport {
            width,
            height,
            scale: 1.0,
            scrollbar: 0
        }));
        let mut picture = Picture::new(width, height).unwrap();
        page.draw(&mut picture).unwrap();
        picture.pixels().to_vec()
    }

    #[test]
    fn the_page_is_drawn_into_the_browsers_memory_exactly_as_the_engine_draws_it() {
        let mut memory = memory_with(&[(7, 300 * 120 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            // It has its size last, or a slow computer could draw it without its picture.
            &[fonts_message(), open(1, content()), size(1, 300, 120, 7)],
        );
        assert_eq!(exit, Exit::Closed);
        assert_eq!(
            sent,
            [
                ToBrowser::Started { refused: 5 },
                opened(1),
                ToBrowser::Title("Test page".into()),
                ToBrowser::Picture {
                    size: 1,
                    complete: true,
                    background: [255; 3],
                },
            ]
        );
        let drawn = memory.pictures[&7].lock().unwrap().clone();
        assert_eq!(drawn, engine_picture(300, 120));
        assert!(drawn.iter().any(|&b| b != 255), "the picture is blank");
    }

    #[test]
    fn each_new_size_gets_one_picture_drawn_for_it() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4), (8, 50 * 30 * 4)]);
        let (_, sent) = run(
            &mut memory,
            &[
                fonts_message(),
                open(1, content()),
                size(1, 40, 30, 7),
                size(2, 50, 30, 8),
                ToPage::BufferBack { size: 1 }.into(),
                ToPage::BufferBack { size: 2 }.into(),
            ],
        );
        let pictures: Vec<_> = sent
            .iter()
            .filter(|m| matches!(m, ToBrowser::Picture { .. }))
            .collect();
        assert_eq!(
            pictures,
            [
                &ToBrowser::Picture {
                    size: 1,
                    complete: true,
                    background: [255; 3],
                },
                &ToBrowser::Picture {
                    size: 2,
                    complete: true,
                    background: [255; 3],
                },
            ]
        );
        assert_eq!(*memory.pictures[&8].lock().unwrap(), engine_picture(50, 30));
    }

    const TALL: &[u8] =
        b"<!DOCTYPE html><style>html { background: #102030 } body { margin: 0 } div { height: 1000px }</style><div></div>";

    fn tall() -> Does {
        open(
            1,
            Content {
                html: TALL.to_vec(),
                ..content()
            },
        )
    }

    fn key(key: Key) -> Does {
        Does::Says(ToPage::Key {
            key,
            modifiers: Modifiers::default(),
        })
    }

    fn scrolled(y: f32) -> ToBrowser {
        scrolled_after(0, y)
    }

    fn scrolled_after(after: u32, y: f32) -> ToBrowser {
        ToBrowser::Scrolled { after, x: 0.0, y }
    }

    #[test]
    fn a_jump_is_answered_with_its_number_and_drawn() {
        let go_to = |number, part: &str, scroll| {
            Does::Says(ToPage::GoTo {
                number,
                address: format!("rust-browser:test/x{part}"),
                scroll,
            })
        };
        let picture = || ToBrowser::Picture {
            size: 1,
            complete: true,
            background: [0x10, 0x20, 0x30],
        };
        let html = b"<!DOCTYPE html><style>html { background: #102030 } body { margin: 0 }
            div { height: 500px }</style><div></div><div id=x></div>";
        let mut memory = memory_with(&[(7, 40 * 100 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            &[
                fonts_message(),
                size(1, 40, 100, 7),
                open(
                    1,
                    Content {
                        html: html.to_vec(),
                        ..content()
                    },
                ),
                ToPage::BufferBack { size: 1 }.into(),
                go_to(1, "#x", None),
                ToPage::BufferBack { size: 1 }.into(),
                // Answered also if the page stays where it is.
                go_to(2, "#nothing", None),
                ToPage::BufferBack { size: 1 }.into(),
                key(Key::Down),
                ToPage::BufferBack { size: 1 }.into(),
                go_to(3, "", Some([0.0, 30.0])),
            ],
        );
        assert_eq!(exit, Exit::Closed);
        let positions = sent
            .iter()
            .filter(|m| matches!(m, ToBrowser::Scrolled { .. }));
        assert_eq!(
            positions.cloned().collect::<Vec<_>>(),
            [
                scrolled_after(1, 500.0),
                scrolled_after(2, 500.0),
                scrolled_after(2, 540.0),
                scrolled_after(3, 30.0),
            ]
        );
        assert_eq!(sent.last(), Some(&picture()));
    }

    #[test]
    fn a_jump_to_a_part_that_never_comes_is_answered_when_the_page_is_complete() {
        let mut memory = memory_with(&[(7, 40 * 100 * 4)]);
        let (exit, ..) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 40, 100, 7));
            browser.say(&start(1, 0.0, "rust-browser:test/x"));
            let html = "<!DOCTYPE html><p>text</p><div style='height: 500px'></div>";
            let html = html.to_owned() + &" ".repeat(100);
            browser.say(&ToPage::Contents(html.into_bytes()));
            browser.hear_until(&ToBrowser::Ready);
            browser.say(&ToPage::GoTo {
                number: 1,
                address: "rust-browser:test/x#late".into(),
                scroll: None,
            });
            // Answers after what was said before it.
            browser.say(&ToPage::Ping { number: 1 });
            let heard = browser.hear_until(&ToBrowser::StillHere { number: 1 });
            let is_position = |m: &ToBrowser| matches!(m, ToBrowser::Scrolled { .. });
            assert!(!heard.iter().any(is_position), "{heard:?}");
            browser.say(&ToPage::BufferBack { size: 1 });
            browser.say(&ToPage::End);
            let mut heard = browser.hear_until(&ToBrowser::Complete);
            heard.retain(is_position);
            assert_eq!(heard, [scrolled_after(1, 0.0)]);
        });
        assert_eq!(exit, Exit::Closed);
    }

    #[test]
    fn scrolling_reports_the_position_and_draws_once_for_everything_handled_meanwhile() {
        let picture = || ToBrowser::Picture {
            size: 1,
            complete: true,
            background: [0x10, 0x20, 0x30],
        };
        let mut memory = memory_with(&[(7, 40 * 100 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            &[
                fonts_message(),
                size(1, 40, 100, 7),
                tall(),
                // The browser still has the first picture.
                ToPage::Wheel { x: 0.0, y: 120.0 }.into(),
                key(Key::Down),
                ToPage::BufferBack { size: 1 }.into(),
                key(Key::End),
                ToPage::BufferBack { size: 1 }.into(),
                // Nothing further down, so nothing to draw.
                key(Key::End),
                ToPage::Wheel { x: 0.0, y: 120.0 }.into(),
            ],
        );
        assert_eq!(exit, Exit::Closed);
        assert_eq!(
            sent[1..],
            [
                opened(1),
                picture(),
                scrolled(120.0),
                ToBrowser::MotionHandled,
                scrolled(160.0),
                picture(),
                scrolled(900.0),
                picture(),
                ToBrowser::MotionHandled,
            ]
        );
    }

    #[test]
    fn a_hidden_page_draws_nothing_until_it_gets_memory_again() {
        let picture = |size| ToBrowser::Picture {
            size,
            complete: true,
            background: [0x10, 0x20, 0x30],
        };
        let mut memory = memory_with(&[(7, 40 * 100 * 4), (8, 40 * 100 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            &[
                fonts_message(),
                size(1, 40, 100, 7),
                tall(),
                ToPage::Hidden.into(),
                // Sent before it was hidden; there is no memory to draw into.
                ToPage::BufferBack { size: 1 }.into(),
                ToPage::Wheel { x: 0.0, y: 120.0 }.into(),
                ToPage::Ping { number: 1 }.into(),
                size(2, 40, 100, 8),
            ],
        );
        assert_eq!(exit, Exit::Closed);
        assert_eq!(
            sent[1..],
            [
                opened(1),
                picture(1),
                scrolled(120.0),
                ToBrowser::MotionHandled,
                ToBrowser::StillHere { number: 1 },
                picture(2),
            ]
        );
    }

    #[test]
    fn a_larger_area_that_moves_the_scroll_position_reports_it() {
        let mut memory = memory_with(&[(7, 40 * 100 * 4), (8, 40 * 400 * 4)]);
        let (_, sent) = run(
            &mut memory,
            &[
                fonts_message(),
                size(1, 40, 100, 7),
                tall(),
                key(Key::End),
                size(2, 40, 400, 8),
                ToPage::BufferBack { size: 2 }.into(),
            ],
        );
        assert!(sent.contains(&scrolled(900.0)));
        assert!(sent.contains(&scrolled(600.0)));
        // One picture already shows it.
        let drawn = |m: &&ToBrowser| matches!(m, ToBrowser::Picture { size: 2, .. });
        assert_eq!(sent.iter().filter(drawn).count(), 1);
    }

    #[test]
    fn input_a_page_does_nothing_with_is_taken_quietly() {
        let mut memory = memory_with(&[(7, 40 * 100 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            &[
                // Before there is a page, too.
                ToPage::PointerMoved {
                    x: 1.0,
                    y: 1.0,
                    held: false,
                }
                .into(),
                fonts_message(),
                tall(),
                ToPage::Focus { gained: true }.into(),
                key(Key::Character('a')),
                ToPage::Text("a".into()).into(),
                ToPage::PointerMoved {
                    x: 1.0,
                    y: 1.0,
                    held: false,
                }
                .into(),
                ToPage::Focus { gained: false }.into(),
            ],
        );
        assert_eq!(exit, Exit::Closed);
        assert_eq!(
            sent[1..],
            [
                ToBrowser::MotionHandled,
                opened(1),
                ToBrowser::MotionHandled
            ]
        );
    }

    const ONCE: Press = Press {
        clicks: 1,
        shift: false,
    };

    fn boxes(opens: Opens) -> ToBrowser {
        ToBrowser::LinkFollowed {
            address: "rust-browser:test/boxes".into(),
            opens,
        }
    }

    #[test]
    fn links_open_beside_the_page_and_menus_are_answered() {
        let linked = Content {
            html:
                b"<style>body { margin: 0; font-size: 50px }</style><a href=boxes target=x>xx</a>"
                    .to_vec(),
            ..content()
        };
        let button = |button| {
            Does::Says(ToPage::PointerButton {
                x: 10.0,
                y: 30.0,
                button,
            })
        };
        let menu = |number, y| Does::Says(ToPage::MenuAsked { number, x: 10.0, y });
        let mut memory = memory_with(&[(7, 40 * 100 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            &[
                // Every question is answered, also without a page.
                menu(1, 30.0),
                fonts_message(),
                size(1, 40, 100, 7),
                open(1, linked),
                button(Button::Down(ONCE)),
                button(Button::Up { control: false }),
                button(Button::Down(ONCE)),
                button(Button::Up { control: true }),
                button(Button::MiddleDown),
                button(Button::MiddleUp),
                menu(2, 30.0),
                menu(3, 90.0),
            ],
        );
        assert_eq!(exit, Exit::Closed);
        let is_picture = |said: &ToBrowser| matches!(said, ToBrowser::Picture { .. });
        let said: Vec<_> = sent.into_iter().filter(|said| !is_picture(said)).collect();
        let menu_at = |number, link: Option<&str>| ToBrowser::MenuAt {
            number,
            marked: false,
            link: link.map(str::to_owned),
        };
        assert_eq!(
            said[1..],
            [
                menu_at(1, None),
                opened(1),
                boxes(Opens::InFront),
                boxes(Opens::Behind),
                boxes(Opens::Behind),
                menu_at(2, Some("rust-browser:test/boxes")),
                menu_at(3, None),
            ]
        );
    }

    #[test]
    fn words_are_looked_for_until_the_bar_closes_or_another_page_opens() {
        let find = |number, words: &str| {
            let words = words.into();
            Does::Says(ToPage::Find { number, words })
        };
        let next = |number| {
            Does::Says(ToPage::FindNext {
                number,
                forward: true,
            })
        };
        let line = |number| Does::Says(ToPage::MarkedLineAsked { number });
        let page = Content {
            html: b"<!DOCTYPE html><title>T</title><p>one two one".to_vec(),
            ..content()
        };
        let mut memory = memory_with(&[(7, 40 * 100 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            &[
                // Every question is answered, also without a page.
                find(1, "one"),
                line(1),
                fonts_message(),
                size(1, 40, 100, 7),
                open(1, page.clone()),
                find(2, "one"),
                next(3),
                ToPage::FindClosed.into(),
                next(4),
                line(2),
                find(5, "one"),
                // Drawn again with the matches.
                ToPage::BufferBack { size: 1 }.into(),
                ToPage::BufferBack { size: 1 }.into(),
                open(2, page),
                next(6),
            ],
        );
        assert_eq!(exit, Exit::Closed);
        let is_answer = |said: &ToBrowser| {
            matches!(said, ToBrowser::Found { .. } | ToBrowser::MarkedLine { .. })
        };
        let said: Vec<_> = sent.into_iter().filter(is_answer).collect();
        let found = |number, current, count| {
            let found = Found {
                current,
                count,
                more: false,
            };
            ToBrowser::Found { number, found }
        };
        let marked = |number, text: &str| ToBrowser::MarkedLine {
            number,
            text: text.into(),
        };
        assert_eq!(
            said,
            [
                found(1, 0, 0),
                marked(1, ""),
                found(2, 1, 2),
                found(3, 2, 2),
                found(4, 0, 0),
                marked(2, "one"),
                found(5, 1, 2),
                found(6, 0, 0),
            ]
        );
    }

    #[test]
    fn marked_text_is_copied_only_when_asked_for() {
        let copy = |number| Does::Says(ToPage::CopyAsked { number });
        let page = Content {
            html: b"<!DOCTYPE html><title>T</title><p>one<p>two".to_vec(),
            ..content()
        };
        let too_long = format!(
            "<!DOCTYPE html><title>T</title><img title={}>",
            "x".repeat(message::MAX_COPIED + 1)
        );
        let too_long = Content {
            html: too_long.into_bytes(),
            ..content()
        };
        let all = || {
            Does::Says(ToPage::Key {
                key: Key::Character('a'),
                modifiers: Modifiers {
                    control: true,
                    ..Modifiers::default()
                },
            })
        };
        let mut memory = memory_with(&[(7, 40 * 100 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            &[
                // Before there is a page, and with nothing marked.
                copy(1),
                fonts_message(),
                size(1, 40, 100, 7),
                open(1, page),
                copy(2),
                all(),
                copy(3),
                // Drawn again with the marking.
                ToPage::BufferBack { size: 1 }.into(),
                ToPage::BufferBack { size: 1 }.into(),
                open(2, too_long),
                all(),
                copy(4),
            ],
        );
        assert_eq!(exit, Exit::Closed);
        let is_copy = |said: &ToBrowser| {
            matches!(
                said,
                ToBrowser::CopiedText { .. } | ToBrowser::CopyEnd { .. }
            )
        };
        let end = |number, whole| ToBrowser::CopyEnd { number, whole };
        let text = "one\n\ntwo".to_owned();
        assert_eq!(
            sent.into_iter().filter(is_copy).collect::<Vec<_>>(),
            [
                end(1, true),
                end(2, true),
                ToBrowser::CopiedText { number: 3, text },
                end(3, true),
                end(4, false),
            ]
        );
    }

    #[test]
    fn a_clicked_link_is_reported_and_a_page_opens_where_it_was_left() {
        let linked = Content {
            html: b"<!DOCTYPE html><title>Links</title><style>body { margin: 0 } a { font-size: 50px }</style><a href=boxes>xxxx</a>".to_vec(),
            ..content()
        };
        let button = |button| {
            Does::Says(ToPage::PointerButton {
                x: 10.0,
                y: 30.0,
                button,
            })
        };
        let mut memory = memory_with(&[(7, 40 * 100 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            &[
                fonts_message(),
                size(1, 40, 100, 7),
                open(1, linked),
                button(Button::Down(ONCE)),
                button(Button::Up { control: false }),
                ToPage::BufferBack { size: 1 }.into(),
                Does::Opens(
                    2,
                    400.0,
                    Content {
                        html: TALL.to_vec(),
                        ..content()
                    },
                ),
                key(Key::Down),
                // Drawn again, and given back again.
                ToPage::BufferBack { size: 1 }.into(),
                ToPage::BufferBack { size: 1 }.into(),
                // Further down than the page reaches.
                Does::Opens(
                    3,
                    5000.0,
                    Content {
                        html: TALL.to_vec(),
                        ..content()
                    },
                ),
            ],
        );
        assert_eq!(exit, Exit::Closed);
        let picture = |background| ToBrowser::Picture {
            size: 1,
            complete: true,
            background,
        };
        assert_eq!(
            sent[1..],
            [
                opened(1),
                ToBrowser::Title("Links".into()),
                picture([255; 3]),
                boxes(Opens::Here),
                opened(2),
                picture([0x10, 0x20, 0x30]),
                scrolled(440.0),
                picture([0x10, 0x20, 0x30]),
                opened(3),
                scrolled(900.0),
                picture([0x10, 0x20, 0x30]),
            ]
        );
    }

    #[test]
    fn every_question_is_answered_with_its_number() {
        let mut memory = memory_with(&[]);
        let (exit, sent) = run(
            &mut memory,
            &[1, 2].map(|number| ToPage::Ping { number }.into()),
        );
        assert_eq!(exit, Exit::Closed);
        assert_eq!(
            sent,
            [
                ToBrowser::Started { refused: 5 },
                ToBrowser::StillHere { number: 1 },
                ToBrowser::StillHere { number: 2 },
            ]
        );
    }

    #[test]
    fn close_ends_the_loop_at_once() {
        let mut memory = memory_with(&[]);
        let (exit, sent) = run(&mut memory, &[ToPage::Close.into(), fonts_message()]);
        assert_eq!(exit, Exit::Closed);
        assert_eq!(sent, [ToBrowser::Started { refused: 5 }]);
    }

    #[test]
    fn messages_it_cannot_act_on_end_it() {
        let page = || start(1, 0.0, "https://a.example/").into();
        let cases: [(&[Does], &str); 8] = [
            (&[page()], "a page before fonts"),
            (&[ToPage::End.into()], "contents before a page"),
            (
                &[ToPage::Contents(vec![1]).into()],
                "contents before a page",
            ),
            (&[told(1, FilePart::Whole).into()], "contents before a page"),
            (
                &[fonts_message(), page(), told(1, FilePart::Whole).into()],
                "a file never asked for",
            ),
            (&[fonts_message(), fonts_message()], "fonts twice"),
            (
                &[size(1, 10, 10, 99)],
                "picture memory that cannot be mapped",
            ),
            (&[size(1, 0, 10, 7)], "a size the engine does not draw"),
        ];
        for (messages, why) in cases {
            let mut memory = memory_with(&[(7, 400)]);
            assert_eq!(run(&mut memory, messages).0, Exit::BadMessage(why));
        }
    }

    #[test]
    fn each_misbehaviour_replaces_the_first_picture_with_what_no_correct_page_process_sends() {
        let messages = [fonts_message(), size(1, 40, 30, 7), open(1, content())];
        let started = || ToBrowser::Started { refused: 5 };
        let title = || ToBrowser::Title("Test page".into());
        for how in Misbehaviour::ALL {
            assert_eq!(Misbehaviour::from_name(how.name()), Some(how));
            let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
            let mut messages = messages.to_vec();
            if how == Misbehaviour::Attack {
                messages.push(ToPage::Text("find x".into()).into());
            }
            let (exit, sent, refused) = run_as(&mut memory, &messages, Some(how));
            match how {
                Misbehaviour::Crash => {
                    assert_eq!(exit, Exit::Crash);
                    assert_eq!(sent, [started(), opened(1), title()]);
                    assert_eq!(refused, None);
                }
                Misbehaviour::BadMessage => {
                    assert_eq!(sent, [started(), opened(1), title()]);
                    assert_eq!(refused, Some(Refused::BadText));
                }
                Misbehaviour::PictureNotFit => {
                    assert_eq!(
                        sent,
                        [
                            started(),
                            opened(1),
                            title(),
                            ToBrowser::Picture {
                                size: 2,
                                complete: true,
                                background: [255; 3],
                            }
                        ]
                    );
                    assert_eq!(refused, None);
                }
                Misbehaviour::OutOfOrder => {
                    assert_eq!(sent, [started(), opened(1), title()]);
                    assert_eq!(refused, Some(Refused::OutOfOrder));
                }
                Misbehaviour::BrokenStructure => {
                    assert_eq!(
                        sent,
                        [
                            started(),
                            opened(1),
                            title(),
                            ToBrowser::Notice(Notice::BrokenStructure)
                        ]
                    );
                    assert_eq!(refused, None);
                }
                Misbehaviour::NoPicture => {
                    assert_eq!(exit, Exit::Closed);
                    assert_eq!(sent, [started(), opened(1), title()]);
                    assert_eq!(refused, None);
                }
                Misbehaviour::Attack => {
                    assert_eq!(exit, Exit::Closed);
                    assert_eq!(
                        sent[3..],
                        [
                            ToBrowser::Picture {
                                size: 1,
                                complete: true,
                                background: [255; 3],
                            },
                            ToBrowser::Title("cannot find x".into())
                        ]
                    );
                    assert_eq!(refused, None);
                }
                // Only for some addresses, which are not this page's.
                Misbehaviour::Stall => {
                    assert_eq!(exit, Exit::Closed);
                    assert!(matches!(sent[3..], [ToBrowser::Picture { size: 1, .. }]));
                    assert_eq!(refused, None);
                }
                // A page's own requests are left out of `sent`, so this is its own test below.
                Misbehaviour::ImpossibleFile => assert_eq!(refused, None),
                // The page program does these itself once the loop hands them back.
                Misbehaviour::Hang | Misbehaviour::GrowMemory | Misbehaviour::GrowSharedMemory => {
                    assert_eq!(exit, Exit::Then(how));
                    assert_eq!(
                        sent,
                        [
                            started(),
                            opened(1),
                            title(),
                            ToBrowser::Picture {
                                size: 1,
                                complete: true,
                                background: [255; 3],
                            }
                        ]
                    );
                    assert_eq!(refused, None);
                }
            }
        }
        assert_eq!(Misbehaviour::from_name("sleep"), None);
    }

    /// Everything a page process sends about a page while it loads.
    #[test]
    fn a_page_in_pieces_asks_for_its_files_and_says_when_it_is_ready_and_complete() {
        let wanted = |number, kind, address: &str| ToBrowser::Wanted {
            number,
            kind,
            address: address.into(),
        };
        let sheet = |address: &str| FilePart::StyleSheet {
            address: address.into(),
            sent: message::Sent::default(),
        };
        let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
        let (exit, sent, _) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 40, 30, 7));
            browser.say(&start(1, 0.0, "https://a.example/dir/page"));
            let html = "<title>A</title><link rel=stylesheet href=http://b.example/a.css><p>";
            // The engine keeps the last few bytes back, as they could go on differently.
            let html = html.to_owned() + &" ".repeat(100);
            browser.say(&ToPage::Contents(html.into_bytes()));
            // Asked for before the page is there.
            browser.hear_until(&wanted(1, FileKind::StyleSheet, "https://b.example/a.css"));
            let html = b"<img src=file:///C:/a.png><img src=rust-browser:a.png><img src=p.png>";
            browser.say(&ToPage::Contents(html.to_vec()));
            browser.say(&ToPage::End);
            browser.hear_until(&ToBrowser::Title("A".into()));
            browser.say(&told(1, sheet("https://c.example/moved/a.css")));
            for piece in ["@import 'b.css'; p { co", "lor: red }"] {
                browser.say(&told(1, FilePart::Contents(piece.into())));
            }
            browser.say(&told(1, FilePart::Whole));
            // From where the style sheet was in the end.
            let imported = "https://c.example/moved/b.css";
            browser.hear_until(&wanted(2, FileKind::StyleSheet, imported));
            browser.say(&told(2, sheet(imported)));
            // An empty one.
            browser.say(&told(2, FilePart::Whole));
            browser.hear_until(&wanted(3, FileKind::Picture, "https://a.example/dir/p.png"));
            // It breaks off, so what came is of no use.
            browser.say(&told(3, FilePart::Contents(HOUSE.1[..90].to_vec())));
            browser.say(&told(3, FilePart::Missing));
            browser.hear_until(&ToBrowser::Complete);
        });
        assert_eq!(exit, Exit::Closed);
        let picture = ToBrowser::Picture {
            size: 1,
            complete: true,
            background: [255; 3],
        };
        assert_eq!(
            sent,
            [
                ToBrowser::Started { refused: 5 },
                opened(1),
                wanted(1, FileKind::StyleSheet, "https://b.example/a.css"),
                ToBrowser::Title("A".into()),
                wanted(2, FileKind::StyleSheet, "https://c.example/moved/b.css"),
                wanted(3, FileKind::Picture, "https://a.example/dir/p.png"),
                ToBrowser::Ready,
                picture,
                ToBrowser::Complete,
            ]
        );
    }

    #[test]
    fn a_complete_page_asks_for_the_picture_that_a_new_size_needs() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4), (8, 80 * 30 * 4), (9, 40 * 30 * 4)]);
        let wide = Arc::clone(&memory.pictures[&8]);
        let wanted = ToBrowser::Wanted {
            number: 1,
            kind: FileKind::Picture,
            address: "https://a.example/house.png".into(),
        };
        let is_picture = |message: &ToBrowser| matches!(message, ToBrowser::Picture { .. });
        let mut shown = Vec::new();
        let (exit, sent, _) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 40, 30, 7));
            browser.say(&start(1, 0.0, "https://a.example/"));
            let html = "<style>p { height: 30px; margin: 0 }
                @media (min-width: 60px) { body { margin: 0 } p { background: url(house.png) } }
                </style><p>";
            browser.say(&ToPage::Contents(html.into()));
            browser.say(&ToPage::End);
            browser.hear_until(&ToBrowser::Complete);
            browser.does(&size(2, 80, 30, 8));
            browser.hear_until(&wanted);
            browser.say(&told(1, FilePart::Contents(HOUSE.1.to_vec())));
            browser.say(&told(1, FilePart::Whole));
            // Its first picture at that size may have been before the file.
            while let Some(message) = browser.hear() {
                shown = wide.lock().unwrap().clone();
                if is_picture(&message) && shown.iter().any(|byte| !matches!(*byte, 0 | 255)) {
                    break;
                }
                browser.say(&ToPage::BufferBack { size: 2 });
            }
            browser.does(&size(3, 40, 30, 9));
            while browser.hear().is_some_and(|message| !is_picture(&message)) {}
        });
        assert_eq!(exit, Exit::Closed);
        assert!(shown.iter().any(|byte| !matches!(*byte, 0 | 255)));
        let count = |message: &ToBrowser| sent.iter().filter(|said| *said == message).count();
        assert_eq!(count(&wanted), 1);
        assert_eq!(count(&ToBrowser::Ready), 1);
        assert_eq!(count(&ToBrowser::Complete), 1);
    }

    /// The browser would end a page process that calls a page complete that waits for a file.
    #[test]
    fn a_page_resized_while_it_completes_is_complete_before_it_asks_for_more() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4), (8, 80 * 30 * 4)]);
        let wanted = |number, address: &str| ToBrowser::Wanted {
            number,
            kind: FileKind::Picture,
            address: address.into(),
        };
        let wide = wanted(2, "https://a.example/house.png");
        let is_picture = |message: &ToBrowser| matches!(message, ToBrowser::Picture { .. });
        let (exit, sent, _) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 40, 30, 7));
            browser.say(&start(1, 0.0, "https://a.example/"));
            let html = "<style>@media (min-width: 60px) { p { background: url(house.png) } }
                </style><p>Text<img src=a.png width=9 height=9>";
            browser.say(&ToPage::Contents(html.into()));
            browser.say(&ToPage::End);
            while browser.hear().is_some_and(|message| !is_picture(&message)) {}
            // It has all it needs, but the browser still has its picture's memory, so it
            // cannot draw that yet.
            browser.say(&told(1, FilePart::Missing));
            std::thread::sleep(Duration::from_millis(300));
            browser.does(&size(2, 80, 30, 8));
            browser.hear_until(&wide);
            browser.say(&told(2, FilePart::Missing));
            while browser.hear().is_some_and(|message| !is_picture(&message)) {}
        });
        assert_eq!(exit, Exit::Closed);
        let place = |message| sent.iter().position(|said| *said == message);
        assert!(place(ToBrowser::Complete).is_some(), "{sent:?}");
        assert!(place(ToBrowser::Complete) < place(wide), "{sent:?}");
    }

    #[test]
    fn a_page_shows_before_its_pictures_and_again_when_they_come() {
        let mut memory = memory_with(&[(7, 60 * 40 * 4), (8, 60 * 40 * 4)]);
        let pixels = |memory: &Mutex<Vec<u8>>| memory.lock().unwrap().clone();
        let [first, second] = [7, 8].map(|buffer| Arc::clone(&memory.pictures[&buffer]));
        let is_picture = |message: &ToBrowser| matches!(message, ToBrowser::Picture { .. });
        let (exit, sent, _) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 60, 40, 7));
            // A section that is named but never comes leaves it at its top.
            browser.say(&start(1, 0.0, "https://a.example/#gone"));
            let html = b"<!DOCTYPE html><body style='margin: 0'><img src=a.png><img src=b.png>text";
            browser.say(&ToPage::Contents(html.to_vec()));
            browser.say(&ToPage::End);
            // Nothing more is said to it, so it finds the time to draw by itself.
            browser.hear_until(&ToBrowser::Ready);
            while browser.hear().is_some_and(|message| !is_picture(&message)) {}
            let before = pixels(&first);
            assert!(before.iter().any(|&byte| byte != 255), "it shows its text");
            browser.say(&ToPage::BufferBack { size: 1 });
            let house = |number| {
                let contents = FilePart::Contents(HOUSE.1.to_vec());
                [told(number, contents), told(number, FilePart::Whole)]
            };
            house(1).iter().for_each(|part| browser.say(part));
            while browser.hear().is_some_and(|message| !is_picture(&message)) {}
            assert_ne!(pixels(&first), before, "the picture came");

            // Hidden, it goes on loading and draws nothing until it is shown.
            browser.say(&ToPage::BufferBack { size: 1 });
            browser.say(&ToPage::Hidden);
            house(2).iter().for_each(|part| browser.say(part));
            browser.hear_until(&ToBrowser::Complete);
            browser.say(&ToPage::Ping { number: 1 });
            let heard = browser.hear_until(&ToBrowser::StillHere { number: 1 });
            assert!(!heard.iter().any(is_picture));
            browser.does(&size(2, 60, 40, 8));
            while browser.hear().is_some_and(|message| !is_picture(&message)) {}
            assert_ne!(pixels(&second), pixels(&first));
        });
        assert_eq!(exit, Exit::Closed);
        let count = |of: &ToBrowser| sent.iter().filter(|message| *message == of).count();
        assert_eq!(count(&ToBrowser::Ready), 1);
        assert_eq!(count(&ToBrowser::Complete), 1);
    }

    #[test]
    fn only_a_page_of_the_browser_asks_for_files_of_the_browser() {
        for (address, own, asked) in [
            ("https://b.example/a", false, Some("https://b.example/a")),
            ("http://b.example/a", true, Some("https://b.example/a")),
            ("rust-browser:test/a", true, Some("rust-browser:test/a")),
            ("rust-browser:test/a", false, None),
            ("file:///C:/a", true, None),
            ("data:text/css,a", false, None),
            ("about:blank", false, None),
        ] {
            assert_eq!(may_ask(address, own).as_deref(), asked, "{address}");
        }
    }

    /// A page that takes far longer to load than a question to answer.
    fn long_page() -> Content {
        Content {
            html: "<p>Some words <b>of</b> a long page</p>"
                .repeat(1500)
                .into_bytes(),
            ..content()
        }
    }

    #[test]
    fn questions_and_input_are_answered_while_a_page_loads() {
        let page = long_page();
        let mut memory = memory_with(&[(7, 40 * 30 * 4), (8, 50 * 30 * 4)]);
        let (_, sent, _) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 40, 30, 7));
            browser.say(&start(1, 0.0, page.address));
            // It cannot show before this style sheet is there, however slow the computer.
            browser.say(&ToPage::Contents(
                b"<link rel=stylesheet href=a.css>".into(),
            ));
            browser.say(&ToPage::Contents(page.html.clone()));
            browser.say(&ToPage::End);
            for number in 1..=3 {
                browser.say(&ToPage::Ping { number });
                browser.hear_until(&ToBrowser::StillHere { number });
            }
            browser.say(&ToPage::Wheel { x: 0.0, y: 100.0 });
            browser.hear_until(&ToBrowser::MotionHandled);
            browser.does(&size(2, 50, 30, 8));
            // A slow computer may not have come to the style sheet yet, and an answer to
            // no request ends the page process.
            let asks = |message: &ToBrowser| matches!(message, ToBrowser::Wanted { .. });
            while !browser.heard.iter().any(asks) && browser.hear().is_some() {}
            browser.say(&told(1, FilePart::Missing));
            browser.say(&ToPage::Ping { number: 4 });
            browser.hear_until(&ToBrowser::Complete);
        });
        let place = |what: &ToBrowser| sent.iter().position(|message| message == what);
        let ready = place(&ToBrowser::Ready).unwrap();
        assert!(place(&ToBrowser::StillHere { number: 4 }).unwrap() < ready);
        assert!(place(&ToBrowser::MotionHandled).unwrap() < ready);
        // It did not move, and its only picture is for the latest size.
        assert_eq!(
            sent[ready..],
            [
                ToBrowser::Ready,
                ToBrowser::Picture {
                    size: 2,
                    complete: true,
                    background: [255; 3],
                },
                ToBrowser::Complete,
            ]
        );
    }

    #[test]
    fn a_page_opened_while_another_loads_takes_its_place() {
        let page = long_page();
        let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
        let (exit, sent, _) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 40, 30, 7));
            browser.say(&start(1, 0.0, page.address));
            browser.say(&ToPage::Contents(page.html.clone()));
            browser.say(&ToPage::End);
            browser.does(&open(2, content()));
        });
        assert_eq!(exit, Exit::Closed);
        let ready = |message: &&ToBrowser| **message == ToBrowser::Ready;
        assert_eq!(sent.iter().filter(ready).count(), 1);
        assert!(sent.contains(&opened(2)));
        assert_eq!(*memory.pictures[&7].lock().unwrap(), engine_picture(40, 30));
    }

    /// Hears up to the next picture.
    fn picture(browser: &mut Browser) -> ToBrowser {
        loop {
            let message = browser.hear().expect("a picture");
            if matches!(message, ToBrowser::Picture { .. }) {
                return message;
            }
        }
    }

    const SLOW: &[u8] = b"<!DOCTYPE html><title>Slow</title><link rel=stylesheet href=slow.css>";

    /// A page is shown, and the next is opened, of which only its start has come.
    fn in_the_gap(browser: &mut Browser) {
        browser.does(&fonts_message());
        browser.does(&size(1, 40, 30, 7));
        browser.does(&open(1, content()));
        browser.say(&ToPage::BufferBack { size: 1 });
        browser.say(&start(2, 0.0, "https://a.example/slow"));
        browser.say(&ToPage::Contents(SLOW.to_vec()));
        browser.say(&ToPage::Contents(vec![b' '; 100]));
        while !matches!(browser.hear().unwrap(), ToBrowser::Wanted { .. }) {}
    }

    #[test]
    fn a_page_without_text_that_is_stopped_gives_way_to_the_page_before() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4), (8, 60 * 40 * 4)]);
        let first = Arc::clone(&memory.pictures[&7]);
        let second = Arc::clone(&memory.pictures[&8]);
        let (exit, sent, refused) = converse(&mut memory, None, |browser| {
            in_the_gap(browser);
            // The page before is still drawn, for a new size too.
            browser.does(&size(2, 60, 40, 8));
            assert!(matches!(
                picture(browser),
                ToBrowser::Picture { size: 2, .. }
            ));
            assert_eq!(*second.lock().unwrap(), engine_picture(60, 40));
            browser.say(&ToPage::BufferBack { size: 2 });
            browser.say(&ToPage::Stopped);
            browser.say(&ToPage::End);
            browser.say(&told(1, FilePart::Missing));
            let said = browser.hear_until(&ToBrowser::NoText);
            let shows =
                |message: &ToBrowser| matches!(message, ToBrowser::Ready | ToBrowser::Complete);
            assert!(!said.iter().any(shows), "{said:?}");
            first.lock().unwrap().fill(1);
            browser.does(&size(3, 40, 30, 7));
            while !matches!(picture(browser), ToBrowser::Picture { size: 3, .. }) {}
            assert_eq!(*first.lock().unwrap(), engine_picture(40, 30));
            // It takes input again, and another page can follow.
            browser.say(&ToPage::BufferBack { size: 3 });
            browser.say(&ToPage::Wheel { x: 0.0, y: 10.0 });
            browser.hear_until(&scrolled(10.0));
            picture(browser);
            browser.say(&ToPage::BufferBack { size: 3 });
            browser.does(&open(3, content()));
        });
        assert_eq!((exit, refused), (Exit::Closed, None));
        assert!(sent.contains(&opened(3)));
        assert_eq!(sent.last(), Some(&ToBrowser::Complete));
    }

    #[test]
    fn a_stopped_page_with_text_shows_what_arrived() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
        let (_, sent, _) = converse(&mut memory, None, |browser| {
            in_the_gap(browser);
            browser.say(&ToPage::Contents(b"<p>Text".to_vec()));
            browser.say(&ToPage::Stopped);
            browser.say(&ToPage::End);
            browser.say(&told(1, FilePart::Missing));
            browser.hear_until(&ToBrowser::Ready);
            browser.say(&ToPage::DropBefore);
            browser.hear_until(&ToBrowser::Complete);
        });
        assert!(!sent.contains(&ToBrowser::NoText));
    }

    #[test]
    fn a_page_that_broke_off_shows_only_with_text() {
        // The second is packed, and cut off without the browser knowing.
        let packed = |browser: &mut Browser| {
            let packed = message::Sent {
                gzip: true,
                ..message::Sent::default()
            };
            let opening = Opening {
                address: "https://a.example/packed".into(),
                sent: packed,
                scroll: None,
            };
            browser.say(&ToPage::Open {
                number: 3,
                keeps_before: true,
                opening,
            });
            browser.say(&ToPage::Contents(b"\x1f\x8b\x08\0".to_vec()));
            browser.say(&ToPage::End);
        };
        let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
        let (_, sent, _) = converse(&mut memory, None, |browser| {
            in_the_gap(browser);
            browser.say(&ToPage::BrokeOff);
            browser.say(&ToPage::End);
            browser.say(&told(1, FilePart::Missing));
            browser.hear_until(&ToBrowser::NoText);
            packed(browser);
            browser.hear_until(&ToBrowser::Notice(Notice::Incomplete));
            browser.hear_until(&ToBrowser::NoText);
        });
        let after = sent.iter().position(|message| *message == opened(2));
        assert!(!sent[after.unwrap()..].contains(&ToBrowser::Ready));

        let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
        let (_, sent, _) = converse(&mut memory, None, |browser| {
            in_the_gap(browser);
            browser.say(&ToPage::Contents(b"<p>Text".to_vec()));
            browser.say(&ToPage::BrokeOff);
            browser.say(&ToPage::End);
            browser.say(&told(1, FilePart::Missing));
            browser.hear_until(&ToBrowser::Ready);
            browser.hear_until(&ToBrowser::Complete);
        });
        assert!(!sent.contains(&ToBrowser::NoText));
        let missing = ToBrowser::StyleSheetMissing {
            number: 1,
            problem: SheetProblem::Missing,
        };
        assert!(sent.contains(&missing));
    }

    #[test]
    fn a_style_sheet_that_no_page_may_have_has_no_number() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
        let (_, sent, _) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 40, 30, 7));
            browser.say(&start(1, 0.0, "https://a.example/"));
            let html = b"<link rel=stylesheet href=file:///C:/a.css><p>Text";
            browser.say(&ToPage::Contents(html.to_vec()));
            browser.say(&ToPage::End);
            browser.hear_until(&ToBrowser::Complete);
        });
        let problem = SheetProblem::Missing;
        let missing = ToBrowser::StyleSheetMissing { number: 0, problem };
        assert!(sent.contains(&missing), "{sent:?}");
    }

    #[test]
    fn a_page_that_forwards_stays_and_says_where_to() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
        let (_, sent, _) = converse(&mut memory, None, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 40, 30, 7));
            browser.say(&start(1, 0.0, "https://a.example/"));
            let html = b"<meta http-equiv=refresh content='0; url=/next'><p>Text";
            browser.say(&ToPage::Contents(html.to_vec()));
            browser.say(&ToPage::End);
            browser.hear_until(&ToBrowser::Complete);
        });
        let address = "https://a.example/next".to_owned();
        let forwards = ToBrowser::Forwards { address };
        let said = sent.iter().filter(|message| **message == forwards);
        assert_eq!(said.count(), 1, "{sent:?}");
    }

    #[test]
    fn the_browser_can_have_the_page_before_back_until_it_shows_the_next() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4), (8, 60 * 40 * 4)]);
        let second = Arc::clone(&memory.pictures[&8]);
        converse(&mut memory, None, |browser| {
            in_the_gap(browser);
            browser.say(&ToPage::Contents(b"<p>Text".to_vec()));
            browser.say(&ToPage::End);
            browser.say(&told(1, FilePart::Missing));
            browser.hear_until(&ToBrowser::Complete);
            browser.say(&ToPage::GoBack { number: 3 });
            browser.hear_until(&opened(3));
            browser.does(&size(2, 60, 40, 8));
            while !matches!(picture(browser), ToBrowser::Picture { size: 2, .. }) {}
            assert_eq!(*second.lock().unwrap(), engine_picture(60, 40));
        });
    }

    #[test]
    fn a_page_process_that_went_back_by_itself_stays_there_when_it_is_told_to() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4), (8, 60 * 40 * 4)]);
        let second = Arc::clone(&memory.pictures[&8]);
        converse(&mut memory, None, |browser| {
            in_the_gap(browser);
            browser.say(&ToPage::Stopped);
            browser.say(&ToPage::End);
            browser.say(&told(1, FilePart::Missing));
            browser.hear_until(&ToBrowser::NoText);
            // Sent before the browser heard that.
            browser.say(&ToPage::GoBack { number: 3 });
            browser.hear_until(&opened(3));
            browser.does(&size(2, 60, 40, 8));
            while !matches!(picture(browser), ToBrowser::Picture { size: 2, .. }) {}
            assert_eq!(*second.lock().unwrap(), engine_picture(60, 40));
        });
    }

    #[test]
    fn the_page_before_makes_room_for_a_large_one_which_then_shows_without_text() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
        let (_, sent, _) = converse(&mut memory, None, |browser| {
            in_the_gap(browser);
            for _ in 0..21 {
                browser.say(&ToPage::Contents(b"<b></b>".repeat(10_000)));
            }
            browser.hear_until(&ToBrowser::BeforeGone);
            browser.say(&ToPage::Stopped);
            browser.say(&ToPage::End);
            browser.say(&told(1, FilePart::Missing));
            browser.hear_until(&ToBrowser::Ready);
        });
        assert!(!sent.contains(&ToBrowser::NoText));
    }

    #[test]
    fn a_page_that_never_showed_is_not_kept_for_the_next() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4), (8, 60 * 40 * 4)]);
        let second = Arc::clone(&memory.pictures[&8]);
        converse(&mut memory, None, |browser| {
            in_the_gap(browser);
            // It cannot show before it is stopped, as it waits for its style sheet.
            browser.say(&start(3, 0.0, "https://a.example/empty"));
            browser.say(&ToPage::Contents(SLOW.to_vec()));
            browser.say(&ToPage::End);
            browser.hear_until(&opened(3));
            while !matches!(browser.hear().unwrap(), ToBrowser::Wanted { .. }) {}
            browser.say(&ToPage::Stopped);
            browser.say(&told(1, FilePart::Missing));
            browser.hear_until(&ToBrowser::NoText);
            browser.does(&size(2, 60, 40, 8));
            while !matches!(picture(browser), ToBrowser::Picture { size: 2, .. }) {}
            assert_eq!(*second.lock().unwrap(), engine_picture(60, 40));
        });
    }

    #[test]
    fn the_misbehaving_page_asks_for_a_file_on_the_computer() {
        let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
        let how = Some(Misbehaviour::ImpossibleFile);
        let (_, sent, _) = converse(&mut memory, how, |browser| {
            browser.does(&fonts_message());
            browser.does(&size(1, 40, 30, 7));
            browser.does(&open(1, content()));
        });
        assert_eq!(sent[1], opened(1));
        let ToBrowser::Wanted { address, .. } = &sent[2] else {
            panic!("{sent:?}")
        };
        assert!(address.starts_with("file:"));
    }
}
