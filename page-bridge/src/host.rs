//! The browser's side of one page process: starts it, sends it the page, the
//! fonts and the size, checks everything it sends back and keeps its own copy
//! of each picture.
//!
//! The pipes are read and written on two threads of their own, so the thread
//! that calls [`PageProcess`] never waits for the page process. Received
//! messages wait in a queue until [`PageProcess::pump`]; `wake` is called after
//! each one so the caller knows to pump.
//!
//! A third thread calls `wake` once a second. Each pump then asks the page
//! process "are you still there?" (once the last question was answered). A page
//! process that has not started, answered or sent a picture it was asked for
//! within [`HANG`] is hung ([`Change::Hung`]) until it does,
//! [`PageProcess::wait`] gives it another [`HANG`], or
//! [`PageProcess::close_hung`] ends it.
//!
//! Its memory is not watched here but by the [`Launcher`]'s memory check, on a
//! thread of its own that ends a page process itself; this side then only reads
//! why ([`Stop::OverMemory`], [`Stop::LowMemory`]).

#[cfg(feature = "misbehave")]
use crate::windows::ContainerDetails;
use crate::{
    message::{
        self, Content, FONT_FILES, Key, Modifiers, Notice, ReadError, Reader, Refused, Size,
        ToBrowser, ToPage, Writer,
    },
    session::{Fault, Outcome, Session},
    windows::{Child, Ending, Launcher, LockdownError, OUT_OF_MEMORY, SharedMemory},
};
use std::{
    fs::File,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

/// How long a page process may go without starting, answering "are you still
/// there?" or sending a picture it was asked for before it counts as hung.
pub const HANG: Duration = Duration::from_secs(5);
/// How often the browser asks "are you still there?".
pub const TICK: Duration = Duration::from_secs(1);

/// The largest page area side, in screen pixels.
pub const MAX_SIDE: u32 = 16_384;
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
    /// ([`MEMORY_LIMIT`](crate::windows::MEMORY_LIMIT)), shared memory included, or
    /// could not get the memory it asked for.
    OverMemory,
    /// Windows reported that memory was running low, and this page process was
    /// the first to go: the one that used the most, hidden ones before shown ones.
    LowMemory,
    /// The browser closed it after it stopped answering.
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

/// What changed in one [`PageProcess::pump`].
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Picture,
    /// The page is scrolled this many CSS pixels down.
    Scrolled(f32),
    Title(String),
    /// A link to this address was clicked. Only a request: whoever shows the
    /// page checks the address and decides what opens.
    LinkFollowed(String),
    /// A page too large to read whole ([`Notice::TooLarge`]); a broken
    /// structure stops the page process instead.
    Notice(Notice),
    /// It has not answered within [`HANG`].
    Hung,
    /// It answers again, or the browser chose to wait for it.
    Responding,
    Stopped(Stop),
}

enum Incoming {
    Message(ToBrowser),
    Refused(Refused),
    /// The pipe closed, or broke in the middle of a message.
    Ended,
}

/// The memory of the current size.
struct Area {
    size: Size,
    memory: SharedMemory,
}

pub struct PageProcess {
    number: u32,
    child: Arc<Child>,
    writer: Writer,
    outgoing: Option<Sender<Vec<u8>>>,
    incoming: Receiver<Incoming>,
    session: Session,
    status: Status,
    fonts: Option<(u64, [u32; FONT_FILES.len()])>,
    /// Waiting for the lockdown to be confirmed.
    pending_page: Option<(Content, f32)>,
    pending_area: bool,
    area: Option<Area>,
    picture: Option<Picture>,
    /// Whether the page area has the keyboard.
    focused: bool,
    /// How far down the page is scrolled, in CSS pixels, as last reported.
    scroll: f32,
    /// Not yet handed out by [`PageProcess::pump`].
    changes: Vec<Change>,
    /// Dropped to end the thread that wakes the caller every [`TICK`].
    clock: Option<Sender<()>>,
    /// When the next "are you still there?" is due.
    next_tick: Instant,
    /// Since when each thing the page process owes the browser is awaited:
    /// its start, an answer, the picture for the latest size or page.
    since_start: Option<Instant>,
    since_question: Option<Instant>,
    since_picture: Option<Instant>,
    hung: bool,
}

