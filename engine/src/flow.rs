//! The flow tree: the page's boxes and text in order, before anything has a
//! position. Nothing in it depends on the size of the page area or its scale,
//! so a resize lays out again without reading the text again.
//!
//! A block container holds block boxes, paragraphs, floats and the places where
//! boxes taken out of the flow would stand. A paragraph is the text,
//! inline boxes and inline blocks between two block boxes, as one string with
//! white space collapsed and case changed as the page's styles ask. Every byte of
//! that string knows the byte of the node's text it came from. The string is
//! split into runs, each from one node, in one font and one script; each run is
//! shaped on its own ([`crate::text`]), so text from different nodes is never
//! merged. Then it is cut where a line may end.
//!
//! What `::before`, `::after` and the markers of list items show is worked out
//! on the way ([`crate::counters`]). A marker inside its list item starts the
//! item's first paragraph; one beside it is a paragraph of its own.
//!
//! An `<img>` is a box without contents, whose picture says how large it is
//! unless the page does. One whose picture is not there holds what stands for it.
//!
//! What is in a flex container or a grid is a box each, in the order `order` gives them. Text
//! right inside one gets a box of its own.
//!
//! A table holds its captions, columns and row groups, those hold rows, and rows hold
//! cells. Where the page left some out they are made, and the table gets a [`Grid`]
//! that says where each cell is.
//!
//! What paints on its own (positioned and translucent elements) is a layer. Which
//! stacking context orders a layer depends on the page alone, so it is found
//! here.
//!
//! The walk uses an explicit stack, never recursion, because the page decides
//! how deep its tree is.

use crate::address::Base;
use crate::controls::{self, Control, Mark, OwnSize};
use crate::counters::Counters;
use crate::css::selector::{MissingPart, PseudoElement};
use crate::dom::{Document, Namespace, NodeData, NodeId};
use crate::embedded::{self, Embedded};
use crate::font::Fonts;
use crate::image::{ImageId, Images, Missing, Seen};
use crate::pace::{Pace, Progress};
use crate::style::{
    self, Align, Alignment, BOTTOM, Clear, ComputedStyle, Display, Float, LEFT, Position, RIGHT,
    Size, Styles, TOP, TextTransform, WhiteSpace, WordBreak,
};
use crate::text::{self, Glyphs, Hyphen, Learned, Letter, Shaper};
use finishing::{Finishing, Place};
use icu_segmenter::options::{LineBreakOptions, LineBreakWordOption};
use icu_segmenter::{LineSegmenter, LineSegmenterBorrowed};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

mod finishing;
pub mod table;

use table::{Grid, Kind};

/// An element, or what its `::before`, `::after` or marker generates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Source {
    pub node: NodeId,
    pub pseudo: Option<PseudoElement>,
}

impl Source {
    pub fn style(self, styles: &Styles) -> Option<&ComputedStyle> {
        match self.pseudo {
            None => styles.of(self.node),
            Some(pseudo) => styles.of_pseudo(self.node, pseudo),
        }
    }
}

#[derive(Debug, Default)]
pub struct FlowTree {
    /// The first box is the page's root box. A box comes after its parent.
    pub boxes: Vec<FlowBox>,
    /// Elements that draw lines along the text inside them.
    pub decorations: Vec<Decoration>,
    /// In the order of the page. The first is the page's own.
    pub layers: Vec<Layer>,
    /// Some `order` put boxes in another order than the page's.
    reordered: bool,
    /// Some box can be as wide as its contents: an inline block, a float, a box
    /// taken out of the flow, a flex or grid item or a table.
    pub has_shrunk_boxes: bool,
    /// The page has more than fits in [`MOST_MEMORY`]; the end is left out.
    pub too_large: bool,
    /// How many paragraphs its boxes hold, markers not counted.
    pub paragraphs: usize,
    /// Of the tables, by [`FlowBox::table`].
    pub tables: Vec<Grid>,
    /// What is left of [`MOST_BORDER_PLACES`].
    border_places: usize,
    /// What is left of [`MOST_MEMORY`], for the page's pictures: its text comes first.
    pub memory_left: usize,
    /// Whether any box divides its contents into columns.
    pub has_columns: bool,
}

impl FlowTree {
    /// Whether its boxes are in another order than the page's elements.
    pub fn is_reordered(&self) -> bool {
        self.reordered
    }

    /// Whether it holds any visible text of the page's own, or the words of a control. What
    /// style sheets make and what stands for a missing picture are neither.
    pub fn has_text(&self, styles: &Styles) -> bool {
        let contents = self.boxes.iter().flat_map(|of| &of.contents);
        contents.into_iter().any(|content| match content {
            Content::Lines(paragraph) => paragraph.runs.iter().any(|run| {
                let own = matches!(run.source.pseudo, None | Some(PseudoElement::Label));
                let text = paragraph.text.get(run.text.clone());
                let is_visible = || run.source.style(styles).is_some_and(|s| s.visible);
                own && text.is_some_and(|text| !text.trim().is_empty()) && is_visible()
            }),
            _ => false,
        })
    }
}

/// About the most memory a page's nodes, styles, boxes and text may take, so that one
/// past it shows its start instead of being ended at the page process's 1 GiB.
/// Only pages of hundreds of thousands of elements, or of several megabytes of
/// text, come near it. The page's decoded pictures take what is left of it.
pub const MOST_MEMORY: usize = 850 << 20;

/// About what a page takes before it has any boxes, with so much for its styles.
pub fn memory_before(document: &Document, styles: usize) -> usize {
    document.nodes.memory().saturating_add(styles)
}
/// About what an element or a piece of text that shows takes besides: here, in
/// the layout and in the drawing list.
const SHOWN_MEMORY: usize = 1200;
/// About the most a flex or grid item takes on top of that: it is laid out on its own, up to
/// twice, and text gets a box.
const ITEM_MEMORY: usize = 2000;
/// About the most a part of a table takes that the page left out, and what a cell takes
/// on top of any other element: it is laid out on its own and paints what is behind it.
const MISSING_PART_MEMORY: usize = 3000;
const CELL_MEMORY: usize = 1300;
/// About the most a box that scrolls on its own takes on top of any other element.
const SCROLL_BOX_MEMORY: usize = 500;
/// About the most that all parts of divided boxes of a page take together: the layout
/// has a limit for them, past which each box with columns has two at most, which are small
/// beside the box.
const COLUMNS_MEMORY: usize = 80 << 20;
/// The most places ([`Grid::places`]) in all tables of a page together that share their
/// borders; a table of ordinary cells has two for each. The borders of a table past it, or
/// of one that they do not fit in memory for, stand beside each other.
const MOST_BORDER_PLACES: usize = 1 << 20;
/// About the most each of them takes.
const PLACE_MEMORY: usize = 250;
/// About the most each byte of text takes in all of them, lists that grow
/// included.
const BYTE_MEMORY: usize = 130;
/// The same where a line may end after every letter, or every space.
const APART_MEMORY: usize = 230;

/// What a line feed that ends a line takes besides.
const LINE_FEED_MEMORY: usize = 250;

/// About the most each byte of `text` in `style` takes.
fn byte_memory(text: &str, style: &ComputedStyle) -> usize {
    let feeds = if style.white_space.keeps_line_feeds() {
        text.bytes().filter(|&byte| byte == b'\n').count()
    } else {
        0
    };
    let more = (feeds * LINE_FEED_MEMORY).div_ceil(text.len().max(1));
    more + if style.word_break == WordBreak::BreakAll
        || style.white_space == WhiteSpace::BreakSpaces
    {
        APART_MEMORY
    } else {
        BYTE_MEMORY
    }
}

/// What is left of the memory a page may take.
struct Room(usize);

impl Room {
    /// Whether there was room for what a flex or grid item takes besides.
    fn take_item(&mut self) -> bool {
        let left = self.0.checked_sub(ITEM_MEMORY);
        self.0 = left.unwrap_or(0);
        left.is_some()
    }

    /// Takes room for what was made already. If there is not enough, nothing more fits.
    fn take_made(&mut self, made: usize) {
        self.0 = self.0.saturating_sub(made);
    }

    /// Whether there was room for the borders that the cells of a table share. Those of
    /// one simple cell each are part of [`CELL_MEMORY`].
    fn take_borders(&mut self, grid: &Grid) -> bool {
        let more = grid.places().saturating_sub(2 * grid.cells.len());
        let left = self.0.checked_sub(more.saturating_mul(PLACE_MEMORY));
        self.0 = left.unwrap_or(self.0);
        left.is_some()
    }

    /// Takes room for an element, or for as much of `text` as there is room
    /// for, each byte of which takes `each`. Returns that part; `None` if there is no
    /// room at all.
    fn take<'a>(&mut self, text: &'a str, each: usize) -> Option<&'a str> {
        self.0 = self.0.checked_sub(SHOWN_MEMORY)?;
        let mut end = text.len().min(self.0 / each);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if end < text.len() {
            self.0 = 0;
        } else {
            self.0 -= end * each;
        }
        text.get(..end)
    }
}

/// A block container.
#[derive(Debug)]
pub struct FlowBox {
    pub source: Source,
    pub contents: Vec<Content>,
    /// In [`FlowTree::layers`], if it paints on its own.
    pub layer: Option<usize>,
    /// The innermost layer among the inline elements it is in, inside its own
    /// block container: it paints and moves with that one.
    pub inside: Option<usize>,
    /// What `top`, `left` and percentages are measured from when it is out of
    /// the flow.
    pub containing: Containing,
    /// What stands beside it when it is a list item: one line of text.
    pub marker: Option<Arc<Paragraph>>,
    /// It shows this picture, and has no contents.
    pub picture: Option<Picture>,
    /// It stands on the line in it even when it cuts what it holds.
    pub keeps_baseline: bool,
    /// How large it is when the page does not say: it stands for a control.
    pub own: Option<OwnSize>,
    /// Drawn in it, in the colour of its text.
    pub mark: Option<Mark>,
    /// Its contents are items: only [`Content::Block`] and [`Content::Out`].
    pub items: Option<Items>,
    /// It is a flex or grid item, which paints as a whole.
    pub item: bool,
    /// Where it goes among blocks, if `justify-self` or the `justify-items` of the
    /// element around it say more than to fill the room.
    pub aligned: Option<Alignment>,
    /// It is a table, whose grid is at this place in [`FlowTree::tables`].
    pub table: Option<usize>,
    /// It is a grid that contains a box out of the flow which says where in it that goes.
    pub places_outs: bool,
    /// Something in it goes by how tall it is, if that is known: a percentage, or a
    /// picture that a flex container or a grid makes as tall as itself.
    pub height_matters: bool,
}

/// What lays the contents of a box out as its items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Items {
    Flex,
    Grid,
}

impl Items {
    fn of(display: Display) -> Option<Items> {
        if display.is_flex() {
            Some(Items::Flex)
        } else {
            display.is_grid().then_some(Items::Grid)
        }
    }
}

/// A picture in the page, and its own size in CSS pixels. Without an `image` it is missing
/// and keeps its space, in which there can be words, or on its way.
#[derive(Clone, Copy, Debug)]
pub struct Picture {
    pub image: Option<ImageId>,
    pub width: f32,
    pub height: f32,
}

impl Picture {
    fn new(image: Option<ImageId>, (width, height): (u32, u32)) -> Picture {
        Picture {
            image,
            width: width as f32,
            height: height as f32,
        }
    }

    /// Whether one side follows from the other. A picture that is still on its way and
    /// says nothing of its size has none.
    pub fn has_shape(&self) -> bool {
        self.width > 0.0 && self.height > 0.0
    }
}

/// The box that contains one taken out of the flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Containing {
    /// The page area.
    Page,
    /// The padding box of a positioned box or one with a `transform`, by its place in
    /// [`FlowTree::boxes`].
    Box(usize),
    /// A positioned inline element, by its place in [`FlowTree::layers`].
    Inline(usize),
}

/// An element that paints on its own, over what is around it in the page: a
/// positioned or translucent one, or one with a `transform`.
#[derive(Clone, Debug)]
pub struct Layer {
    pub source: Source,
    /// Its box in [`FlowTree::boxes`]; `None` for an inline element.
    pub flow: Option<usize>,
    /// Starts a stacking context: the layers inside it are ordered in it.
    pub stacks: bool,
    /// The stacking context that orders this one.
    pub context: usize,
    pub z: i32,
    pub opacity: f32,
    /// The next layer among the inline elements around this one, inside the
    /// same block container.
    pub outer: Option<usize>,
    /// Its place in the page once `order` moved what it moves: of two with the same
    /// `z`, the later one is on top.
    pub rank: usize,
}

#[derive(Debug)]
pub enum Content {
    /// A block box, by its place in [`FlowTree::boxes`].
    Block(usize),
    Lines(Arc<Paragraph>),
    Float(usize),
    /// Where a box taken out of the flow would stand.
    Out(usize),
}

/// An element with `text-decoration`, and the next one around it.
#[derive(Debug)]
pub struct Decoration {
    pub source: Source,
    pub outer: Option<usize>,
}

