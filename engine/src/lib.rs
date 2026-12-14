//! The own engine: reads a page, lays it out and draws it into a picture on the
//! CPU. It knows nothing about the browser, its windows, processes or WebView2,
//! opens no files, and is called from one thread at a time.
//!
//! So far: HTML read into a node tree by the standard's rules, CSS read into
//! style rules, computed styles from the cascade (the browser's defaults, the
//! page's style sheets and `style` attributes), block layout with the CSS 2
//! box model and lines of text, backgrounds and borders, and letters filled by
//! our own code. Calls that have nothing to do
//! yet return nothing.

mod css;
mod display;
mod dom;
mod font;
mod html;
mod layout;
mod raster;
mod style;

pub use dom::NodeId;
pub use font::Fonts;
pub use style::sheets::StyleSheetFile;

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

/// What a person did in the page area.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Input {
    /// A wheel turn, in screen pixels.
    Wheel { x: f32, y: f32 },
}

/// Something the page reports to whoever shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The page's title, from its `<title>`.
    Title(String),
    /// Something the person should be told about the page.
    Notice(Notice),
}

/// A problem with a page, shown in the notice bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// The page has more nodes than the engine keeps; it stopped loading and
    /// shows what came before.
    TooLarge,
    /// A number inside the page's own structure was out of date; the page is
    /// stopped and draws nothing more.
    BrokenStructure,
}

/// What is at a point of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub node: NodeId,
    /// A byte position in the node's text, for text.
    pub offset: Option<usize>,
}

/// Whether a picture shows the whole page area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawn {
    Complete,
    /// The page needed more than the drawing limit; the rest is not drawn.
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
    pub style_sheets: Vec<StyleSheetFile>,
}

/// One page: its structure, styles and layout, kept apart.
#[derive(Debug)]
pub struct Page {
    document: dom::Document,
    styles: style::Styles,
    fonts: Fonts,
    viewport: Option<Viewport>,
    /// Laid out for the current viewport; `None` until needed again.
    drawing: Option<display::DrawingList>,
    scroll_y: f32,
    events: VecDeque<Event>,
    /// Stopped for a broken structure: nothing more is drawn.
    stopped: bool,
    ignored: style::Ignored,
}

impl Page {
    /// Reads a page from its bytes. `base` is the page's address, for links
    /// and style sheets.
    pub fn load(bytes: &[u8], base: &str, resources: Resources) -> Page {
        Page::from_parsed(html::read(bytes), base, resources)
    }

    fn from_parsed(parsed: html::Parsed, base: &str, resources: Resources) -> Page {
        let document = parsed.document;
        let mut events = VecDeque::new();
        if parsed.too_large {
            events.push_back(Event::Notice(Notice::TooLarge));
        }
        let stopped = document.nodes.verify().is_err();
        if stopped {
            events.push_back(Event::Notice(Notice::BrokenStructure));
        } else if let Some(title) = title(&document) {
            events.push_back(Event::Title(title));
        }
        let mut ignored = style::Ignored::default();
        let page_rules =
            style::sheets::page_rules(&document, base, &resources.style_sheets, &mut ignored);
        let fonts = resources.fonts;
        let styles = style::compute(&document, &page_rules, &fonts, &mut ignored);
        Page {
            document,
            styles,
            fonts,
            ignored,
            viewport: None,
            drawing: None,
            scroll_y: 0.0,
            events,
            stopped,
        }
    }

    /// Sets the page area. Returns false, changing nothing, for a size or scale
    /// the engine does not draw.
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

    /// Handles input and returns what it caused. Nothing yet.
    pub fn input(&mut self, input: Input) -> Vec<Event> {
        let _ = input;
        Vec::new()
    }

    /// What is at a point of the page area. Nothing yet.
    pub fn lookup(&self, x: f32, y: f32) -> Option<Hit> {
        let _ = (x, y);
        None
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
        let drawing = self.drawing.get_or_insert_with(|| {
            let area = layout::Area {
                width: viewport.width as f32 / viewport.scale,
                height: viewport.height as f32 / viewport.scale,
                scale: viewport.scale,
            };
            let tree = layout::layout(&self.document, &self.styles, &self.fonts, area);
            display::build(&tree, viewport.scale)
        });
        Some(raster::draw(drawing, &self.fonts, self.scroll_y, picture))
    }

    /// What the page had that the engine ignored, for developers: unsupported
    /// properties, values, selectors and rules, each kind once.
    pub fn ignored(&self) -> Vec<String> {
        self.ignored.list()
    }

    /// The next thing the page has to report, oldest first.
    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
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
        assert!(page.input(Input::Wheel { x: 0.0, y: 10.0 }).is_empty());
        assert_eq!(page.lookup(1.0, 1.0), None);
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
