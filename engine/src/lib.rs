//! The own engine: reads a page, lays it out and draws it into a picture on the
//! CPU. It knows nothing about the browser, its windows, processes or WebView2,
//! opens no files, and is called from one thread at a time.
//!
//! So far: HTML read into a node tree by the standard's rules, CSS read into
//! style rules, computed styles from the cascade (the browser's defaults, the
//! page's style sheets and `style` attributes), text shaped in the shipped
//! fonts and broken into lines, lists and the text style sheets generate, block
//! layout with the CSS 2 box model, floats and positioned boxes, painting in CSS
//! 2's order with clipping and opacity, backgrounds and borders, pictures,
//! letters filled by our own code, scrolling, and links found by looking up what
//! is at a point, which selections of its text use too.

mod address;
mod contents;
mod controls;
mod corners;
mod counters;
mod css;
mod display;
mod dom;
mod embedded;
mod encoding;
mod floats;
mod flow;
mod font;
mod gzip;
mod html;
mod image;
mod layout;
mod lines;
mod loading;
mod lookup;
#[cfg(feature = "layout-tests")]
mod measure;
mod pace;
mod paint;
mod raster;
mod selection;
mod shapes;
mod style;
mod text;
#[cfg(feature = "layout-tests")]
mod tree;

pub use display::MAX_STEPS as MAX_DRAWING_STEPS;
pub use dom::NodeId;
pub use font::Fonts;
#[cfg(feature = "layout-tests")]
pub use html::named_reference;
pub use loading::{Delivery, FileId, FileKind, MOST_FILES, Wanted};
#[cfg(feature = "layout-tests")]
pub use measure::Measured;
pub use style::sheets::PageFile;
#[cfg(feature = "layout-tests")]
pub use tree::{ElementKind, Tree, TreeAttribute};
pub use web_address::MAX_ADDRESS;

use css::selector::PseudoElement;
use embedded::Embedded;
use image::decoded::{Decoded, Screen};
use layout::LayoutTree;
use loading::Made;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The largest picture the engine draws, per side, in screen pixels.
pub const MAX_PICTURE_SIDE: u32 = 16_384;

/// The largest scale: Windows' largest display scale, 500%, at the largest zoom, 500%.
const MAX_SCALE: f32 = 25.0;

/// The page area: its size in screen pixels and how many screen pixels make one
/// CSS pixel (the display scale times the zoom).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl Viewport {
    fn usable(self) -> bool {
        (1..=MAX_PICTURE_SIDE).contains(&self.width)
            && (1..=MAX_PICTURE_SIDE).contains(&self.height)
            && self.scale.is_finite()
            && (0.25..=MAX_SCALE).contains(&self.scale)
    }

    /// What a page is styled for before it is known how large the page area is.
    const ASSUMED: Viewport = Viewport {
        width: 800,
        height: 600,
        scale: 1.0,
    };

    /// Its size in CSS pixels, for the units that go by it.
    fn css_area(self) -> css::math::Area {
        let layout::Area { width, height, .. } = self.area();
        css::math::Area { width, height }
    }

    fn area(self) -> layout::Area {
        layout::Area {
            width: self.width as f32 / self.scale,
            height: self.height as f32 / self.scale,
            scale: self.scale,
        }
    }
}

/// What a person did in the page area. Lengths and positions are in CSS pixels.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Input {
    /// A wheel turn: how far down the page it asks to go.
    Wheel { y: f32 },
    /// A key went down. What it types, if anything, comes as [`Input::Text`].
    Key { key: Key, modifiers: Modifiers },
    /// Text typed on the keyboard. Nothing on a page takes text yet.
    Text(String),
    /// The pointer moved to this point of the page area, or outside it while its main
    /// button is `held` down, which marks the text up to there. Above or below the page
    /// area that also scrolls, a little further each time: repeat it at an even pace.
    PointerMoved { x: f32, y: f32, held: bool },
    /// The pointer's main button went down at this point of the page area, for the
    /// `clicks`th time there in a short time, counted from 1: the second time marks the
    /// word, the third the paragraph. With `shift` the selection there is reaches to it.
    PointerPressed {
        x: f32,
        y: f32,
        clicks: u8,
        shift: bool,
    },
    /// It came up again, anywhere: on the link it went down on, that link is
    /// followed, unless it was dragged over the text. With `control` the link opens
    /// [`Opens::Behind`].
    PointerReleased { x: f32, y: f32, control: bool },
    /// The pointer's middle button went down at this point of the page area.
    MiddlePressed { x: f32, y: f32 },
    /// It came up again: on the link it went down on, that opens [`Opens::Behind`].
    MiddleReleased { x: f32, y: f32 },
    /// The page area gained or lost the keyboard, which the colour of a selection shows.
    Focus(bool),
}

/// A key, by what it does rather than where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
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

/// The modifier keys held down with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