#[derive(Debug, Default)]
pub struct Paragraph {
    /// What the runs show, with a line feed for each forced line break and
    /// U+FFFC for each inline block.
    pub text: String,
    /// Which bytes of the node's text those of `text` came from: a byte of `text` and its
    /// source, wherever that is not simply the one after the last.
    sources: Vec<(u32, u32)>,
    pub runs: Vec<Run>,
    pub inlines: Vec<Inline>,
    pub tokens: Vec<Token>,
    /// The tokens between two places where a line may end.
    pub chunks: Vec<Chunk>,
    pub letters: Vec<Letter>,
    pub glyphs: Glyphs,
    /// Its first line is its block container's first, which `text-indent`
    /// moves.
    pub first: bool,
    /// Its place among [`FlowTree::paragraphs`].
    pub number: usize,
}

/// Lists that one paragraph after the other is made in, so that each takes new memory only
/// once, and no more than it needs.
#[derive(Default)]
struct Lists {
    letters: Vec<Letter>,
    glyphs: Glyphs,
    tokens: Vec<Token>,
    chunks: Vec<Chunk>,
}

/// Text from one node in one script.
#[derive(Debug)]
pub struct Run {
    pub source: Source,
    /// In [`Paragraph::text`].
    pub text: Range<usize>,
    /// Where its last letter ends in the node's text.
    source_end: usize,
    script: Option<harfrust::Script>,
    /// Shows as letters, which a tab and a list item's bullet do not.
    shaped: bool,
    /// The innermost inline box it is in.
    pub inline: Option<usize>,
    /// The innermost element decorating it, in [`FlowTree::decorations`].
    pub decoration: Option<usize>,
    letters: Range<usize>,
}

/// The part of an inline element's box inside one paragraph: a block box
/// inside the element splits it.
#[derive(Debug)]
pub struct Inline {
    pub source: Source,
    /// The inline box around it, which comes before it.
    pub parent: Option<usize>,
    /// Has the element's left edge.
    pub starts: bool,
    /// The innermost layer it is in or is itself, inside its block container.
    pub layer: Option<usize>,
}

#[derive(Clone, Debug)]
pub enum Token {
    Open(usize),
    /// The element's right edge.
    Close(usize),
    /// Letters of one run.
    Text(TextToken),
    /// A tab in text that keeps its white space, at this byte of the text.
    Tab {
        run: usize,
        at: usize,
    },
    /// The bullet of a list item, by its run.
    Bullet(usize),
    /// A forced line break. What comes after it goes below these floats. A `<br>` says
    /// which one it is.
    Break(Clear, Option<NodeId>),
    InlineBlock {
        /// In [`FlowTree::boxes`].
        flow: usize,
        /// The innermost inline box it is in.
        inline: Option<usize>,
    },
    /// A float, by its place in [`FlowTree::boxes`].
    Float(usize),
    /// Where a box taken out of the flow would stand.
    Out(usize),
}

impl Token {
    /// Takes room on a line, or ends one.
    pub fn is_content(&self) -> bool {
        match self {
            Token::Text(_)
            | Token::Tab { .. }
            | Token::Bullet(_)
            | Token::Break(..)
            | Token::InlineBlock { .. } => true,
            Token::Open(_) | Token::Close(_) | Token::Float(_) | Token::Out(_) => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct TextToken {
    run: u32,
    /// Where its letters are in [`Paragraph::letters`].
    from: u32,
    to: u32,
    pub width: f32,
    /// How many spaces at its end disappear when a line ends there, and how
    /// wide they are.
    spaces: u32,
    pub spaces_width: f32,
    /// Its spaces are kept as written (`pre-wrap`): at the end of a line that a
    /// forced break or the paragraph's end ends, they hang only as far as they
    /// do not fit (CSS Text 3 section 4.1.3).
    pub kept: bool,
    /// Drawn when a line ends here: the token ends with a soft hyphen.
    pub hyphen: Option<Hyphen>,
}

#[derive(Clone, Debug)]
pub struct Chunk {
    /// Where its tokens are in [`Paragraph::tokens`].
    start: u32,
    end: u32,
    /// Ends with a forced line break.
    pub forced: bool,
}

/// A place in one of a paragraph's lists, of which a long page has very many: no text that
/// fits into a page has more than these can say.
pub(crate) fn narrow(place: usize) -> u32 {
    u32::try_from(place).unwrap_or(u32::MAX)
}

impl TextToken {
    /// Its place in [`Paragraph::runs`].
    pub fn run(&self) -> usize {
        self.run as usize
    }

    /// In [`Paragraph::letters`].
    pub fn letters(&self) -> Range<usize> {
        self.from as usize..self.to as usize
    }

    pub fn spaces(&self) -> usize {
        self.spaces as usize
    }

    /// Without the letters past the first `count`, so that it ends in none that disappear.
    pub fn end_at(&mut self, count: usize) {
        self.to = self.to.min(self.from.saturating_add(narrow(count)));
        (self.spaces, self.spaces_width, self.hyphen) = (0, 0.0, None);
    }

    /// Without the first `count` letters.
    pub fn start_at(&mut self, count: usize) {
        self.from = self.to.min(self.from.saturating_add(narrow(count)));
        self.spaces = self.spaces.min(self.to - self.from);
    }
}

impl Chunk {
    pub fn start(&self) -> usize {
        self.start as usize
    }

    pub fn end(&self) -> usize {
        self.end as usize
    }

    pub fn tokens(&self) -> Range<usize> {
        self.start()..self.end()
    }
}

impl Paragraph {
    /// The inline blocks in it, by their places in [`FlowTree::boxes`], or `None`
    /// if it also has floats or places of boxes out of the flow.
    pub fn inline_blocks(&self) -> Option<impl Iterator<Item = usize>> {
        let aside = |token: &Token| matches!(token, Token::Float(_) | Token::Out(_));
        let blocks = self.tokens.iter().filter_map(|token| match token {
            Token::InlineBlock { flow, .. } => Some(*flow),
            _ => None,
        });
        (!self.tokens.iter().any(aside)).then_some(blocks)
    }

    fn swap(&mut self, lists: &mut Lists) {
        std::mem::swap(&mut self.letters, &mut lists.letters);
        std::mem::swap(&mut self.glyphs, &mut lists.glyphs);
        std::mem::swap(&mut self.tokens, &mut lists.tokens);
        std::mem::swap(&mut self.chunks, &mut lists.chunks);
    }

    /// Gives back the room its lists did not need, which in many short
    /// paragraphs is most of what they take, and those that were lent to it.
    fn shrink(&mut self, lists: &mut Lists) {
        self.text.shrink_to_fit();
        self.sources.shrink_to_fit();
        self.runs.shrink_to_fit();
        self.inlines.shrink_to_fit();
        text::give_back(&mut self.tokens, &mut lists.tokens);
        text::give_back(&mut self.chunks, &mut lists.chunks);
        text::give_back(&mut self.letters, &mut lists.letters);
        self.glyphs.give_back(&mut lists.glyphs);
    }

    /// The byte in the node's text where the letter at byte `at` of the
    /// paragraph's text starts.
    pub fn source_of(&self, at: usize) -> usize {
        if at >= self.text.len() {
            return 0;
        }
        let after = self
            .sources
            .partition_point(|&(from, _)| from as usize <= at);
        let known = after.checked_sub(1).and_then(|last| self.sources.get(last));
        known.map_or(0, |&(from, source)| source as usize + at - from as usize)
    }

    /// Where what `run` shows before byte `at` ends in the node's text.
    pub fn source_end(&self, run: &Run, at: usize) -> usize {
        if at >= run.text.end {
            run.source_end
        } else {
            self.source_of(at)
        }
    }
}

/// What a paragraph holds, in order, before it is cut where lines may end.
enum Item {
    Open(usize),
    Close(usize),
    Run(usize),
    Tab {
        run: usize,
        at: usize,
    },
    Bullet(usize),
    Break(Clear, Option<NodeId>),
    /// A zero-width space of no run, for `<wbr>`.
    WordBreak,
    InlineBlock {
        flow: usize,
        inline: Option<usize>,
    },
    Float(usize),
    Out(usize),
}

/// A paragraph being read.
struct Builder {
    paragraph: Paragraph,
    items: Vec<Item>,
    /// The last thing was white space that collapses, or the line started.
    after_space: bool,
    /// Inside a word, for `text-transform: capitalize`.
    in_word: bool,
    /// Something in it makes a line: text, a break, an inline block, or an
    /// inline box with an edge.
    solid: bool,
    /// Whether lines wrap in the block container and in each open inline box.
    wraps: Vec<bool>,
    /// How many inline boxes hold both what came last and what comes next.
    common: usize,
    /// Where one piece of content meets the next, and whether a line may end
    /// there: the innermost element around both decides.
    joints: Vec<(usize, bool)>,
}

/// An inline element whose end has not come yet.
struct Open {
    source: Source,
    /// In the current paragraph.
    index: usize,
    wraps: bool,
    /// What decorated the text before it started.
    decoration: Option<usize>,
    around: Around,
}

/// What a box finds around it.
#[derive(Clone, Copy)]
struct Around {
    /// The innermost stacking context.
    context: usize,
    /// What contains the boxes `position: absolute` takes out of the flow.
    containing: Containing,
    /// The same for `position: fixed`: the page area, but for what is in a box with a
    /// `transform`.
    fixed: Containing,
    /// The innermost layer among the inline elements, inside the block
    /// container.
    layer: Option<usize>,
}

/// An open block container.
struct Container {
    flow: usize,
    wraps: bool,
    inlines: Vec<Open>,
    paragraph: Option<Builder>,
    decoration: Option<usize>,
    around: Around,
    added: Added,
    /// See [`Grid::nested`].
    nested: bool,
    /// Text of white space alone that came after parts of a table: it shows only if
    /// what comes next is not one too.
    blanks: Vec<Source>,
}

/// Whether the page made a box, or it is there because its contents need it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Added {
    No,
    /// Around text in a flex container or a grid. It ends where the text does.
    TextItem,
    /// A part of a table that the page left out. It ends where something comes that
    /// does not go in it.
    Part(MissingPart),
}

/// One step of the walk through the tree.
#[derive(Clone, Copy)]
enum Walk {
    Open(Source),
    /// The same, once its contents are read.
    Close(Source),
}

fn has_edge(style: &ComputedStyle, side: usize) -> bool {
    let set = |size: &Size| !matches!(size, Size::Px(0.0) | Size::Auto);
    set(&style.margin[side]) || set(&style.padding[side]) || style.border[side].width > 0.0
}

/// Reads the page's boxes and text in order, and shapes the text, some paragraphs at a time.
/// A paragraph is shaped in one go.
pub struct Building {
    tree: FlowTree,
    containers: Vec<Container>,
    counters: Counters,
    walk: Vec<Walk>,
    room: Room,
    finishing: Finishing,
    /// What was learned of the page's text.
    learned: Learned,
}

/// About the most that what stands for a missing picture takes: an icon, a frame and the
/// words for it.
pub fn stand_in_memory(picture: &crate::dom::Element) -> usize {
    let words = style::picture_text(picture).unwrap_or_default();
    3 * SHOWN_MEMORY + words.len() * BYTE_MEMORY
}

/// What the flow tree is built from.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub document: &'a Document,
    pub base: &'a Base,
    pub styles: &'a Arc<Styles>,
    pub fonts: &'a Fonts,
    pub images: &'a Images,
}

fn element(node: NodeId) -> Source {
    Source { node, pseudo: None }
}

fn push_children(walk: &mut Vec<Walk>, document: &Document, id: NodeId) {
    let from = walk.len();
    let children = document.nodes.children(id);
    walk.extend(children.map(|id| Walk::Open(element(id))));
    walk[from..].reverse();
}

impl Building {
    /// `most` is the memory it may take, with the page's nodes. A draft is left to one
    /// thread: it is small, and the page itself needs the second core more.
    pub fn new(document: &Document, styles: &Styles, most: usize, is_draft: bool) -> Building {
        let root = element(document.root);
        let mut walk = Vec::new();
        push_children(&mut walk, document, document.root);
        let read = memory_before(document, styles.memory());
        Building {
            tree: FlowTree {
                border_places: MOST_BORDER_PLACES,
                memory_left: 0,
                has_columns: false,
                boxes: vec![FlowBox {
                    source: root,
                    contents: Vec::new(),
                    layer: Some(0),
                    inside: None,
                    containing: Containing::Page,
                    marker: None,
                    picture: None,
                    keeps_baseline: false,
                    own: None,
                    mark: None,
                    items: None,
                    item: false,
                    aligned: None,
                    table: None,
                    places_outs: false,
                    height_matters: false,
                }],
                decorations: Vec::new(),
                layers: vec![Layer {
                    source: root,
                    flow: Some(0),
                    stacks: true,
                    context: 0,
                    z: 0,
                    opacity: 1.0,
                    outer: None,
                    rank: 0,
                }],
                reordered: false,
                has_shrunk_boxes: false,
                too_large: false,
                paragraphs: 0,
                tables: Vec::new(),
            },
            containers: vec![Container {
                flow: 0,
                wraps: true,
                inlines: Vec::new(),
                paragraph: None,
                decoration: None,
                around: Around {
                    context: 0,
                    containing: Containing::Page,
                    fixed: Containing::Page,
                    layer: None,
                },
                added: Added::No,
                nested: false,
                blanks: Vec::new(),
            }],
            counters: Counters::new(document, styles),
            walk,
            room: Room(most.saturating_sub(read)),
            finishing: Finishing::new(!is_draft),
            learned: Default::default(),
        }
    }

