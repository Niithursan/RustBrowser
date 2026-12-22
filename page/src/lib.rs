//! The page program's loop: it receives messages from the browser, calls the
//! own engine and sends back pictures and the engine's events. It is the only
//! translator between the engine's events and messages; the engine never
//! builds a message.
//!
//! The loop knows nothing about Windows: the memory the browser shares comes
//! through [`Memory`], so the loop is tested on every system.

use own_engine::{
    Event, Fonts, Input, Notice as EngineNotice, Page, PageFile, Picture, Resources, Viewport,
};
use page_bridge::message::{
    self, FONT_FILES, Key, Modifiers, Notice, ReadError, Reader, Size, ToBrowser, ToPage, Writer,
};
use std::io::{Read, Write};

// The engine asks only for files whose addresses fit into a message.
const _: () = assert!(own_engine::MAX_ADDRESS == message::MAX_ADDRESS);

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

/// In every page program built with the misbehaving mode, so that the packaging
/// (`packaging/windows/package.ps1`) can refuse to ship one.
#[cfg(feature = "misbehave")]
pub const TEST_ONLY_MODES: &str = "rust-browser-page: built with test-only modes";

/// The misbehaving mode, in test builds only. Each is something no correct
/// page process does, done in place of sending its first picture, so tests can
/// see the browser stop the page for the right cause.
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
    /// Sends its first picture, then stops answering.
    Hang,
    /// Sends its first picture, then takes more memory of its own than its
    /// job allows.
    GrowMemory,
    /// Sends its first picture, then makes shared memory of its own past the
    /// limit, which its job does not count.
    GrowSharedMemory,
    /// Sends its first picture, then goes on answering but takes each typed
    /// text as an order to attack something ([`Memory::attack`]). How that went
    /// comes back as a title.
    Attack,
}

#[cfg(feature = "misbehave")]
impl Misbehaviour {
    pub const ALL: [Misbehaviour; 10] = [
        Misbehaviour::Crash,
        Misbehaviour::BadMessage,
        Misbehaviour::PictureNotFit,
        Misbehaviour::OutOfOrder,
        Misbehaviour::BrokenStructure,
        Misbehaviour::NoPicture,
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
    picture: Picture,
    /// True while the browser has not copied the last picture.
    lent: bool,
}

struct Loop<'a, W: Write, M: Memory> {
    output: &'a mut W,
    writer: Writer,
    memory: &'a mut M,
    fonts: Option<Fonts>,
    page: Option<Page>,
    area: Option<Area<M::Picture>>,
    /// The page has changed since its last picture.
    dirty: bool,
    /// How to misbehave instead of sending the first picture (test builds).
    #[cfg(feature = "misbehave")]
    misbehave: Option<Misbehaviour>,
    /// Typed text is an order to attack (test builds).
    #[cfg(feature = "misbehave")]
    attacks: bool,
}

/// Runs the page process until the browser closes it. `refused` is the error
/// opening the file it must not open, which the browser checks first.
pub fn serve<M: Memory>(
    process: u32,
    refused: u32,
    input: &mut impl Read,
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
    input: &mut impl Read,
    output: &mut impl Write,
    memory: &mut M,
    how: Misbehaviour,
) -> Exit {
    run(process, refused, input, output, memory, Some(how))
}

fn run<M: Memory>(
    process: u32,
    refused: u32,
    input: &mut impl Read,
    output: &mut impl Write,
    memory: &mut M,
    #[cfg(feature = "misbehave")] misbehave: Option<Misbehaviour>,
) -> Exit {
    let mut state = Loop {
        output,
        writer: Writer::new(process),
        memory,
        fonts: None,
        page: None,
        area: None,
        dirty: false,
        #[cfg(feature = "misbehave")]
        misbehave,
        #[cfg(feature = "misbehave")]
        attacks: false,
    };
    if !state.send(&ToBrowser::Started { refused }) {
        return Exit::Broken;
    }
    let mut reader = Reader::new(process);
    loop {
        if state.can_draw() {
            if let Err(exit) = state.draw() {
                return exit;
            }
            continue;
        }
        let message = match reader.from_browser(input) {
            Ok(message) => message,
            Err(ReadError::Closed) => return Exit::Closed,
            Err(ReadError::Io(_)) => return Exit::Broken,
            Err(ReadError::Refused(_)) => return Exit::BadMessage("a message not in the format"),
        };
        match state.handle(message) {
            Ok(true) => {}
            Ok(false) => return Exit::Closed,
            Err(exit) => return exit,
        }
    }
}