/// How far an arrow key scrolls, in CSS pixels.
const LINE: f32 = 40.0;
/// The share of the page area Page Down scrolls, so some lines stay in sight.
const SCREEN: f32 = 0.875;

struct LinkAt {
    node: NodeId,
    address: String,
}

/// Something the page reports to whoever shows it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// The page's title, from its `<title>`.
    Title(String),
    /// The page is now scrolled `y` CSS pixels down.
    Scrolled { y: f32 },
    /// A link was clicked. This is only a request: whoever shows the page
    /// decides whether to open the address. One that cannot be read, or is over
    /// [`MAX_ADDRESS`], comes as the page wrote it, so that they can say so.
    LinkFollowed { address: String, opens: Opens },
    /// Something the person should be told about the page.
    Notice(Notice),
    /// The page needs this file: [`Page::deliver`] it, or say that it is missing.
    Wanted(Wanted),
    /// A style sheet that the page names in its `<head>`, or that one there imports, is
    /// missing, so the page may look wrong. Comes once for each that it uses, when all have
    /// arrived or failed. There is no file for those at an address that is never asked for,
    /// such as `data:`; they come once for all of them.
    StyleSheetMissing {
        file: Option<FileId>,
        problem: SheetProblem,
    },
    /// The page can be shown for the first time. More of it may still arrive.
    Ready,
    /// The page looks different than before, because more of it arrived, its styles for a
    /// new size of the page area are there or something else is marked: draw it again.
    Changed,
    /// The page is loaded: all its contents and files are in it, but for those that
    /// are missing.
    Complete,
}

/// Where a clicked link asks to be opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opens {
    /// In place of the page it is on.
    Here,
    /// Beside it, and shown at once: the page wants it in a window of its own.
    InFront,
    /// Beside it, while this page goes on being shown: the person asked for that.
    Behind,
}

/// What a menu for a point of the page needs to know ([`Page::menu_at`]).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuAt {
    /// Where the link there leads, if one is there, as in [`Event::LinkFollowed`].
    pub link: Option<String>,
    /// [`Event::Changed`] if something was marked that no longer is.
    pub changed: Option<Event>,
}

/// Why a page cannot use a style sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetProblem {
    /// Whoever loads the page said so: [`Delivery::Missing`].
    Missing,
    /// It is packed, and was damaged or cut off on its way.
    Damaged,
    /// Unpacked it is larger than one may be.
    TooLarge,
}

/// A problem with a page, shown in the notice bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// The page has more bytes or nodes than the engine reads, or more boxes and
    /// text than fit in memory; it stopped loading and shows what came before.
    TooLarge,
    /// A number inside the page's own structure was out of date; the page is
    /// stopped and draws nothing more.
    BrokenStructure,
    /// The page is packed, and was damaged or ended too early: it shows what was readable.
    Incomplete,
    /// The page uses more style sheets or pictures than it may have in all, by their number
    /// or size, so some are missing.
    FilesLeftOut,
}

/// What is at a point of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub node: NodeId,
    /// For text, the position between two of its characters nearest to the
    /// point, as a byte position in the node's text.
    pub offset: Option<usize>,
}

/// Whether a picture shows the whole page area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawn {
    Complete,
    /// The page needed more than [`MAX_DRAWING_STEPS`]; the rest is not drawn.
    CutShort,
}