    /// Builds as far as the pace allows.
    pub fn build(&mut self, sources: Sources<'_>, pace: &mut Pace) -> Progress {
        let learned = std::mem::take(&mut self.learned);
        let mut reading = Reading {
            styles: sources.styles,
            document: sources.document,
            shaper: Shaper::new(sources.fonts, learned),
            lists: Lists::default(),
            finishing: std::mem::replace(&mut self.finishing, Finishing::new(false)),
            tree: std::mem::take(&mut self.tree),
            containers: std::mem::take(&mut self.containers),
            breaks: Breaks::new(),
            room: std::mem::replace(&mut self.room, Room(0)),
        };
        let progress = self.read(sources, &mut reading, pace);
        self.tree = reading.tree;
        self.containers = reading.containers;
        self.room = reading.room;
        self.finishing = reading.finishing;
        self.learned = reading.shaper.learned();
        progress
    }

    /// What is left of the memory it may take.
    pub fn memory_left(&self) -> usize {
        self.room.0
    }

    pub fn finish(mut self) -> FlowTree {
        self.tree.memory_left = self.room.0;
        self.tree
    }

    fn read(
        &mut self,
        sources: Sources<'_>,
        reading: &mut Reading<'_>,
        pace: &mut Pace,
    ) -> Progress {
        let Sources {
            document,
            base,
            styles,
            images,
            ..
        } = sources;
        let Building { counters, walk, .. } = self;
        let generated = |source: Source, pseudo| {
            Walk::Open(Source {
                pseudo: Some(pseudo),
                ..source
            })
        };
        loop {
            if pace.ends_before_long_step() {
                return Progress::More;
            }
            reading.finishing.start(sources, reading.breaks);
            if reading.finishing.has_many() {
                reading.finish_some();
                continue;
            }
            let Some(step) = walk.pop() else {
                while !reading.containers.is_empty() {
                    reading.close_box();
                }
                if reading.finish_some() {
                    continue;
                }
                break;
            };
            let (source, closing) = match step {
                Walk::Open(source) => (source, false),
                Walk::Close(source) => (source, true),
            };
            let Some(style) = source.style(styles) else {
                continue;
            };
            if style.display == Display::None {
                continue;
            }
            if closing {
                reading.close(style);
                counters.leave();
                continue;
            }
            if reading.leaves_out(style) {
                continue;
            }
            let blank = |text: &str| text.chars().all(is_white_space);
            if reading.makes_items()
                && !document.text(source.node).is_some_and(blank)
                && !reading.room.take_item()
            {
                reading.tree.too_large = true;
                continue;
            }
            if source.pseudo.is_some() {
                let Some(parts) = style.generates() else {
                    continue;
                };
                counters.count(None, style);
                let text = counters.text(parts, &style.quotes, document.element(source.node));
                let Some(text) = reading.room.take(&text, byte_memory(&text, style)) else {
                    reading.tree.too_large = true;
                    continue;
                };
                reading.open(source, style);
                reading.marker(source, style, counters);
                reading.text(source, text, style);
                counters.enter(None);
                walk.push(Walk::Close(source));
                continue;
            }
            let Some(node) = document.nodes.get(source.node) else {
                continue;
            };
            let text = document.text(source.node).unwrap_or_default();
            let Some(fits) = reading.room.take(text, byte_memory(text, style)) else {
                reading.tree.too_large = true;
                continue;
            };
            reading.tree.too_large |= fits.len() < text.len();
            match &node.data {
                NodeData::Text(_) => reading.text(source, fits, style),
                NodeData::Element(e) => {
                    counters.count(Some((source.node, e)), style);
                    if e.is(Namespace::Html, "br") {
                        reading.line_break(style.clear, Some(source.node));
                        continue;
                    }
                    if e.is(Namespace::Html, "wbr") {
                        reading.word_break();
                        continue;
                    }
                    if style::is_picture(e) {
                        match images.of_element(source.node) {
                            Seen::Picture(image, size) => {
                                let picture = Picture::new(Some(image), size);
                                reading.picture(source, style, picture);
                            }
                            Seen::Awaited => {
                                let stated = styles.stated_size(document, source.node, e);
                                let (width, height) = stated.unwrap_or_default();
                                let space = Picture {
                                    image: None,
                                    width,
                                    height,
                                };
                                reading.missing_picture(source, style, None, Some(space));
                            }
                            Seen::Missing(missing) => {
                                let space = match missing {
                                    Missing::Broken => None,
                                    Missing::Space(Some(size)) => Some(Picture::new(None, size)),
                                    Missing::Space(None) => {
                                        let stated = styles.stated_size(document, source.node, e);
                                        stated.map(|(width, height)| Picture {
                                            image: None,
                                            width,
                                            height,
                                        })
                                    }
                                };
                                let words = style::picture_text(e);
                                reading.missing_picture(source, style, words, space);
                            }
                        }
                        continue;
                    }
                    if let Some(control) = Control::of(e) {
                        let own = control.own_size(document, source.node, e, style, |text| {
                            reading.width(text, style)
                        });
                        reading.open(source, style);
                        reading.stands_for(own, control.mark(e), !control.cuts());
                        if control == Control::File {
                            let text = reading.fits("Choose File");
                            reading.part(source, PseudoElement::FileButton, text);
                        }
                        if let Some(label) = control.label(document, source.node, e) {
                            let text = reading.fits(&label.text);
                            reading.part(source, PseudoElement::Label, text);
                        }
                        if !control.shows_contents() {
                            reading.close_box();
                            continue;
                        }
                        counters.enter(Some(e));
                        walk.push(Walk::Close(source));
                        // Only a button has them, as in other browsers.
                        let adds = control == Control::Button;
                        walk.extend(adds.then(|| generated(source, PseudoElement::After)));
                        push_children(walk, document, source.node);
                        walk.extend(adds.then(|| generated(source, PseudoElement::Before)));
                        continue;
                    }
                    if let Some(embedded) = Embedded::of(document, source.node, base) {
                        reading.open(source, style);
                        reading.stands_for(embedded::OWN_SIZE, None, false);
                        if let Some(words) = &embedded.words {
                            let words = reading.fits(words);
                            reading.part(source, PseudoElement::Label, words);
                        }
                        reading.close_box();
                        continue;
                    }
                    if let Some(label) = controls::option_label(e) {
                        let text = reading.fits(label);
                        reading.open(source, style);
                        reading.words(source, PseudoElement::Label, text);
                        reading.close(style);
                        continue;
                    }
                    reading.open(source, style);
                    if embedded::is_film(e) {
                        let stated = styles.stated_size(document, source.node, e);
                        let own = OwnSize {
                            ratio: stated.map(|(width, height)| width / height),
                            ..embedded::OWN_SIZE
                        };
                        reading.stands_for(own, None, false);
                    }
                    reading.marker(source, style, counters);
                    counters.enter(Some(e));
                    walk.push(Walk::Close(source));
                    walk.push(generated(source, PseudoElement::After));
                    push_children(walk, document, source.node);
                    walk.push(generated(source, PseudoElement::Before));
                }
                NodeData::Document { .. }
                | NodeData::Doctype { .. }
                | NodeData::Comment(_)
                | NodeData::ProcessingInstruction { .. }
                | NodeData::DocumentFragment => {}
            }
        }
        if reading.tree.reordered {
            reading.tree.rank_layers();
        }
        Progress::Done
    }
}

/// The flow tree at once.
#[cfg(test)]
pub fn build(sources: Sources<'_>) -> FlowTree {
    let mut building = Building::new(sources.document, sources.styles, MOST_MEMORY, false);
    assert_eq!(
        building.build(sources, &mut Pace::unlimited()),
        Progress::Done
    );
    building.finish()
}

/// A text in the case it is drawn in, near enough to measure it.
fn in_case(text: &str, transform: TextTransform) -> Cow<'_, str> {
    match transform {
        TextTransform::None => text.into(),
        TextTransform::Uppercase => text.to_uppercase().into(),
        TextTransform::Lowercase => text.to_lowercase().into(),
        TextTransform::Capitalize => {
            let mut word = false;
            let mut out = String::with_capacity(text.len());
            for c in text.chars() {
                if !word && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                } else {
                    out.push(c);
                }
                word = text::continues_word(c, word);
            }
            out.into()
        }
    }
}

struct Reading<'a> {
    styles: &'a Styles,
    document: &'a Document,
    shaper: Shaper<'a>,
    lists: Lists,
    finishing: Finishing,
    tree: FlowTree,
    containers: Vec<Container>,
    breaks: Breaks,
    room: Room,
}

/// Finds where a line may end, by the values of `word-break`.
#[derive(Clone, Copy)]
struct Breaks {
    normal: LineSegmenterBorrowed<'static>,
    all: LineSegmenterBorrowed<'static>,
    keep: LineSegmenterBorrowed<'static>,
}

impl Breaks {
    fn new() -> Breaks {
        let with = |word: LineBreakWordOption| {
            let mut options = LineBreakOptions::default();
            options.word_option = Some(word);
            LineSegmenter::new_for_non_complex_scripts(options)
        };
        Breaks {
            normal: with(LineBreakWordOption::Normal),
            all: with(LineBreakWordOption::BreakAll),
            keep: with(LineBreakWordOption::KeepAll),
        }
    }

    /// Whether a line may end at `at`, between two letters or signs of ASCII; `None` if
    /// one of them is something else. `all` is for `break-all`. The Unicode standard has it
    /// a little different; this is Edge's rule, which keeps addresses and file names whole.
    fn between_ascii(text: &str, at: usize, all: bool) -> Option<bool> {
        let sign = |at: usize| text.as_bytes().get(at).filter(|b| b.is_ascii_graphic());
        let (before, after) = (*sign(at.checked_sub(1)?)?, *sign(at)?);
        let is_one_of = |signs: &[u8]| signs.contains(&after);
        Some(match before {
            b'$' | b'\'' | b'(' | b'[' | b'{' => false,
            b'"' => is_one_of(b"(<[{"),
            b'\\' if all => is_one_of(b"%(<[{"),
            b'-' if all => !is_one_of(b"!$),./:;?]}"),
            b',' | b'.' | b':' | b';' if all => !is_one_of(b"!\"$%'),./:;?\\]}"),
            b'!' | b'%' | b'?' if all => !is_one_of(b"!\"'),./:;?]}"),
            _ if all => !is_one_of(b"!\"%'),./:;?]}"),
            // It can be the sign of a number.
            b'-' if after.is_ascii_digit() => at
                .checked_sub(2)
                .and_then(sign)
                .is_some_and(u8::is_ascii_alphanumeric),
            b'-' => !is_one_of(b"!),./:;?]}"),
            b'?' => !is_one_of(b"!\"'),./:;?]}"),
            b'/' | b'<' | b'@' | b'^' | b'_' | b'`' => false,
            _ => !before.is_ascii_alphanumeric() && is_one_of(b"(<[{"),
        })
    }

    /// The places in text of nothing but signs of ASCII and spaces, where the Unicode
    /// standard's rules come to little: a line may end after spaces, but not after an
    /// opening bracket before them or before a sign that ends something. `None` for any
    /// other text.
    fn in_plain_text(text: &str) -> Option<Vec<usize>> {
        let bytes = text.as_bytes();
        if !bytes.iter().all(|b| matches!(b, b' '..=b'~')) {
            return None;
        }
        // The last sign that is no space.
        let mut last = b' ';
        let inside = bytes.iter().enumerate().filter_map(|(at, &sign)| {
            let after_space = at > 0 && bytes.get(at - 1) == Some(&b' ');
            let before = last;
            if sign == b' ' {
                return None;
            }
            last = sign;
            let ends = if after_space {
                !b"([{".contains(&before) && !b"!),./:;?]}".contains(&sign)
            } else {
                Breaks::between_ascii(text, at, false) == Some(true)
            };
            ends.then_some(at)
        });
        Some([0].into_iter().chain(inside).chain([text.len()]).collect())
    }

