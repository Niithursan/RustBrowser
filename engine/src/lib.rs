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
//! is at a point.

mod address;
mod contents;
mod controls;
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
use std::collections::VecDeque;
use std::sync::Arc;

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
    /// The pointer moved to this point of the page area. Nothing follows it yet.
    PointerMoved { x: f32, y: f32 },
    /// The pointer's main button went down at this point of the page area.
    PointerPressed { x: f32, y: f32 },
    /// It came up again, anywhere: on the link it went down on, that link is
    /// followed.
    PointerReleased { x: f32, y: f32 },
    /// The page area gained or lost the keyboard. Nothing shows it yet.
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
    LinkFollowed(String),
    /// Something the person should be told about the page.
    Notice(Notice),
    /// The page needs this file: [`Page::deliver`] it, or say that it is missing.
    Wanted(Wanted),
    /// The page can be shown for the first time.
    Ready,
    /// The page is loaded: all its contents and files are in it, but for those that
    /// are missing.
    Complete,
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
    tree: layout::LayoutTree,
    list: display::DrawingList,
    /// The furthest the page scrolls, in CSS pixels.
    furthest: f32,
}

/// One page: its structure, styles and layout, kept apart.
#[derive(Debug)]
pub struct Page {
    document: dom::Document,
    /// What links are resolved against.
    base: address::Base,
    styles: Arc<style::Styles>,
    /// The boxes and the shaped text, which every layout reads.
    flow: Arc<flow::FlowTree>,
    /// What the last layout left for the next.
    layout_cache: layout::LayoutCache,
    fonts: Fonts,
    images: image::Images,
    /// The letters and the scaled pictures drawn so far.
    shapes: shapes::Shapes,
    scaled: image::Scaled,
    viewport: Option<Viewport>,
    /// Laid out for the current viewport; `None` until needed again.
    drawing: Option<Drawing>,
    /// In CSS pixels, kept apart from the drawing list, which has page positions.
    scroll_y: f32,
    /// The text that stays where it is while the scale changes, from the first change
    /// until the page is scrolled: zoomed in and out again, it is where it was.
    held: Option<lookup::HeldText>,
    /// Text held in place while files arrive: stopped by a person scrolling.
    held_loading: Option<lookup::HeldText>,
    /// A person moved this loading page, so later files must not jump it.
    person_moved: bool,
    /// Jump to this fragment once its element has arrived.
    fragment: Option<String>,
    /// The fragment has been found and jumped to.
    fragment_done: bool,
    /// A saved reading position was supplied before the first layout.
    restore_position: bool,
    /// The link the pointer's button went down on.
    pressed: Option<NodeId>,
    /// The canvas colour of the last layout, opaque.
    background: [u8; 3],
    events: VecDeque<Event>,
    /// Stopped for a broken structure: nothing more is drawn.
    stopped: bool,
    /// [`Notice::TooLarge`] was given.
    said_too_large: bool,
    ignored: style::Ignored,
    /// The addresses of files it needs but did not get.
    missing: Vec<String>,
    /// A layout or picture changed since the browser last drew it.
    changed: bool,
    /// What is left of loading it.
    loading: Option<Box<loading::Loading>>,
}