/// RGBA pixels, four bytes each, row by row from the top-left corner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Picture {
    /// A white picture, or `None` for a size the engine does not draw.
    pub fn new(width: u32, height: u32) -> Option<Picture> {
        if !(1..=MAX_PICTURE_SIDE).contains(&width) || !(1..=MAX_PICTURE_SIDE).contains(&height) {
            return None;
        }
        Some(Picture {
            width,
            height,
            pixels: vec![255; width as usize * height as usize * 4],
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

/// What a server declared of the text it sent, for a page or a style sheet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// The name of its encoding, as the server wrote it.
    pub encoding: Option<String>,
    /// It is packed with gzip.
    pub gzip: bool,
}

/// What a page that is loaded whole is handed besides its bytes.
#[derive(Clone, Debug, Default)]
pub struct Resources {
    pub fonts: Fonts,
    /// The style sheets the page links to or imports, by their addresses.
    pub style_sheets: Vec<PageFile>,
    /// The pictures it can show, PNG, JPEG and GIF files, by their addresses.
    pub images: Vec<PageFile>,
}

/// A page laid out for one viewport.
#[derive(Debug)]
struct Drawing {
    tree: LayoutTree,
    list: display::DrawingList,
    /// The furthest the page scrolls, in CSS pixels.
    furthest: f32,
}

impl Drawing {
    fn new(tree: LayoutTree, images: &image::Images, viewport: Viewport) -> Drawing {
        Drawing {
            list: display::build(&tree, images, viewport.scale),
            furthest: (tree.height - viewport.area().height).max(0.0),
            tree,
        }
    }
}

/// What a page showed before it showed more of itself.
#[derive(Debug)]
struct Before {
    drawing: Option<Drawing>,
    _document: Arc<dom::Document>,
    _styles: Arc<style::Styles>,
    _flow: Arc<flow::FlowTree>,
    _images: image::Images,
    _layout_cache: layout::LayoutCache,
}

/// One page: its structure, styles and layout, kept apart.
#[derive(Debug)]
pub struct Page {
    document: Arc<dom::Document>,
    /// What links are resolved against.
    base: address::Base,
    styles: Arc<style::Styles>,
    /// The boxes and the shaped text, which every layout reads.
    flow: Arc<flow::FlowTree>,
    /// What the last layout left for the next.
    layout_cache: layout::LayoutCache,
    fonts: Fonts,
    images: image::Images,
    /// The letters drawn so far.
    shapes: shapes::Shapes,
    /// The pictures decoded for what was drawn last.
    decoded: Decoded,
    viewport: Option<Viewport>,
    /// Laid out for the current viewport; `None` until needed again.
    drawing: Option<Drawing>,
    /// In CSS pixels, kept apart from the drawing list, which has page positions.
    scroll_y: f32,
    /// The text that stays where it is while the scale changes, or while more of the page
    /// arrives, from the first change until the page is scrolled: zoomed in and out again,
    /// it is where it was.
    held: Option<lookup::HeldText>,
    goal: Option<Goal>,
    /// The scroll position that whoever shows the page knows of.
    reported_y: f32,
    /// The link the pointer's button went down on.
    pressed: Option<NodeId>,
    /// The same for the middle button.
    middle_pressed: Option<NodeId>,
    marking: selection::Marking,
    /// The canvas colour of the last layout, opaque.
    background: [u8; 3],
    events: VecDeque<Event>,
    /// There is something to see: a draft of the page while it loads, then all of it.
    shown: bool,
    /// The draft was given up again to make room for the page itself.
    given_up: bool,
    /// Nobody sees it.
    hidden: bool,
    /// Stopped for a broken structure: nothing more is drawn.
    stopped: bool,
    /// [`Notice::TooLarge`] was given.
    said_too_large: bool,
    /// [`Notice::FilesLeftOut`] was given.
    said_left_out: bool,
    ignored: style::Ignored,
    /// The addresses of files it needs but did not get.
    missing: Vec<String>,
    /// What is left of loading it, or of making it again for another size of the page area.
    loading: Option<Box<loading::Loading>>,
    /// What the latter takes, for a page whose styles go by that size.
    kept: Option<Box<loading::Kept>>,
    /// How long it took the last time.
    restyling_took: Duration,
    /// All files there are for a page that was loaded whole, if it needs them again.
    resources: Option<Resources>,
    /// It was loaded whole, and nobody works on it between two drawings.
    is_whole: bool,
}

/// Where a page that is loading goes by itself, until the person scrolls.
#[derive(Clone, Debug)]
enum Goal {
    /// Where it was left, once it is that long.
    Position(f32),
    /// The element with this ID, once it is there.
    Section(String),
}

impl Goal {
    /// The section that an address names.
    fn section(address: &str) -> Option<Goal> {
        let (_, fragment) = address.split_once('#')?;
        (!fragment.is_empty()).then(|| Goal::Section(percent_decoded(fragment)))
    }

    /// The scroll position, if there is one yet in what is drawn of the page.
    fn position(&self, drawing: &Drawing, page: &dom::Document) -> Option<f32> {
        let (tree, furthest) = (&drawing.tree, drawing.furthest);
        match self {
            Goal::Position(y) => (*y <= furthest).then_some(*y),
            Goal::Section(id) => {
                let named = |node| {
                    let element = page.element(node);
                    element.and_then(|e| e.attribute("id")) == Some(id)
                };
                let mut boxes = tree.boxes.iter().zip(tree.places());
                let found = boxes.find(|(shown, _)| shown.pseudo.is_none() && named(shown.node));
                found.map(|(_, place)| place.top.min(furthest))
            }
        }
    }
}

/// What a part of an address stands for once its `%` codes are read, if that is text.
fn percent_decoded(part: &str) -> String {
    let mut bytes = Vec::with_capacity(part.len());
    let mut rest = part.as_bytes();
    let digit = |byte: u8| char::from(byte).to_digit(16);
    while let Some((&first, after)) = rest.split_first() {
        let code = match (first, after) {
            (b'%', [high, low, ..]) => digit(*high).zip(digit(*low)),
            _ => None,
        };
        match code {
            Some((high, low)) => {
                bytes.push((high * 16 + low) as u8);
                rest = &after[2..];
            }
            None => {
                bytes.push(first);
                rest = after;
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| part.to_owned())
}

impl Page {
    /// Opens a page that arrives in pieces. Links, style sheets and pictures are
    /// resolved against its address, which is the one it came from in the end, or its
    /// `<base>`, by the URL standard. `sent` is what its server said of its contents.
    ///
    /// [`Page::add`] its contents and [`Page::end`] them, call [`Page::work`] while
    /// there is something to do and again after [`Page::resumes_in`], and see what the page reports with
    /// [`Page::next_event`]: the files it needs, that it is ready to be shown, that it
    /// changed since, and that it is complete. Until it is ready it draws nothing and takes
    /// no input. Set the viewport before that: without one it is only ready when it is
    /// complete.
    pub fn open(address: &str, sent: Sent, fonts: Fonts) -> Page {
        let mut page = Page::empty(fonts);
        page.goal = Goal::section(address);
        page.loading = Some(Box::new(loading::Loading::new(address, &sent)));
        page
    }

    fn empty(fonts: Fonts) -> Page {
        Page {
            document: Arc::default(),
            base: address::Base::default(),
            styles: Arc::default(),
            flow: Arc::default(),
            layout_cache: layout::LayoutCache::default(),
            fonts,
            images: image::Images::default(),
            shapes: shapes::Shapes::default(),
            decoded: Decoded::default(),
            viewport: None,
            drawing: None,
            scroll_y: 0.0,
            held: None,
            goal: None,
            reported_y: 0.0,
            pressed: None,
            middle_pressed: None,
            marking: selection::Marking::default(),
            background: [255; 3],
            events: VecDeque::new(),
            shown: false,
            given_up: false,
            hidden: false,
            stopped: false,
            said_too_large: false,
            said_left_out: false,
            ignored: style::Ignored::default(),
            missing: Vec::new(),
            loading: None,
            kept: None,
            restyling_took: Duration::ZERO,
            resources: None,
            is_whole: false,
        }
    }

    /// Loads a page from all its bytes and files at once. Files it needs but was not
    /// handed count as missing.
    pub fn load(bytes: &[u8], address: &str, resources: Resources) -> Page {
        let mut page = Page::open(address, Sent::default(), resources.fonts.clone());
        page.add(bytes);
        page.end();
        page.finish_with(resources);
        page
    }

    /// A page whose tree another reader built, such as the layout test
    /// runner's XML reader.
    #[cfg(feature = "layout-tests")]
    pub fn from_tree(tree: Tree, address: &str, resources: Resources) -> Page {
        Page::from_parsed(tree.finish(), address, resources)
    }

    #[cfg(any(test, feature = "layout-tests"))]
    fn from_parsed(parsed: html::Parsed, address: &str, resources: Resources) -> Page {
        let mut page = Page::empty(resources.fonts.clone());
        page.loading = Some(Box::new(loading::Loading::of(parsed, address)));
        page.finish_with(resources);
        page
    }

    /// Sets the page area. Returns false, changing nothing, for a size or scale
    /// the engine does not draw. A new one lays the page out again, and computes its styles
    /// again if they go by the size: [`Page::draw`] does that for most pages, and
    /// [`Page::work`] for those that take longer or need files they did not ask for yet,
    /// also after [`Event::Complete`]. Then [`Event::Changed`] comes when they are there. The
    /// scroll position stays as far as the page still reaches; when the scale changes,
    /// which is what zooming does, the text at the top stays in place instead.
    pub fn set_viewport(&mut self, viewport: Viewport) -> bool {
        if !viewport.usable() {
            return false;
        }
        if self.viewport != Some(viewport) {
            // Without a drawing nobody has seen the last size, and what it held still counts.
            if let (Some(before), Some(drawing)) = (self.viewport, &self.drawing) {
                if before.scale == viewport.scale {
                    self.held = None;
                } else {
                    if self.held.is_none() && self.scroll_y > 0.0 {
                        self.held = lookup::text_at_top(&drawing.tree, self.scroll_y);
                    }
                    // Where it was left, the page is what the person sees from here on.
                    if matches!(self.goal, Some(Goal::Position(y)) if y == self.scroll_y) {
                        self.goal = None;
                    }
                }
            }
            self.viewport = Some(viewport);
            self.drawing = None;
            self.decoded.stop();
            if self.follow_area()
                && let Some(resources) = self.resources.take()
            {
                self.finish_with(resources);
            }
        }
        true
    }

    /// Says whether nobody sees the page. It goes on loading, but once it has something to
    /// show, no more is made ready to be seen until it is complete or seen again. Nobody
    /// goes on marking text with the button held down meanwhile. Its decoded pictures are
    /// given up; they come back when it is drawn again.
    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
        if hidden {
            self.release();
            self.decoded.clear();
        }
    }

    /// Opens a page part way down, as it was left: `y` CSS pixels, once it is that long.
    /// One that ends before goes as far as it reaches, which [`Event::Scrolled`] then
    /// reports. It counts more than the section that the address names. Call it before the
    /// page is first drawn. The person scrolling meanwhile ends it.
    pub fn start_at(&mut self, y: f32) {
        if y.is_finite() {
            let y = y.max(0.0);
            self.goal = Some(Goal::Position(y));
            self.reported_y = y;
        }
    }

    /// Handles input and returns what it caused: after [`Event::Scrolled`]
    /// and [`Event::Changed`] the page has to be drawn again.
    pub fn input(&mut self, input: Input) -> Vec<Event> {
        if let Input::Focus(focused) = input {
            // Also before there is anything to see.
            return self.set_focused(focused).into_iter().collect();
        }
        let (Some(viewport), true) = (self.viewport, self.shows()) else {
            return Vec::new();
        };
        // First, as a new layout can move the scroll position.
        self.lay_out();
        let screen = viewport.height as f32 / viewport.scale * SCREEN;
        let y = self.scroll_y;
        let to = match input {
            Input::Wheel { y: by } => y + by,
            Input::Key { key, modifiers } => {
                let Modifiers {
                    shift,
                    control,
                    alt,
                } = modifiers;
                match (key, shift, control, alt) {
                    (Key::Up, false, false, false) => y - LINE,
                    (Key::Down, false, false, false) => y + LINE,
                    (Key::PageUp, false, false, false) => y - screen,
                    (Key::PageDown, false, false, false) => y + screen,
                    (Key::Character(' '), true, false, false) => y - screen,
                    (Key::Character(' '), false, false, false) => y + screen,
                    (Key::Home, false, _, false) => 0.0,
                    (Key::End, false, _, false) => f32::INFINITY,
                    (Key::Character('a'), false, true, false) => {
                        return self.select_all().into_iter().collect();
                    }
                    _ => return Vec::new(),
                }
            }
            Input::PointerPressed {
                x,
                y,
                clicks,
                shift,
            } => {
                self.pressed = self.link_at(x, y).map(|link| link.node);
                return self.press(x, y, clicks, shift).into_iter().collect();
            }
            Input::PointerMoved { x, y, held } => return self.drag_to(x, y, held),
            Input::PointerReleased { x, y, control } => {
                self.release();
                let pressed = self.pressed.take();
                let followed = self.click_link(pressed, (x, y), control);
                let left = followed.as_ref().and_then(|_| self.left_by_link());
                return followed.into_iter().chain(left).collect();
            }
            Input::MiddlePressed { x, y } => {
                self.middle_pressed = self.link_at(x, y).map(|link| link.node);
                return Vec::new();
            }
            Input::MiddleReleased { x, y } => {
                let pressed = self.middle_pressed.take();
                let followed = self.click_link(pressed, (x, y), true);
                return followed.into_iter().collect();
            }
            Input::Text(_) | Input::Focus(_) => return Vec::new(),
        };
        let scrolled = self.scroll_by_hand(to);
        // A selection being made goes on to what is at the pointer now.
        scrolled.into_iter().chain(self.reach()).collect()
    }

    /// Scrolls because a person asked for it.
    fn scroll_by_hand(&mut self, to: f32) -> Option<Event> {
        // Even if there is nowhere to go: the page must not jump under the person's hands.
        self.goal = None;
        if self.scroll_to(to) {
            self.held = None;
        }
        // A position the layout reported is out of date now.
        self.events.retain(|e| !matches!(e, Event::Scrolled { .. }));
        self.moved()
    }

    /// The scroll position, if whoever shows the page knows of another.
    fn moved(&mut self) -> Option<Event> {
        let y = self.scroll_y;
        (std::mem::replace(&mut self.reported_y, y) != y).then_some(Event::Scrolled { y })
    }

    /// Scrolls to `y`, or as near as the page reaches; false if that is where
    /// it already was. Needs a layout.
    fn scroll_to(&mut self, y: f32) -> bool {
        let furthest = self.drawing.as_ref().map_or(0.0, |d| d.furthest);
        if y.is_nan() {
            return false;
        }
        let y = y.clamp(0.0, furthest);
        std::mem::replace(&mut self.scroll_y, y) != y
    }

    /// Whether there is anything to see of it.
    fn shows(&self) -> bool {
        self.shown && !self.given_up && !self.stopped
    }

    /// Lays the page out for the current viewport, unless that is done already.
    fn lay_out(&mut self) {
        let (Some(viewport), None) = (self.viewport, &self.drawing) else {
            return;
        };
        let tree = layout::layout(
            &self.document,
            &self.styles,
            &self.flow,
            &self.fonts,
            viewport.area(),
            &mut self.layout_cache,
        );
        let held = self.held.as_ref();
        let held = held.and_then(|held| held.scroll_position(&tree));
        let drawing = Drawing::new(tree, &self.images, viewport);
        let is_whole = self.loading.as_ref().is_none_or(|l| l.is_shown_whole());
        self.show(drawing, held, is_whole);
    }

    /// Shows what was made of the page: a draft, or the page itself if it `is_whole`.
    /// Gives what it showed before, which can take a while to drop.
    fn show_made(&mut self, made: Made, is_whole: bool) -> Before {
        let before = Before {
            drawing: self.drawing.take(),
            _document: std::mem::replace(&mut self.document, made.document),
            _styles: std::mem::replace(&mut self.styles, made.styles),
            _flow: std::mem::replace(&mut self.flow, made.flow),
            _images: std::mem::replace(&mut self.images, made.images),
            _layout_cache: std::mem::take(&mut self.layout_cache),
        };
        self.given_up = false;
        // Each numbers the pictures in its own order.
        self.decoded.stop();
        self.renumber();
        self.base = made.base;
        if is_whole {
            self.ignored = made.ignored;
        }
        if let Some((viewport, drawing, cache)) = made.drawing {
            self.layout_cache = cache;
            let after = &drawing.tree;
            let held = match (&before.drawing, self.held.take()) {
                // At the very top there is nothing above that could move it.
                _ if self.goal.is_some() || self.scroll_y == 0.0 => None,
                (Some(before), held) => {
                    let height = viewport.area().height;
                    lookup::stay(held, &before.tree, self.scroll_y, height, after)
                }
                (None, held) => held.and_then(|held| {
                    let at = held.scroll_position(after)?;
                    Some((held, at))
                }),
            };
            let (held, at) = held.unzip();
            self.held = held;
            self.show(drawing, at, is_whole);
        }
        let event = if std::mem::replace(&mut self.shown, true) {
            Event::Changed
        } else {
            Event::Ready
        };
        self.events.push_back(event);
        before
    }

    /// Gives up what a draft shows, to have its memory for the page itself.
    fn give_up_draft(&mut self) {
        if let Some(drawing) = self.drawing.take() {
            if self.goal.is_none() && self.held.is_none() && self.scroll_y > 0.0 {
                self.held = lookup::text_at_top(&drawing.tree, self.scroll_y);
            }
            self.given_up = true;
            self.renumber();
            self.document = Arc::default();
            self.styles = Arc::default();
            self.flow = Arc::default();
            self.images = image::Images::default();
            self.decoded.clear();
            self.layout_cache = layout::LayoutCache::default();
        }
    }

    /// Shows a drawing for the current viewport, of a draft or of the page itself if it
    /// `is_whole`. `held` is where the page is scrolled to if the text that is held stays.
    fn show(&mut self, drawing: Drawing, held: Option<f32>, is_whole: bool) {
        let goal = self.goal.as_ref();
        let reached = goal.and_then(|goal| goal.position(&drawing, &self.document));
        // A whole page that is shorter than it was goes as far as it reaches.
        let nearest = match goal {
            Some(Goal::Position(y)) if is_whole => Some(*y),
            _ => None,
        };
        let to = reached.or(nearest).or(held).unwrap_or(self.scroll_y);
        let canvas = display::over_white(drawing.tree.canvas.color);
        self.background = [canvas.r, canvas.g, canvas.b];
        self.drawing = Some(drawing);
        // A page that got shorter may no longer reach the scroll position.
        self.scroll_to(to);
        if is_whole {
            self.goal = None;
        }
        // Until it is where it was left, that is still where it goes.
        if self.goal.is_none() || reached.is_some() {
            let moved = self.moved();
            self.events.extend(moved);
        }
    }

    /// The colour behind the page, for what the last drawing does not cover: white
    /// until the page is first laid out.
    pub fn background(&self) -> [u8; 3] {
        self.background
    }

    /// What is at a point of the page area, in CSS pixels from its top-left
    /// corner: the topmost text or else the topmost element, which is the root
    /// element where there is nothing else. `None` outside the page area.
    pub fn lookup(&mut self, x: f32, y: f32) -> Option<Hit> {
        Some(self.find(x, y)?.hit)
    }

    fn find(&mut self, x: f32, y: f32) -> Option<lookup::Found> {
        if !self.shows() {
            return None;
        }
        let viewport = self.viewport?;
        let inside = |at: f32, side: u32| (0.0..side as f32 / viewport.scale).contains(&at);
        if !inside(x, viewport.width) || !inside(y, viewport.height) {
            return None;
        }
        self.whatever_is_at(x, y)
    }

    /// The same also outside the page area, for what is there of the page.
    fn whatever_is_at(&mut self, x: f32, y: f32) -> Option<lookup::Found> {
        let viewport = self.viewport?;
        self.lay_out();
        let tree = &self.drawing.as_ref()?.tree;
        // Where the picture shows the page, which is on a whole screen pixel.
        let scroll = self.scroll_pixels(viewport) / viewport.scale;
        lookup::at(tree, &self.document, (x, y), scroll)
    }

    /// A button came up at a point after it went down on the link `pressed`, if on any.
    fn click_link(
        &mut self,
        pressed: Option<NodeId>,
        (x, y): (f32, f32),
        behind: bool,
    ) -> Option<Event> {
        let link = self.link_at(x, y).filter(|l| pressed == Some(l.node))?;
        let opens = if behind {
            Opens::Behind
        } else if lookup::wants_window(&self.document, link.node) {
            Opens::InFront
        } else {
            Opens::Here
        };
        let address = link.address;
        Some(Event::LinkFollowed { address, opens })
    }

    /// What a menu opened at a point of the page area is about. As in other browsers that
    /// takes away what is marked elsewhere.
    pub fn menu_at(&mut self, x: f32, y: f32) -> MenuAt {
        MenuAt {
            changed: self.unmark_beside(x, y),
            link: self.link_at(x, y).map(|link| link.address),
        }
    }

    /// The link at a point of the page area.
    fn link_at(&mut self, x: f32, y: f32) -> Option<LinkAt> {
        let lookup::Found { hit, pseudo, .. } = self.find(x, y)?;
        let (node, written) = match Embedded::of(&self.document, hit.node, &self.base) {
            // Its words are the link, not all of its box.
            Some(embedded) => {
                let words = pseudo == Some(PseudoElement::Label);
                (hit.node, embedded.address.filter(|_| words)?)
            }
            None => lookup::link(&self.document, hit.node)?,
        };
        let address = match self.base.resolve(written) {
            Ok(address) => address.as_str().to_owned(),
            Err(_) => written.to_owned(),
        };
        Some(LinkAt { node, address })
    }

    /// The scroll position in whole screen pixels, so that boxes and letters
    /// move together.
    fn scroll_pixels(&self, viewport: Viewport) -> f32 {
        (self.scroll_y * viewport.scale).round()
    }

    /// How many bytes the decoded pictures take that the page has now.
    pub fn picture_memory(&self) -> usize {
        self.decoded.bytes()
    }

    /// Draws the page area into `picture`, which must have the viewport's size.
    /// Without a viewport, or with a picture of another size, nothing is drawn. A very
    /// large page that had to give up what it showed, to have room for the rest, is only
    /// its background until it is complete. Pictures that take long to decode are left out if
    /// they were not near before, as after going to the end of the page; [`Page::work`] then
    /// goes on with them.
    pub fn draw(&mut self, picture: &mut Picture) -> Option<Drawn> {
        if !self.shown || self.stopped {
            return None;
        }
        let viewport = self.viewport?;
        if (picture.width, picture.height) != (viewport.width, viewport.height) {
            return None;
        }
        if self.given_up {
            let [r, g, b] = self.background;
            picture.pixels.as_chunks_mut().0.fill([r, g, b, 255]);
            return Some(Drawn::Complete);
        }
        let started = Instant::now();
        self.restyle_before_drawing();
        if self.stopped || self.given_up {
            return self.draw(picture);
        }
        self.lay_out();
        let scroll = self.scroll_pixels(viewport);
        let ends = self.marked_ends();
        let list = &self.drawing.as_ref()?.list;
        let screen = Screen {
            scroll,
            width: viewport.width as f32,
            height: viewport.height as f32,
        };
        self.decoded
            .prepare(&self.images, &list.pictures, screen, self.is_whole);
        let supplies = raster::Supplies {
            fonts: &self.fonts,
            images: &self.images,
            shapes: &mut self.shapes,
            decoded: &mut self.decoded,
            marked: ends.and_then(|ends| self.marking.show(ends, &self.styles)),
        };
        let drawn = raster::draw(list, supplies, scroll, picture);
        if let Some(loading) = &mut self.loading {
            loading.drew(started.elapsed());
        }
        Some(drawn)
    }

    /// What the page had that the engine ignored, for developers: unsupported
    /// properties, values, selectors and rules, each kind once.
    pub fn ignored(&self) -> Vec<String> {
        self.ignored.list()
    }

    /// The addresses of the style sheets and pictures the page would use but
    /// did not get, each once, when it is complete: those that loading the page again
    /// can add to its [`Resources`]. A style sheet that is added can name more.
    pub fn missing_files(&self) -> &[String] {
        &self.missing
    }

    /// The next thing the page has to report, oldest first.
    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_given_up_draws_as_an_empty_page() {
        let mut page = Page::load(
            b"<body style='background: blue'><p>x</p>",
            "",
            Resources::default(),
        );
        assert!(page.set_viewport(viewport()));
        let mut picture = Picture::new(8, 8).unwrap();
        assert!(page.draw(&mut picture).is_some());
        page.give_up_draft();
        let mut picture = Picture::new(8, 8).unwrap();
        // Whoever waits for a picture gets one.
        assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
        let blue = [0, 0, 255, 255];
        assert!(picture.pixels().chunks(4).all(|pixel| pixel == blue));
        assert_eq!(page.input(Input::Wheel { y: 10.0 }), []);
    }

    /// A window that is dragged gives many sizes, each before the styles for the last are there.
    #[test]
    fn a_large_page_that_is_dragged_waits_in_vain_only_once() {
        let rows = "<div><b>a</b> <i>word</i></div>".repeat(60_000);
        let html = format!("<style>div {{ margin: 1vw }}</style>{rows}");
        let mut page = Page::open("", Sent::default(), Fonts::default());
        let mut size = viewport();
        page.set_viewport(size);
        page.add(html.as_bytes());
        page.end();
        while page.work(Duration::from_secs(60)) {}
        assert_eq!(page.restyling_took, Duration::ZERO);
        let mut picture = Picture::new(8, 8).unwrap();
        size.scale = 2.0;
        page.set_viewport(size);
        page.draw(&mut picture);
        assert_eq!(page.restyling_took, Duration::MAX);
        // Once it is there, it is known how long the next takes.
        while page.work(Duration::from_secs(60)) {}
        assert!(page.restyling_took > Duration::ZERO && page.restyling_took < Duration::MAX);
    }

    #[test]
    fn codes_in_a_section_name_are_read_if_they_make_text() {
        assert_eq!(percent_decoded("hello%20world"), "hello world");
        assert_eq!(percent_decoded("%C3%A9"), "\u{e9}");
        for as_written in ["%ZZ", "%", "%4", "%FF"] {
            assert_eq!(percent_decoded(as_written), as_written);
        }
    }

    /// Fails to build if page data could not be shared between threads.
    #[test]
    fn page_data_can_be_shared_between_threads() {
        fn shareable<T: Send + Sync>() {}
        shareable::<dom::NodeTable>();
        shareable::<style::Styles>();
        shareable::<layout::LayoutTree>();
        shareable::<display::DrawingList>();
        shareable::<Page>();
    }

    #[test]
    fn the_title_is_reported_once() {
        let mut page = Page::load(
            b"<title> A\n  page </title><p>x</p>",
            "rust-browser:test/x",
            Resources::default(),
        );
        assert_eq!(page.next_event(), Some(Event::Title("A page".into())));
        assert_eq!(page.next_event(), None);
    }

    #[test]
    fn unusable_viewports_and_pictures_are_refused() {
        let mut page = Page::load(b"<p>x</p>", "", Resources::default());
        let mut picture = Picture::new(10, 10).unwrap();
        assert_eq!(page.draw(&mut picture), None);
        for viewport in [
            Viewport {
                width: 0,
                height: 10,
                scale: 1.0,
            },
            Viewport {
                width: 10,
                height: MAX_PICTURE_SIDE + 1,
                scale: 1.0,
            },
            Viewport {
                width: 10,
                height: 10,
                scale: f32::NAN,
            },
            Viewport {
                width: 10,
                height: 10,
                scale: 0.0,
            },
        ] {
            assert!(!page.set_viewport(viewport), "{viewport:?}");
        }
        assert!(page.set_viewport(Viewport {
            width: 20,
            height: 10,
            scale: 1.0
        }));
        assert_eq!(page.draw(&mut picture), None);
        assert!(Picture::new(0, 1).is_none());
    }

    #[test]
    fn missing_fonts_draw_only_the_canvas() {
        let mut page = Page::load(b"<p>text</p>", "", Resources::default());
        assert!(page.set_viewport(Viewport {
            width: 8,
            height: 8,
            scale: 1.0
        }));
        let mut picture = Picture::new(8, 8).unwrap();
        assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
        assert!(picture.pixels().iter().all(|&b| b == 255));
    }

    fn viewport() -> Viewport {
        Viewport {
            width: 8,
            height: 8,
            scale: 1.0,
        }
    }

    #[test]
    fn a_page_past_the_node_limit_says_so_and_still_draws() {
        let page = "<title>Big</title>".to_owned() + &"<p>x".repeat(1_000_001);
        let mut page = Page::load(page.as_bytes(), "", Resources::default());
        assert_eq!(page.next_event(), Some(Event::Notice(Notice::TooLarge)));
        assert_eq!(page.next_event(), Some(Event::Title("Big".into())));
        assert!(page.set_viewport(viewport()));
        let mut picture = Picture::new(8, 8).unwrap();
        assert!(page.draw(&mut picture).is_some());
    }

    #[test]
    fn a_stale_number_inside_the_structure_stops_the_page() {
        let mut parsed = html::read(b"<title>T</title><p>one</p><p>two</p>");
        let text = parsed
            .document
            .in_order()
            .into_iter()
            .find(|&(id, _)| parsed.document.text(id) == Some("two"))
            .map(|(id, _)| id)
            .unwrap();
        parsed.document.nodes.retire(text);
        let mut page = Page::from_parsed(parsed, "", Resources::default());
        assert_eq!(
            page.next_event(),
            Some(Event::Notice(Notice::BrokenStructure))
        );
        assert_eq!(page.next_event(), None);
        assert!(page.set_viewport(viewport()));
        let mut picture = Picture::new(8, 8).unwrap();
        assert_eq!(page.draw(&mut picture), None);
    }
}