    /// The places in the paragraph's text where a line may end, in order. `joints` are
    /// [`Builder::joints`].
    fn places<'a>(
        self,
        paragraph: &Paragraph,
        joints: &[(usize, bool)],
        style_of: &dyn Fn(Source) -> &'a ComputedStyle,
    ) -> Vec<usize> {
        // `break-word` is about words that do not fit alone.
        let kind = |run: &Run| match style_of(run.source).word_break {
            WordBreak::BreakWord => WordBreak::Normal,
            kind => kind,
        };
        let kinds = [
            (WordBreak::Normal, self.normal),
            (WordBreak::BreakAll, self.all),
            (WordBreak::KeepAll, self.keep),
        ];
        let mut places = Vec::new();
        for (wanted, segmenter) in kinds {
            if wanted != WordBreak::Normal && !paragraph.runs.iter().any(|run| kind(run) == wanted)
            {
                continue;
            }
            let mut joints = joints.iter().peekable();
            // The runs that a place is after or in, and those that what follows it is in.
            let mut before = paragraph.runs.iter().peekable();
            let mut after = paragraph.runs.iter().peekable();
            let text = &paragraph.text;
            let all = wanted == WordBreak::BreakAll;
            let between = |at: usize| Breaks::between_ascii(text, at, all);
            let plain = if wanted == WordBreak::Normal {
                Breaks::in_plain_text(text)
            } else {
                None
            };
            let found = plain.unwrap_or_else(|| {
                let mut found: Vec<usize> = segmenter.segment_str(text).collect();
                found.retain(|&at| between(at).is_none());
                found.extend((1..text.len()).filter(|&at| between(at) == Some(true)));
                found.sort_unstable();
                found
            });
            places.extend(found.into_iter().filter(|&at| {
                if at == 0 || paragraph.text.as_bytes().get(at - 1) == Some(&b'\n') {
                    return false;
                }
                let mut joint = None;
                while let Some((place, wraps)) = joints.next_if(|(place, _)| *place <= at) {
                    joint = (*place == at).then_some(*wraps || joint == Some(true));
                }
                while before.next_if(|run| run.text.end < at).is_some() {}
                while after.next_if(|run| run.text.end <= at).is_some() {}
                // The element that the letter before the place is in says how words break.
                let holder = before.peek().filter(|run| run.text.start < at);
                holder.map_or(WordBreak::Normal, |run| kind(run)) == wanted
                    && joint.unwrap_or_else(|| {
                        after
                            .peek()
                            .is_none_or(|run| style_of(run.source).white_space.wraps())
                    })
            }));
        }
        let text = paragraph.text.as_bytes();
        for run in &paragraph.runs {
            if style_of(run.source).white_space == WhiteSpace::BreakSpaces {
                // A forced break ends the line that the last space before it is on.
                places.extend(
                    run.text
                        .clone()
                        .filter(|&at| {
                            let next = text.get(at + 1);
                            matches!(text.get(at), Some(b' ' | b'\t'))
                                && next.is_some_and(|c| *c != b'\n')
                        })
                        .map(|at| at + 1),
                );
            }
        }
        places.sort_unstable();
        places.dedup();
        places
    }
}