fn percent_decode(fragment: &str) -> String {
    let mut bytes = Vec::with_capacity(fragment.len());
    let mut index = 0;
    while index < fragment.len() {
        if fragment.as_bytes()[index] == b'%'
            && index + 2 < fragment.len()
            && let (Some(high), Some(low)) = (
                (fragment.as_bytes()[index + 1] as char).to_digit(16),
                (fragment.as_bytes()[index + 2] as char).to_digit(16),
            )
        {
            bytes.push((high * 16 + low) as u8);
            index += 3;
        } else {
            bytes.push(fragment.as_bytes()[index]);
            index += 1;
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| fragment.to_owned())
}

fn fragment_top(
    document: &dom::Document,
    tree: &layout::LayoutTree,
    fragment: &str,
) -> Option<f32> {
    let decoded = percent_decode(fragment);
    let id = document.in_order().into_iter().find_map(|(id, _)| {
        document
            .element(id)
            .and_then(|element| element.attribute("id"))
            .filter(|id| *id == decoded)
            .map(|_| id)
    })?;
    tree.boxes
        .iter()
        .zip(tree.places())
        .find(|(box_, _)| box_.pseudo.is_none() && box_.node == id)
        .map(|(_, place)| place.top)
}

impl Page {
    /// Opens a page that arrives in pieces. Links, style sheets and pictures are
    /// resolved against its address, which is the one it came from in the end, or its
    /// `<base>`, by the URL standard. `sent` is what its server said of its contents.
    ///
    /// [`Page::add`] its contents and [`Page::end`] them, call [`Page::work`] while
    /// there is something to do, and see what the page reports with
    /// [`Page::next_event`]: the files it needs, that it is ready to be shown, and that
    /// it is complete. Until it is ready it draws nothing and takes no input. Set the
    /// viewport before that, so that it is also laid out.
    pub fn open(address: &str, sent: Sent, fonts: Fonts) -> Page {
        let mut page = Page::empty(fonts);
        page.fragment = address
            .split_once('#')
            .and_then(|(_, fragment)| (!fragment.is_empty()).then(|| fragment.to_owned()));
        page.ignored.note_encoding(sent.encoding.as_deref());
        page.loading = Some(Box::new(loading::Loading::new(address, &sent)));
        page
    }

    fn empty(fonts: Fonts) -> Page {
        Page {
            document: dom::Document::default(),
            base: address::Base::default(),
            styles: Arc::default(),
            flow: Arc::default(),
            layout_cache: layout::LayoutCache::default(),
            fonts,
            images: image::Images::default(),
            shapes: shapes::Shapes::default(),
            scaled: image::Scaled::default(),
            viewport: None,
            drawing: None,
            scroll_y: 0.0,
            held: None,
            held_loading: None,
            person_moved: false,
            fragment: None,
            fragment_done: false,
            restore_position: false,
            pressed: None,
            background: [255; 3],
            events: VecDeque::new(),
            stopped: false,
            said_too_large: false,
            ignored: style::Ignored::default(),
            missing: Vec::new(),
            changed: false,
            loading: None,
        }
    }

    /// Loads a page from all its bytes and files at once. Files it needs but was not
    /// handed count as missing.
    pub fn load(bytes: &[u8], address: &str, resources: Resources) -> Page {
        let mut page = Page::open(address, Sent::default(), resources.fonts.clone());
        page.add(bytes);
        page.end();
        page.finish_with(&resources);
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
        page.finish_with(&resources);
        page
    }

    /// Sets the page area. Returns false, changing nothing, for a size or scale
    /// the engine does not draw. A new one lays the page out again. The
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
                } else if self.held.is_none() && self.scroll_y > 0.0 {
                    self.held = lookup::text_at_top(&drawing.tree, self.scroll_y);
                }
            }
            self.viewport = Some(viewport);
            self.drawing = None;
        }
        true
    }

    /// Opens a page part way down, as it was left: `y` CSS pixels, or as far as
    /// it reaches, which [`Event::Scrolled`] then reports. Call it before the
    /// page is first drawn.
    pub fn start_at(&mut self, y: f32) {
        if y.is_finite() {
            self.scroll_y = y.max(0.0);
            self.restore_position = true;
            self.person_moved = false;
            self.held_loading = None;
        }
    }

    /// Handles input and returns what it caused: after [`Event::Scrolled`] the
    /// page has to be drawn again.
    pub fn input(&mut self, input: Input) -> Vec<Event> {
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
                    _ => return Vec::new(),
                }
            }
            Input::PointerPressed { x, y } => {
                self.pressed = self.link_at(x, y).map(|(link, _)| link);
                return Vec::new();
            }
            Input::PointerReleased { x, y } => {
                let pressed = self.pressed.take();
                return match self.link_at(x, y) {
                    Some((link, address)) if pressed == Some(link) => {
                        vec![Event::LinkFollowed(address)]
                    }
                    _ => Vec::new(),
                };
            }
            Input::Text(_) | Input::PointerMoved { .. } | Input::Focus(_) => return Vec::new(),
        };
        if self.scroll_to(to) {
            self.held = None;
            self.held_loading = None;
            self.person_moved = true;
            // A position the layout reported is out of date now.
            self.events.retain(|e| !matches!(e, Event::Scrolled { .. }));
            vec![Event::Scrolled { y: self.scroll_y }]
        } else {
            Vec::new()
        }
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
        !self.stopped && self.loading.is_none()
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
        self.show(tree, viewport);
    }

    /// Takes the page's layout for this viewport, the current one.
    fn show(&mut self, tree: layout::LayoutTree, viewport: Viewport) {
        let area = viewport.area();
        self.changed = true;
        if !self.person_moved
            && self.held_loading.is_none()
            && self.loading.is_some()
            && let Some(drawing) = &self.drawing
        {
            self.held_loading = lookup::text_at_top(&drawing.tree, self.scroll_y);
        }
        let held_loading = self
            .held_loading
            .as_ref()
            .and_then(|held| held.scroll_position(&tree));
        let held_scale = self
            .held
            .as_ref()
            .and_then(|held| held.scroll_position(&tree));
        let mut held = held_loading.or(held_scale);
        if !self.person_moved
            && !self.restore_position
            && !self.fragment_done
            && let Some(fragment) = self.fragment.as_deref()
            && let Some(top) = fragment_top(&self.document, &tree, fragment)
        {
            self.scroll_y = top;
            self.fragment_done = true;
            held = Some(top);
        }
        let list = display::build(&tree, &self.images, viewport.scale);
        let canvas = display::over_white(tree.canvas.color);
        self.background = [canvas.r, canvas.g, canvas.b];
        self.drawing = Some(Drawing {
            list,
            furthest: (tree.height - area.height).max(0.0),
            tree,
        });
        // A page that got shorter may no longer reach the scroll position.
        if self.scroll_to(held.unwrap_or(self.scroll_y)) {
            self.events.push_back(Event::Scrolled { y: self.scroll_y });
        }
    }

    /// The colour behind the page, for what the last drawing does not cover: white
    /// until the page is first laid out.
    pub fn background(&self) -> [u8; 3] {
        self.background
    }

    /// Whether loading changed the page's layout or picture since the last call.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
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
        self.lay_out();
        let tree = &self.drawing.as_ref()?.tree;
        // Where the picture shows the page, which is on a whole screen pixel.
        let scroll = self.scroll_pixels(viewport) / viewport.scale;
        lookup::at(tree, &self.document, (x, y), scroll)
    }

    /// The link at a point of the page area and the address it leads to.
    fn link_at(&mut self, x: f32, y: f32) -> Option<(NodeId, String)> {
        let lookup::Found { hit, pseudo } = self.find(x, y)?;
        let (link, written) = match Embedded::of(&self.document, hit.node, &self.base) {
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
        Some((link, address))
    }

    /// The scroll position in whole screen pixels, so that boxes and letters
    /// move together.
    fn scroll_pixels(&self, viewport: Viewport) -> f32 {
        (self.scroll_y * viewport.scale).round()
    }

    /// Draws the page area into `picture`, which must have the viewport's size.
    /// Without a viewport, or with a picture of another size, nothing is drawn.
    pub fn draw(&mut self, picture: &mut Picture) -> Option<Drawn> {
        if !self.shows() {
            return None;
        }
        let viewport = self.viewport?;
        if (picture.width, picture.height) != (viewport.width, viewport.height) {
            return None;
        }
        self.lay_out();
        let scroll = self.scroll_pixels(viewport);
        let list = &self.drawing.as_ref()?.list;
        let supplies = raster::Supplies {
            fonts: &self.fonts,
            images: &self.images,
            shapes: &mut self.shapes,
            scaled: &mut self.scaled,
        };
        Some(raster::draw(list, supplies, scroll, picture))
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
    use std::time::Duration;

    #[test]
    fn a_saved_scroll_position_beats_a_late_fragment() {
        let mut page = Page::open(
            "https://a.example/page#target",
            Sent::default(),
            Resources::default().fonts,
        );
        assert!(page.set_viewport(Viewport {
            width: 120,
            height: 100,
            scale: 1.0,
        }));
        page.start_at(25.0);
        page.add(b"<div style='height:200px'></div><p id=target>Target</p>");
        page.end();
        while page.work(Duration::from_millis(8)) {}
        assert_eq!(page.scroll_y, 25.0);
    }

    #[test]
    fn fragments_decode_percent_escaped_utf8() {
        assert_eq!(percent_decode("hello%20world"), "hello world");
        assert_eq!(percent_decode("%C3%A9"), "\u{00e9}");
        assert_eq!(percent_decode("%ZZ"), "%ZZ");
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