impl<W: Write, M: Memory> Loop<'_, W, M> {
    fn send(&mut self, message: &ToBrowser) -> bool {
        let bytes = self.writer.to_browser(message);
        message::send(self.output, &bytes).is_ok()
    }

    fn can_draw(&self) -> bool {
        self.dirty && self.page.is_some() && self.area.as_ref().is_some_and(|a| !a.lent)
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
            ToPage::Content {
                number,
                scroll,
                content,
            } => {
                let fonts = self
                    .fonts
                    .clone()
                    .ok_or(Exit::BadMessage("content before fonts"))?;
                let resources = Resources {
                    fonts,
                    style_sheets: engine_files(content.style_sheets),
                    images: engine_files(content.images),
                };
                if !self.send(&ToBrowser::PageOpened { number }) {
                    return Err(Exit::Broken);
                }
                let mut page = Page::load(&content.html, &content.address, resources);
                page.start_at(scroll);
                if let Some(area) = &self.area {
                    set_viewport(&mut page, area.size)?;
                }
                self.page = Some(page);
                self.dirty = true;
                self.report_events()?;
            }
            ToPage::Size(size) => {
                // The old memory is released before the new one is mapped.
                self.area = None;
                let length = (size.width as usize) * (size.height as usize) * 4;
                let picture = Picture::new(size.width, size.height)
                    .ok_or(Exit::BadMessage("a size the engine does not draw"))?;
                if let Some(page) = &mut self.page {
                    set_viewport(page, size)?;
                }
                let memory = self
                    .memory
                    .picture(size.buffer, length)
                    .ok_or(Exit::BadMessage("picture memory that cannot be mapped"))?;
                self.area = Some(Area {
                    size,
                    memory,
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
                let went = self.memory.attack(&order);
                if !self.send(&ToBrowser::Title(went)) {
                    return Err(Exit::Broken);
                }
            }
            ToPage::Text(text) => self.input(Input::Text(text))?,
            ToPage::Focus { gained } => self.input(Input::Focus(gained))?,
            ToPage::PointerMoved { x, y } => {
                self.input(Input::PointerMoved { x, y })?;
                self.motion_handled()?;
            }
            ToPage::Wheel { y } => {
                self.input(Input::Wheel { y })?;
                self.motion_handled()?;
            }
            ToPage::PointerButton { x, y, pressed } => self.input(if pressed {
                Input::PointerPressed { x, y }
            } else {
                Input::PointerReleased { x, y }
            })?,
            // Nothing is drawn without an area; the next size brings one.
            ToPage::Hidden => self.area = None,
            ToPage::Close => return Ok(false),
        }
        Ok(true)
    }

    /// Gives input to the page, if there is one, and reports what it caused.
    fn input(&mut self, input: Input) -> Result<(), Exit> {
        let events = self.page.as_mut().map(|page| page.input(input));
        for event in events.unwrap_or_default() {
            self.report(event)?;
        }
        Ok(())
    }

    /// Lets the browser send the moves and wheel turns it merged meanwhile.
    fn motion_handled(&mut self) -> Result<(), Exit> {
        if self.send(&ToBrowser::MotionHandled) {
            Ok(())
        } else {
            Err(Exit::Broken)
        }
    }

    /// Draws a picture into the shared memory and lends it to the browser.
    fn draw(&mut self) -> Result<(), Exit> {
        self.dirty = false;
        let (Some(page), Some(area)) = (&mut self.page, &mut self.area) else {
            return Ok(());
        };
        // A stopped page draws nothing; its notice was sent.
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
        if let Some(how) = self.misbehave.take() {
            return self.misbehave(how, picture);
        }
        if self.send(&picture) {
            Ok(())
        } else {
            Err(Exit::Broken)
        }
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
        while let Some(event) = self.page.as_mut().and_then(Page::next_event) {
            self.report(event)?;
        }
        Ok(())
    }

    fn report(&mut self, event: Event) -> Result<(), Exit> {
        let message = match event {
            Event::Title(title) => ToBrowser::Title(title),
            Event::Scrolled { y } => {
                self.dirty = true;
                ToBrowser::Scrolled { y }
            }
            Event::LinkFollowed(address) => ToBrowser::LinkFollowed(address),
            Event::Notice(EngineNotice::TooLarge) => ToBrowser::Notice(Notice::TooLarge),
            Event::Notice(EngineNotice::BrokenStructure) => {
                ToBrowser::Notice(Notice::BrokenStructure)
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

fn engine_modifiers(held: Modifiers) -> own_engine::Modifiers {
    own_engine::Modifiers {
        shift: held.shift,
        control: held.control,
        alt: held.alt,
    }
}

/// What the engine takes a file of the page as.
fn engine_files(files: Vec<page_bridge::message::PageFile>) -> Vec<PageFile> {
    let file = |file: page_bridge::message::PageFile| PageFile {
        address: file.address,
        bytes: file.bytes,
    };
    files.into_iter().map(file).collect()
}

fn set_viewport(page: &mut Page, size: Size) -> Result<(), Exit> {
    let viewport = Viewport {
        width: size.width,
        height: size.height,
        scale: size.scale,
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
    use page_bridge::message::{Content, PageFile};
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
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
            self.0.lock().unwrap().copy_from_slice(bytes);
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

    /// The picture in the page, by its address.
    const HOUSE: (&str, &[u8]) = (
        "rust-browser:test/pictures-house.png",
        include_bytes!("../../engine/pages/pictures-house.png"),
    );

    const PAGE: &[u8] =
        b"<title>Test page</title><style>p { color: green }</style><p>Hello from the page process\
          <img src=pictures-house.png>";

    fn content() -> Content {
        Content {
            address: "rust-browser:test/start".into(),
            html: PAGE.to_vec(),
            style_sheets: vec![PageFile {
                address: "rust-browser:test/unused.css".into(),
                bytes: b"p { color: red }".to_vec(),
            }],
            images: vec![PageFile {
                address: HOUSE.0.into(),
                bytes: HOUSE.1.to_vec(),
            }],
        }
    }

    fn open(number: u32, content: Content) -> ToPage {
        ToPage::Content {
            number,
            scroll: 0.0,
            content,
        }
    }

    fn opened(number: u32) -> ToBrowser {
        ToBrowser::PageOpened { number }
    }

    fn size(number: u32, width: u32, height: u32, buffer: u64) -> ToPage {
        ToPage::Size(Size {
            number,
            width,
            height,
            scale: 1.0,
            buffer,
        })
    }

    fn fonts_message() -> ToPage {
        ToPage::Fonts {
            memory: 1,
            lengths: [0; FONT_FILES.len()],
        }
    }

    /// Runs the loop over `messages` and returns why it ended and what it sent.
    fn run(memory: &mut TestMemory, messages: &[ToPage]) -> (Exit, Vec<ToBrowser>) {
        let (exit, sent, refused) = run_as(memory, messages, None);
        assert_eq!(refused, None);
        (exit, sent)
    }

    /// Runs the loop, misbehaving as `how` if given, and returns why it ended,
    /// what it sent and why the browser's reader refused a message, if it did.
    fn run_as(
        memory: &mut TestMemory,
        messages: &[ToPage],
        how: Option<Misbehaviour>,
    ) -> (Exit, Vec<ToBrowser>, Option<page_bridge::message::Refused>) {
        let mut writer = Writer::new(4);
        let input: Vec<u8> = messages.iter().flat_map(|m| writer.to_page(m)).collect();
        let mut output = Vec::new();
        let exit = match how {
            Some(how) => serve_misbehaving(4, 5, &mut input.as_slice(), &mut output, memory, how),
            None => serve(4, 5, &mut input.as_slice(), &mut output, memory),
        };
        let mut reader = Reader::new(4);
        let mut sent = Vec::new();
        let mut rest = output.as_slice();
        loop {
            match reader.from_page(&mut rest) {
                Ok(message) => sent.push(message),
                Err(ReadError::Closed) => return (exit, sent, None),
                Err(ReadError::Refused(refused)) => return (exit, sent, Some(refused)),
                Err(error) => panic!("{error:?}"),
            }
        }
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

    fn engine_picture(width: u32, height: u32) -> Vec<u8> {
        let resources = Resources {
            fonts: fonts(),
            style_sheets: vec![],
            images: vec![own_engine::PageFile {
                address: HOUSE.0.into(),
                bytes: HOUSE.1.to_vec(),
            }],
        };
        let mut page = Page::load(PAGE, "rust-browser:test/start", resources);
        assert!(page.set_viewport(Viewport {
            width,
            height,
            scale: 1.0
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
            &[fonts_message(), size(1, 300, 120, 7), open(1, content())],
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
                ToPage::BufferBack { size: 1 },
                ToPage::BufferBack { size: 2 },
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

    fn tall() -> ToPage {
        open(
            1,
            Content {
                html: TALL.to_vec(),
                ..content()
            },
        )
    }

    fn key(key: Key) -> ToPage {
        ToPage::Key {
            key,
            modifiers: Modifiers::default(),
        }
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
                ToPage::Wheel { y: 120.0 },
                key(Key::Down),
                ToPage::BufferBack { size: 1 },
                key(Key::End),
                ToPage::BufferBack { size: 1 },
                // Nothing further down, so nothing to draw.
                key(Key::End),
                ToPage::Wheel { y: 120.0 },
            ],
        );
        assert_eq!(exit, Exit::Closed);
        assert_eq!(
            sent[1..],
            [
                opened(1),
                picture(),
                ToBrowser::Scrolled { y: 120.0 },
                ToBrowser::MotionHandled,
                ToBrowser::Scrolled { y: 160.0 },
                picture(),
                ToBrowser::Scrolled { y: 900.0 },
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
                ToPage::Hidden,
                // Sent before it was hidden; there is no memory to draw into.
                ToPage::BufferBack { size: 1 },
                ToPage::Wheel { y: 120.0 },
                ToPage::Ping { number: 1 },
                size(2, 40, 100, 8),
            ],
        );
        assert_eq!(exit, Exit::Closed);
        assert_eq!(
            sent[1..],
            [
                opened(1),
                picture(1),
                ToBrowser::Scrolled { y: 120.0 },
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
                ToPage::BufferBack { size: 2 },
            ],
        );
        assert!(sent.contains(&ToBrowser::Scrolled { y: 900.0 }));
        assert!(sent.contains(&ToBrowser::Scrolled { y: 600.0 }));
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
                ToPage::PointerMoved { x: 1.0, y: 1.0 },
                fonts_message(),
                tall(),
                ToPage::Focus { gained: true },
                key(Key::Character('a')),
                ToPage::Text("a".into()),
                ToPage::PointerMoved { x: 1.0, y: 1.0 },
                ToPage::Focus { gained: false },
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

    #[test]
    fn a_clicked_link_is_reported_and_a_page_opens_where_it_was_left() {
        let linked = Content {
            html: b"<!DOCTYPE html><title>Links</title><style>body { margin: 0 } a { font-size: 50px }</style><a href=boxes>xxxx</a>".to_vec(),
            ..content()
        };
        let button = |pressed| ToPage::PointerButton {
            x: 10.0,
            y: 30.0,
            pressed,
        };
        let mut memory = memory_with(&[(7, 40 * 100 * 4)]);
        let (exit, sent) = run(
            &mut memory,
            &[
                fonts_message(),
                size(1, 40, 100, 7),
                open(1, linked),
                button(true),
                button(false),
                ToPage::Content {
                    number: 2,
                    scroll: 400.0,
                    content: Content {
                        html: TALL.to_vec(),
                        ..content()
                    },
                },
                ToPage::BufferBack { size: 1 },
                key(Key::Down),
                // Further down than the page reaches.
                ToPage::Content {
                    number: 3,
                    scroll: 5000.0,
                    content: Content {
                        html: TALL.to_vec(),
                        ..content()
                    },
                },
                ToPage::BufferBack { size: 1 },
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
                ToBrowser::LinkFollowed("rust-browser:test/boxes".into()),
                opened(2),
                picture([0x10, 0x20, 0x30]),
                ToBrowser::Scrolled { y: 440.0 },
                opened(3),
                ToBrowser::Scrolled { y: 900.0 },
                picture([0x10, 0x20, 0x30]),
            ]
        );
    }

    #[test]
    fn every_question_is_answered_with_its_number() {
        let mut memory = memory_with(&[]);
        let (exit, sent) = run(
            &mut memory,
            &[ToPage::Ping { number: 1 }, ToPage::Ping { number: 2 }],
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
        let (exit, sent) = run(&mut memory, &[ToPage::Close, fonts_message()]);
        assert_eq!(exit, Exit::Closed);
        assert_eq!(sent, [ToBrowser::Started { refused: 5 }]);
    }

    #[test]
    fn messages_it_cannot_act_on_end_it() {
        let cases: [(&[ToPage], &str); 4] = [
            (&[open(1, content())], "content before fonts"),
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
        use page_bridge::message::Refused;
        let messages = [fonts_message(), size(1, 40, 30, 7), open(1, content())];
        let started = || ToBrowser::Started { refused: 5 };
        let title = || ToBrowser::Title("Test page".into());
        for how in Misbehaviour::ALL {
            assert_eq!(Misbehaviour::from_name(how.name()), Some(how));
            let mut memory = memory_with(&[(7, 40 * 30 * 4)]);
            let mut messages = messages.to_vec();
            if how == Misbehaviour::Attack {
                messages.push(ToPage::Text("find x".into()));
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
}