impl Reading<'_> {
    /// Starts an element's box, or its `::before` or `::after`'s.
    fn open(&mut self, source: Source, style: &ComputedStyle) {
        self.end_text_item();
        self.make_way(Kind::of(style.display));
        self.add(source, style);
    }

    /// The same where there is nothing in the way.
    fn add(&mut self, source: Source, style: &ComputedStyle) {
        if style.display == Display::Cell {
            self.room.take_made(CELL_MEMORY);
        }
        if style.scrolls() != [false; 2] {
            self.room.take_made(SCROLL_BOX_MEMORY);
        }
        if style.columns.divides() && !self.tree.has_columns {
            self.tree.has_columns = true;
            self.room.take_made(COLUMNS_MEMORY);
        }
        if let Some(grid) = style.grid.as_ref().filter(|_| style.display.is_grid()) {
            self.room.take_made(grid.memory());
        }
        match style.display {
            Display::None => {}
            Display::Inline => self.open_inline(source, style),
            Display::Block
            | Display::FlowRoot
            | Display::ListItem
            | Display::Flex
            | Display::Grid
            | Display::Table
            | Display::RowGroup
            | Display::HeaderGroup
            | Display::FooterGroup
            | Display::Row
            | Display::ColumnGroup
            | Display::Column
            | Display::Cell
            | Display::Caption => {
                let out = style.position.out_of_flow();
                if out || style.float != Float::None {
                    self.open_aside(source, style, out);
                    return;
                }
                self.end_paragraph();
                let flow = self.add_box(source, style);
                let Some(parent) = self.containers.last() else {
                    return;
                };
                if let Some(holder) = self.tree.boxes.get_mut(parent.flow) {
                    holder.contents.push(Content::Block(flow));
                }
                let decoration = self.decorated(source, style, parent.decoration);
                self.enter(flow, style, decoration);
            }
            Display::InlineBlock
            | Display::InlineFlex
            | Display::InlineGrid
            | Display::InlineTable => {
                let flow = self.add_box(source, style);
                self.tree.has_shrunk_boxes = true;
                let Some(container) = self.containers.last_mut() else {
                    return;
                };
                let (paragraph, inline) = container.paragraph();
                paragraph.content();
                paragraph.push('\u{FFFC}', 0);
                paragraph.after_space = false;
                paragraph.in_word = false;
                paragraph.items.push(Item::InlineBlock { flow, inline });
                // Lines along the text outside do not go through it.
                let decoration = self.decorated(source, style, None);
                self.enter(flow, style, decoration);
            }
        }
    }

    /// Ends what [`Reading::open`] started, once its contents are read.
    fn close(&mut self, style: &ComputedStyle) {
        match style.display {
            Display::Inline => self.close_inline(style),
            _ => self.close_box(),
        }
    }

    /// Adds a box that shows a picture.
    fn picture(&mut self, source: Source, style: &ComputedStyle, picture: Picture) {
        self.open(source, style);
        if let Some(made) = self.tree.boxes.last_mut() {
            made.picture = Some(picture);
        }
        self.close_box();
    }

    /// Adds the box of an `<img>` whose picture is not there, with what stands
    /// for that: those parts of it that have a style. `space` is what it keeps the space
    /// of.
    fn missing_picture(
        &mut self,
        source: Source,
        style: &ComputedStyle,
        text: Option<&str>,
        space: Option<Picture>,
    ) {
        let part = |pseudo| {
            let part = Source {
                node: source.node,
                pseudo: Some(pseudo),
            };
            Some((part, part.style(self.styles)?))
        };
        let frame = part(PseudoElement::PictureFrame);
        let icon = part(PseudoElement::PictureIcon);
        let words = part(PseudoElement::PictureText);
        self.open(source, style);
        if let Some(made) = self.tree.boxes.last_mut() {
            made.picture = space;
            // In the space of a picture the words are not on the line around it.
            made.keeps_baseline = space.is_none();
        }
        if let Some((part, style)) = frame {
            self.open(part, style);
        }
        if let Some((part, style)) = icon {
            let broken = Picture {
                image: Some(ImageId::BROKEN),
                width: 0.0,
                height: 0.0,
            };
            self.picture(part, style, broken);
        }
        if let (Some((part, style)), Some(text)) = (words, text) {
            let text = self.fits(text);
            self.text(part, text, style);
        }
        if frame.is_some() {
            self.close_box();
        }
        self.close_box();
    }

    /// As much of a text that the engine adds as there is room for.
    fn fits<'t>(&mut self, text: &'t str) -> &'t str {
        let fits = self.room.take(text, APART_MEMORY);
        self.tree.too_large |= fits.is_none_or(|fits| fits.len() < text.len());
        fits.unwrap_or_default()
    }

    /// Makes the box that was opened last one that stands for a control.
    fn stands_for(&mut self, own: OwnSize, mark: Option<Mark>, keeps_baseline: bool) {
        self.tree.has_shrunk_boxes = true;
        if let Some(made) = self.tree.boxes.last_mut() {
            made.own = Some(own);
            made.mark = mark;
            made.keeps_baseline = keeps_baseline;
        }
    }

    /// Adds a box in the element at `source` with what the engine says there, a
    /// line even without any text.
    fn part(&mut self, source: Source, pseudo: PseudoElement, text: &str) {
        let part = Source {
            pseudo: Some(pseudo),
            ..source
        };
        let Some(style) = part.style(self.styles) else {
            return;
        };
        self.open(part, style);
        if let Some(made) = self.tree.boxes.last_mut() {
            made.keeps_baseline = true;
        }
        if text.is_empty() {
            self.line_break(Clear::default(), None);
        } else {
            self.words(source, pseudo, text);
        }
        self.close_box();
    }

    /// Adds text that the engine puts in the element at `source`.
    fn words(&mut self, source: Source, pseudo: PseudoElement, text: &str) {
        let part = Source {
            pseudo: Some(pseudo),
            ..source
        };
        if let Some(style) = part.style(self.styles) {
            self.text(part, text, style);
        }
    }

    /// How wide a text is on one line.
    fn width(&mut self, text: &str, style: &ComputedStyle) -> f32 {
        let (mut letters, mut glyphs) = (Vec::new(), Glyphs::default());
        let text = &*in_case(text, style.text_transform);
        let script = text.chars().find_map(text::script);
        self.shaper
            .shape(text, 0, script, style, &mut letters, &mut glyphs);
        letters.iter().map(|letter| letter.advance).sum()
    }

    /// Starts a float, or a box taken out of the flow: the text goes on as if
    /// it were not there.
    fn open_aside(&mut self, source: Source, style: &ComputedStyle, out: bool) {
        let flow = self.add_box(source, style);
        self.tree.has_shrunk_boxes = true;
        let Some(container) = self.containers.last_mut() else {
            return;
        };
        // Before anything that makes a line, it stands before the paragraph,
        // unless its place is on a line.
        if out && style.from_line {
            container.paragraph().0.items.push(Item::Out(flow));
        } else if let Some(paragraph) = container.paragraph.as_mut().filter(|p| p.solid) {
            let item = if out { Item::Out } else { Item::Float };
            paragraph.items.push(item(flow));
        } else if let Some(holder) = self.tree.boxes.get_mut(container.flow) {
            let content = if out { Content::Out } else { Content::Float };
            holder.contents.push(content(flow));
        }
        let decoration = self.decorated(source, style, None);
        self.enter(flow, style, decoration);
    }

    /// What the next box finds around it.
    fn around(&self) -> Around {
        self.containers.last().map_or(
            Around {
                context: 0,
                containing: Containing::Page,
                fixed: Containing::Page,
                layer: None,
            },
            |container| {
                let inline = container.inlines.last();
                inline.map_or(container.around, |open| open.around)
            },
        )
    }

    fn add_box(&mut self, source: Source, style: &ComputedStyle) -> usize {
        let around = self.around();
        let flow = self.tree.boxes.len();
        let holder = self.containers.last().map(|container| container.flow);
        let holder = holder.and_then(|holder| self.tree.boxes.get_mut(holder));
        let items = holder.as_ref().and_then(|holder| holder.items);
        let item = items.is_some();
        if let Some(holder) = holder {
            let basis = items == Some(Items::Flex)
                && style.flex.basis.as_ref().is_some_and(Size::has_percentage);
            holder.height_matters |= goes_by_height(style) || basis;
        }
        let aligned = if item || style.display == Display::Caption {
            None
        } else {
            self.aligned(style)
        };
        let layer = self.add_layer(source, style, Some(flow), around, item);
        self.tree.has_shrunk_boxes |=
            aligned.is_some() || style.display.holds_items() || style.display.is_table();
        if style.position.out_of_flow()
            && style.grid.as_ref().is_some_and(|grid| grid.is_placed())
            && let Containing::Box(containing) = around.containing
            && style.position != Position::Fixed
            && let Some(containing) = self.tree.boxes.get_mut(containing)
        {
            containing.places_outs = containing.items == Some(Items::Grid);
        }
        self.tree.boxes.push(FlowBox {
            source,
            contents: Vec::new(),
            layer,
            inside: around.layer,
            containing: match style.position {
                Position::Fixed => around.fixed,
                _ => around.containing,
            },
            marker: None,
            picture: None,
            keeps_baseline: false,
            own: None,
            mark: None,
            items: Items::of(style.display),
            item,
            aligned,
            table: None,
            places_outs: false,
            // How tall it is made decides how its columns are filled.
            height_matters: style.columns.divides()
                || style.flex.row_gap.has_percentage()
                || style
                    .grid
                    .as_ref()
                    .is_some_and(|grid| grid.goes_by_height()),
        });
        flow
    }

    /// See [`FlowBox::aligned`].
    fn aligned(&self, style: &ComputedStyle) -> Option<Alignment> {
        let align = match style.flex.justify_self {
            Alignment::AUTO => {
                // An inline element has no `justify-items`.
                let parent = self
                    .containers
                    .last()
                    .filter(|open| open.inlines.is_empty())?;
                let parent = self.tree.boxes.get(parent.flow)?;
                parent.source.style(self.styles)?.flex.justify_items
            }
            own => own,
        };
        (!matches!(align.at, Align::Normal | Align::Stretch)).then_some(align)
    }

    /// Whether what comes next is right inside a flex or grid container.
    fn makes_items(&self) -> bool {
        let holder = |container: &Container| self.tree.boxes.get(container.flow);
        self.containers
            .last()
            .and_then(holder)
            .is_some_and(|b| b.items.is_some())
    }

    /// Opens a box for text if what comes next is right inside a flex or grid container.
    fn open_text_item(&mut self) {
        let holder = |container: &Container| self.tree.boxes.get(container.flow);
        let Some(container) = self.containers.last().and_then(holder) else {
            return;
        };
        if container.items.is_some() {
            let source = Source {
                pseudo: Some(PseudoElement::text_item_of(container.source.pseudo)),
                ..container.source
            };
            if let Some(style) = source.style(self.styles) {
                self.add(source, style);
                if let Some(opened) = self.containers.last_mut() {
                    opened.added = Added::TextItem;
                }
            }
        }
    }

    /// Closes the box that [`Reading::open_text_item`] opened, if one is open.
    fn end_text_item(&mut self) {
        let text_item = |open: &Container| open.added == Added::TextItem;
        if self.containers.last().is_some_and(text_item) {
            self.end_container();
        }
    }

    /// Whether the innermost box shows nothing of this in it: only columns show in a
    /// group of columns, and nothing in a column.
    fn leaves_out(&self, style: &ComputedStyle) -> bool {
        let holder = self.innermost_display();
        holder.is_column() && table::missing(holder, Kind::of(style.display)).is_none()
    }

    fn innermost_display(&self) -> Display {
        let holder = self.containers.last();
        let holder = holder.and_then(|holder| self.tree.boxes.get(holder.flow));
        let style = holder.and_then(|holder| holder.source.style(self.styles));
        style.map_or(Display::None, |style| style.display)
    }

    /// How many of the innermost containers are parts of a table that the page left
    /// out, with nothing open in them.
    fn open_parts(&self) -> usize {
        let part =
            |open: &&Container| matches!(open.added, Added::Part(_)) && open.inlines.is_empty();
        self.containers.iter().rev().take_while(part).count()
    }

    /// Ends the parts of tables that something of this kind does not go in, and makes
    /// those it needs around it.
    fn make_way(&mut self, kind: Kind) {
        let parts = self.open_parts();
        let from = self.containers.len() - parts;
        let Some(holder) = from.checked_sub(1).and_then(|at| self.containers.get(at)) else {
            return;
        };
        let inline = holder.inlines.last().map(|open| open.source);
        let around = self.tree.boxes.get(holder.flow).map(|b| b.source);
        let display = match inline {
            Some(_) => Display::Inline,
            None => {
                let style = around.and_then(|around| around.style(self.styles));
                style.map_or(Display::Block, |style| style.display)
            }
        };
        let wanted = table::missing(display, kind).unwrap_or_default();
        if parts == 0 && wanted.is_empty() {
            return;
        }
        // In a line the table is one too.
        let wanted: Vec<MissingPart> = wanted
            .iter()
            .map(|&part| match part {
                MissingPart::Table if inline.is_some() => MissingPart::InlineTable,
                part => part,
            })
            .collect();
        let open = self.containers[from..].iter().map(|open| open.added);
        let same = open.zip(&wanted);
        let same = same.take_while(|(open, part)| *open == Added::Part(**part));
        let same = same.count();
        for _ in same..parts {
            self.end_container();
        }
        if same == 0 {
            self.show_blanks();
        } else if let Some(holder) = self.containers.get_mut(from - 1) {
            holder.blanks.clear();
        }
        for &part in &wanted[same..] {
            let holder = self.containers.last().and_then(|holder| {
                let inline = holder.inlines.last().map(|open| open.source);
                inline.or(self.tree.boxes.get(holder.flow).map(|b| b.source))
            });
            let Some(holder) = holder else {
                return;
            };
            let source = Source {
                pseudo: Some(PseudoElement::missing(part, holder.pseudo)),
                ..holder
            };
            let Some(style) = source.style(self.styles) else {
                return;
            };
            self.room.take_made(MISSING_PART_MEMORY);
            self.add(source, style);
            if let Some(opened) = self.containers.last_mut() {
                opened.added = Added::Part(part);
            }
        }
    }

    /// Adds the white space that came after a table, now that it is over.
    fn show_blanks(&mut self) {
        let blanks = self.containers.last_mut().map(|c| &mut c.blanks);
        for source in blanks.map(std::mem::take).unwrap_or_default() {
            let style = source.style(self.styles);
            if let (Some(text), Some(style)) = (self.document.text(source.node), style) {
                self.text(source, text, style);
            }
        }
    }

    /// Ends the parts of tables that the page left out and that are still open at the
    /// end of what is around them.
    fn end_parts(&mut self) {
        for _ in 0..self.open_parts() {
            self.end_container();
        }
        self.show_blanks();
    }

    /// Adds the marker of `item`, whose box was opened last, if it is a list
    /// item with one.
    fn marker(&mut self, item: Source, style: &ComputedStyle, counters: &mut Counters) {
        if !style.has_marker() {
            return;
        }
        let source = Source {
            node: item.node,
            pseudo: Some(PseudoElement::marker_of(item.pseudo)),
        };
        let (Some(container), Some(own)) = (self.containers.last_mut(), source.style(self.styles))
        else {
            return;
        };
        let text = counters.marker(style.list_style);
        if style.marker_inside {
            let decoration = container.decoration;
            let (paragraph, _) = container.paragraph();
            paragraph.marker(source, &text, own, decoration);
            return;
        }
        let mut builder = Builder::new(false);
        builder.marker(source, &text, own, None);
        if let Some(holder) = self.tree.boxes.get_mut(container.flow) {
            holder.marker = Some(Arc::default());
            let place = Place {
                flow: container.flow,
                at: None,
            };
            self.finishing.add(place, builder);
        }
    }

    /// Adds the element's layer, if it paints on its own.
    fn add_layer(
        &mut self,
        source: Source,
        style: &ComputedStyle,
        flow: Option<usize>,
        around: Around,
        item: bool,
    ) -> Option<usize> {
        let positioned = style.positioned();
        // A flex or grid item has a `z-index` also without a position.
        let ordered = style.z_index.filter(|_| positioned || item);
        let moves = flow.is_some() && style.is_moved_box();
        if !positioned && !moves && ordered.is_none() && style.opacity >= 1.0 {
            return None;
        }
        self.tree.layers.push(Layer {
            source,
            flow,
            stacks: style.opacity < 1.0
                || moves
                || matches!(style.position, Position::Fixed | Position::Sticky)
                || ordered.is_some(),
            context: around.context,
            z: ordered.unwrap_or(0),
            opacity: style.opacity,
            outer: around.layer,
            rank: self.tree.layers.len(),
        });
        Some(self.tree.layers.len() - 1)
    }

    /// What is around the contents of an element whose layer is `layer`, where
    /// `own` is what it contains boxes in when it is positioned.
    fn inside(
        &self,
        around: Around,
        layer: Option<usize>,
        style: &ComputedStyle,
        own: Option<Containing>,
    ) -> Around {
        let stacks = |at: &usize| self.tree.layers.get(*at).is_some_and(|l| l.stacks);
        let moves = matches!(own, Some(Containing::Box(_))) && style.is_moved_box();
        Around {
            context: layer.filter(stacks).unwrap_or(around.context),
            containing: own
                .filter(|_| style.positioned() || moves)
                .unwrap_or(around.containing),
            fixed: own.filter(|_| moves).unwrap_or(around.fixed),
            layer: layer.or(around.layer),
        }
    }

    fn enter(&mut self, flow: usize, style: &ComputedStyle, decoration: Option<usize>) {
        let layer = self.tree.boxes.get(flow).and_then(|b| b.layer);
        let inside = self.inside(self.around(), layer, style, Some(Containing::Box(flow)));
        self.containers.push(Container {
            flow,
            wraps: style.white_space.wraps(),
            inlines: Vec::new(),
            paragraph: None,
            decoration,
            around: Around {
                layer: None,
                ..inside
            },
            added: Added::No,
            nested: self.nested() || style.display.is_table() || style.display.holds_items(),
            blanks: Vec::new(),
        });
    }

    fn nested(&self) -> bool {
        self.containers.last().is_some_and(|around| around.nested)
    }

    /// What decorates the text inside `source`, where `outer` decorates what
    /// is around it.
    fn decorated(
        &mut self,
        source: Source,
        style: &ComputedStyle,
        outer: Option<usize>,
    ) -> Option<usize> {
        if !style.decoration.any() {
            return outer;
        }
        self.tree.decorations.push(Decoration { source, outer });
        Some(self.tree.decorations.len() - 1)
    }

    fn open_inline(&mut self, source: Source, style: &ComputedStyle) {
        let Some(outer) = self.containers.last().map(|c| c.decoration) else {
            return;
        };
        let decoration = self.decorated(source, style, outer);
        let outside = self.around();
        let layer = self.add_layer(source, style, None, outside, false);
        let around = self.inside(outside, layer, style, layer.map(Containing::Inline));
        let Some(container) = self.containers.last_mut() else {
            return;
        };
        container.decoration = decoration;
        if let Some(holder) = self.tree.boxes.get_mut(container.flow) {
            holder.height_matters |= goes_by_height(style);
        }
        let wraps = style.white_space.wraps();
        let (paragraph, parent) = container.paragraph();
        paragraph.solid |= has_edge(style, LEFT);
        let index = paragraph.paragraph.inlines.len();
        paragraph.open(
            Inline {
                source,
                parent,
                starts: true,
                layer: around.layer,
            },
            wraps,
        );
        container.inlines.push(Open {
            source,
            index,
            wraps,
            decoration: outer,
            around,
        });
    }

    fn close_inline(&mut self, style: &ComputedStyle) {
        self.end_parts();
        let Some(container) = self.containers.last_mut() else {
            return;
        };
        // After a block inside the element there is only a paragraph to end
        // it in when something follows, or its right edge shows.
        let edge = has_edge(style, RIGHT);
        if edge && !container.inlines.is_empty() {
            container.paragraph().0.solid = true;
        }
        let Some(open) = container.inlines.pop() else {
            return;
        };
        container.decoration = open.decoration;
        if let Some(paragraph) = &mut container.paragraph {
            paragraph.close(open.index);
        }
    }

    /// Ends the innermost block container that an element made.
    fn close_box(&mut self) {
        self.end_text_item();
        self.end_parts();
        self.end_container();
    }

    fn end_container(&mut self) {
        self.add_marker_line();
        self.end_paragraph();
        let Some(closed) = self.containers.pop() else {
            return;
        };
        let ended = self.tree.boxes.get(closed.flow);
        let (items, item) = ended.map_or((None, false), |ended| {
            (ended.items, ended.item && ended.height_matters)
        });
        if items.is_some() {
            self.put_in_order(closed.flow);
            // A picture in a row as tall as this is as wide as that makes it.
            let boxes = &self.tree.boxes;
            let picture = |content: &Content| match content {
                Content::Block(flow) => boxes.get(*flow).is_some_and(|b| b.picture.is_some()),
                _ => false,
            };
            let holds = &boxes[closed.flow].contents;
            let matters = holds.iter().any(picture);
            self.tree.boxes[closed.flow].height_matters |= matters;
        }
        if item
            && let Some(around) = self.containers.last()
            && let Some(around) = self.tree.boxes.get_mut(around.flow)
        {
            // An item can be as tall as the container.
            around.height_matters = true;
        }
        let source = self.tree.boxes.get(closed.flow).map(|b| b.source);
        let style = source.and_then(|source| source.style(self.styles));
        if self.document.in_quirks_mode()
            && self.tree.boxes[closed.flow].height_matters
            && style.is_some_and(passes_height_on)
            && let Some(around) = self.containers.last()
            && let Some(around) = self.tree.boxes.get_mut(around.flow)
        {
            // What goes by this one's height goes by the one around it.
            around.height_matters = true;
        }
        if style.is_some_and(|style| style.display.is_table()) {
            let boxes = &self.tree.boxes;
            let nested = self.nested();
            let mut grid = table::grid(boxes, self.styles, self.document, closed.flow, nested);
            if style.is_some_and(|style| style.table.collapses) {
                let left = self.tree.border_places.checked_sub(grid.places());
                if let Some(left) = left.filter(|_| self.room.take_borders(&grid)) {
                    grid.shares = true;
                    self.tree.border_places = left;
                }
            }
            self.tree.boxes[closed.flow].table = Some(self.tree.tables.len());
            self.tree.tables.push(grid);
        }
        if let Some(holder) = self.tree.boxes.get_mut(closed.flow) {
            holder.contents.shrink_to_fit();
        }
    }

    /// Puts the contents of a flex or grid container in the order that `order` asks for.
    fn put_in_order(&mut self, flow: usize) {
        let Some(holder) = self.tree.boxes.get_mut(flow) else {
            return;
        };
        let mut contents = std::mem::take(&mut holder.contents);
        let order = |content: &Content| {
            // `order` is not for boxes out of the flow.
            let Content::Block(flow) = content else {
                return 0;
            };
            let holder = self.tree.boxes.get(*flow);
            let style = holder.and_then(|holder| holder.source.style(self.styles));
            style.map_or(0, |style| style.flex.order)
        };
        if !contents.is_sorted_by_key(order) {
            contents.sort_by_cached_key(order);
            self.tree.reordered = true;
        }
        self.tree.boxes[flow].contents = contents;
    }

    /// Gives the innermost block container an empty line if it is a list item
    /// with a marker beside it and has neither a line nor a block.
    fn add_marker_line(&mut self) {
        let Some(container) = self.containers.last_mut() else {
            return;
        };
        let aside = |content: &Content| matches!(content, Content::Float(_) | Content::Out(_));
        let holder = self.tree.boxes.get(container.flow);
        let bare = holder.is_some_and(|h| h.marker.is_some() && h.contents.iter().all(aside));
        if bare && container.paragraph.as_ref().is_none_or(|p| !p.solid) {
            container
                .paragraph()
                .0
                .line_break(0, Clear::default(), None);
        }
    }

    fn line_break(&mut self, clear: Clear, node: Option<NodeId>) {
        self.open_text_item();
        self.make_way(Kind::Content);
        if let Some(container) = self.containers.last_mut() {
            container.paragraph().0.line_break(0, clear, node);
        }
    }

    /// `<wbr>`: a line may end here, even where lines do not wrap.
    fn word_break(&mut self) {
        if let Some(container) = self.containers.last_mut()
            && let Some(paragraph) = &mut container.paragraph
        {
            paragraph.content();
            paragraph.push('\u{200B}', 0);
            paragraph.items.push(Item::WordBreak);
            paragraph
                .joints
                .push((paragraph.paragraph.text.len(), true));
        }
    }

    fn text(&mut self, source: Source, text: &str, style: &ComputedStyle) {
        let Some(container) = self.containers.last_mut() else {
            return;
        };
        let blank = text.chars().all(is_white_space);
        let parts = matches!(container.added, Added::Part(part) if part != MissingPart::Cell);
        if blank && parts && container.inlines.is_empty() {
            let from = self.containers.len() - self.open_parts();
            if let Some(holder) = from
                .checked_sub(1)
                .and_then(|at| self.containers.get_mut(at))
            {
                holder.blanks.push(source);
            }
            return;
        }
        let display = self.innermost_display();
        if blank && (display.is_table() || no_lines(display)) {
            return;
        }
        let Some(container) = self.containers.last_mut() else {
            return;
        };
        let space = style.white_space;
        let shows = |c: char| {
            !is_white_space(c) || !space.collapses() || (c == '\n' && space.keeps_line_feeds())
        };
        if container.paragraph.is_none() && !text.contains(shows) {
            return;
        }
        // White space alone makes no item, whatever `white-space` says.
        let holder = self.tree.boxes.get(container.flow);
        if blank && holder.is_some_and(|holder| holder.items.is_some()) {
            return;
        }
        self.open_text_item();
        self.make_way(Kind::Content);
        let Some(container) = self.containers.last_mut() else {
            return;
        };
        let decoration = container.decoration;
        let (paragraph, inline) = container.paragraph();
        paragraph.text(source, text, style, inline, decoration);
    }

    /// Ends the paragraph being read, if any, and gives it to its container.
    fn end_paragraph(&mut self) {
        let Some(container) = self.containers.last_mut() else {
            return;
        };
        let Some(mut builder) = container.paragraph.take() else {
            return;
        };
        if !builder.solid {
            // There is no line for the boxes whose place is on one.
            if let Some(holder) = self.tree.boxes.get_mut(container.flow) {
                let outs = builder.items.iter().filter_map(|item| match item {
                    Item::Out(flow) => Some(Content::Out(*flow)),
                    _ => None,
                });
                holder.contents.extend(outs);
            }
            return;
        }
        let paragraph = &mut builder.paragraph;
        if let Some(holder) = self.tree.boxes.get_mut(container.flow) {
            let before = |c: &Content| matches!(c, Content::Block(_) | Content::Lines(_));
            paragraph.first = !holder.contents.iter().any(before);
            paragraph.number = self.tree.paragraphs;
            self.tree.paragraphs += 1;
            let place = Place {
                flow: container.flow,
                at: Some(holder.contents.len()),
            };
            holder.contents.push(Content::Lines(Arc::default()));
            self.finishing.add(place, builder);
        }
    }

    /// Finishes some of the paragraphs that were read. Returns false once all are finished.
    fn finish_some(&mut self) -> bool {
        let Reading {
            finishing, tree, ..
        } = self;
        let finish = |builder: Builder| {
            builder.finish(self.styles, &mut self.shaper, self.breaks, &mut self.lists)
        };
        finishing.finish_some(tree, finish)
    }
}