impl PageProcess {
    /// Starts a page process. Nothing is sent to it until it has confirmed its
    /// lockdown; `wake` is called from another thread whenever it sent something.
    pub fn start(
        launcher: &Launcher,
        fonts: &SharedFonts,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<PageProcess, LockdownError> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let started = launcher.start(number)?;
        let child = Arc::new(started.child);
        let font_handle = child
            .give(&fonts.memory, false)
            .map_err(|e| LockdownError {
                step: "give the page process its fonts",
                code: e.raw_os_error().unwrap_or(0) as u32,
            })?;

        let (clock, ticks) = mpsc::channel::<()>();
        let clock_wake = Arc::clone(&wake);
        thread::Builder::new()
            .name("page process clock".into())
            .spawn(move || {
                while let Err(RecvTimeoutError::Timeout) = ticks.recv_timeout(TICK) {
                    clock_wake();
                }
            })
            .map_err(|e| LockdownError {
                step: "start the page process clock",
                code: e.raw_os_error().unwrap_or(0) as u32,
            })?;
        let (incoming_tx, incoming) = mpsc::channel();
        let reader_child = Arc::clone(&child);
        let mut from_page = started.from_page;
        thread::Builder::new()
            .name("page process reader".into())
            .spawn(move || {
                read_messages(number, &mut from_page, &reader_child, &incoming_tx, &*wake)
            })
            .map_err(|e| LockdownError {
                step: "start reading from the page process",
                code: e.raw_os_error().unwrap_or(0) as u32,
            })?;
        let (outgoing, outgoing_rx) = mpsc::channel::<Vec<u8>>();
        let to_page = started.to_page;
        thread::Builder::new()
            .name("page process writer".into())
            .spawn(move || write_messages(to_page, &outgoing_rx))
            .map_err(|e| LockdownError {
                step: "start writing to the page process",
                code: e.raw_os_error().unwrap_or(0) as u32,
            })?;

        Ok(PageProcess {
            number,
            child,
            writer: Writer::new(number),
            outgoing: Some(outgoing),
            incoming,
            session: Session::new(),
            status: Status::Starting,
            fonts: Some((font_handle, fonts.lengths)),
            pending_page: None,
            pending_area: false,
            area: None,
            picture: None,
            focused: false,
            scroll: 0.0,
            changes: Vec::new(),
            clock: Some(clock),
            next_tick: Instant::now() + TICK,
            since_start: Some(Instant::now()),
            since_question: None,
            since_picture: None,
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
        for since in [
            &mut self.since_start,
            &mut self.since_question,
            &mut self.since_picture,
        ] {
            if since.is_some() {
                *since = Some(now);
            }
        }
        if std::mem::take(&mut self.hung) {
            self.changes.push(Change::Responding);
        }
    }

    /// Ends a hung page process.
    pub fn close_hung(&mut self) {
        if !matches!(self.status, Status::Stopped(_)) {
            self.stop(Stop::Hung);
        }
    }

    /// The latest picture for the current size, copied out of shared memory.
    pub fn picture(&self) -> Option<&Picture> {
        self.picture.as_ref()
    }

    /// How far down the page is scrolled, in CSS pixels.
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// Opens `content` in place of the page before, `scroll` CSS pixels down,
    /// now or once the lockdown is confirmed. The last picture stays until the
    /// new page's first; nothing else of the page before is reported any more.
    pub fn load(&mut self, content: Content, scroll: f32) {
        if self.session.confirmed() {
            self.send_page(content, scroll);
        } else {
            self.pending_page = Some((content, scroll));
        }
    }

    fn send_page(&mut self, content: Content, scroll: f32) {
        self.scroll = scroll;
        if self.area.is_some() {
            self.since_picture = Some(Instant::now());
        }
        let number = self.session.next_page();
        self.send(&ToPage::Content {
            number,
            scroll,
            content,
        });
    }

    /// Sets the page area's size in screen pixels and its scale. The page
    /// process draws a new picture for it; pictures for earlier sizes are ignored.
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) -> std::io::Result<()> {
        let bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|&n| n <= MAX_PICTURE_BYTES);
        let usable = (1..=MAX_SIDE).contains(&width)
            && (1..=MAX_SIDE).contains(&height)
            && scale.is_finite()
            && scale > 0.0;
        let Some(bytes) = bytes.filter(|_| usable) else {
            return Err(std::io::ErrorKind::InvalidInput.into());
        };
        if matches!(self.status, Status::Stopped(_)) {
            return Ok(());
        }
        let memory = SharedMemory::new(bytes)?;
        let size = Size {
            number: self.session.next_size(),
            width,
            height,
            scale,
            buffer: 0,
        };
        self.area = Some(Area { size, memory });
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
        if self.area.take().is_some() && self.session.confirmed() {
            self.send(&ToPage::Hidden);
        }
    }

