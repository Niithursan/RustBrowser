//! The own engine: reads a page, lays it out and draws it into a picture on the
//! CPU. It knows nothing about the browser, its windows, processes or WebView2,
//! opens no files, and is called from one thread at a time.
//!
//! So far: HTML read into a node tree by the standard's rules, CSS read into
//! style rules, computed styles from the cascade (the browser's defaults, the
//! page's style sheets and `style` attributes), text shaped in the shipped
//! fonts and broken into lines, lists and the text style sheets generate, block
//! layout with the CSS 2 box model, floats and positioned boxes, painting in CSS
//! 2's order with clipping and opacity, backgrounds and borders, PNG pictures,
//! letters filled by our own code, scrolling, and links found by looking up what
//! is at a point.

mod address;
mod controls;
mod counters;
mod css;
mod display;
mod dom;
mod embedded;
mod floats;
mod flow;
mod font;
mod html;
mod image;
mod layout;
mod lines;
mod lookup;
#[cfg(feature = "layout-tests")]
mod measure;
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
#[cfg(feature = "layout-tests")]
pub use measure::Measured;
pub use style::sheets::PageFile;
#[cfg(feature = "layout-tests")]
pub use tree::{ElementKind, Tree, TreeAttribute};
pub use web_address::MAX_ADDRESS;

use css::selector::PseudoElement;
use embedded::Embedded;
use std::collections::VecDeque;

/// The largest picture the engine draws, per side, in screen pixels.
pub const MAX_PICTURE_SIDE: u32 = 16_384;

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
            && (0.25..=8.0).contains(&self.scale)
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
}

/// A problem with a page, shown in the notice bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// The page has more nodes than the engine keeps, or more boxes and text
    /// than fit in memory; it stopped loading and shows what came before.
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

/// What the browser hands a page besides its bytes. The engine opens no files
/// and fetches nothing.
#[derive(Clone, Debug, Default)]
pub struct Resources {
    pub fonts: Fonts,
    /// The style sheets the page links to or imports, by their addresses.
    pub style_sheets: Vec<PageFile>,
    /// The pictures it can show, all PNG files, by their addresses.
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
    styles: style::Styles,
    /// The boxes and the shaped text, which every layout reads.
    flow: flow::FlowTree,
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
    /// The link the pointer's button went down on.
    pressed: Option<NodeId>,
    /// The canvas colour of the last layout, opaque.
    background: [u8; 3],
    events: VecDeque<Event>,
    /// Stopped for a broken structure: nothing more is drawn.
    stopped: bool,
    ignored: style::Ignored,
    /// The addresses of files it needs but was not handed.
    missing: Vec<String>,
}

impl Page {
    /// Reads a page from its bytes. Links, style sheets and pictures are
    /// resolved against its address, or its `<base>`, by the URL standard.
    pub fn load(bytes: &[u8], address: &str, resources: Resources) -> Page {
        Page::from_parsed(html::read(bytes), address, resources)
    }

    /// A page whose tree another reader built, such as the layout test
    /// runner's XML reader.
    #[cfg(feature = "layout-tests")]
    pub fn from_tree(tree: Tree, address: &str, resources: Resources) -> Page {
        Page::from_parsed(tree.finish(), address, resources)
    }