/// A part of a table that holds other parts, and no lines.
fn no_lines(display: Display) -> bool {
    display == Display::Row || display.is_row_group() || display.is_column()
}

/// Has a percentage of the height of the box it is in.
fn goes_by_height(style: &ComputedStyle) -> bool {
    let moved = style.position == Position::Relative;
    let heights = [&style.height, &style.min_height, &style.max_height];
    let offsets = [&style.offset[TOP], &style.offset[BOTTOM]];
    heights.into_iter().any(Size::has_percentage)
        || (moved && offsets.into_iter().any(Size::has_percentage))
}

/// Whether percentages in such a box without a height are of the height of the box around
/// it in quirks mode.
pub fn passes_height_on(style: &ComputedStyle) -> bool {
    style.height == Size::Auto
        && style.display != Display::Cell
        && !style.display.holds_items()
        && !style.position.out_of_flow()
        && !style.columns.divides()
}

impl FlowTree {
    /// The columns, rows and cells of a table. `None` for any other box.
    pub fn table(&self, flow: usize) -> Option<&Grid> {
        self.tables.get(self.boxes.get(flow)?.table?)
    }

    /// Gives each layer its place among all of them once `order` moved boxes.
    fn rank_layers(&mut self) {
        /// Something still to go through.
        enum Next {
            Box(usize),
            /// What a box holds at this place.
            Content(usize, usize),
            Layer(usize),
        }
        let mut ranks: Vec<Option<usize>> = vec![None; self.layers.len()];
        let mut count = 0;
        let mut give = |layer: Option<usize>| {
            if let Some(rank @ None) = layer.and_then(|at| ranks.get_mut(at)) {
                *rank = Some(count);
                count += 1;
            }
        };
        let mut left = vec![Next::Box(0)];
        while let Some(next) = left.pop() {
            match next {
                Next::Layer(layer) => give(Some(layer)),
                Next::Box(flow) => {
                    if let Some(holder) = self.boxes.get(flow) {
                        // The inline elements around it, outermost first: one that
                        // holds no line is not found in any.
                        let outer = |at: &usize| self.layers.get(*at)?.outer;
                        let around = std::iter::successors(holder.inside, outer);
                        let around: Vec<usize> = around.collect();
                        around.into_iter().rev().for_each(|layer| give(Some(layer)));
                        give(holder.layer);
                        let contents = (0..holder.contents.len()).rev();
                        left.extend(contents.map(|at| Next::Content(flow, at)));
                    }
                }
                Next::Content(flow, at) => {
                    match self.boxes.get(flow).and_then(|b| b.contents.get(at)) {
                        Some(Content::Block(flow) | Content::Float(flow) | Content::Out(flow)) => {
                            left.push(Next::Box(*flow))
                        }
                        Some(Content::Lines(paragraph)) => {
                            let inside = |token: &Token| match token {
                                Token::Open(at) => {
                                    // An element around it can have the same layer; that
                                    // came first and so has its place already.
                                    let inline = paragraph.inlines.get(*at)?;
                                    inline.layer.map(Next::Layer)
                                }
                                Token::InlineBlock { flow, .. }
                                | Token::Float(flow)
                                | Token::Out(flow) => Some(Next::Box(*flow)),
                                _ => None,
                            };
                            left.extend(paragraph.tokens.iter().rev().filter_map(inside));
                        }
                        None => {}
                    }
                }
            }
        }
        for (layer, rank) in self.layers.iter_mut().zip(ranks) {
            // One without a rank holds neither a line nor a box.
            layer.rank = rank.unwrap_or(usize::MAX);
        }
    }
}

impl Container {
    /// The paragraph being read. A new one starts inside the inline elements
    /// that are open. Also the innermost of those.
    fn paragraph(&mut self) -> (&mut Builder, Option<usize>) {
        let inlines = &mut self.inlines;
        let builder = self.paragraph.get_or_insert_with(|| {
            let mut builder = Builder::new(self.wraps);
            let mut parent = None;
            for open in inlines.iter_mut() {
                open.index = builder.paragraph.inlines.len();
                builder.open(
                    Inline {
                        source: open.source,
                        parent,
                        starts: false,
                        layer: open.around.layer,
                    },
                    open.wraps,
                );
                parent = Some(open.index);
            }
            builder
        });
        (builder, inlines.last().map(|open| open.index))
    }
}

/// White space the CSS standard collapses: not the no-break space, nor any
/// other wide or narrow space.
pub fn is_white_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

impl Builder {
    /// `wraps` is whether lines wrap in the block container.
    fn new(wraps: bool) -> Builder {
        Builder {
            paragraph: Paragraph::default(),
            items: Vec::new(),
            after_space: true,
            in_word: false,
            solid: false,
            wraps: vec![wraps],
            common: 0,
            joints: Vec::new(),
        }
    }

    /// Adds a list item's marker. The text after it starts as it would without
    /// one.
    fn marker(
        &mut self,
        source: Source,
        text: &str,
        style: &ComputedStyle,
        decoration: Option<usize>,
    ) {
        if style.list_style.bullet().is_some() {
            self.content();
            let start = self.paragraph.text.len();
            for (at, c) in text.char_indices() {
                self.push(c, at);
            }
            self.items.push(Item::Bullet(self.paragraph.runs.len()));
            self.paragraph.runs.push(Run {
                source,
                text: start..self.paragraph.text.len(),
                source_end: text.len(),
                script: None,
                shaped: false,
                inline: None,
                decoration: None,
                letters: 0..0,
            });
        } else {
            self.text(source, text, style, None, decoration);
        }
        self.after_space = true;
        self.in_word = false;
    }

    fn open(&mut self, inline: Inline, wraps: bool) {
        self.items.push(Item::Open(self.paragraph.inlines.len()));
        self.paragraph.inlines.push(inline);
        self.wraps.push(wraps);
    }

    fn close(&mut self, index: usize) {
        self.items.push(Item::Close(index));
        if self.wraps.len() > 1 {
            self.wraps.pop();
        }
        self.common = self.common.min(self.wraps.len() - 1);
    }

    /// Something that takes place on a line comes next.
    fn content(&mut self) {
        self.solid = true;
        let wraps = self.wraps.get(self.common).copied().unwrap_or(true);
        self.joints.push((self.paragraph.text.len(), wraps));
        self.common = self.wraps.len() - 1;
    }

    fn push(&mut self, c: char, from: usize) {
        let at = self.paragraph.text.len();
        self.paragraph.text.push(c);
        let place = narrow;
        let goes_on = |&(last, source): &(u32, u32)| at - last as usize + source as usize == from;
        if !self.paragraph.sources.last().is_some_and(goes_on) {
            self.paragraph.sources.push((place(at), place(from)));
        }
    }

    fn line_break(&mut self, from: usize, clear: Clear, node: Option<NodeId>) {
        self.content();
        self.push('\n', from);
        self.items.push(Item::Break(clear, node));
        self.after_space = true;
        self.in_word = false;
    }

    /// Adds one node's text: white space as `white-space` says, case as
    /// `text-transform` says, and a run for each script in it.
    fn text(
        &mut self,
        source: Source,
        text: &str,
        style: &ComputedStyle,
        inline: Option<usize>,
        decoration: Option<usize>,
    ) {
        let space = style.white_space;
        // The run being read, if any.
        let mut open = false;
        let run = |start: usize, end: usize, script| Run {
            source,
            text: start..start,
            source_end: end,
            script,
            shaped: true,
            inline,
            decoration,
            letters: 0..0,
        };
        // At most what is needed for text whose case stays as it is.
        self.paragraph.text.reserve(text.len());
        let mut before: Option<char> = None;
        for (at, c) in text.char_indices() {
            let end = at + c.len_utf8();
            let mut shown = c;
            if is_white_space(c) {
                if c == '\n' && space.keeps_line_feeds() {
                    self.line_break(at, Clear::default(), None);
                    open = false;
                    before = Some(c);
                    continue;
                }
                if space.collapses() {
                    if self.after_space {
                        // Part of the space before it, if that is this node's.
                        if open && let Some(run) = self.paragraph.runs.last_mut() {
                            run.source_end = end;
                        }
                        continue;
                    }
                    shown = ' ';
                } else if c == '\r' {
                    continue;
                }
            }
            if shown == '\t' {
                self.content();
                let start = self.paragraph.text.len();
                self.push('\t', at);
                let index = self.paragraph.runs.len();
                let mut tab = run(start, end, None);
                tab.text.end = start + 1;
                tab.shaped = false;
                self.paragraph.runs.push(tab);
                self.items.push(Item::Tab {
                    run: index,
                    at: start,
                });
                open = false;
                self.in_word = false;
                before = Some(c);
                continue;
            }
            self.after_space = shown == ' ' && space.collapses();
            let script = text::script(shown);
            let current = self.paragraph.runs.last().and_then(|run| run.script);
            if !open || (script.is_some() && current.is_some() && script != current) {
                self.content();
                let start = self.paragraph.text.len();
                self.items.push(Item::Run(self.paragraph.runs.len()));
                self.paragraph.runs.push(run(start, end, script));
                open = true;
            }
            let word = self.in_word;
            self.in_word = text::continues_word(shown, word);
            let next = || text.get(end..).and_then(|rest| rest.chars().next());
            match style.text_transform {
                TextTransform::None => self.push(shown, at),
                TextTransform::Uppercase => shown.to_uppercase().for_each(|c| self.push(c, at)),
                // A capital sigma at the end of a word has its own small form.
                TextTransform::Lowercase
                    if shown == 'Σ'
                        && before.is_some_and(char::is_alphabetic)
                        && !next().is_some_and(char::is_alphabetic) =>
                {
                    self.push('ς', at);
                }
                TextTransform::Lowercase => shown.to_lowercase().for_each(|c| self.push(c, at)),
                TextTransform::Capitalize if !word && shown.is_alphabetic() => {
                    // One letter can become two, of which the first is large.
                    for (n, c) in shown.to_uppercase().enumerate() {
                        if n == 0 {
                            self.push(c, at);
                        } else {
                            c.to_lowercase().for_each(|c| self.push(c, at));
                        }
                    }
                }
                TextTransform::Capitalize => self.push(shown, at),
            }
            let written = self.paragraph.text.len();
            if let Some(run) = self.paragraph.runs.last_mut() {
                run.script = run.script.or(script);
                run.text.end = written;
                run.source_end = end;
            }
            before = Some(c);
        }
    }