    /// Whether input can go to the page: not before it was sent its content,
    /// and not while it does not answer, so none piles up.
    fn takes_input(&self) -> bool {
        self.session.confirmed() && !self.hung && !matches!(self.status, Status::Stopped(_))
    }

    /// The pointer moved to this point of the page area, in CSS pixels.
    pub fn pointer_moved(&mut self, x: f32, y: f32) {
        if self.takes_input() {
            self.session.pointer_moved(x, y);
            self.send_motion();
        }
    }

    /// The wheel turned, asking to go `y` CSS pixels down the page.
    pub fn wheel(&mut self, y: f32) {
        if self.takes_input() {
            self.session.wheel(y);
            self.send_motion();
        }
    }

    fn send_motion(&mut self) {
        for message in self.session.motion_due() {
            self.send(&message);
        }
    }

    /// A key went down that is not one of the browser's shortcuts.
    pub fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.send_in_order(&ToPage::Key { key, modifiers });
    }

    /// Text was typed.
    pub fn text(&mut self, text: String) {
        self.send_in_order(&ToPage::Text(text));
    }

    /// The pointer's main button went down (`pressed`) or came up at this point
    /// of the page area, in CSS pixels.
    pub fn pointer_button(&mut self, x: f32, y: f32, pressed: bool) {
        if self.takes_input() {
            if !pressed {
                self.session.clicked();
            }
            self.send_in_order(&ToPage::PointerButton { x, y, pressed });
        }
    }

    /// Sends input after the moves and turns that came before it.
    fn send_in_order(&mut self, input: &ToPage) {
        if self.takes_input() {
            for message in self.session.motion_now() {
                self.send(&message);
            }
            self.send(input);
        }
    }

    /// The page area gained or lost the keyboard. Told to the page process
    /// now, or once it has its content.
    pub fn set_focused(&mut self, focused: bool) {
        if std::mem::replace(&mut self.focused, focused) != focused && self.session.confirmed() {
            self.send(&ToPage::Focus { gained: focused });
        }
    }

    /// Handles everything the page process sent since the last call.
    pub fn pump(&mut self) -> Vec<Change> {
        while !matches!(self.status, Status::Stopped(_)) {
            let Ok(incoming) = self.incoming.try_recv() else {
                break;
            };
            match incoming {
                Incoming::Message(message) => self.handle(message),
                Incoming::Refused(refused) => self.stop(Stop::BadMessage(format!("{refused:?}"))),
                Incoming::Ended => self.stop(self.why_it_ended(1000)),
            }
        }
        self.check(Instant::now());
        std::mem::take(&mut self.changes)
    }

    /// Why a page process that is gone, or going, ended. Waits at most
    /// `wait_ms` for its exit code, if that has to tell.
    fn why_it_ended(&self, wait_ms: u32) -> Stop {
        match self.child.ended_by_check() {
            Some(Ending::OverLimit) => Stop::OverMemory,
            Some(Ending::LowMemory) => Stop::LowMemory,
            None => match self.child.exit_code(wait_ms) {
                Some(OUT_OF_MEMORY) => Stop::OverMemory,
                code => Stop::Crashed { code },
            },
        }
    }

    /// Once a [`TICK`]: asks "are you still there?". Then decides whether the
    /// page process is hung. One the memory check ended is stopped here if its
    /// pipe has not told so yet.
    fn check(&mut self, now: Instant) {
        if matches!(self.status, Status::Stopped(_)) {
            return;
        }
        if self.child.ended_by_check().is_some() {
            self.stop(self.why_it_ended(0));
            return;
        }
        if now >= self.next_tick {
            self.next_tick = now + TICK;
            if self.session.confirmed() && !self.session.waiting_for_answer() {
                let number = self.session.next_ping();
                self.send(&ToPage::Ping { number });
                self.since_question = Some(now);
            }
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
                    self.send(&ToPage::Fonts { memory, lengths });
                }
                if std::mem::take(&mut self.pending_area) {
                    self.send_area();
                }
                if let Some((content, scroll)) = self.pending_page.take() {
                    self.send_page(content, scroll);
                }
                if self.focused {
                    self.send(&ToPage::Focus { gained: true });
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
                picture.pixels.resize(area.memory.len(), 0);
                area.memory.copy_to(&mut picture.pixels);
                picture.size = size;
                picture.width = area.size.width;
                picture.height = area.size.height;
                picture.complete = complete;
                picture.background = background;
                self.since_picture = None;
                self.send(&ToPage::BufferBack { size });
                self.changes.push(Change::Picture);
            }
            Outcome::Late | Outcome::Opened => {}
            Outcome::GiveBack { size } => self.send(&ToPage::BufferBack { size }),
            Outcome::LinkFollowed(address) => self.changes.push(Change::LinkFollowed(address)),
            Outcome::StillHere => self.since_question = None,
            Outcome::Scrolled(y) => {
                self.scroll = y;
                self.changes.push(Change::Scrolled(y));
            }
            Outcome::MotionHandled => self.send_motion(),
            Outcome::Title(title) => self.changes.push(Change::Title(title)),
            // The engine stopped the page: it will draw nothing more.
            Outcome::Notice(Notice::BrokenStructure) => self.stop(Stop::BrokenStructure),
            Outcome::Notice(notice) => self.changes.push(Change::Notice(notice)),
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
        let Some(area) = &self.area else { return };
        match self.child.give(&area.memory, true) {
            Ok(buffer) => {
                let size = Size {
                    buffer,
                    ..area.size
                };
                self.since_picture.get_or_insert_with(Instant::now);
                self.send(&ToPage::Size(size));
            }
            // Mostly because the page process is gone.
            Err(_) => self.stop(self.why_it_ended(0)),
        }
    }

    fn send(&mut self, message: &ToPage) {
        let bytes = self.writer.to_page(message);
        if let Some(outgoing) = &self.outgoing {
            // A closed writer means the page process is gone; reading notices.
            let _ = outgoing.send(bytes);
        }
    }

    fn stop(&mut self, stop: Stop) {
        self.child.kill();
        self.outgoing = None;
        self.clock = None;
        self.hung = false;
        self.area = None;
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
            self.send(&ToPage::Close);
            self.outgoing = None;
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

fn read_messages(
    number: u32,
    from_page: &mut File,
    child: &Child,
    queue: &Sender<Incoming>,
    wake: &(dyn Fn() + Send + Sync),
) {
    let mut reader = Reader::new(number);
    loop {
        let incoming = match reader.from_page(from_page) {
            Ok(message) => Incoming::Message(message),
            Err(ReadError::Refused(refused)) => {
                // Ended at once, before the browser even looks at it.
                child.kill();
                Incoming::Refused(refused)
            }
            Err(ReadError::Closed | ReadError::Io(_)) => Incoming::Ended,
        };
        let last = !matches!(incoming, Incoming::Message(_));
        if queue.send(incoming).is_err() {
            return;
        }
        wake();
        if last {
            return;
        }
    }
}

fn write_messages(mut to_page: File, queue: &Receiver<Vec<u8>>) {
    while let Ok(bytes) = queue.recv() {
        if message::send(&mut to_page, &bytes).is_err() {
            return;
        }
    }
}