    fn from_parsed(parsed: html::Parsed, address: &str, resources: Resources) -> Page {
        let mut document = parsed.document;
        open_details(&mut document);
        let base = address::Base::of_page(&document, address);
        let mut events = VecDeque::new();
        let stopped = document.nodes.verify().is_err();
        if stopped {
            events.push_back(Event::Notice(Notice::BrokenStructure));
        } else if let Some(title) = title(&document) {
            events.push_back(Event::Title(title));
        }
        let mut ignored = style::Ignored::default();
        let mut images = image::Images::new(resources.images);
        let mut style_sheets = style::sheets::Files::new(&resources.style_sheets);
        let page_rules = style::sheets::page_rules(
            &document,
            &base,
            &mut style_sheets,
            &mut images,
            &mut ignored,
        );
        let fonts = resources.fonts;
        let styles = style::compute(
            &document,
            &page_rules,
            &base,
            &fonts,
            &mut images,
            &mut ignored,
        );
        let mut missing = style_sheets.missing;
        missing.extend(images.finish());
        let flow = if stopped {
            flow::FlowTree::default()
        } else {
            flow::build(&document, &base, &styles, &fonts, &images)
        };
        if parsed.too_large || flow.too_large {
            events.push_front(Event::Notice(Notice::TooLarge));
        }
        Page {
            document,
            base,
            styles,
            flow,
            layout_cache: layout::LayoutCache::default(),
            fonts,
            images,
            shapes: shapes::Shapes::default(),
            scaled: image::Scaled::default(),
            ignored,
            missing,
            viewport: None,
            drawing: None,
            scroll_y: 0.0,
            pressed: None,
            background: [255; 3],
            events,
            stopped,
        }
    }

    /// Sets the page area. Returns false, changing nothing, for a size or scale
    /// the engine does not draw. A new one lays the page out again; the
    /// scroll position stays as far as the page still reaches.
    pub fn set_viewport(&mut self, viewport: Viewport) -> bool {
        if !viewport.usable() {
            return false;
        }
        if self.viewport != Some(viewport) {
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
        }
    }

    /// Handles input and returns what it caused: after [`Event::Scrolled`] the
    /// page has to be drawn again.
    pub fn input(&mut self, input: Input) -> Vec<Event> {
        let (Some(viewport), false) = (self.viewport, self.stopped) else {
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

    /// Lays the page out for the current viewport, unless that is done already.
    fn lay_out(&mut self) {
        let (Some(viewport), None) = (self.viewport, &self.drawing) else {
            return;
        };
        let area = layout::Area {
            width: viewport.width as f32 / viewport.scale,
            height: viewport.height as f32 / viewport.scale,
            scale: viewport.scale,
        };
        let tree = layout::layout(
            &self.document,
            &self.styles,
            &self.flow,
            &self.fonts,
            area,
            &mut self.layout_cache,
        );
        let list = display::build(&tree, &self.images, viewport.scale);
        let canvas = display::over_white(tree.canvas.color);
        self.background = [canvas.r, canvas.g, canvas.b];
        self.drawing = Some(Drawing {
            list,
            furthest: (tree.height - area.height).max(0.0),
            tree,
        });
        // A page that got shorter may no longer reach the scroll position.
        if self.scroll_to(self.scroll_y) {
            self.events.push_back(Event::Scrolled { y: self.scroll_y });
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
        if self.stopped {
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
        if self.stopped {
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
    /// was not handed, each once: those that loading the page again can add to
    /// its [`Resources`]. A style sheet that is added can name more.
    pub fn missing_files(&self) -> &[String] {
        &self.missing
    }

    /// The next thing the page has to report, oldest first.
    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
}

/// Opens every `<details>`, for the page's own styles too: nothing could open
/// one later.
fn open_details(document: &mut dom::Document) {
    for (id, _) in document.in_order() {
        if document.element_name(id) == Some("details")
            && let Some(node) = document.nodes.get_mut(id)
            && let dom::NodeData::Element(details) = &mut node.data
            && details.attribute("open").is_none()
        {
            details.attributes.push(dom::Attribute {
                name: "open".to_owned(),
                value: String::new(),
                namespace: None,
            });
        }
    }
}

/// The text of the first `<title>`, with white space collapsed.
fn title(document: &dom::Document) -> Option<String> {
    let (id, _) = document
        .in_order()
        .into_iter()
        .find(|&(id, _)| document.element_name(id) == Some("title"))?;
    let text: String = document
        .nodes
        .children(id)
        .filter_map(|child| document.text(child))
        .collect();
    let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!title.is_empty()).then_some(title)
}

#[cfg(test)]
mod tests {
    use super::*;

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