    /// Shapes the runs and cuts them where a line may end.
    fn finish(
        self,
        styles: &Styles,
        shaper: &mut Shaper<'_>,
        breaks: Breaks,
        lists: &mut Lists,
    ) -> Paragraph {
        let mut paragraph = self.paragraph;
        paragraph.swap(lists);
        let initial = ComputedStyle::initial();
        let style_of = |source: Source| source.style(styles).unwrap_or(&initial);
        for run in &mut paragraph.runs {
            let start = paragraph.letters.len();
            let text = paragraph.text.get(run.text.clone()).unwrap_or_default();
            if run.shaped {
                shaper.shape(
                    text,
                    run.text.start,
                    run.script,
                    style_of(run.source),
                    &mut paragraph.letters,
                    &mut paragraph.glyphs,
                );
            }
            run.letters = start..paragraph.letters.len();
        }

        let opportunities = breaks.places(&paragraph, &self.joints, &style_of);
        let mut cutter = Cutter {
            opportunities: opportunities.into_iter().peekable(),
            tokens: std::mem::take(&mut paragraph.tokens),
            chunks: std::mem::take(&mut paragraph.chunks),
            chunk: 0,
            may_end: false,
        };
        // How far into the text the tokens reach.
        let mut reached = 0;
        let after = |c: char, from: usize| {
            let rest = paragraph.text.get(from..).unwrap_or_default();
            rest.find(c).map_or(from, |at| from + at + c.len_utf8())
        };
        for item in self.items {
            match item {
                Item::Open(inline) => cutter.add(Token::Open(inline), reached),
                Item::Close(inline) => cutter.close(inline),
                Item::Break(clear, node) => {
                    reached = after('\n', reached);
                    cutter.add(Token::Break(clear, node), reached);
                    cutter.end_chunk(true);
                }
                Item::WordBreak => {
                    reached = after('\u{200B}', reached);
                    cutter.reach(reached);
                }
                Item::Tab { run, at } => {
                    reached = at + 1;
                    cutter.add(Token::Tab { run, at }, reached);
                }
                Item::Bullet(run) => {
                    reached = paragraph.runs.get(run).map_or(reached, |run| run.text.end);
                    cutter.add(Token::Bullet(run), reached);
                }
                Item::InlineBlock { flow, inline } => {
                    reached = after('\u{FFFC}', reached);
                    cutter.add(Token::InlineBlock { flow, inline }, reached);
                }
                Item::Float(flow) => cutter.add(Token::Float(flow), reached),
                // Where a line may end, it stands at that line's end.
                Item::Out(flow) => cutter.tokens.push(Token::Out(flow)),
                Item::Run(index) => {
                    let Some(run) = paragraph.runs.get(index) else {
                        continue;
                    };
                    let style = style_of(run.source);
                    cutter.run(index, run, &paragraph, style.white_space, &|| {
                        shaper.hyphen(style)
                    });
                    reached = run.text.end;
                }
            }
        }
        cutter.end_chunk(false);
        paragraph.tokens = cutter.tokens;
        paragraph.chunks = cutter.chunks;
        // Empty elements and floats at the very end make no line of their own.
        let shows = |token: &Token| match token {
            Token::Open(at) | Token::Close(at) => paragraph.inlines.get(*at).is_none_or(|inline| {
                let style = style_of(inline.source);
                has_edge(style, LEFT) || has_edge(style, RIGHT)
            }),
            token => token.is_content(),
        };
        if let [.., before, last] = &mut paragraph.chunks[..]
            && let Some(tokens) = paragraph.tokens.get(last.tokens())
            && !tokens.iter().any(shows)
        {
            before.end = last.end;
            paragraph.chunks.pop();
        }
        paragraph.shrink(lists);
        paragraph
    }
}

/// Cuts a paragraph's content into tokens and chunks at the opportunities.
struct Cutter {
    opportunities: std::iter::Peekable<std::vec::IntoIter<usize>>,
    tokens: Vec<Token>,
    chunks: Vec<Chunk>,
    /// Where the current chunk's tokens start.
    chunk: usize,
    /// A line may end before what comes next, unless that is the end of an
    /// inline element: it ends on the line its contents are on.
    may_end: bool,
}

impl Cutter {
    /// Adds a token whose text, if any, ends at `end`.
    fn add(&mut self, token: Token, end: usize) {
        if self.may_end {
            self.end_chunk(false);
        }
        let text = token.is_content();
        self.tokens.push(token);
        if text {
            self.reach(end);
        }
    }

    /// Notes whether a line may end at `end`, up to which the tokens reach.
    fn reach(&mut self, end: usize) {
        while let Some(at) = self.opportunities.next_if(|&at| at <= end) {
            self.may_end |= at == end;
        }
    }

    fn close(&mut self, inline: usize) {
        self.tokens.push(Token::Close(inline));
        // Right after a forced break it still belongs to the line before.
        if self.chunk + 1 == self.tokens.len()
            && let Some(last) = self.chunks.last_mut()
            && last.forced
        {
            last.end += 1;
            self.chunk += 1;
        }
    }

    fn end_chunk(&mut self, forced: bool) {
        self.may_end = false;
        if self.tokens.len() > self.chunk {
            self.chunks.push(Chunk {
                start: narrow(self.chunk),
                end: narrow(self.tokens.len()),
                forced,
            });
            self.chunk = self.tokens.len();
        }
    }

    /// Adds a run's letters, cut where a line may end. Letters drawn as one
    /// shape stay together.
    fn run(
        &mut self,
        index: usize,
        run: &Run,
        paragraph: &Paragraph,
        white_space: WhiteSpace,
        hyphen: &dyn Fn() -> Option<Hyphen>,
    ) {
        let Some(letters) = paragraph.letters.get(run.letters.clone()) else {
            return;
        };
        let mut from = 0;
        while from < letters.len() {
            let cut = loop {
                match self.opportunities.peek() {
                    Some(&at) if at < run.text.end => {
                        self.opportunities.next();
                        let place = letters.partition_point(|l| (l.at as usize) < at);
                        if place > from
                            && letters
                                .get(place)
                                .is_some_and(|l| l.at as usize == at && !l.is_joined())
                        {
                            break Some((place, at));
                        }
                    }
                    _ => break None,
                }
            };
            let (to, end) = cut.unwrap_or((letters.len(), run.text.end));
            let taken = &letters[from..to];
            // Spaces kept exactly as written never go away.
            let spaces = if matches!(white_space, WhiteSpace::Pre | WhiteSpace::BreakSpaces) {
                0
            } else {
                taken
                    .iter()
                    .rev()
                    .take_while(|l| paragraph.text.as_bytes().get(l.at as usize) == Some(&b' '))
                    .count()
            };
            let width = |letters: &[Letter]| letters.iter().map(|l| l.advance).sum::<f32>();
            let soft_hyphen = paragraph
                .text
                .get(..end)
                .is_some_and(|text| text.ends_with('\u{AD}'));
            self.add(
                Token::Text(TextToken {
                    run: narrow(index),
                    from: narrow(run.letters.start + from),
                    to: narrow(run.letters.start + to),
                    width: width(taken),
                    spaces: narrow(spaces),
                    spaces_width: width(&taken[taken.len() - spaces..]),
                    kept: white_space == WhiteSpace::PreWrap,
                    hyphen: soft_hyphen.then(hyphen).flatten(),
                }),
                end,
            );
            self.may_end |= cut.is_some();
            from = to;
        }
        // Without its font a run has no letters, but it still takes its place.
        self.reach(run.text.end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::Base;
    use crate::html;
    use crate::style::{self, Ignored, sheets};

    /// The page's paragraphs in order, each as its text with `|` where a line
    /// may end and `/` where one must.
    fn paragraphs(page: &str) -> Vec<String> {
        let mut out = Vec::new();
        for holder in &tree(page).boxes {
            for content in &holder.contents {
                if let Content::Lines(paragraph) = content {
                    out.push(describe(paragraph));
                }
            }
        }
        out
    }

    fn tree(page: &str) -> FlowTree {
        let document = html::read(page.as_bytes()).document;
        let mut ignored = Ignored::default();
        let mut images = Images::default();
        let base = Base::at("rust-browser:test/t");
        let rules = sheets::page_rules(&document, &base, &[], &mut images, &mut ignored);
        let fonts = crate::font::shipped();
        let styles = style::compute(&document, &rules, &base, &fonts, &mut images, &mut ignored);
        build(Sources {
            document: &document,
            base: &base,
            styles: &Arc::new(styles),
            fonts: &fonts,
            images: &images,
        })
    }

    fn describe(paragraph: &Paragraph) -> String {
        let chunks: Vec<String> = paragraph
            .chunks
            .iter()
            .map(|chunk| {
                let mut out = String::new();
                for token in &paragraph.tokens[chunk.tokens()] {
                    match token {
                        Token::Open(_) => out.push('<'),
                        Token::Close(_) => out.push('>'),
                        Token::Text(t) => {
                            let run = &paragraph.runs[t.run()];
                            let start = paragraph.letters[t.letters().start].at as usize;
                            let end = paragraph
                                .letters
                                .get(t.letters().end)
                                .map_or(run.text.end, |l| (l.at as usize).min(run.text.end));
                            let end = if end <= start { run.text.end } else { end };
                            out.push_str(&paragraph.text[start..end]);
                        }
                        Token::Tab { .. } => out.push('\t'),
                        Token::Bullet(_) => out.push('*'),
                        Token::Break(..) => out.push('/'),
                        Token::InlineBlock { .. } => out.push('#'),
                        Token::Float(_) => out.push('~'),
                        Token::Out(_) => out.push('^'),
                    }
                }
                out
            })
            .collect();
        chunks.join("|")
    }

    fn one(page: &str) -> String {
        let mut found = paragraphs(page);
        assert_eq!(found.len(), 1, "{found:?}");
        found.remove(0)
    }

    #[test]
    fn white_space_collapses_across_elements() {
        assert_eq!(
            one("<p> one \n two <b> three</b>  </p>"),
            "one |two |<three> "
        );
        // Other spaces stay, and the no-break space holds its words together.
        assert_eq!(
            one("<p>a&nbsp; b&nbsp;c &emsp;d"),
            "a\u{A0} |b\u{A0}c |\u{2003}|d"
        );
        assert!(paragraphs("<div> <p>\n</p> <b> </b> </div>").is_empty());
    }

    #[test]
    fn white_space_values_keep_and_wrap_as_they_say() {
        let text = " a  b\n c ";
        let with = |value: &str| one(&format!("<p style='white-space: {value}'>{text}</p>"));
        assert_eq!(with("normal"), "a |b |c ");
        assert_eq!(with("nowrap"), "a b c ");
        assert_eq!(with("pre"), " a  b/| c ");
        assert_eq!(with("pre-wrap"), " |a  |b/| |c ");
        assert_eq!(with("pre-line"), "a |b/|c ");
        assert_eq!(with("break-spaces"), " |a | |b/| |c ");
    }

    #[test]
    fn breaks_go_where_the_innermost_shared_element_lets_them() {
        assert_eq!(one("<p>a <nobr>b c</nobr> d"), "a |<b c> |d");
        assert_eq!(one("<p><nobr>a <span>b</span> </nobr>c"), "<a <b> >|c");
        assert_eq!(one("<p><nobr>ab<wbr>cd</nobr>"), "<ab|cd>");
        assert_eq!(one("<p>well-known a/b x.y"), "well-|known |a/b |x.y");
    }

    /// As Edge has it, measured for every pair of these letters and signs.
    #[test]
    fn an_address_ends_a_line_only_at_a_few_signs() {
        let address = "http://a.example/b/c_d,e;f=g&amp;h?i=j-k#l%20m";
        assert_eq!(
            one(&format!("<p>{address}")),
            "http://a.example/b/c_d,e;f=g&h?|i=j-|k#l%20m"
        );
        // A bracket starts a word of its own, except after a letter.
        assert_eq!(one("<p>a.(b)[c] f(x)"), "a.|(b)|[c] |f(x)");
        // The sign of a number stays with it.
        assert_eq!(one("<p>-1 (-1) 3-4 a-1 --1"), "-1 |(-1) |3-|4 |a-|1 |-|-1");
        let all = |text: &str| one(&format!("<p style='word-break: break-all'>{text}"));
        assert_eq!(all("a-b.c 'd' $1/2"), "a|-|b.|c |'d' |$1/|2");
        // Other letters go by the Unicode standard.
        assert_eq!(one("<p>\u{e9}/\u{e9}"), "\u{e9}/|\u{e9}");
    }

    #[test]
    fn ends_stay_with_what_they_end_and_starts_with_what_they_start() {
        assert_eq!(one("<p><i>a </i><b>b</b>"), "<a >|<b>");
        assert_eq!(one("<p><b>a<br></b>c"), "<a/>|c");
        assert_eq!(one("<p>a<br><br>b<br>"), "a/|/|b/");
    }

    #[test]
    fn inline_blocks_stand_on_the_line_like_letters() {
        let page = "<p>a<span style='display: inline-block'>x y</span> b";
        assert_eq!(paragraphs(page), ["a|# |b", "x |y"]);
    }

    #[test]
    fn text_goes_on_around_floats_and_boxes_out_of_the_flow() {
        let float = "<b style='float: left'>F</b>";
        let out = "<b style='position: absolute'>O</b>";
        // A space on each side is still one space.
        assert_eq!(
            paragraphs(&format!("<p>a {float} b{out}c d")),
            ["a |~b^c |d", "F", "O"]
        );
        // Before the first text a float stands before the paragraph. So does a
        // box out of the flow, unless it would be on a line.
        assert_eq!(
            paragraphs(&format!("<p> {float} <i>{out}a</i>")),
            ["<^a>", "F", "O"]
        );
        // At the end they make no line of their own.
        assert_eq!(
            paragraphs(&format!("<p>a <i>b</i> {float}")),
            ["a |<b> ~", "F"]
        );
    }

    /// The markers beside the page's list items, in order.
    fn markers(page: &str) -> Vec<String> {
        let tree = tree(page);
        let boxes = tree.boxes.iter();
        boxes
            .filter_map(|b| Some(describe(b.marker.as_ref()?)))
            .collect()
    }

    /// What the page's text is, generated text included.
    fn text(page: &str) -> String {
        let tree = tree(page);
        let contents = tree.boxes.iter().flat_map(|holder| &holder.contents);
        let texts = contents.filter_map(|content| match content {
            Content::Lines(paragraph) => Some(paragraph.text.clone()),
            _ => None,
        });
        texts.collect::<Vec<_>>().join("/")
    }

    #[test]
    fn list_items_are_numbered() {
        let cases: [(&str, &[&str]); 12] = [
            (
                "<ol><li>a<li>b<ol><li>c</ol><li>d</ol>",
                &["1. ", "2. ", "1. ", "3. "],
            ),
            (
                "<ol start=5><li>a<li value=9>b<li value=x>c</ol>",
                &["5. ", "9. ", "10. "],
            ),
            (
                "<ol reversed><li>a<ul><li>x</ul><li hidden>n<li>b</ol>",
                &["2. ", "*", "1. "],
            ),
            (
                "<ol reversed start=10><li>a<li value=3>b<li>c</ol>",
                &["10. ", "3. ", "2. "],
            ),
            // Items that are no list items are not counted.
            (
                "<ol><li>a<li style='display: block'>b<li>c</ol>",
                &["1. ", "2. "],
            ),
            // The page's own counters do not stop the list's.
            (
                "<ol style='counter-reset: x'><li>a<li style='counter-increment: x'>b</ol>",
                &["1. ", "2. "],
            ),
            (
                "<ol style='counter-reset: list-item 7'><li>a\
                 <li style='counter-increment: list-item 5'>b</ol>",
                &["8. ", "13. "],
            ),
            (
                "<ol><li value=5 style='counter-increment: list-item 2'>a<li>b</ol>",
                &["5. ", "6. "],
            ),
            ("<ol type=i><li>a<li type=A>b</ol>", &["i. ", "B. "]),
            // Outside any list they are numbered with their siblings.
            (
                "<style>p { display: list-item; list-style: decimal }</style>\
                 <p>a<p>b<div><p>c</div><p>d",
                &["1. ", "2. ", "3. ", "4. "],
            ),
            ("<ol style='list-style: none'><li>a</ol>", &[]),
            (
                "<style>p::before { display: list-item; content: 'x'; list-style: decimal }</style><p>a",
                &["1. "],
            ),
        ];
        for (page, expected) in cases {
            assert_eq!(markers(page), expected, "{page}");
        }
    }

    #[test]
    fn a_marker_inside_its_list_item_starts_the_first_line() {
        let inside = |list: &str| format!("<{list} style='list-style-position: inside'>");
        // White space at the start of the item still goes away.
        let page = inside("ol") + "<li> a b<li><div>c</div><li></ol>";
        assert_eq!(paragraphs(&page), ["1. |a |b", "2. ", "c", "3. "]);
        assert_eq!(paragraphs(&(inside("ul") + "<li>a")), ["*|a"]);
        assert!(markers(&page).is_empty());
    }

    #[test]
    fn counters_count_in_the_order_of_the_page() {
        // From the public CSS 2 tests counters-scope-000 to -004 and
        // counters-scope-implied-001.
        let scope = "<style>.scope { counter-reset: c 1 } .scope::before, .scope::after, \
            .c::before { content: counter(c) } .one::before { counter-reset: c 2 } \
            .two { counter-reset: c 3 }</style>";
        let page = |inner: &str| {
            format!(
                "{scope}<p><b class=scope><b class='{inner} c'><b class=c></b></b>\
                 <b class=c></b></b><b class=c></b>"
            )
        };
        assert_eq!(text(&page("one")), "122111");
        assert_eq!(text(&page("two")), "133331");

        let nested = |reset: &str, contents: &str| {
            text(&format!(
                "<style>b::before {{ counter-increment: c 1; content: 'B' counters(c, '.') '-' }} \
                 b::after {{ counter-increment: c 1; content: 'A' counters(c, '.') '-' }} \
                 body, {reset} {{ counter-reset: c 0 }}</style><p>{contents}"
            ))
        };
        assert_eq!(
            nested(
                "#r",
                "<b><b><b id=r><b></b><b></b></b><b><b></b></b></b></b>"
            ),
            "B1-B2-B2.1-B2.2-A2.3-B2.4-A2.5-A2.6-B2.7-B2.8-A2.9-A2.10-A2.11-A3-"
        );
        let contents = "<b><b id=r><b></b></b></b>";
        assert_eq!(nested("#r::before", contents), "B1-B1.1-B1.2-A1.3-A1.4-A2-");
        assert_eq!(nested("#r::after", contents), "B1-B2-B3-A4-A4.1-A5-");

        assert_eq!(
            text(
                "<style>.reset { counter-reset: c } .rb::before { counter-reset: c; content: 'R' } \
                 .use { counter-increment: c } .use::before { content: counters(c, '.') ' ' }</style>\
                 <p><b class=reset></b><b class=use></b><b class=reset></b><b class=use></b>\
                 <b class=rb><b class=use></b><b class=reset></b><b class=use></b></b>"
            ),
            "1 1 R1.1 1.1 "
        );
        assert_eq!(
            text(
                "<style>.i { counter-increment: c } .r { counter-reset: c } \
                 .u::before { content: counters(c, '.') ' ' }</style>\
                 <p><b class=u></b><b class=r><b class='i u'></b></b>"
            ),
            "0 1 "
        );
        // What has no box counts nothing.
        assert_eq!(
            text(
                "<style>b { counter-increment: c } i::before { content: counter(c, upper-roman) }\
                 </style><p><b></b><b hidden><b></b></b><b style='visibility: hidden'></b><i></i>"
            ),
            "II"
        );
    }

    #[test]
    fn quotes_nest_and_attributes_show() {
        assert_eq!(text("<p><q>a <q>b <q>c</q></q></q> d"), "“a ‘b ‘c’’” d");
        let style = "<style>p { quotes: '<' '>' '[' ']' }</style>";
        assert_eq!(
            text(&format!("{style}<p><q>a<q>b<q>c</q></q></q>")),
            "<a[b[c]]>"
        );
        assert_eq!(text("<p style='quotes: none'><q>a<q>b</q></q>"), "ab");
        // A mark that closes nothing is left out, and the rest stays.
        let style = "<style>p::before { content: close-quote '1' open-quote no-open-quote } \
            p::after { content: open-quote '2' no-close-quote close-quote close-quote close-quote }";
        assert_eq!(text(&format!("{style}</style><p>x")), "1“x‘2’”");
        assert_eq!(
            text(
                "<style>p::after { content: '[' attr(DATA-x) attr(none) ']' }</style><p data-x=v>"
            ),
            "[v]"
        );
    }

    #[test]
    fn layers_know_their_stacking_context_and_what_contains_them() {
        let page = "<div style='opacity: 0.5'>\
            <p style='position: relative'><i style='position: relative; z-index: 3'>a\
            <b style='position: absolute'>b</b></i><b style='position: fixed'>c</b>\
            <b style='position: absolute'>d</b></p></div>\
            <b style='position: absolute'>e</b>";
        let tree = tree(page);
        let layers: Vec<_> = tree
            .layers
            .iter()
            .map(|l| (l.flow.is_some(), l.stacks, l.context, l.z))
            .collect();
        assert_eq!(
            layers,
            [
                (true, true, 0, 0),
                (true, true, 0, 0),
                (true, false, 1, 0),
                (false, true, 1, 3),
                (true, false, 3, 0),
                (true, true, 1, 0),
                (true, false, 1, 0),
                (true, false, 0, 0),
            ]
        );
        let containing: Vec<_> = tree
            .layers
            .iter()
            .filter_map(|l| tree.boxes.get(l.flow?))
            .map(|b| b.containing)
            .collect();
        let p = tree.layers[2].flow.unwrap();
        assert_eq!(
            containing[3..],
            [
                Containing::Inline(3),
                Containing::Page,
                Containing::Box(p),
                Containing::Page
            ]
        );
    }

    #[test]
    fn a_block_inside_an_inline_element_splits_it() {
        let page = "<section>a<b>b<div>c</div></b>d</section>";
        assert_eq!(paragraphs(page), ["a<b", "d", "c"]);
        // The right edge shows after the block even without text.
        let page = "<b style='padding: 1px'>b<div>c</div></b>";
        assert_eq!(paragraphs(page), ["<b", "<>", "c"]);
    }

    #[test]
    fn case_changes_and_capitals_start_words() {
        let with = |value: &str, text: &str| {
            one(&format!("<p style='text-transform: {value}'>{text}</p>"))
        };
        assert_eq!(with("uppercase", "Straße"), "STRASSE");
        assert_eq!(with("lowercase", "ΟΔΟΣ Σ"), "οδος |σ");
        assert_eq!(
            with("capitalize", "it's w<b>o</b>rd ß 3d \u{2018}a-b\u{2019}"),
            "It's |W<o>rd |Ss |3d |\u{2018}A-|B\u{2019}"
        );
    }

    #[test]
    fn words_are_cut_at_soft_hyphens() {
        assert_eq!(one("<p>extra&shy;ordinary"), "extra\u{AD}|ordinary");
    }
}

#[cfg(test)]
mod plain_text {
    use super::Breaks;

    /// What the segmenter finds, with our own rule between two signs.
    fn by_segmenter(text: &str) -> Vec<usize> {
        let between = |at: usize| Breaks::between_ascii(text, at, false);
        let mut found: Vec<usize> = Breaks::new().normal.segment_str(text).collect();
        found.retain(|&at| between(at).is_none());
        found.extend((1..text.len()).filter(|&at| between(at) == Some(true)));
        found.sort_unstable();
        found.dedup();
        found
    }

    #[test]
    fn lines_end_in_plain_text_where_the_segmenter_says() {
        for a in ' '..='~' {
            for b in ' '..='~' {
                for text in [
                    format!("{a} {b}"),
                    format!("x{a}  {b}x"),
                    format!(" {a}{b} 1"),
                ] {
                    let mut plain = Breaks::in_plain_text(&text).unwrap();
                    plain.dedup();
                    assert_eq!(plain, by_segmenter(&text), "{text:?}");
                }
            }
        }
        // Longer texts of signs that the rules treat in different ways.
        let signs = b"  a1.,-(\"/$%:'!)";
        let mut seed = 1_u32;
        for _ in 0..20_000 {
            let next = |_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                char::from(signs[(seed >> 16) as usize % signs.len()])
            };
            let text: String = (0..9).map(next).collect();
            assert_eq!(
                Breaks::in_plain_text(&text).unwrap(),
                by_segmenter(&text),
                "{text:?}"
            );
        }
        assert_eq!(Breaks::in_plain_text("a\u{A0}b"), None);
        assert_eq!(Breaks::in_plain_text("a\nb"), None);
    }
}
