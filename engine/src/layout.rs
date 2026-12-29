//! Block layout with the CSS 2 box model: block boxes stacked down the page
//! with their widths, heights, margins, borders and padding, vertical margins
//! collapsing where CSS 2 says they do, and their paragraphs broken into lines
//! ([`crate::lines`]) beside the floats ([`crate::floats`]).
//!
//! A box that holds its own floats and margins (a block formatting context: a
//! float, an inline block, `flow-root`, `overflow: hidden`, a box out of the
//! flow) is laid out on its own first and then put in its place. Boxes out of
//! the flow come last, once the box that contains them is finished.
//!
//! Such a box may be asked for again: a block beside floats can turn out to need
//! another width, and then everything in it is laid out again. How a box comes out
//! on its own depends on little ([`Measures`]), so what was made at the same measures
//! is taken over whole. [`Layout::kept`] has the rules. Otherwise the work would
//! double with every level such boxes are nested. Where each level has another width
//! every time, as with text that fills the width there is, less can be taken over:
//! every level then adds about as much again as the one before it, and the limit
//! for the whole page ([`AGAIN`]) ends that. A box of the flow tree has one place
//! in the layout tree however often it is laid out, so taking one over copies
//! nothing and there is never a second layout in memory.
//!
//! A flex container and a grid are laid out on their own too, and so is each item in
//! them ([`flex`], [`grid`]). The same goes for a table and its cells ([`table`]).
//!
//! The marker beside a list item is a line of that item's box. It waits for the
//! first line inside the item, whichever box that is in, and stands on the same
//! baseline. If only boxes without lines are in the item, it stands at the item's
//! top, and the item is at least as tall. CSS 2 leaves all this open; it is what
//! Chromium does.
//!
//! Layout is its own tree. Each box refers to the node it came from by number and
//! never owns it; its position is relative to its parent box, and a finished
//! layout is never edited. The walk uses an explicit stack, never recursion,
//! because the page decides how deep its tree is.
//!
//! While the walk runs, positions are from the corner of the box that is being
//! laid out on its own, because a box's top is not known until margins that may
//! collapse through it are settled; they are made relative to the parent box
//! at the end.

use crate::bars::{ACROSS, DOWN};
use crate::controls::{Mark, OwnHeight, OwnSize};
use crate::corners::{Corners, Rounded};
use crate::css::selector::PseudoElement;
use crate::display::Edges;
use crate::dom::{Document, Namespace, NodeId};
use crate::floats::{FloatBox, Floats, Row};
use crate::flow::{
    Containing, Content, FlowTree, Items, Paragraph, Picture, Source, Token, passes_height_on,
};
use crate::font::Fonts;
use crate::image::ImageId;
use crate::lines::{self, InlineBlock, Line, Piece, Room, SLACK, Setup};
use crate::pace::{Pace, Progress};
use crate::paint::{Clip, Place};
use crate::planes::{Plane, ScrollBox};
use crate::shapes::Quick;
use crate::style::{
    Align, Alignment, BOTTOM, BackgroundImage, Border, BoxSizing, Clear, Color, ComputedStyle,
    Display, Float, LEFT, Overflow, Position, RIGHT, Size, Styles, TOP, TextAlign,
};
use columns::{Rules, Slice};
use item::spread;
use scroll_boxes::{BoxBars, Needed};
use std::collections::{HashMap, hash_map::Entry};
use std::sync::Arc;
pub use table::borders::SharedBorders;

pub mod beside_bars;
pub mod columns;
mod flex;
mod grid;
mod item;
pub mod scroll_boxes;
mod table;

/// Lengths are in CSS pixels.
#[derive(Debug)]
pub struct BlockBox {
    pub node: NodeId,
    /// Set for a box an element's `::before` or `::after` makes.
    pub pseudo: Option<PseudoElement>,
    /// The box it is placed in, which comes before it in
    /// [`LayoutTree::boxes`]: the one around it, or the one that contains it
    /// when it is out of the flow.
    pub parent: usize,
    /// The border box, relative to the parent's border box.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// By side, with widths a whole number of screen pixels.
    pub border: [Border; 4],
    pub corners: Option<Arc<Corners>>,
    pub background: Color,
    pub background_image: BackgroundImage,
    /// The picture it shows inside its border and padding.
    pub picture: Option<PlacedPicture>,
    /// Drawn in it in this colour: it is a form control.
    pub mark: Option<(Mark, Color)>,
    pub visible: bool,
    /// Cuts its contents to its padding box.
    pub clips: bool,
    /// Stays where it is when the page scrolls.
    pub fixed: bool,
    pub floats: bool,
    /// It is a flex or grid item.
    pub item: bool,
    /// Set for tables and their parts where one of its fields says something.
    pub table: Option<Box<TablePart>>,
    /// Set for a box that is divided between columns, and for one with lines between its
    /// own. Of the first, `height` is that of all parts together, and what is in it is where
    /// it is on the page, whichever part that is in.
    pub columns: Option<Box<InColumns>>,
    /// In [`LayoutTree::layers`], if it paints on its own.
    pub layer: Option<usize>,
    /// The layer of the inline element it is in, if that paints on its own.
    pub inside: Option<usize>,
    /// Its block boxes and floats, as indexes into [`LayoutTree::boxes`].
    /// Inline blocks are on its lines.
    pub children: Vec<usize>,
    pub lines: Vec<Line>,
}

impl BlockBox {
    /// Puts a box where it goes, at the size it has there.
    fn place(&mut self, corner: (f32, f32), width: f64, height: f64) {
        (self.x, self.y) = corner;
        (self.width, self.height) = (width as f32, height as f32);
    }

    /// Its parts, one unless it is divided between columns.
    pub fn parts(&self) -> impl DoubleEndedIterator<Item = Slice> + '_ {
        let slices = self.columns.as_ref().map_or(&[][..], |c| &c.slices);
        let whole = slices.is_empty().then_some(Slice {
            x: 0.0,
            y: 0.0,
            from: 0.0,
            to: self.height,
        });
        slices.iter().copied().chain(whole)
    }

    /// The lines between its columns.
    pub fn rules(&self) -> Option<&columns::Rules> {
        self.columns.as_ref()?.rules.as_ref()
    }

    /// Where the columns are that what is in it is divided between, from its corner: its own,
    /// or those that it is divided between itself.
    pub fn spread(&self) -> Option<columns::Spread> {
        let columns = self.columns.as_ref()?;
        let around = || match columns.slices[..] {
            [first, second, ..] => Some(columns::Spread {
                left: first.x,
                width: self.width,
                apart: second.x - first.x,
            }),
            _ => None,
        };
        columns.spread.or_else(around)
    }

    /// Whether it is divided between columns.
    pub fn is_divided(&self) -> bool {
        self.columns.as_ref().is_some_and(|c| !c.slices.is_empty())
    }

    /// How far right and down from its corner any part of it reaches.
    pub fn extent(&self) -> (f32, f32) {
        self.parts()
            .fold((self.width, 0.0), |(right, bottom), part| {
                (right.max(part.x + self.width), bottom.max(part.y + part.to))
            })
    }

    /// How far up from its corner any part of it reaches: a part in the next column can be
    /// higher than the first.
    pub fn highest(&self) -> f32 {
        let tops = self.parts().map(|part| part.y + part.from);
        tops.fold(0.0, f32::min)
    }

    /// Where a place is, from the corner of the box, that is so far from the top of all its
    /// parts together.
    fn place_in_parts(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let part = self.last_part(|part| part.from <= y);
        part.map_or((x, y), |part| (x + part.x, y + part.y))
    }

    /// The reverse of that.
    fn place_in_whole(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let part = self.last_part(|part| part.x <= x + SLACK);
        part.map_or((x, y), |part| (x - part.x, y - part.y))
    }

    /// The last of its parts for which this holds, as it does for all before that. `None` if
    /// it is not divided. Each box out of the flow asks, so it must not go through them all.
    fn last_part(&self, holds: impl Fn(&Slice) -> bool) -> Option<Slice> {
        let slices = &self.columns.as_ref()?.slices;
        let after = slices.partition_point(holds);
        slices.get(after.checked_sub(1)?).copied()
    }

    /// What only boxes in columns and with columns have, to set something there.
    fn in_columns(&mut self) -> &mut InColumns {
        self.columns.get_or_insert_default()
    }

    /// The shape of its border box, or of a table's without the captions, between `edges`,
    /// which are `scale` times as far apart as in CSS pixels. `None` if that is a rectangle.
    pub fn rounded(&self, edges: Edges, scale: f32) -> Option<Rounded> {
        let corners = self.corners.as_ref()?;
        let inset = self.table.as_ref().map_or([0.0; 4], |part| part.inset);
        let size = (
            self.width - inset[LEFT] - inset[RIGHT],
            self.height - inset[TOP] - inset[BOTTOM],
        );
        corners.round(size, edges, scale, [true; 2])
    }

    /// What only tables and their parts have, to set something there.
    fn table_part(&mut self) -> &mut TablePart {
        self.table.get_or_insert_default()
    }
}

/// What only boxes in columns and boxes with columns have.
#[derive(Clone, Debug, Default)]
pub struct InColumns {
    /// Its parts, if it is divided: at least two.
    pub slices: Box<[Slice]>,
    /// Where its columns are, if what is in it is divided.
    pub spread: Option<columns::Spread>,
    pub rules: Option<Rules>,
}

/// What only the boxes of tables and of their parts have.
#[derive(Clone, Debug, Default)]
pub struct TablePart {
    /// How far inside its edges the border and background are: a table has its captions
    /// outside them, and a cell that is painted by itself the borders it shares.
    pub inset: [f32; 4],
    /// How far the borders reach into a table or a cell that shares them. A background
    /// picture starts there, as it does inside of borders of its own.
    pub sharing: [f32; 4],
    /// How wide the borders are that its style gives a table that shares them. One with
    /// round corners cuts what is in it, shared borders too, that far inside, as in Edge.
    pub own_border: [f32; 4],
    /// It is a row, a column or a group of a table, whose background its cells show.
    pub shows_nothing: bool,
    /// Those, for a cell, the lowest first.
    pub behind: Box<[Behind]>,
    /// Those that the cells of a table share.
    pub borders: SharedBorders,
}

/// The background of a part of a table, behind one of its cells.
#[derive(Clone, Debug)]
pub struct Behind {
    pub color: Color,
    pub image: BackgroundImage,
    /// The corner of that part from the cell's, and its size.
    pub corner: (f32, f32),
    pub size: (f32, f32),
}

/// A picture, by the edges of its area from the corner of the border box around
/// it.
#[derive(Clone, Copy, Debug)]
pub struct PlacedPicture {
    pub node: NodeId,
    /// `None` for one that is missing and keeps its space.
    pub image: Option<ImageId>,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// What is behind everything: the root element's background, or the body's when
/// the root has none.
#[derive(Debug)]
pub struct Canvas {
    /// Transparent when neither has one.
    pub color: Color,
    pub image: BackgroundImage,
    /// The root element's box, in [`LayoutTree::boxes`], which the picture is
    /// placed in whichever element it came from. It covers the whole canvas.
    pub root: usize,
}

/// An element that paints on its own. See [`crate::flow::Layer`].
#[derive(Debug)]
pub struct PaintLayer {
    /// Its box; `None` for an inline element, which is on lines.
    pub root: Option<usize>,
    pub context: usize,
    pub z: i32,
    /// See [`crate::flow::Layer::rank`].
    pub rank: usize,
    pub opacity: f32,
}

#[derive(Debug)]
pub struct LayoutTree {
    /// The first box is the page's root box: the viewport.
    pub boxes: Vec<BlockBox>,
    /// In the order of the page. The first is the page's own.
    pub layers: Vec<PaintLayer>,
    pub canvas: Canvas,
    /// The width and height of the page area.
    pub area: (f32, f32),
    /// How far to the right and down the page its contents reach, the margins at its
    /// lower end and anything sticking out of its box included; 0 where the page does
    /// not scroll (`overflow: hidden` on the root element).
    pub reach: [f32; 2],
    /// The boxes that scroll on their own, in the order of `boxes`.
    pub scroll_boxes: Vec<ScrollBox>,
    /// It has more than [`MOST_LINES`]; the end is left out.
    pub is_cut: bool,
}

/// The most lines a page has. How much text is on one goes by the page area, so they are not
/// part of what a page is estimated to take before it is laid out, but for ordinary ones. One
/// takes about 450 bytes.
const MOST_LINES: usize = 500_000;

/// The size of the area the page is laid out in, and how many screen pixels
/// make a CSS pixel, which border widths snap to.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

/// What one layout of a page leaves for the next, which takes over the parts
/// that come out the same: what a resize does not change is not worked out again.
/// A layout with it is the same as one without.
#[derive(Debug, Default)]
pub struct LayoutCache {
    /// The scale it was all made at, as bits.
    scale: u32,
    /// The bars of boxes that take room beside their contents: `extremes`, `widest` and
    /// `collapsed` were made with them.
    beside: scroll_boxes::Beside,
    /// [`Layout::extremes`]. They depend on nothing else but the page and the scale.
    extremes: Vec<(f32, f32)>,
    /// [`Layout::widest`] and [`Layout::collapsed`], the same.
    widest: HashMap<usize, f32>,
    collapsed: table::AllCollapsed,
    /// By [`Paragraph::number`].
    lines: Vec<Option<CachedLines>>,
    #[cfg(test)]
    trial: Trial,
}

/// What tests ask of a layout, and what they learn of it.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
struct Trial {
    /// Lay every box out again instead of taking over [`Layout::kept`].
    keep_nothing: bool,
    /// Lay out again as often as is asked for, whatever [`AGAIN`] says.
    no_limit: bool,
    /// How many boxes and pieces of text the last layout laid out, one that was
    /// laid out again counting again and one taken over not.
    laid_out: usize,
    /// How many the page has.
    on_page: usize,
}

#[cfg(test)]
impl Trial {
    /// Starts to count, and gives how many may be laid out again.
    fn start(&mut self, repeats_left: usize) -> usize {
        self.laid_out = 0;
        self.on_page = repeats_left / AGAIN;
        if self.no_limit {
            usize::MAX
        } else {
            repeats_left
        }
    }

    fn count(&mut self, boxes: usize) {
        self.laid_out += boxes;
        // Work that doubles with every level would never end without the limit.
        assert!(
            self.laid_out <= 1000 * self.on_page,
            "far too much laid out again"
        );
    }
}

impl LayoutCache {
    /// Drops what does not hold for a layout at `scale`.
    fn start(&mut self, flow: &FlowTree, scale: f32, bars: &BoxBars) {
        if self.scale != scale.to_bits() {
            *self = LayoutCache {
                scale: scale.to_bits(),
                #[cfg(test)]
                trial: self.trial,
                ..LayoutCache::default()
            };
        }
        self.lines.resize_with(flow.paragraphs, || None);
        let beside = bars.beside();
        if self.beside != beside {
            self.beside = beside;
            self.extremes = Vec::new();
            self.widest = HashMap::new();
            self.collapsed = table::AllCollapsed::default();
        }
    }
}

/// A paragraph's lines as they were before they got their places on the page.
#[derive(Debug)]
struct CachedLines {
    made_from: MadeFrom,
    lines: Box<[Line]>,
    /// See [`lines::Lines::count`].
    count: usize,
}

/// All that decides the lines of a paragraph without floats beside it, besides
/// the page and the scale. It is compared bit by bit, so that even rounding
/// comes out the same.
#[derive(Debug, PartialEq)]
struct MadeFrom {
    /// The width of the content box, and its height if that is known.
    width: u32,
    height: Option<u32>,
    /// From the content box's left edge to its right one. Rounding can make it
    /// differ from the width.
    room: u32,
    /// The inline blocks in it, each once it is laid out.
    blocks: Box<[Option<CachedBlock>]>,
}

/// An inline block in a paragraph: where it is in the layout tree and its
/// measures, bit by bit.
type CachedBlock = (usize, [u32; 5]);

/// Vertical margins waiting to be placed: they collapse into the largest
/// positive one plus the most negative one.
#[derive(Clone, Copy, Debug, Default)]
struct Margins {
    positive: f32,
    negative: f32,
    /// The largest of the [`crate::style::QuirkyMargins`].
    quirky: f32,
    /// They stand at the top of a cell or the body in quirks mode, where those do not
    /// count.
    drops_quirky: bool,
}

/// A vertical margin.
#[derive(Clone, Copy, Debug, Default)]
struct Margin {
    size: f32,
    quirky: bool,
}

impl Margins {
    fn add(&mut self, margin: Margin) {
        if !margin.quirky {
            self.positive = self.positive.max(margin.size);
            self.negative = self.negative.min(margin.size);
        } else if !self.drops_quirky {
            self.quirky = self.quirky.max(margin.size);
        }
    }

    fn total(self) -> f32 {
        self.positive.max(self.quirky) + self.negative
    }

    /// The same at the bottom of a box that leaves quirky margins out.
    fn total_inside(self, drops_quirky: bool) -> f32 {
        if drops_quirky {
            self.positive + self.negative
        } else {
            self.total()
        }
    }
}

/// A box that was laid out on its own.
#[derive(Clone, Copy, Debug)]
struct Alone {
    index: usize,
    /// Of its border box.
    height: f32,
    /// Where the baselines of its first and its last line are.
    first_baseline: Option<f32>,
    baseline: Option<f32>,
    /// How tall its border box would be if that went by its contents.
    contents: f32,
    cost: Cost,
}

/// What laying a box out on its own counts as toward the limit for the whole
/// page ([`AGAIN`]).
#[derive(Clone, Copy, Debug, Default)]
struct Cost {
    /// The boxes and pieces of text laid out for it, itself included, and again
    /// each time they were laid out again. Those taken over count as if they had
    /// been laid out, so that what the limit allows does not depend on what was
    /// kept.
    boxes: usize,
    /// How many of them [`Layout::repeats_left`] was charged for.
    repeats: usize,
}

impl Cost {
    /// A sum too large to hold stays the largest number, which no page's limit
    /// allows to be laid out again.
    fn add(&mut self, other: Cost) {
        self.boxes = self.boxes.saturating_add(other.boxes);
        self.repeats = self.repeats.saturating_add(other.repeats);
    }
}

/// All that decides how a box laid out on its own comes out, besides the page, the
/// scale and [`Layout::repeats_left`], bit by bit. Where it goes and its margins
/// are not among them, nor how far `position: relative` moves it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Measures {
    /// Of the content box.
    width: u32,
    /// Percentages of a width outside the box.
    padding: [u32; 4],
    /// They can be percentages of a height outside it.
    height: Option<u32>,
    /// Percentages in it are of that height.
    definite: bool,
    /// [`Sizing::finds_height`].
    finds_height: bool,
    /// [`Sizing::passes_on`] and [`Sizing::fills`].
    passes_on: Option<u32>,
    fills: Option<u32>,
    min_height: u32,
    max_height: u32,
}

impl Measures {
    fn new(sizing: &Sizing, width: f32) -> Measures {
        Measures {
            width: width.to_bits(),
            padding: sizing.padding.map(f32::to_bits),
            height: sizing.height.map(f32::to_bits),
            definite: sizing.definite,
            finds_height: sizing.finds_height,
            passes_on: sizing.passes_on.map(f32::to_bits),
            fills: sizing.fills.map(f32::to_bits),
            min_height: sizing.min_height.to_bits(),
            max_height: sizing.max_height.to_bits(),
        }
    }
}

/// How a box came out when it was laid out on its own.
#[derive(Debug)]
struct Kept {
    /// The last time, which its boxes in the layout tree are from.
    last: (Measures, Alone),
    /// At other measures, the latest first. Only what this says is left of them.
    others: Vec<(Measures, Alone)>,
}

impl Kept {
    fn add(&mut self, at: Measures, alone: Alone) {
        let before = std::mem::replace(&mut self.last, (at, alone));
        self.others.retain(|(other, _)| *other != at);
        if before.0 != at {
            self.others.truncate(MOST_KEPT - 2);
            // Most have one, and a page can have very many.
            self.others.reserve_exact(1);
            self.others.insert(0, before);
        }
    }
}

/// At how many measures one box is kept. Blocks in each other that try their
/// largest width first need one more on every level. Past the fourth such level some
/// are laid out again, and each level adds about a fifth more than the one before.
const MOST_KEPT: usize = 4;

/// What [`Layout::known`] finds of a box at some measures.
enum Known {
    Whole(Whole),
    /// It was laid out at other measures since. This is how it came out, but its
    /// boxes in the layout tree are not from then.
    Size(Alone),
}

/// A box whose boxes in the layout tree are those of this layout.
struct Whole(Alone);

/// A box to lay out on its own, and what it is laid out at.
struct Ask<'a> {
    flow: usize,
    sizing: &'a Sizing,
    /// Of its content box.
    width: f32,
    containing: ContainingSize,
    /// Whether the caller itself may ask for it again.
    again: bool,
    /// It was laid out before for the same box around it: all that is laid out in it
    /// now counts toward the limit for the whole page.
    repeats: bool,
}

/// One open block container.
struct Frame {
    box_index: usize,
    /// In the flow tree.
    flow: usize,
    /// The top of the border box, once known. Until then, the box's top margin
    /// is among the margins waiting to be placed.
    top: Option<f32>,
    cleared: Option<Cleared>,
    /// The content box's left edge and width.
    content_left: f32,
    content_width: f32,
    /// The content box's height when it is known before the contents, for
    /// percentages.
    definite_height: Option<f32>,
    /// [`Sizing::passes_on`].
    passes_on: Option<f32>,
    /// Of a body that fills the page area.
    fill: Option<Fill>,
    /// The border and padding above and below the content.
    above: f32,
    below: f32,
    /// The content height `height` asks for, and the limits.
    height: Option<f32>,
    min_height: f32,
    /// The same without what makes it fill the page in quirks mode.
    own_min_height: f32,
    max_height: f32,
    margin_bottom: Margin,
    /// How far the marker of the list item it is in moves it down.
    pushed: f32,
    /// [`Sizing::finds_height`].
    finds_height: bool,
    /// Its padding on the right and at the bottom.
    padding_end: [f32; 2],
    /// Where its contents end, as it holds the last line that a clamp leaves.
    cut: Option<f32>,
}

impl Frame {
    fn clamp(&self, height: f32) -> f32 {
        height.min(self.max_height).max(self.min_height)
    }

    /// What percentages in it are of.
    fn containing(&self) -> ContainingSize {
        (self.content_width, self.definite_height)
    }
}

/// What makes the body as tall as the page area in quirks mode, if its margins are not
/// kept apart from those of what is in it: how tall is only known at its end then.
#[derive(Clone, Copy)]
struct Fill {
    /// Where the margins above it start, and how tall it is with those and the ones below.
    from: f32,
    height: f32,
}

/// Where a box has to start to be below the floats it clears.
#[derive(Clone, Copy)]
enum Cleared {
    /// At least this far down, or lower where its margins take it.
    Below(f32),
    /// Right here, whatever its margins. The floats were still waiting for the
    /// same margins, and no browser then counts those again.
    At(f32),
}

impl Cleared {
    /// Where the box starts that its margins take to `y`.
    fn start(self, y: f32) -> f32 {
        match self {
            Cleared::Below(bottom) => y.max(bottom),
            Cleared::At(bottom) => bottom,
        }
    }
}

/// Where a block that holds its own floats goes, as far as the floats say.
enum Fit {
    /// Here, at this left edge and this wide.
    Here { x: f32, width: f32 },
    /// It does not fit: try again this far down.
    Lower(f32),
}

/// Blocks beside floats may lay out this many times the page again. Past that
/// they stay where they are, even if they grew to lie under a float.
const AGAIN: usize = 16;

/// The width of a containing block, and its height if that is known.
type ContainingSize = (f32, Option<f32>);

/// Where a box out of the flow would stand: from the corner of the box being
/// laid out on its own, and from its parent box once that is finished.
#[derive(Clone, Copy, Debug)]
struct Out {
    flow: usize,
    /// The box around it in the page.
    parent: usize,
    x: f32,
    y: f32,
    /// The room it stands in across and down. None but in a flex container or a grid.
    room: [Space; 2],
}

/// The room along one axis that a box out of the flow would stand in.
#[derive(Clone, Copy, Debug, Default)]
struct Space {
    length: f32,
    /// How much of what the box leaves of it is before the box.
    share: f32,
    /// A box that is longer starts where the room does.
    safe: bool,
}

/// What waits for the top of the box it is in.
#[derive(Clone, Copy)]
enum Waiting {
    /// A float and the edges it goes between.
    Float { flow: usize, left: f32, right: f32 },
    /// Its `y` is from that top. One that would be on a line is at the start of
    /// an empty one, which goes between these edges.
    Out(Out, Option<LineStart>),
    /// A box with nothing in it that is there too.
    Empty(usize),
    /// The marker of the list item that is this box.
    Marker(usize),
}

/// The marker of a list item that has no line yet.
struct Marker {
    /// The list item's box, here and in the flow tree.
    index: usize,
    flow: usize,
    /// How many floats on the left came before the list item. Those move it when
    /// it is beside them; the ones in the item do not.
    floats: usize,
}

#[derive(Clone, Copy)]
struct LineStart {
    left: f32,
    right: f32,
    /// How much of the room `text-align` leaves before it.
    share: f32,
}

/// Where the walk is in one block formatting context.
#[derive(Default)]
struct Flow {
    /// The box of the flow tree this is for and what it is laid out at, if it may
    /// be asked for again.
    asked: Option<(usize, Measures)>,
    /// Of what was laid out in it so far.
    cost: Cost,
    /// [`Ask::repeats`], of it or of a box around it.
    repeats: bool,
    /// The bottom of what was placed last.
    cursor: f32,
    /// Margins after it that are not placed yet.
    pending: Margins,
    /// Where the baselines of the first and the last line are.
    first_baseline: Option<f32>,
    baseline: Option<f32>,
    /// Of the open list items, outermost first.
    markers: Vec<Marker>,
    floats: Floats,
    waiting: Vec<Waiting>,
    /// The sides of the floats among those.
    waiting_floats: Clear,
    /// The last box was empty and moved below floats: its margins do not
    /// collapse with the bottom margin of the box around it.
    after_clearance: bool,
    /// How many more lines [`crate::style::ComputedStyle::clamp`] leaves in it.
    lines_left: Option<usize>,
    /// What is in it, if it is to be divided into columns.
    strip: Option<Box<columns::Strip>>,
}

/// Where a block that holds its own floats goes.
#[derive(Clone, Copy)]
struct Spot {
    flow: usize,
    x: f32,
    y: f32,
    /// Of its border box.
    width: f32,
    /// How tall it came out when it was tried before, if it was. There is room for
    /// that much.
    height: Option<f32>,
}

/// One step of the walk through the flow tree.
#[derive(Clone, Copy)]
enum Walk {
    /// A block box, by its place in the flow tree.
    Open(usize),
    Close,
    /// The same for one that holds its own floats.
    OpenAlone(Spot),
    CloseAlone(Spot),
    /// A paragraph, by its box and its place there: its inline blocks and floats
    /// first.
    Paragraph(usize, usize),
    /// The paragraph's lines, once those are laid out.
    Lines(usize, usize),
    /// An inline block or a float on its own.
    OpenShrunk(usize),
    CloseShrunk(usize),
    /// A float between blocks, once it is laid out.
    Float(usize),
    Out(usize),
    Flex(flex::Step),
    /// The next step of the innermost grid.
    Grid(grid::Step),
    Table(table::Step),
}

/// The root element and the `<body>` that is its child, if any.
pub fn root_and_body(document: &Document) -> (Option<NodeId>, Option<NodeId>) {
    let root = document
        .nodes
        .children(document.root)
        .find(|&id| document.element(id).is_some());
    let body = root.and_then(|root| {
        document.nodes.children(root).find(|&id| {
            document
                .element(id)
                .is_some_and(|e| e.is(Namespace::Html, "body"))
        })
    });
    (root, body)
}

/// The first of the root element and the body that `has` something the whole page then
/// takes from it. Only an HTML page has a body.
fn first_of_page(
    document: &Document,
    styles: &Styles,
    has: &dyn Fn(&ComputedStyle) -> bool,
) -> Option<NodeId> {
    let (root, body) = root_and_body(document);
    let root_element = root.and_then(|root| document.element(root));
    let html = root_element.is_some_and(|e| e.is(Namespace::Html, "html"));
    let shown = [root, body.filter(|_| html)].into_iter().flatten();
    shown
        .filter_map(|id| Some((id, styles.of(id)?)))
        .find(|(_, style)| style.display != Display::None && has(style))
        .map(|(id, _)| id)
}

/// What the page area does with what reaches out of it across and down: it hides that,
/// always has a scrollbar, or has one when it is needed. With it comes the element that
/// says so, if one does.
pub fn page_overflow(document: &Document, styles: &Styles) -> (Option<NodeId>, [Overflow; 2]) {
    let says = |style: &ComputedStyle| style.overflow != [Overflow::Visible; 2];
    let of = first_of_page(document, styles, &says);
    let written = of.and_then(|id| styles.of(id)).map(|style| style.overflow);
    let overflow = written.unwrap_or([Overflow::Auto; 2]).map(|way| match way {
        Overflow::Visible => Overflow::Auto,
        Overflow::Clip => Overflow::Hidden,
        other => other,
    });
    (of, overflow)
}

/// A layout of a page that is under way.
impl Layout {
    /// `cache` is what the last layout of the page left.
    pub fn new(
        document: &Document,
        styles: Arc<Styles>,
        flow: Arc<FlowTree>,
        fonts: &Fonts,
        (area, bars): (Area, BoxBars),
        mut cache: LayoutCache,
    ) -> Layout {
        cache.start(&flow, area.scale, &bars);
        let no_border = Border {
            width: 0.0,
            style: crate::style::BorderStyle::None,
            color: Color::BLACK,
        };
        // The canvas takes the root's background, or the body's: the element it
        // came from then paints none of its own. The page area takes `overflow` the
        // same way.
        let (root, body) = root_and_body(document);
        let background = first_of_page(document, &styles, &|style| {
            style.background.a != 0 || style.background_image.image.is_some()
        });
        let (overflow_of, overflow) = page_overflow(document, &styles);
        let contents = flow.boxes.iter().flat_map(|holder| &holder.contents);
        let chunks = contents.map(|content| match content {
            Content::Lines(paragraph) => paragraph.chunks.len(),
            Content::Block(_) | Content::Float(_) | Content::Out(_) => 0,
        });
        let chunks: usize = chunks.sum();
        // Growing means copying, and every box of the page has one here.
        let mut boxes = Vec::with_capacity(flow.boxes.len());
        boxes.push(BlockBox {
            node: document.root,
            pseudo: None,
            parent: 0,
            x: 0.0,
            y: 0.0,
            width: area.width,
            height: 0.0,
            border: [no_border; 4],
            corners: None,
            background: Color::TRANSPARENT,
            background_image: BackgroundImage::NONE,
            picture: None,
            mark: None,
            visible: true,
            clips: false,
            fixed: false,
            floats: false,
            item: false,
            table: None,
            columns: None,
            layer: Some(0),
            inside: None,
            children: Vec::new(),
            lines: Vec::new(),
        });
        let repeats_left = AGAIN * (flow.boxes.len() + chunks);
        #[cfg(test)]
        let repeats_left = cache.trial.start(repeats_left);
        // Nothing needs its widths measured first, or the last layout did that.
        let measured = !flow.has_shrunk_boxes || !cache.extremes.is_empty();
        let mut steps = Vec::new();
        push_contents(&mut steps, &flow, 0);
        Layout {
            stage: if measured {
                Stage::Flow
            } else {
                Stage::Measure(flow.boxes.len())
            },
            steps,
            boxes,
            alone: vec![true],
            shifts: vec![(0.0, 0.0)],
            frames: vec![Frame {
                box_index: 0,
                flow: 0,
                top: Some(0.0),
                cleared: None,
                content_left: 0.0,
                content_width: area.width,
                definite_height: Some(area.height),
                passes_on: None,
                fill: None,
                above: 0.0,
                below: 0.0,
                height: None,
                min_height: 0.0,
                own_min_height: 0.0,
                max_height: f32::INFINITY,
                margin_bottom: Margin::default(),
                pushed: 0.0,
                finds_height: false,
                padding_end: [0.0; 2],
                cut: None,
            }],
            flow: Flow::default(),
            outer: Vec::new(),
            flexes: Vec::new(),
            grids: Vec::new(),
            grid_areas: HashMap::new(),
            tables: Vec::new(),
            box_of: vec![None; flow.boxes.len()],
            shrunk: if flow.has_shrunk_boxes {
                vec![None; flow.boxes.len()]
            } else {
                Vec::new()
            },
            extremes: if measured {
                cache.extremes
            } else {
                vec![(0.0, 0.0); flow.boxes.len()]
            },
            widest: cache.widest,
            collapsed: cache.collapsed,
            line_counts: vec![0; cache.lines.len()],
            lines_made: 0,
            is_cut: false,
            cached_lines: cache.lines,
            kept: HashMap::with_hasher(Quick::new()),
            outs: Vec::new(),
            out_of: HashMap::with_hasher(Quick::new()),
            centred: HashMap::with_hasher(Quick::new()),
            inline_areas: HashMap::new(),
            repeats_left,
            #[cfg(test)]
            trial: cache.trial,
            tree: flow,
            styles,
            initial: ComputedStyle::initial(),
            fonts: fonts.clone(),
            area,
            root,
            body,
            quirks: document.in_quirks_mode(),
            quirky_lines: document.has_quirky_lines(),
            propagated: background,
            overflow_of,
            overflow,
            bars,
            scrolling: Vec::new(),
            in_flow: HashMap::with_hasher(Quick::new()),
            tracks_end: None,
            with_columns: None,
        }
    }

    /// Lays out as far as the pace allows. A paragraph is laid out in one go.
    pub fn run(&mut self, pace: &mut Pace) -> Progress {
        loop {
            match self.stage {
                Stage::Measure(left) => {
                    let Some(flow) = left.checked_sub(1) else {
                        self.stage = Stage::Flow;
                        continue;
                    };
                    if pace.ends_before_long_step() {
                        return Progress::More;
                    }
                    self.measure(flow);
                    self.stage = Stage::Measure(flow);
                }
                Stage::Flow => {
                    if self.walk(pace) == Progress::More {
                        return Progress::More;
                    }
                    self.close_alone();
                    self.finish(0, 0);
                    self.stage = Stage::NextOut(0);
                }
                Stage::NextOut(at) => {
                    let Some(&out) = self.outs.get(at) else {
                        return Progress::Done;
                    };
                    if pace.ends_before_long_step() {
                        return Progress::More;
                    }
                    self.stage = match self.open_out_of_the_flow(out) {
                        Some(open) => Stage::Out(at, open),
                        None => Stage::NextOut(at + 1),
                    };
                }
                Stage::Out(at, open) => {
                    if self.walk(pace) == Progress::More {
                        return Progress::More;
                    }
                    self.close_out_of_the_flow(&open);
                    self.stage = Stage::NextOut(at + 1);
                }
            }
        }
    }

    /// Moves the boxes that have a `transform` from where they are laid out, each with all
    /// that is in it. Nothing else goes by that, but for how far the page and boxes scroll:
    /// to both places, so the shift is noted.
    fn transform(&mut self) {
        for layer in &self.tree.layers {
            let style = layer.source.style(&self.styles);
            let style = style.filter(|style| style.is_moved_box());
            let Some(moves) = style.and_then(|style| style.moves.as_ref()) else {
                continue;
            };
            let index = layer.flow.and_then(|flow| self.box_at(flow));
            if let Some(block) = index.and_then(|index| self.boxes.get_mut(index)) {
                let [right, down] = moves.of([block.width, block.height]);
                (block.x, block.y) = (block.x + right, block.y + down);
                if let Some(shift) = index.and_then(|index| self.shifts.get_mut(index)) {
                    *shift = (shift.0 + right, shift.1 + down);
                }
            }
        }
    }

    /// The layout once it is done, and what it leaves for the next.
    pub fn into_tree(mut self) -> (LayoutTree, Needed, LayoutCache) {
        self.transform();
        let scrolling = self.take_scrolling();
        let layers = self.tree.layers.iter().enumerate().map(|(index, layer)| {
            PaintLayer {
                // The page's own layer is the page's root box.
                root: if index == 0 {
                    Some(0)
                } else {
                    layer.flow.and_then(|flow| self.box_at(flow))
                },
                context: layer.context,
                z: layer.z,
                rank: layer.rank,
                opacity: layer.opacity,
            }
        });
        let layers = layers.collect();
        let is_root = |block: &BlockBox| Some(block.node) == self.root && block.pseudo.is_none();
        let background = self.propagated.and_then(|id| self.styles.of(id));
        let background = background.unwrap_or(&self.initial);
        let canvas = Canvas {
            color: background.background,
            image: background.background_image.clone(),
            root: self.boxes.iter().position(is_root).unwrap_or(0),
        };
        let mut tree = LayoutTree {
            layers,
            boxes: self.boxes,
            canvas,
            area: (self.area.width, self.area.height),
            reach: [0.0; 2],
            scroll_boxes: Vec::new(),
            is_cut: self.is_cut,
        };
        let beside = self.bars.beside();
        let (reach, needed) = scroll_boxes::settle(&mut tree, scrolling, self.bars);
        for ((of_tree, reach), overflow) in tree.reach.iter_mut().zip(reach).zip(self.overflow) {
            if overflow != Overflow::Hidden {
                *of_tree = reach;
            }
        }
        let cache = LayoutCache {
            scale: self.area.scale.to_bits(),
            beside,
            extremes: self.extremes,
            widest: self.widest,
            collapsed: self.collapsed,
            lines: self.cached_lines,
            #[cfg(test)]
            trial: self.trial,
        };
        (tree, needed, cache)
    }
}

/// Moves `furthest`, which each plane has, out to the furthest right and lowest edges of any
/// box or line on it, as far as nothing on it cuts them.
fn reach(tree: &LayoutTree, places: &[Place], furthest: &mut [[f32; 2]]) {
    let boxes = tree.boxes.iter().enumerate().zip(places);
    let mut add = |plane: Plane, right: f32, bottom: f32, clip: Option<Clip>| {
        let Some(furthest) = furthest.get_mut(plane.index()) else {
            return;
        };
        let corner = match clip {
            // Nothing in it shows.
            Some(clip) if clip.bottom <= clip.top || clip.right <= clip.left => return,
            Some(clip) => [right.min(clip.right), bottom.min(clip.bottom)],
            None => [right, bottom],
        };
        for (furthest, edge) in furthest.iter_mut().zip(corner) {
            if edge.is_finite() {
                *furthest = furthest.max(edge);
            }
        }
    };
    for ((index, block), place) in boxes {
        // One that takes no room is no reason to scroll.
        if block.width > 0.0 && block.height > 0.0 {
            let (right, bottom) = block.extent();
            add(
                place.plane,
                place.left + right,
                place.top + bottom,
                place.clip,
            );
        }
        for line in &block.lines {
            let (right, height) = line_reach(line);
            add(
                tree.inner_plane(index, place.plane),
                place.left + line.x + right,
                place.top + line.y + height,
                place.inner_clip,
            );
        }
    }
}

/// How far what is on a line reaches from its corner.
fn line_reach(line: &Line) -> (f32, f32) {
    let (mut right, mut height) = (0.0_f32, line.height);
    for piece in line.pieces.iter() {
        match piece {
            // Elements on a line can reach further down than it does.
            Piece::Inline(shape) if shape.width > 0.0 => {
                right = right.max(shape.x + shape.width);
                height = height.max(shape.y + shape.height);
            }
            Piece::Text(text) => right = right.max(text.x + text.width),
            Piece::Block { end, .. } => right = right.max(*end),
            Piece::Inline(_) => {}
        }
    }
    (right, height)
}

/// How far `position: relative` moves a box from its place in the flow, in a
/// containing block `width` wide and, if that is known, `height` tall.
pub fn relative_offset(style: &ComputedStyle, width: f32, height: Option<f32>) -> (f32, f32) {
    if style.position != Position::Relative {
        return (0.0, 0.0);
    }
    let along = |before: usize, after: usize, of: Option<f32>| {
        let back = || style.offset[after].definite(of).map(|by| -by);
        style.offset[before].definite(of).or_else(back)
    };
    (
        along(LEFT, RIGHT, Some(width)).unwrap_or(0.0),
        along(TOP, BOTTOM, height).unwrap_or(0.0),
    )
}

/// A border width as drawn: a whole number of screen pixels, and at least
/// one when the width is not zero.
fn snap_border(width: f32, scale: f32) -> f32 {
    if width <= 0.0 {
        0.0
    } else if width * scale < 1.0 {
        1.0 / scale
    } else {
        (width * scale + 0.001).floor() / scale
    }
}

/// The borders as drawn, by side.
pub fn snapped_borders(style: &ComputedStyle, scale: f32) -> [Border; 4] {
    style.border.map(|side| Border {
        width: snap_border(side.width, scale),
        ..side
    })
}

/// A size limit in CSS pixels: `None` for `auto` or `none`.
fn limit(size: &Size, of: Option<f32>) -> Option<f32> {
    size.definite(of).filter(|v| v.is_finite())
}

/// A box's edges, and the sizes asked for its content box.
#[derive(Clone)]
struct Sizing {
    border: [Border; 4],
    padding: [f32; 4],
    /// What its scrollbars take of its right and bottom sides, by the way they scroll.
    bars: [f32; 2],
    /// The borders, the padding and any scrollbar on the left and right together.
    horizontal: f32,
    width: Option<f32>,
    min_width: f32,
    max_width: f32,
    height: Option<f32>,
    /// Percentages in it are of that height. An item can be made as tall as this
    /// and still count as one that is as tall as its contents.
    definite: bool,
    /// A cell that is laid out to see how tall it is, before it gets its height. As the
    /// standard for tables has it, what scrolls in it says nothing about that if it is a
    /// part of that height itself.
    finds_height: bool,
    /// The height that percentages in it are of in quirks mode when it has none of its
    /// own: that of a box around it.
    passes_on: Option<f32>,
    /// How tall the page area makes its contents in quirks mode: the root element and
    /// the body.
    fills: Option<f32>,
    min_height: f32,
    max_height: f32,
}

impl Sizing {
    /// Takes over the padding on the left and right.
    fn take_sides(&mut self, other: &Sizing) {
        for side in [LEFT, RIGHT] {
            self.padding[side] = other.padding[side];
        }
        self.horizontal = other.horizontal;
    }

    /// Percentages are of the containing block's width, or of its height, where
    /// those are known. Elsewhere they are of 0 in a minimum and an edge, and make
    /// any other size `auto`. `shared` is what the
    /// borders take that a table shares with its cells, and `bars` how wide the scrollbars
    /// are that it has.
    fn of(
        style: &ComputedStyle,
        containing: Option<f32>,
        containing_height: Option<f32>,
        scale: f32,
        shared: Option<&[f32; 4]>,
        mut bars: [f32; 2],
    ) -> Sizing {
        let mut border = snapped_borders(style, scale);
        let mut padding = style
            .padding
            .each_ref()
            .map(|p| p.resolve(containing.unwrap_or(0.0)).max(0.0));
        if let Some(shared) = shared {
            for side in [TOP, RIGHT, BOTTOM, LEFT] {
                border[side].width = 0.0;
                // Only cells have padding then.
                let own = if style.display.is_table() {
                    0.0
                } else {
                    padding[side]
                };
                padding[side] = own + shared[side];
            }
        }
        let edge = |side: usize| border[side].width + padding[side];
        let horizontal = edge(LEFT) + edge(RIGHT);
        // `box-sizing: border-box` sizes include the border and padding.
        let (less_width, less_height) = match style.box_sizing {
            BoxSizing::ContentBox => (0.0, 0.0),
            BoxSizing::BorderBox => (horizontal, edge(TOP) + edge(BOTTOM)),
        };
        let most = |size: &Size, of: Option<f32>, less: f32| {
            limit(size, of).map(|length| (length - less).max(0.0))
        };
        let own_width = most(&style.width, containing, less_width);
        let own_height = most(&style.height, containing_height, less_height);
        // A bar takes its room from the contents, and no more than they have.
        for (way, size) in [(DOWN, own_width), (ACROSS, own_height)] {
            bars[way] = size.map_or(bars[way], |size| size.min(bars[way]));
        }
        let (less_width, less_height) = (less_width + bars[DOWN], less_height + bars[ACROSS]);
        let horizontal = horizontal + bars[DOWN];
        let least = |size: &Size, of: Option<f32>, less: f32| {
            (size.resolve(of.unwrap_or(0.0)) - less).max(0.0)
        };
        Sizing {
            border,
            padding,
            bars,
            horizontal,
            width: most(&style.width, containing, less_width),
            min_width: least(&style.min_width, containing, less_width),
            max_width: most(&style.max_width, containing, less_width).unwrap_or(f32::INFINITY),
            height: most(&style.height, containing_height, less_height),
            definite: true,
            finds_height: false,
            passes_on: None,
            fills: None,
            min_height: least(&style.min_height, containing_height, less_height),
            max_height: most(&style.max_height, containing_height, less_height)
                .unwrap_or(f32::INFINITY),
        }
    }

    /// Sets the size of a box that shows a picture (CSS 2 sections 10.3.2, 10.4
    /// and 10.6.2): what the page leaves open follows from the picture's own size
    /// and shape.
    fn fit(&mut self, picture: &Picture) {
        let (own_width, own_height) = (picture.width, picture.height);
        if !picture.has_shape() {
            self.width = Some(self.clamp_width(self.width.unwrap_or(own_width)));
            self.height = Some(self.clamp_height(self.height.unwrap_or(own_height)));
            return;
        }
        let ratio = own_width / own_height;
        let (width, height) = match (self.width, self.height) {
            (Some(width), Some(height)) => (width, height),
            (Some(width), None) => (width, self.clamp_width(width) / ratio),
            (None, Some(height)) => (self.clamp_height(height) * ratio, height),
            (None, None) => self.fit_limits(own_width, own_height),
        };
        self.width = Some(self.clamp_width(width));
        self.height = Some(self.clamp_height(height));
    }

    /// CSS 2's table of what to do when the picture's own size is past a limit.
    fn fit_limits(&self, width: f32, height: f32) -> (f32, f32) {
        if width <= 0.0 || height <= 0.0 {
            return (self.clamp_width(width), self.clamp_height(height));
        }
        let (min_width, min_height) = (self.min_width, self.min_height);
        let (max_width, max_height) = (
            self.max_width.max(min_width),
            self.max_height.max(min_height),
        );
        let high = |of_width: f32| of_width * height / width;
        let wide = |of_height: f32| of_height * width / height;
        let (over_width, over_height) = (width > max_width, height > max_height);
        let (under_width, under_height) = (width < min_width, height < min_height);
        match (over_width, over_height, under_width, under_height) {
            (true, true, ..) if high(max_width) <= max_height => {
                (max_width, high(max_width).max(min_height))
            }
            (true, true, ..) => (wide(max_height).max(min_width), max_height),
            (.., true, true) if high(min_width) >= min_height => {
                (min_width, high(min_width).min(max_height))
            }
            (.., true, true) => (wide(min_height).min(max_width), min_height),
            (true, _, _, true) => (max_width, min_height),
            (_, true, true, _) => (min_width, max_height),
            (true, ..) => (max_width, high(max_width).max(min_height)),
            (_, true, ..) => (wide(max_height).max(min_width), max_height),
            (_, _, true, _) => (min_width, high(min_width).min(max_height)),
            (.., true) => (wide(min_height).min(max_width), min_height),
            _ => (width, height),
        }
    }

    /// The border, padding and scrollbar on one side.
    fn edge(&self, side: usize) -> f32 {
        let bar = match side {
            RIGHT => self.bars[DOWN],
            BOTTOM => self.bars[ACROSS],
            _ => 0.0,
        };
        self.border[side].width + self.padding[side] + bar
    }

    fn clamp_width(&self, width: f32) -> f32 {
        width.min(self.max_width).max(self.min_width)
    }

    fn clamp_height(&self, height: f32) -> f32 {
        height.min(self.max_height).max(self.min_height)
    }
}

/// How far a layout is.
#[derive(Clone, Copy)]
enum Stage {
    /// So many boxes are not measured yet: the first ones, as those in a box come
    /// after it.
    Measure(usize),
    /// Laying out what is in the flow.
    Flow,
    /// The next box out of the flow, by its place in [`Layout::outs`].
    NextOut(usize),
    /// What is in it.
    Out(usize, OpenOut),
}

/// A box out of the flow that is being laid out.
#[derive(Clone, Copy)]
struct OpenOut {
    /// In [`Layout::boxes`].
    index: usize,
    /// The box it goes in, and the corner there of the area it is sized by.
    parent: usize,
    corner: (f32, f32),
    across: Along,
    down: Along,
    /// The first box and the first box out of the flow that are laid out with it.
    first: usize,
    outs: usize,
}

/// The state of a layout of a page.
pub struct Layout {
    stage: Stage,
    /// What is still to do of the walk through the box being laid out on its own.
    steps: Vec<Walk>,
    /// Each box of the flow tree gets its place when it is first laid out and keeps
    /// it when it is laid out again. As every time goes through the same boxes,
    /// they are in the same order as if each was laid out once.
    boxes: Vec<BlockBox>,
    /// For each box, whether it is laid out on its own: positions in it are from
    /// its corner.
    alone: Vec<bool>,
    /// How far `position: relative` moves each box, with the inline elements
    /// around it.
    shifts: Vec<(f32, f32)>,
    frames: Vec<Frame>,
    flow: Flow,
    /// The flows around the boxes being laid out on their own.
    outer: Vec<Flow>,
    /// The flex containers being laid out, outermost first.
    flexes: Vec<flex::Flex>,
    /// The same for grids.
    grids: Vec<grid::Grid>,
    /// Those that a box out of the flow says its place in, by their place in the flow
    /// tree.
    grid_areas: HashMap<usize, grid::Areas>,
    /// The same for tables.
    tables: Vec<table::Table>,
    /// Each box of the flow tree in `boxes`.
    box_of: Vec<Option<usize>>,
    /// The inline blocks and floats laid out so far, by their place in the flow
    /// tree.
    shrunk: Vec<Option<InlineBlock>>,
    /// For each box of the flow tree, how wide its contents have to be and how
    /// wide they are on lines that never wrap. Only worked out for a page with
    /// boxes that are as wide as their contents.
    extremes: Vec<(f32, f32)>,
    /// How wide a table is that has all the room it asks for, if that is more than
    /// `extremes` says: what it is in does not count the percentages in it.
    widest: HashMap<usize, f32>,
    /// The borders of tables whose cells share them.
    collapsed: table::AllCollapsed,
    /// [`LayoutCache::lines`].
    cached_lines: Vec<Option<CachedLines>>,
    /// What the lines of each paragraph count, and all of them ([`lines::Lines::count`]).
    line_counts: Vec<usize>,
    lines_made: usize,
    is_cut: bool,
    /// How boxes laid out on their own came out, by their place in the flow tree.
    ///
    /// - A box is kept if it may be asked for again: its caller says so
    ///   ([`Ask::again`]), or a box around it may be
    ///   ([`Layout::may_be_asked_for_again`]). One with nothing in it is not, as it
    ///   is as quickly laid out again.
    /// - What is kept is right for the same [`Measures`], and only while
    ///   [`Layout::repeats_left`] covers what it took.
    /// - The boxes in the layout tree are from the last time a box was laid out.
    ///   Of the times before only the size is kept ([`Known`]). So a caller that
    ///   tries several measures has to ask for the one it settles on last.
    /// - Whoever may ask for a box again drops all that is kept once it has settled
    ///   on where the box goes and nothing around it may be asked for again
    ///   ([`Layout::drop_kept`]). Nothing is kept from one layout of the page to
    ///   the next.
    ///
    /// Boxed, as growing means copying.
    kept: HashMap<usize, Box<Kept>, Quick>,
    /// Boxes out of the flow found so far.
    outs: Vec<Out>,
    /// Those that may be found again in `outs`, by their place in the flow tree.
    /// Kept and dropped as `kept` is.
    out_of: HashMap<usize, usize, Quick>,
    /// How far down the contents of a control are, by its place in `boxes`.
    /// [`Layout::finish`] moves them, as it sees each once.
    centred: HashMap<usize, f32, Quick>,
    /// The padding box of each positioned inline element, by its layer: the
    /// box it is in, and its left, top, right and bottom edges there.
    inline_areas: HashMap<usize, (usize, [f32; 4])>,
    /// How many boxes and pieces of text may still be laid out again. Nested blocks
    /// beside floats could otherwise take twice as long at every level.
    repeats_left: usize,
    #[cfg(test)]
    trial: Trial,
    tree: Arc<FlowTree>,
    styles: Arc<Styles>,
    initial: ComputedStyle,
    fonts: Fonts,
    area: Area,
    root: Option<NodeId>,
    body: Option<NodeId>,
    /// The page is in quirks mode.
    quirks: bool,
    /// [`Setup::quirky`].
    quirky_lines: bool,
    /// The element whose background the canvas took.
    propagated: Option<NodeId>,
    /// The element whose `overflow` the page area took, and what that makes of it.
    overflow_of: Option<NodeId>,
    overflow: [Overflow; 2],
    /// The scrollbars of boxes, which take room beside their contents.
    bars: BoxBars,
    /// The boxes laid out so far that scroll on their own, by their place in the flow tree
    /// and in the order of `boxes`.
    scrolling: Vec<usize>,
    /// Of each of those, by its place in `boxes`, what in it is in the flow.
    in_flow: HashMap<usize, scroll_boxes::InFlow, Quick>,
    /// Where the tracks of the grid that was laid out last end, until its box is closed.
    tracks_end: Option<[f32; 2]>,
    /// How many boxes of the page have columns, once that is known.
    with_columns: Option<usize>,
}

/// What floats leave of a paragraph's block container.
struct Beside<'a> {
    floats: Floats,
    float_box: &'a dyn Fn(usize) -> Option<FloatBox>,
    /// The content box's edges, and the paragraph's top.
    left: f32,
    right: f32,
    top: f32,
    /// The floats placed, by their boxes.
    placed: Vec<(usize, (f32, f32))>,
}

impl Room for Beside<'_> {
    fn between(&self, y: f32, height: f32) -> (f32, f32) {
        let y = self.top + y;
        let (from, to) = self.floats.between(self.left, self.right, y, height);
        (from - self.left, to - self.left)
    }

    fn closed(&self, y: f32, height: f32) -> bool {
        let y = self.top + y;
        self.floats.closed(self.left, self.right, y, height)
    }

    fn next(&self, y: f32) -> Option<f32> {
        // Rounding may not get any further down.
        let next = self.floats.next(self.top + y)? - self.top;
        (next > y).then_some(next)
    }

    fn starts(&self, flow: usize, y: f32) -> bool {
        let float = (self.float_box)(flow);
        float.is_none_or(|float| self.floats.highest(float.clear) <= self.top + y)
    }

    fn below(&self, clear: Clear) -> f32 {
        self.floats.bottom(clear) - self.top
    }

    fn float(&mut self, flow: usize, y: f32) {
        if let Some(float) = (self.float_box)(flow) {
            let y = self.top + y;
            let corner = self.floats.add(&float, self.left, self.right, y);
            self.placed.push((float.index, corner));
        }
    }
}

impl Layout {
    /// Goes on laying out what is in the box that is open, as far as the pace
    /// allows.
    fn walk(&mut self, pace: &mut Pace) -> Progress {
        let mut walk = std::mem::take(&mut self.steps);
        let tree = Arc::clone(&self.tree);
        while !walk.is_empty() {
            if pace.ends_before_long_step() {
                self.steps = walk;
                return Progress::More;
            }
            let Some(step) = walk.pop() else {
                break;
            };
            match step {
                Walk::Open(flow) => self.open_block(flow, &mut walk),
                Walk::Close => self.close_block(),
                Walk::OpenAlone(spot) => self.open_beside(spot, &mut walk),
                Walk::CloseAlone(spot) => {
                    if let Some(alone) = self.close_alone() {
                        self.end_beside(spot, alone, &mut walk);
                    }
                }
                Walk::Paragraph(flow, at) => {
                    walk.push(Walk::Lines(flow, at));
                    let tokens = paragraph(&tree, flow, at).map_or(&[][..], |p| &p.tokens);
                    walk.extend(tokens.iter().rev().filter_map(|token| match token {
                        Token::InlineBlock { flow, .. } | Token::Float(flow) => {
                            Some(Walk::OpenShrunk(*flow))
                        }
                        _ => None,
                    }));
                }
                Walk::Lines(flow, at) => {
                    if let Some(paragraph) = paragraph(&tree, flow, at) {
                        self.add_lines(paragraph, &walk);
                    }
                }
                Walk::OpenShrunk(flow) => self.open_shrunk(flow, &mut walk),
                Walk::CloseShrunk(flow) => {
                    if let Some(alone) = self.close_alone() {
                        self.end_shrunk(flow, alone);
                    }
                }
                Walk::Float(flow) => {
                    if let Some(frame) = self.frames.last() {
                        self.wait(Waiting::Float {
                            flow,
                            left: frame.content_left,
                            right: frame.content_left + frame.content_width,
                        });
                    }
                }
                Walk::Out(flow) => self.add_out(flow),
                Walk::Flex(step) => self.flex_step(step, &mut walk),
                Walk::Grid(step) => self.grid_step(step, &mut walk),
                Walk::Table(step) => self.table_step(step, &mut walk),
            }
        }
        Progress::Done
    }

    /// Counts boxes and pieces of text that are laid out.
    fn count(&mut self, boxes: usize) {
        self.flow.cost.add(Cost { boxes, repeats: 0 });
        if self.flow.repeats {
            self.repeats_left = self.repeats_left.saturating_sub(boxes);
        }
        #[cfg(test)]
        self.trial.count(boxes);
    }

    fn style(&self, flow: usize) -> &ComputedStyle {
        self.tree
            .boxes
            .get(flow)
            .and_then(|holder| holder.source.style(&self.styles))
            .unwrap_or(&self.initial)
    }

    /// The picture a box of the flow tree shows.
    fn picture(&self, flow: usize) -> Option<&Picture> {
        self.tree.boxes.get(flow)?.picture.as_ref()
    }

    /// The size of a box of the flow tree that stands for a control.
    fn own(&self, flow: usize) -> Option<&OwnSize> {
        self.tree.boxes.get(flow)?.own.as_ref()
    }

    /// Whether a box of the flow tree stands on its line even when it cuts it.
    fn keeps_baseline(&self, flow: usize) -> bool {
        let holder = self.tree.boxes.get(flow);
        holder.is_some_and(|holder| holder.keeps_baseline)
    }

    /// The edges and sizes of a box of the flow tree in a containing block of
    /// this size, as far as that is known.
    fn sizing(&self, flow: usize, width: Option<f32>, height: Option<f32>) -> Sizing {
        let mut sizing = self.plain_sizing(flow, width, height);
        if let Some(picture) = self.picture(flow) {
            sizing.fit(picture);
        }
        if let Some(own) = self.own(flow) {
            if let (Some(width), Some(ratio)) = (own.width, own.ratio) {
                sizing.fit(&Picture {
                    image: None,
                    width,
                    height: width / ratio,
                });
            }
            sizing.width = sizing.width.or(own.width);
            let resolve = |height: OwnHeight| {
                let style = self.style(flow);
                let line = lines::one_line(&self.fonts, style, self.area.scale);
                height.resolve(line, style.font_size)
            };
            sizing.height = sizing.height.or(own.height.map(resolve));
        }
        sizing
    }

    /// The same without what a picture or a control adds to it.
    fn plain_sizing(&self, flow: usize, width: Option<f32>, height: Option<f32>) -> Sizing {
        let shared = self.collapsed.edges.get(&flow);
        let style = self.style(flow);
        let bars = self.bar_room(flow);
        let mut sizing = Sizing::of(style, width, height, self.area.scale, shared, bars);
        let content = style.box_sizing == BoxSizing::ContentBox;
        if self.quirks && content && style.display == Display::Cell {
            // The height of a cell is of its border box in quirks mode.
            let edges = sizing.edge(TOP) + sizing.edge(BOTTOM);
            sizing.height = sizing.height.map(|height| (height - edges).max(0.0));
        }
        sizing.passes_on = height.filter(|_| self.passes_on(style, &sizing));
        if self.is_table(flow) {
            // It is never narrower than what is in it.
            let (least, _) = self.extremes.get(flow).copied().unwrap_or_default();
            sizing.min_width = sizing.min_width.max(least);
        }
        sizing
    }

    /// Whether percentages in a box of this size are of the height of the box around it.
    fn passes_on(&self, style: &ComputedStyle, sizing: &Sizing) -> bool {
        self.quirks && sizing.height.is_none() && passes_height_on(style)
    }

    /// The same for a box in this one. In quirks mode its percentages of a height can be
    /// of a box further out, and the page area can be its least height.
    fn sizing_in(&self, flow: usize, parent: &Frame, height: Option<f32>) -> Sizing {
        let style = self.style(flow);
        let around = height.or(parent.passes_on);
        // The standard has only a `height` look past boxes without one.
        let known = if style.height.has_percentage() {
            around
        } else {
            height
        };
        let mut sizing = self.sizing(flow, Some(parent.content_width), known);
        // What is of the height of a cell is right in it.
        let in_cell = self.style(parent.flow).display == Display::Cell;
        sizing.passes_on = around.filter(|_| !in_cell && self.passes_on(style, &sizing));
        if self.fills_page(flow)
            && sizing.height.is_none()
            && let Some(height) = around
        {
            let margins =
                [TOP, BOTTOM].map(|side| style.margin[side].resolve(parent.content_width));
            let edges = sizing.edge(TOP) + sizing.edge(BOTTOM);
            let fill = height - margins[0] - margins[1] - edges;
            let fill = sizing.clamp_height(fill.max(0.0));
            (sizing.fills, sizing.passes_on) = (Some(fill), None);
        }
        sizing
    }

    /// Whether this is the root element or the body and as tall as the page area in quirks
    /// mode, unless it has a height.
    fn fills_page(&self, flow: usize) -> bool {
        let Some(source) = self.tree.boxes.get(flow).map(|holder| holder.source) else {
            return false;
        };
        let style = self.style(flow);
        self.quirks
            && source.pseudo.is_none()
            && (self.root == Some(source.node) || self.body == Some(source.node))
            && style.float == Float::None
            && !style.position.out_of_flow()
            && !style.display.is_table()
            && style.display.as_block() == style.display
    }

    /// [`Layout::sizing`] of a block in the flow. One that stands for a control is only
    /// as wide as it needs to be.
    fn block_sizing(&self, flow: usize, (width, height): ContainingSize) -> Sizing {
        self.shrink_block(flow, width, self.sizing(flow, Some(width), height))
    }

    /// Makes a block without a width only as wide as it needs to be, if it is one of those.
    fn shrink_block(&self, flow: usize, width: f32, mut sizing: Sizing) -> Sizing {
        if sizing.width.is_none() && (self.aligned(flow).is_some() || self.own(flow).is_some()) {
            sizing.width = Some(self.shrink_in(flow, &sizing, width));
        }
        sizing
    }

    /// [`Layout::block_sizing`] of a block in this box.
    fn child_sizing(&self, flow: usize, parent: &Frame) -> Sizing {
        let style = self.style(flow);
        let (width, height) = parent.containing();
        let scrolls = parent.finds_height && style.scrolls()[DOWN] && style.height.has_percentage();
        let sizing = self.sizing_in(flow, parent, height.or(scrolls.then_some(0.0)));
        self.shrink_block(flow, width, sizing)
    }

    /// [`FlowBox::aligned`] of a box of the flow tree.
    fn aligned(&self, flow: usize) -> Option<Alignment> {
        self.tree.boxes.get(flow)?.aligned
    }

    /// Whether a box of the flow tree cuts its contents: the page area does it
    /// for the element it took `overflow` from.
    fn clips(&self, flow: usize) -> bool {
        let source = self.tree.boxes.get(flow).map(|holder| holder.source);
        let taken = |s: Source| s.pseudo.is_none() && self.overflow_of == Some(s.node);
        // There is nothing in a picture to cut.
        let shows = self
            .picture(flow)
            .is_some_and(|picture| picture.image.is_some());
        self.style(flow).clips && !shows && !source.is_some_and(taken)
    }

    /// Whether a box leaves out the [`crate::style::QuirkyMargins`] at its top and bottom:
    /// a cell and the body do in quirks mode.
    fn drops_quirky_margins(&self, flow: usize) -> bool {
        let source = self.tree.boxes.get(flow).map(|holder| holder.source);
        let body = |s: Source| s.pseudo.is_none() && self.body == Some(s.node);
        self.quirks && (self.style(flow).display == Display::Cell || source.is_some_and(body))
    }

    fn margin_bottom(&self, flow: usize, containing: f32) -> Margin {
        let style = self.style(flow);
        Margin {
            size: style.margin[BOTTOM].resolve(containing),
            quirky: style.quirky.bottom,
        }
    }

    /// Whether a block box in the flow holds its own floats and margins.
    fn stands_alone(&self, flow: usize) -> bool {
        let display = self.style(flow).display;
        display == Display::FlowRoot
            || display.holds_items()
            || display.is_table()
            || (self.clips(flow) && !self.style(flow).only_clips())
            || self.picture(flow).is_some()
            || self.has_columns(flow)
    }

    /// Works out [`Layout::extremes`] of a box, for which those of the boxes in it
    /// have to be known.
    fn measure(&mut self, flow: usize) {
        self.collapse_borders(flow);
        let items = self.tree.boxes.get(flow).and_then(|holder| holder.items);
        if let Some(items) = items {
            self.extremes[flow] = match items {
                Items::Flex => self.flex_extremes(flow),
                Items::Grid => self.grid_extremes(flow),
            };
        } else if self.is_table(flow) {
            self.extremes[flow] = self.table_extremes(flow);
        } else if let Some(holder) = self.tree.boxes.get(flow) {
            let (mut narrowest, mut widest) = (0.0f32, 0.0f32);
            // The floats beside what comes next.
            let mut beside = Row::default();
            for content in &holder.contents {
                let (least, most) = match content {
                    Content::Out(_) => continue,
                    Content::Float(float) => {
                        let (least, most) = self.outer_extremes(*float);
                        beside.add(self.style(*float), most);
                        (least, beside.width())
                    }
                    Content::Block(block) => {
                        let (least, most) = self.outer_extremes(*block);
                        beside.clear(self.style(*block).clear);
                        let beside = std::mem::take(&mut beside).width();
                        if self.stands_alone(*block) {
                            (least, beside + most)
                        } else {
                            (least, most)
                        }
                    }
                    Content::Lines(paragraph) => {
                        // An inline block cannot be broken, but it can be as
                        // narrow as its own contents let it.
                        let with = |pick: fn((f32, f32)) -> f32, beside: Row| {
                            let blocks = |block: usize| {
                                Some(InlineBlock {
                                    width: pick(self.outer_extremes(block)),
                                    ..InlineBlock::default()
                                })
                            };
                            let setup = self.setup(flow, paragraph, (0.0, None), &blocks);
                            lines::extremes(&setup, beside)
                        };
                        let beside = std::mem::take(&mut beside);
                        (with(|e| e.0, beside).0, with(|e| e.1, beside).1)
                    }
                };
                narrowest = narrowest.max(least);
                widest = widest.max(most);
            }
            let extremes = (narrowest, widest.max(narrowest));
            self.extremes[flow] = self.columns_extremes(flow, extremes);
        }
    }

    /// The same for a box's margin box, once its contents are measured.
    fn outer_extremes(&self, flow: usize) -> (f32, f32) {
        let style = self.style(flow);
        let sizing = self.sizing(flow, None, None);
        let margin = |side: usize| style.margin[side].resolve(0.0);
        let around = margin(LEFT) + margin(RIGHT) + sizing.horizontal;
        let (least, most) = self.extremes.get(flow).copied().unwrap_or_default();
        let outer = |contents: f32| sizing.clamp_width(sizing.width.unwrap_or(contents)) + around;
        // A picture or control that takes a part of the room there is asks for
        // none.
        let replaced = self.picture(flow).is_some() || self.own(flow).is_some();
        if replaced && (style.width.has_percentage() || style.max_width.has_percentage()) {
            return (sizing.min_width + around, outer(most));
        }
        (outer(least), outer(most))
    }

    /// How wide the contents of a box that is as wide as its contents are when
    /// there is room for `available`: no wider than that unless they cannot be
    /// broken.
    fn shrink(&self, flow: usize, available: f32) -> f32 {
        let (least, most) = self.extremes.get(flow).copied().unwrap_or_default();
        let most = self.widest.get(&flow).copied().unwrap_or(most);
        most.min(available.max(least))
    }

    /// The same in a containing block of this width.
    fn shrink_in(&self, flow: usize, sizing: &Sizing, containing: f32) -> f32 {
        let margin = |side: usize| self.style(flow).margin[side].resolve(containing);
        let around = margin(LEFT) + margin(RIGHT) + sizing.horizontal;
        self.shrink(flow, containing - around)
    }

    fn setup<'s>(
        &'s self,
        flow: usize,
        paragraph: &'s Arc<Paragraph>,
        (width, height): ContainingSize,
        inline_blocks: &'s dyn Fn(usize) -> Option<InlineBlock>,
    ) -> Setup<'s> {
        Setup {
            tree: &self.tree,
            paragraph,
            styles: &self.styles,
            fonts: &self.fonts,
            style: self.style(flow),
            width,
            height,
            scale: self.area.scale,
            quirky: self.quirky_lines,
            inline_blocks,
        }
    }

    /// Adds a paragraph's lines to the innermost box. Lines settle the margins
    /// above them.
    /// `walk` is what is still to do after them.
    fn add_lines(&mut self, paragraph: &Arc<Paragraph>, walk: &[Walk]) {
        self.count(paragraph.chunks.len());
        let top = self.settle();
        let Some(frame) = self.frames.last() else {
            return;
        };
        let (parent, left, containing) = (frame.box_index, frame.content_left, frame.containing());
        let made_from = self.made_from(paragraph, (left, top), containing);
        // Those it had when it was laid out before go.
        let before = self.line_counts.get_mut(paragraph.number);
        self.lines_made -= before.map_or(0, std::mem::take);
        let most = MOST_LINES.saturating_sub(self.lines_made);
        let slot = self.cached_lines.get_mut(paragraph.number);
        let cached = slot.and_then(|slot| {
            // Lines made from anything else are of no more use, and the old layout
            // is gone: they go before new ones take up memory.
            // Neither are more than there is room for by now.
            let is_stale = |cached: &mut CachedLines| {
                made_from.as_ref() != Some(&cached.made_from) || cached.count > most
            };
            slot.take_if(is_stale).map_or(slot.as_ref(), |_| None)
        });
        let (mut lines, end, anchors, placed, count) = if let Some(cached) = cached {
            // No floats are beside them, so they end where the last one does.
            let end = cached.lines.last().map_or(0.0, |last| last.y + last.height);
            (
                cached.lines.to_vec(),
                end,
                Vec::new(),
                Vec::new(),
                cached.count,
            )
        } else {
            let mut room = Beside {
                floats: std::mem::take(&mut self.flow.floats),
                float_box: &|flow| self.float_box(flow),
                left,
                right: left + containing.0,
                top,
                placed: Vec::new(),
            };
            let inline_blocks = |flow: usize| self.shrunk.get(flow).copied().flatten();
            let setup = self.setup(frame.flow, paragraph, containing, &inline_blocks);
            let lines::Lines {
                lines,
                end,
                anchors,
                count,
                is_cut,
            } = lines::lines(&setup, &mut room, most);
            let Beside { floats, placed, .. } = room;
            self.flow.floats = floats;
            self.is_cut |= is_cut;
            if let Some(slot) = self.cached_lines.get_mut(paragraph.number) {
                // Others go by how many lines there were before them.
                let made_from = made_from.filter(|_| !is_cut);
                *slot = made_from.map(|made_from| CachedLines {
                    made_from,
                    lines: lines.as_slice().into(),
                    count,
                });
            }
            (lines, end, anchors, placed, count)
        };
        self.lines_made += count;
        if let Some(of_paragraph) = self.line_counts.get_mut(paragraph.number) {
            *of_paragraph = count;
        }
        if let Some(line) = lines.first() {
            let y = top + line.y;
            self.first_line(y, y + line.baseline);
        }
        for (index, corner) in placed {
            if let Some(float) = self.boxes.get_mut(index) {
                (float.x, float.y) = corner;
            }
        }
        for anchor in anchors {
            let shift = self.inline_shift(anchor.flow, containing);
            let at = self.note_out(Out {
                flow: anchor.flow,
                parent,
                x: left + anchor.x + shift.0,
                y: top + anchor.y + shift.1,
                room: Default::default(),
            });
            self.note_static_place(at, true);
        }
        let Some(block) = self.boxes.get_mut(parent) else {
            return;
        };
        for line in &mut lines {
            line.after = block.children.len();
            line.x += left - block.x;
            line.y += top;
        }
        if let Some(left) = &mut self.flow.lines_left {
            // Once none are left, nothing after them counts. The box ends as any other does
            // if there is nothing.
            if *left > 0
                && let Some(last) = lines.get(*left - 1)
                && (lines.len() > *left || a_block_follows(walk))
                && let Some(frame) = self.frames.last_mut()
            {
                frame.cut = Some(last.y + last.height);
            }
            *left = left.saturating_sub(lines.len());
        }
        if let Some(last) = lines.last() {
            self.flow.cursor = top + end;
            self.flow.baseline = Some(last.y + last.baseline);
        }
        let from = block.lines.len();
        if block.lines.is_empty() {
            block.lines = lines;
        } else {
            block.lines.extend(lines);
        }
        if let Some(flow) = self.frames.last().map(|frame| frame.flow) {
            self.note_lines(parent, flow, from);
        }
    }

    /// What the lines of a paragraph at (`left`, `top`) are made from, or `None`
    /// if floats, or boxes out of the flow, have a part in it.
    fn made_from(
        &self,
        paragraph: &Paragraph,
        (left, top): (f32, f32),
        (width, height): ContainingSize,
    ) -> Option<MadeFrom> {
        let floats = self.flow.floats.bottom(Clear::BOTH);
        // All floats end above it.
        if floats > top || top.is_nan() {
            return None;
        }
        let block = |flow: usize| {
            let block = self.shrunk.get(flow).copied().flatten()?;
            let InlineBlock {
                index,
                width,
                above,
                below,
                left,
                top,
            } = block;
            Some((index, [width, above, below, left, top].map(f32::to_bits)))
        };
        Some(MadeFrom {
            width: width.to_bits(),
            height: height.map(f32::to_bits),
            room: (left + width - left).to_bits(),
            blocks: paragraph.inline_blocks()?.map(block).collect(),
        })
    }

    /// Notes the marker of a list item whose box was opened last.
    fn open_marker(&mut self, flow: usize, index: usize) {
        let holder = self.tree.boxes.get(flow);
        if holder.is_some_and(|holder| holder.marker.is_some()) {
            self.flow.markers.push(Marker {
                index,
                flow,
                floats: 0,
            });
            self.wait(Waiting::Marker(index));
        }
    }

    /// The line a list item's marker is on. It ends at the item's left edge.
    fn marker_line(&self, marker: &Marker) -> Option<Line> {
        let holder = self.tree.boxes.get(marker.flow)?;
        let paragraph = holder.marker.as_ref()?;
        let setup = Setup {
            style: paragraph.runs.first()?.source.style(&self.styles)?,
            ..self.setup(marker.flow, paragraph, (0.0, None), &|_| None)
        };
        let mut room = Beside {
            floats: Floats::default(),
            float_box: &|_| None,
            left: 0.0,
            right: 0.0,
            top: 0.0,
            placed: Vec::new(),
        };
        let mut line = lines::lines(&setup, &mut room, 1)
            .lines
            .into_iter()
            .next()?;
        let width = |piece: &Piece| match piece {
            // A bullet keeps a distance of its own.
            Piece::Text(text) => text
                .bullet
                .map_or(text.x + text.width, |bullet| bullet.beside),
            Piece::Inline(_) | Piece::Block { .. } => 0.0,
        };
        line.x = -line.pieces.iter().map(width).fold(0.0, f32::max);
        Some(line)
    }

    /// Notes the baseline of a first line and puts the markers that wait for one
    /// on it. `top` is the top of that line, or of the box laid out on its own
    /// that the line is in. A marker that reaches higher than what the line is in
    /// moves that down, with all it holds: this returns how far, if that is the
    /// box laid out on its own.
    fn first_line(&mut self, top: f32, mut baseline: f32) -> f32 {
        let mut moved = 0.0;
        for marker in std::mem::take(&mut self.flow.markers).iter().rev() {
            let item = |frame: &Frame| frame.box_index == marker.index;
            let (Some(at), Some(mut line)) =
                (self.frames.iter().rposition(item), self.marker_line(marker))
            else {
                continue;
            };
            // The box in the list item that the line is in, if it is in one.
            let child = self.frames.get_mut(at + 1);
            let held = child.as_ref().and_then(|child| child.top).unwrap_or(top);
            let missing = held + line.baseline - baseline;
            if missing > 0.0 {
                baseline += missing;
                match child {
                    Some(child) => {
                        child.pushed = missing;
                        self.shifts[child.box_index].1 += missing;
                    }
                    None => moved = missing,
                }
            }
            line.y = baseline - line.baseline;
            let left = self.frames[at].content_left;
            line.x += self.flow.floats.start(marker.floats, left, line.y) - left;
            self.boxes[marker.index].lines.push(line);
            self.note_marker(marker.index);
        }
        self.flow.first_baseline.get_or_insert(baseline);
        moved
    }

    /// The marker of the innermost box, if it still waits for a line.
    fn waiting_marker(&mut self) -> Option<Line> {
        let index = self.frames.last()?.box_index;
        let marker = self.flow.markers.pop_if(|marker| marker.index == index)?;
        self.marker_line(&marker)
    }

    /// Places the waiting margins: what comes next starts below them, and
    /// every box whose top waited for them starts there too. Returns that place.
    fn settle(&mut self) -> f32 {
        let mut y = self.flow.cursor + self.flow.pending.total();
        let waits = |frame: &&mut Frame| frame.top.is_none();
        for frame in self.frames.iter_mut().rev().take_while(waits) {
            y = frame.cleared.map_or(y, |cleared| cleared.start(y));
        }
        for frame in self.frames.iter_mut().rev().take_while(waits) {
            frame.top = Some(y);
            if let Some(block) = self.boxes.get_mut(frame.box_index) {
                block.y = y;
            }
        }
        self.flow.pending = Margins::default();
        self.flow.cursor = y;
        self.flow.after_clearance = false;
        self.place_waiting(y);
        y
    }

    /// Places a float, or notes where a box out of the flow would stand: below
    /// what came before it, or with the box it is in once that has its place.
    fn wait(&mut self, waiting: Waiting) {
        if let Waiting::Float { flow, .. } = waiting {
            let side = self.style(flow).float;
            self.flow.waiting_floats.left |= side == Float::Left;
            self.flow.waiting_floats.right |= side == Float::Right;
        }
        self.flow.waiting.push(waiting);
        if self.frames.last().is_none_or(|frame| frame.top.is_some()) {
            self.place_waiting(self.flow.cursor + self.flow.pending.total());
        }
    }

    fn place_waiting(&mut self, y: f32) {
        self.flow.waiting_floats = Clear::default();
        for waiting in std::mem::take(&mut self.flow.waiting) {
            match waiting {
                Waiting::Float { flow, left, right } => {
                    let Some(float) = self.float_box(flow) else {
                        continue;
                    };
                    let corner = self.flow.floats.add(&float, left, right, y);
                    if let Some(block) = self.boxes.get_mut(float.index) {
                        (block.x, block.y) = corner;
                    }
                }
                Waiting::Out(out, line) => {
                    let x = line.map_or(0.0, |line| {
                        let floats = &self.flow.floats;
                        let (from, to) = floats.between(line.left, line.right, y, 0.0);
                        from + (to - from) * line.share
                    });
                    let at = self.note_out(Out {
                        x: out.x + x,
                        y: out.y + y,
                        ..out
                    });
                    self.note_static_place(at, false);
                }
                Waiting::Empty(index) => {
                    if let Some(block) = self.boxes.get_mut(index) {
                        block.y = y;
                    }
                }
                Waiting::Marker(index) => {
                    let floats = self.flow.floats.on_left();
                    let mut markers = self.flow.markers.iter_mut().rev();
                    if let Some(marker) = markers.find(|marker| marker.index == index) {
                        marker.floats = floats;
                    }
                }
            }
        }
    }

    /// A float that is laid out.
    fn float_box(&self, flow: usize) -> Option<FloatBox> {
        let made = self.shrunk.get(flow).copied().flatten()?;
        let style = self.style(flow);
        Some(FloatBox {
            index: made.index,
            side: style.float,
            clear: style.clear,
            width: made.width,
            height: made.above + made.below,
            left: made.left,
            top: made.top,
        })
    }

    /// Notes where a box out of the flow would stand, instead of where it would
    /// have stood when what it is in was laid out before. Gives its place in
    /// [`Layout::outs`].
    fn note_out(&mut self, out: Out) -> usize {
        let next = self.outs.len();
        let at = if self.may_be_asked_for_again() {
            *self.out_of.entry(out.flow).or_insert(next)
        } else {
            next
        };
        match self.outs.get_mut(at) {
            Some(before) => *before = out,
            None => self.outs.push(out),
        }
        at
    }

    /// Notes a box out of the flow that stands between blocks.
    fn add_out(&mut self, flow: usize) {
        let Some(frame) = self.frames.last() else {
            return;
        };
        let left = frame.content_left;
        let line = self.style(flow).from_line.then_some(LineStart {
            left,
            right: left + frame.content_width,
            share: self.style(frame.flow).text_align.share_of_line(),
        });
        let shift = self.inline_shift(flow, frame.containing());
        // `justify-self` moves it in the content box it would stand in.
        let align = self.aligned(flow).filter(|_| line.is_none());
        let across = align.map_or(Space::default(), |align| Space {
            length: frame.content_width,
            share: spread(align, 1.0, 1, false).0,
            safe: align.safe,
        });
        let out = Out {
            flow,
            parent: frame.box_index,
            x: shift.0 + if line.is_some() { 0.0 } else { left },
            y: shift.1,
            room: [across, Space::default()],
        };
        self.wait(Waiting::Out(out, line));
    }

    /// How far the positioned inline elements around a box of the flow tree
    /// move it.
    fn inline_shift(&self, flow: usize, (width, height): ContainingSize) -> (f32, f32) {
        let mut shift = (0.0, 0.0);
        let mut next = self.tree.boxes.get(flow).and_then(|holder| holder.inside);
        while let Some(layer) = next.and_then(|at| self.tree.layers.get(at)) {
            let style = layer.source.style(&self.styles).unwrap_or(&self.initial);
            let by = relative_offset(style, width, height);
            shift = (shift.0 + by.0, shift.1 + by.1);
            next = layer.outer;
        }
        shift
    }

    /// Adds a box whose border box is `x` from the left and whose content box
    /// is `width` wide, and makes it the innermost one. `top` is given for one
    /// that is laid out on its own.
    fn open_box(
        &mut self,
        flow: usize,
        sizing: &Sizing,
        (x, top): (f32, Option<f32>),
        width: f32,
        containing: ContainingSize,
    ) -> usize {
        let parent = self.frames.last().map_or(0, |parent| parent.box_index);
        let index = self.add_box(flow, parent, sizing, (x, top.is_some()), width, containing);
        self.frames.push(Frame {
            box_index: index,
            flow,
            top,
            cleared: None,
            content_left: x + sizing.edge(LEFT),
            content_width: width,
            definite_height: sizing
                .height
                .filter(|_| sizing.definite)
                .map(|h| sizing.clamp_height(h))
                .or(sizing.fills),
            passes_on: sizing.passes_on,
            fill: None,
            above: sizing.edge(TOP),
            below: sizing.edge(BOTTOM),
            height: sizing.height,
            min_height: sizing.min_height.max(sizing.fills.unwrap_or(0.0)),
            own_min_height: sizing.min_height,
            max_height: sizing.max_height,
            margin_bottom: self.margin_bottom(flow, containing.0),
            pushed: 0.0,
            finds_height: sizing.finds_height,
            padding_end: [sizing.padding[RIGHT], sizing.padding[BOTTOM]],
            cut: None,
        });
        index
    }

    /// The box in the layout tree of one of the flow tree, once it has any.
    fn box_at(&self, flow: usize) -> Option<usize> {
        self.box_of.get(flow).copied().flatten()
    }

    /// Adds a box to the layout tree, in the one at `parent` there. `alone` is whether it
    /// is laid out on its own.
    fn add_box(
        &mut self,
        flow: usize,
        parent: usize,
        sizing: &Sizing,
        (x, alone): (f32, bool),
        width: f32,
        containing: ContainingSize,
    ) -> usize {
        self.count(1);
        let index = self.box_of[flow].unwrap_or(self.boxes.len());
        let holder = &self.tree.boxes[flow];
        let source = holder.source;
        let style = self.style(flow);
        let taken = self.propagated == Some(source.node) && source.pseudo.is_none();
        let (background, background_image) = if taken {
            (Color::TRANSPARENT, BackgroundImage::NONE)
        } else {
            (style.background, style.background_image.clone())
        };
        let picture = holder.picture.map(|picture| PlacedPicture {
            node: source.node,
            image: picture.image,
            left: sizing.edge(LEFT),
            top: sizing.edge(TOP),
            right: sizing.edge(LEFT) + width,
            bottom: sizing.edge(TOP) + sizing.height.unwrap_or(0.0),
        });
        let shift = self.shift(flow, style, containing);
        let made = BlockBox {
            node: source.node,
            pseudo: source.pseudo,
            parent,
            x,
            y: 0.0,
            width: width + sizing.horizontal,
            height: 0.0,
            border: sizing.border,
            corners: style.corners.clone(),
            background,
            background_image,
            picture,
            mark: holder.mark.map(|mark| (mark, style.color)),
            visible: style.visible,
            clips: self.clips(flow),
            fixed: style.position == Position::Fixed && holder.containing == Containing::Page,
            floats: style.float != Float::None,
            item: holder.item,
            table: self.collapsed.edges.get(&flow).map(|&sharing| {
                Box::new(TablePart {
                    sharing,
                    own_border: if self.is_table(flow) {
                        snapped_borders(style, self.area.scale).map(|side| side.width)
                    } else {
                        [0.0; 4]
                    },
                    ..TablePart::default()
                })
            }),
            columns: None,
            layer: holder.layer,
            inside: holder.inside,
            children: Vec::new(),
            lines: Vec::new(),
        };
        if let Some(before) = self.boxes.get_mut(index) {
            // Whether it is laid out on its own is the same every time.
            *before = made;
            self.shifts[index] = shift;
        } else {
            self.boxes.push(made);
            self.alone.push(alone);
            self.shifts.push(shift);
            self.box_of[flow] = Some(index);
            if self.scrolls(flow).is_some() {
                self.scrolling.push(flow);
            }
        }
        index
    }

    /// How far `position: relative` moves a box of the flow tree, with the inline
    /// elements around it.
    fn shift(&self, flow: usize, style: &ComputedStyle, containing: ContainingSize) -> (f32, f32) {
        let own = relative_offset(style, containing.0, containing.1);
        let around = self.inline_shift(flow, containing);
        (own.0 + around.0, own.1 + around.1)
    }

    /// Whether the innermost box that is laid out on its own may be asked for again,
    /// and so all that is in it.
    fn may_be_asked_for_again(&self) -> bool {
        self.flow.asked.is_some()
    }

    /// Drops all that is kept, unless some of it may be asked for again: what is in
    /// the innermost box that is laid out on its own, the items of a flex container or a grid, or
    /// the cells of a table.
    fn drop_kept(&mut self) {
        let inside = !(self.flexes.is_empty() && self.grids.is_empty() && self.tables.is_empty());
        if self.may_be_asked_for_again() || inside {
            return;
        }
        // Most often there is nothing.
        if !(self.kept.is_empty() && self.out_of.is_empty()) {
            self.kept = HashMap::with_hasher(*self.kept.hasher());
            self.out_of = HashMap::with_hasher(*self.out_of.hasher());
        }
    }

    /// How a box that is laid out on its own comes out at these measures, if that
    /// is kept.
    fn known(&self, flow: usize, at: &Measures) -> Option<Known> {
        #[cfg(test)]
        if self.trial.keep_nothing {
            return None;
        }
        let kept = self.kept.get(&flow)?;
        let known = if kept.last.0 == *at {
            Known::Whole(Whole(kept.last.1))
        } else {
            Known::Size(kept.others.iter().find(|(other, _)| other == at)?.1)
        };
        let (Known::Whole(Whole(alone)) | Known::Size(alone)) = &known;
        // With fewer repeats left than it took, it would come out differently.
        (alone.cost.repeats <= self.repeats_left).then_some(known)
    }

    /// Counts what is known of a box as if it had been laid out.
    fn charge(&mut self, cost: Cost) {
        self.repeats_left -= cost.repeats;
        self.flow.cost.add(cost);
    }

    /// Takes over what is `known` of a box that is laid out on its own, if its
    /// boxes are still there. Otherwise it starts laying it out, and `close` is the
    /// step of the walk that ends it.
    fn take_over_or_open(
        &mut self,
        known: Option<Known>,
        ask: &Ask,
        close: Walk,
        walk: &mut Vec<Walk>,
    ) -> Option<Alone> {
        if let Some(Known::Whole(whole)) = known {
            return Some(self.take_over(whole, ask));
        }
        self.open_alone(ask);
        walk.push(close);
        push_contents(walk, &self.tree, ask.flow);
        None
    }

    fn take_over(&mut self, Whole(alone): Whole, ask: &Ask) -> Alone {
        self.charge(alone.cost);
        self.shifts[alone.index] = self.shift(ask.flow, self.style(ask.flow), ask.containing);
        alone
    }

    /// Starts laying a box out on its own, its border box's corner at 0.
    ///
    /// A caller that may ask for the same box more than once has to say so the
    /// first time already ([`Ask::again`]) and to follow the rules of
    /// [`Layout::kept`]. It also has to see to the limit for the whole page
    /// ([`AGAIN`]):
    ///
    /// - Each time counts in full in the [`Cost`] of the box around it, taken over
    ///   or not. If every level of nested boxes asks twice for what is in it, that
    ///   cost doubles with every level, and a block beside floats around them is
    ///   soon refused another try, although little was laid out. Such a caller
    ///   should count each box once, however often it asks.
    /// - It has to charge [`Layout::repeats_left`] for what may really be laid out
    ///   again, and to have a way to go on when that is not enough, as blocks beside
    ///   floats do ([`Layout::may_repeat`], [`Layout::go_again`]).
    /// - What it counts and charges must not depend on whether a box was taken over,
    ///   or that would show on the page.
    ///
    /// Blocks beside floats count every time in full. How a page past the limit
    /// looks depends on that.
    ///
    /// Flex containers count each item once and charge only for what is really laid
    /// out again ([`Ask::repeats`]). So past the limit, and only there, the last rule
    /// does not hold for them. If they charged for what is taken over too, the limit
    /// would end pages of a few containers in each other that take hardly any time.
    fn open_alone(&mut self, ask: &Ask) -> usize {
        let again = ask.again || self.may_be_asked_for_again();
        let repeats = ask.repeats || self.flow.repeats;
        self.outer.push(std::mem::take(&mut self.flow));
        self.flow.repeats = repeats;
        self.flow.asked = again.then(|| (ask.flow, Measures::new(ask.sizing, ask.width)));
        self.flow.cursor = ask.sizing.edge(TOP);
        self.flow.lines_left = self.style(ask.flow).clamp.map(|lines| lines as usize);
        self.flow.pending.drops_quirky = self.drops_quirky_margins(ask.flow);
        let corner = (0.0, Some(0.0));
        let index = self.open_box(ask.flow, ask.sizing, corner, ask.width, ask.containing);
        if let Some(columns) = self.columns(ask.flow, ask.width) {
            // Everything in it is laid out in one column first.
            if let Some(frame) = self.frames.last_mut() {
                frame.content_width = columns.width;
            }
            self.start_strip(columns);
        }
        self.open_marker(ask.flow, index);
        index
    }

    /// Ends the innermost box, which was laid out on its own: it is as tall as
    /// its contents and its floats.
    fn close_alone(&mut self) -> Option<Alone> {
        let marker = self.waiting_marker();
        let frame = self.frames.pop()?;
        let floats = self.flow.floats.bottom(Clear::BOTH);
        let quirky = self.drops_quirky_margins(frame.flow);
        let in_flow = self.flow.cursor + self.flow.pending.total_inside(quirky);
        // One that ends after so many lines never grows for its floats.
        let floats_count = self.flow.lines_left.is_none();
        let bottom = if floats_count {
            in_flow.max(floats)
        } else {
            in_flow
        };
        let bottom = frame.cut.unwrap_or(bottom);
        let divided = self.divide(&frame, bottom);
        let (in_flow, floats, bottom) = match &divided {
            Some(divided) => (divided.bottom, 0.0, divided.bottom),
            None => (in_flow, floats, bottom),
        };
        if let Some(divided) = divided
            && let Some(right) = divided.right
        {
            self.tracks_end = Some([right, divided.bottom]);
        }
        let used = frame.clamp(frame.height.unwrap_or(bottom - frame.above));
        let own = self.own(frame.flow).copied();
        // A flex container and a grid say themselves where their items go.
        let items = self.style(frame.flow).display.holds_items();
        // How far down the contents of a control go to be in its middle.
        let spare = used - (bottom - frame.above);
        let down = match own {
            Some(own) if own.centred && !items && spare > 0.0 => spare / 2.0,
            _ => 0.0,
        };
        if own.is_some() {
            self.centred.insert(frame.box_index, down);
        }
        let block = self.boxes.get_mut(frame.box_index)?;
        block.height = frame.above + used.max(0.0) + frame.below;
        if let Some(marker) = marker {
            block.height = block.height.max(marker.height);
            block.lines.push(marker);
        }
        let height = block.height;
        let contents = in_flow.max(floats).max(frame.above) + frame.below;
        self.note_in_flow(&frame, in_flow);
        let inner = std::mem::replace(&mut self.flow, self.outer.pop().unwrap_or_default());
        // A control without a line stands on the bottom of its content box.
        let bare = own.map(|_| frame.above + used.max(0.0));
        let alone = Alone {
            index: frame.box_index,
            height,
            first_baseline: inner.first_baseline.map(|y| y + down),
            baseline: inner.baseline.map(|y| y + down).or(bare),
            contents,
            cost: inner.cost,
        };
        self.flow.cost.add(alone.cost);
        if let Some((flow, at)) = inner.asked
            && let Some(holder) = self.tree.boxes.get(flow)
            && !holder.contents.is_empty()
        {
            match self.kept.entry(flow) {
                Entry::Occupied(mut kept) => kept.get_mut().add(at, alone),
                Entry::Vacant(place) => {
                    place.insert(Box::new(Kept {
                        last: (at, alone),
                        others: Vec::new(),
                    }));
                }
            }
        }
        Some(alone)
    }

    /// Starts a block box below what its parent box holds so far.
    fn open_block(&mut self, flow: usize, walk: &mut Vec<Walk>) {
        let Some(parent) = self.frames.last() else {
            return;
        };
        let (parent_index, parent_left) = (parent.box_index, parent.content_left);
        let align = self.style(parent.flow).text_align;
        let containing = parent.containing();
        let style = self.style(flow);
        let margin_top = Margin {
            size: style.margin[TOP].resolve(containing.0),
            quirky: style.quirky.top,
        };
        let clear = style.clear;
        let above_margins = self.flow.cursor;
        let alone = parent_index == 0 || self.stands_alone(flow);
        let cleared = self.clearance(clear, margin_top);
        let separated = alone && cleared.is_none() && self.loses_margin(flow, margin_top);
        if !separated {
            self.flow.pending.add(margin_top);
        }
        // The root element holds its own floats and margins too.
        if alone {
            let y = self.settle();
            self.flow.cursor = cleared.map_or(y, |cleared| cleared.start(y));
            let spot = Spot {
                flow,
                x: 0.0,
                y: self.flow.cursor,
                width: 0.0,
                height: None,
            };
            walk.push(Walk::OpenAlone(spot));
            return;
        }
        let style = self.style(flow);
        let Some(parent) = self.frames.last() else {
            return;
        };
        let mut sizing = self.sizing_in(flow, parent, containing.1);
        let fill = sizing.fills.and(containing.1).map(|height| Fill {
            from: above_margins,
            height,
        });
        let own = self.aligned(flow);
        if own.is_some() && sizing.width.is_none() {
            sizing.width = Some(self.shrink_in(flow, &sizing, containing.0));
        }
        let (width, margin_left) = block_width(style, &sizing, containing.0, align, own);
        let x = parent_left + margin_left;
        let index = self.open_box(flow, &sizing, (x, None), width, containing);
        self.boxes[parent_index].children.push(index);
        self.note_open(index, flow, margin_top.size);
        if let Some(frame) = self.frames.last_mut() {
            frame.cleared = cleared;
            frame.fill = fill;
            // A border or padding above the contents keeps the first child's
            // margin apart: the box's top is settled now.
            let above = frame.above;
            if above > 0.0 {
                self.settle();
                self.flow.cursor += above;
            }
        }
        self.flow.pending.drops_quirky |= self.drops_quirky_margins(flow);
        self.open_marker(flow, index);
        walk.push(Walk::Close);
        push_contents(walk, &self.tree, flow);
    }

    /// Whether a block that holds its own floats, with `margin_top`, would not
    /// fit beside the floats that wait for the same margins. Then its margin
    /// does not collapse with those before it, and the floats go where those
    /// alone take them, as with clearance; it goes below them, where it fits,
    /// its own margin left out. That is what Chromium does, and Edge passes the
    /// public tests of it (`css/CSS2/floats/new-fc-separates-from-float*`).
    fn loses_margin(&self, flow: usize, margin_top: Margin) -> bool {
        if margin_top.size == 0.0 || !self.flow.waiting_floats.any() {
            return false;
        }
        let Some(parent) = self.frames.last() else {
            return false;
        };
        let mut margins = self.flow.pending;
        margins.add(margin_top);
        let mut y = self.flow.cursor + margins.total();
        let waits = |frame: &&Frame| frame.top.is_none();
        for frame in self.frames.iter().rev().take_while(waits) {
            y = frame.cleared.map_or(y, |cleared| cleared.start(y));
        }
        let mut floats = self.flow.floats.clone();
        for waiting in &self.flow.waiting {
            if let Waiting::Float { flow, left, right } = *waiting
                && let Some(float) = self.float_box(flow)
            {
                floats.add(&float, left, right, y);
            }
        }
        let sizing = self.child_sizing(flow, parent);
        matches!(self.beside(&floats, flow, &sizing, y, 0.0), Fit::Lower(_))
    }

    /// The same as [`Layout::settle`] for a box whose margin still counts as one at the
    /// top of the box around it.
    fn settle_above(&mut self) -> f32 {
        let drops_quirky = self.flow.pending.drops_quirky;
        let y = self.settle();
        self.flow.pending.drops_quirky = drops_quirky;
        y
    }

    /// How far down a box has to start to be below the floats it clears, if its
    /// margins do not take it there (CSS 2 section 9.5.2).
    fn clearance(&mut self, clear: Clear, margin_top: Margin) -> Option<Cleared> {
        if !clear.any() {
            return None;
        }
        let waiting = self.flow.waiting_floats;
        let waits = (clear.left && waiting.left) || (clear.right && waiting.right);
        if waits {
            let y = self.settle_above();
            let bottom = self.flow.floats.bottom(clear);
            return (bottom > y).then_some(Cleared::At(bottom));
        }
        let bottom = self.flow.floats.bottom(clear);
        let mut margins = self.flow.pending;
        margins.add(margin_top);
        if bottom <= self.flow.cursor + margins.total() {
            return None;
        }
        // Its margin does not collapse with those above it.
        self.settle_above();
        Some(Cleared::Below(bottom))
    }

    /// Starts a block that holds its own floats and so goes beside those around
    /// it, as high as it fits (CSS 2 section 9.5).
    fn open_beside(&mut self, mut spot: Spot, walk: &mut Vec<Walk>) {
        let Some(parent) = self.frames.last() else {
            return;
        };
        let containing = parent.containing();
        let sizing = self.child_sizing(spot.flow, parent);
        let height = spot.height.unwrap_or(0.0);
        let (x, width) = loop {
            match self.beside(&self.flow.floats, spot.flow, &sizing, spot.y, height) {
                Fit::Here { x, width } => break (x, width),
                Fit::Lower(next) => spot.y = next,
            }
        };
        (spot.x, spot.width) = (x, width + sizing.horizontal);
        let known = self.known(spot.flow, &Measures::new(&sizing, width));
        // Its size alone can tell that it does not stay here.
        if let Some(Known::Size(alone)) = known
            && self.has_to_move(&spot, &alone)
            && self.may_repeat(alone.cost.boxes.saturating_add(alone.cost.repeats))
        {
            self.charge(alone.cost);
            self.go_again(spot, &alone, walk);
            return;
        }
        // It has to move only if a float reaches further down than its top. When it
        // did move, it is laid out again, and what is in it was noted before
        // ([`Layout::out_of`]), whatever is beside it now.
        let again = spot.height.is_some() || self.flow.floats.bottom(Clear::BOTH) > spot.y;
        let ask = Ask {
            flow: spot.flow,
            sizing: &sizing,
            width,
            containing,
            again,
            repeats: false,
        };
        if let Some(alone) = self.take_over_or_open(known, &ask, Walk::CloseAlone(spot), walk) {
            self.end_beside(spot, alone, walk);
        }
    }

    /// Where a block that holds its own floats goes beside `floats` at `y`, as
    /// tall as `height`, or how far down it has to try again.
    fn beside(&self, floats: &Floats, flow: usize, sizing: &Sizing, y: f32, height: f32) -> Fit {
        let Some(parent) = self.frames.last() else {
            return Fit::Here { x: 0.0, width: 0.0 };
        };
        let (left, containing) = (parent.content_left, parent.containing());
        let right = left + containing.0;
        let style = self.style(flow);
        let align = self.style(parent.flow).text_align;
        let own = self.aligned(flow);
        let margin = |side: usize| style.margin[side].resolve(containing.0);
        let (from, to) = floats.between(left, right, y, height);
        // A table is only as wide as it needs to be.
        let table = self.is_table(flow) && sizing.width.is_none();
        if from <= left && to >= right {
            let mut sizing = sizing.clone();
            if table {
                sizing.width = Some(self.shrink_in(flow, &sizing, containing.0));
            }
            let (width, margin_left) = block_width(style, &sizing, containing.0, align, own);
            return Fit::Here {
                x: left + margin_left,
                width,
            };
        }
        // Its margins may lie under the floats.
        let start = from.max(left + margin(LEFT));
        let free = to.min(right - margin(RIGHT)) - start - sizing.horizontal;
        let filling = if table {
            self.shrink(flow, free)
        } else {
            free.max(0.0)
        };
        let width = sizing.clamp_width(sizing.width.unwrap_or(filling));
        // With a set width its right margin gives way.
        let room = to - start - sizing.horizontal;
        match floats.next(y) {
            Some(next) if width > room + SLACK => Fit::Lower(next),
            _ => {
                let spare = (free - width).max(0.0);
                let auto = |side: usize| style.margin[side] == Size::Auto;
                let x = match (auto(LEFT), auto(RIGHT)) {
                    (true, true) => start + spare / 2.0,
                    (true, false) => start + spare,
                    (false, true) => start,
                    (false, false) => {
                        let own = own.map(|own| spread(own, spare, 1, false).0);
                        start + own.unwrap_or(spare * align.share_of_blocks())
                    }
                };
                Fit::Here { x, width }
            }
        }
    }

    /// Whether a block at `spot` turned out to reach down to floats it does not fit
    /// beside.
    fn has_to_move(&self, spot: &Spot, alone: &Alone) -> bool {
        let edges = (spot.x, spot.x + spot.width);
        let floats = &self.flow.floats;
        floats.between(edges.0, edges.1, spot.y, alone.height) != edges
            && alone.height > spot.height.unwrap_or(0.0)
    }

    /// Whether so many boxes and pieces of text may be laid out again.
    fn may_repeat(&self, boxes: usize) -> bool {
        boxes <= self.repeats_left
    }

    /// Tries such a block again, now that more of its height is known.
    fn go_again(&mut self, spot: Spot, alone: &Alone, walk: &mut Vec<Walk>) {
        let repeats = alone.cost.boxes;
        self.repeats_left -= repeats;
        self.flow.cost.add(Cost { boxes: 0, repeats });
        walk.push(Walk::OpenAlone(Spot {
            height: Some(alone.height),
            ..spot
        }));
    }

    /// Ends such a block, unless it has to move and may.
    fn end_beside(&mut self, mut spot: Spot, alone: Alone, walk: &mut Vec<Walk>) {
        if self.has_to_move(&spot, &alone) && self.may_repeat(alone.cost.boxes) {
            self.go_again(spot, &alone, walk);
            return;
        }
        let Alone {
            index,
            height,
            first_baseline,
            baseline,
            ..
        } = alone;
        let (Some(block), Some(parent)) = (self.boxes.get(index), self.frames.last()) else {
            return;
        };
        let clips = block.clips && !self.keeps_baseline(spot.flow);
        let containing = parent.content_width;
        self.boxes[parent.box_index].children.push(index);
        self.drop_kept();
        if let Some(first) = first_baseline {
            // One that cuts its lines has no baseline below its bottom.
            let first = if clips { first.min(height) } else { first };
            spot.y += self.first_line(spot.y, spot.y + first);
        }
        if let Some(block) = self.boxes.get_mut(index) {
            (block.x, block.y) = (spot.x, spot.y);
        }
        let margin_top = self.style(spot.flow).margin[TOP].resolve(containing);
        self.note_whole(index, spot.flow, margin_top);
        self.flow.cursor = spot.y + height;
        let margin_bottom = self.margin_bottom(spot.flow, containing);
        // Lines that are items count with the first of them, and those in a table
        // do not count.
        let has_items = self.style(spot.flow).display.holds_items();
        let baseline = first_baseline.filter(|_| has_items).or(baseline);
        // One that cuts its lines has its bottom for a baseline.
        let baseline = baseline.filter(|_| !clips);
        if let Some(baseline) = baseline.or_else(|| clips.then_some(height + margin_bottom.size)) {
            self.flow.baseline = Some(spot.y + baseline);
        }
        self.flow.pending.add(margin_bottom);
    }

    /// Starts laying out an inline block or a float, as wide as its contents
    /// unless its width is set (CSS 2 sections 10.3.5 and 10.3.9).
    fn open_shrunk(&mut self, flow: usize, walk: &mut Vec<Walk>) {
        let Some(parent) = self.frames.last() else {
            return;
        };
        let containing = parent.containing();
        let sizing = self.sizing_in(flow, parent, containing.1);
        let shrunk = || self.shrink_in(flow, &sizing, containing.0);
        let width = sizing.width.unwrap_or_else(shrunk);
        let width = sizing.clamp_width(width);
        let known = self.known(flow, &Measures::new(&sizing, width));
        let ask = Ask {
            flow,
            sizing: &sizing,
            width,
            containing,
            again: false,
            repeats: false,
        };
        if let Some(alone) = self.take_over_or_open(known, &ask, Walk::CloseShrunk(flow), walk) {
            self.end_shrunk(flow, alone);
        }
    }

    /// Ends one: it is ready to be put on its line, or beside it.
    fn end_shrunk(&mut self, flow: usize, alone: Alone) {
        let Alone { index, .. } = alone;
        let (Some(parent), Some(block)) = (self.frames.last(), self.boxes.get(index)) else {
            return;
        };
        let margin = &self.style(flow).margin;
        let margin = margin.each_ref().map(|m| m.resolve(parent.content_width));
        // An inline block stands on its last line's baseline, or without lines,
        // or when it cuts them, on the bottom of its margin.
        let bottom = block.height + margin[BOTTOM];
        // The words for a missing picture, or on a control, are on the line even
        // when they are cut.
        let on_line = (!block.clips || self.keeps_baseline(flow)) && !block.floats;
        // A flex container, a grid and a table stand on their first line, also when they cut it.
        let holder = self.tree.boxes.get(flow);
        let on_first =
            holder.is_some_and(|holder| holder.items.is_some() || holder.table.is_some());
        let (on_line, baseline) = if on_first && !block.floats {
            (true, alone.first_baseline.or(alone.baseline))
        } else {
            (on_line, alone.baseline)
        };
        let baseline = baseline.filter(|_| on_line).unwrap_or(bottom);
        let made = InlineBlock {
            index,
            width: margin[LEFT] + block.width + margin[RIGHT],
            above: margin[TOP] + baseline,
            below: bottom - baseline,
            left: margin[LEFT],
            top: margin[TOP],
        };
        if let Some(slot) = self.shrunk.get_mut(flow) {
            *slot = Some(made);
        }
        if block.floats {
            self.boxes[parent.box_index].children.push(index);
            self.note_whole(index, flow, 0.0);
        }
    }

    /// Ends the innermost block box: its height from its contents, and the
    /// margin below it waiting for what follows.
    fn close_block(&mut self) {
        let marker = self.waiting_marker();
        let Some(frame) = self.frames.last() else {
            return;
        };
        let mut empty = false;
        if frame.top.is_none() {
            let inner = frame.clamp(frame.height.unwrap_or(0.0));
            empty = inner <= 0.0 && frame.below <= 0.0;
            if empty && marker.is_none() {
                self.close_empty();
                return;
            }
            let margins = self.flow.pending;
            self.settle();
            // Nothing but the marker stands between the margins above it and
            // below it, which are the same ones.
            if empty {
                self.flow.pending = margins;
            }
        }
        let Some(mut frame) = self.frames.pop() else {
            return;
        };
        let top = frame.top.unwrap_or(self.flow.cursor);
        if let Some(fill) = frame.fill {
            let mut margins = Margins::default();
            if frame.below <= 0.0 {
                margins = self.flow.pending;
            }
            margins.add(frame.margin_bottom);
            let bottom = fill.from + fill.height - margins.total();
            let inner = bottom - top - frame.above - frame.below;
            frame.min_height = frame.own_min_height.max(inner.min(frame.max_height));
        }
        let content_top = top + frame.above;
        // The last child's bottom margin collapses with this box's own unless
        // something holds them apart.
        let mut collapses =
            empty || (frame.below <= 0.0 && frame.height.is_none() && !self.flow.after_clearance);
        let quirky = self.drops_quirky_margins(frame.flow);
        let held = self.flow.cursor + self.flow.pending.total_inside(quirky) - content_top;
        let mut inner = if collapses {
            (self.flow.cursor - content_top).max(0.0)
        } else {
            held
        };
        if let Some(cut) = frame.cut {
            (collapses, inner) = (false, (cut - content_top).max(0.0));
        }
        let used = frame.clamp(frame.height.unwrap_or(inner));
        // Past a minimum or maximum height the margin is lost, as browsers have
        // it.
        collapses &= used == inner;
        if !collapses {
            self.flow.pending = Margins::default();
            self.flow.after_clearance = false;
        }
        let mut height = frame.above + used.max(0.0) + frame.below;
        let mut has_marker = false;
        if let Some(block) = self.boxes.get_mut(frame.box_index) {
            if let Some(mut marker) = marker {
                height = height.max(marker.height);
                marker.y = top;
                block.lines.push(marker);
                has_marker = true;
            }
            block.y = top;
            block.height = height;
        }
        if has_marker {
            self.note_marker(frame.box_index);
        }
        self.note_close(&frame, used - inner);
        self.flow.cursor = top + height + frame.pushed;
        if let Some(baseline) = &mut self.flow.baseline {
            *baseline += frame.pushed;
        }
        if frame.cut.is_some() {
            // The box around it ends right there too, without its margin.
            let cut = Some(self.flow.cursor);
            if let Some(around) = self.frames.last_mut() {
                around.cut = cut;
            }
        }
        self.flow.pending.add(frame.margin_bottom);
    }

    /// Ends a block box with nothing in it and nothing to hold margins apart:
    /// its margins collapse through it, and it sits where its top margin ends, or
    /// at the top of the box around it if that waits for the same margins.
    fn close_empty(&mut self) {
        let Some(frame) = self.frames.pop() else {
            return;
        };
        let margins = self.flow.pending.total();
        let mut y = self.flow.cursor + margins;
        let start = frame.cleared.map_or(y, |cleared| cleared.start(y));
        if start != y {
            y = start;
            self.flow.cursor = y - margins;
            self.flow.after_clearance = true;
        }
        self.note_close(&frame, 0.0);
        self.flow.waiting.push(Waiting::Empty(frame.box_index));
        if self.frames.last().is_none_or(|around| around.top.is_some()) {
            self.place_waiting(y);
        }
        // Its margins are one, which the upper says more about.
        let quirky = self.style(frame.flow).quirky.top;
        self.flow.pending.add(Margin {
            quirky,
            ..frame.margin_bottom
        });
    }

    /// The box that a box out of the flow is placed in, and the left, top, right
    /// and bottom edges there of the area it is sized by. Then those of what it is kept
    /// in where it is aligned, which is all of a grid.
    fn area_of(&self, out: Out) -> Option<(usize, [f32; 4], [f32; 4])> {
        let area = match self.tree.boxes.get(out.flow)?.containing {
            Containing::Page => {
                let page = [0.0, 0.0, self.area.width, self.area.height];
                Some((0, page, page))
            }
            Containing::Box(flow) => {
                let index = self.box_at(flow)?;
                let block = self.boxes.get(index)?;
                let edge = |side: usize| block.border[side].width;
                let bars = self.bar_room(flow);
                let right = (block.width - edge(RIGHT) - bars[DOWN]).max(edge(LEFT));
                let bottom = (block.height - edge(BOTTOM) - bars[ACROSS]).max(edge(TOP));
                let padding = [edge(LEFT), edge(TOP), right, bottom];
                Some((index, self.grid_area(flow, out.flow, padding), padding))
            }
            Containing::Inline(layer) => {
                let area = self.inline_areas.get(&layer).copied();
                area.map(|(index, area)| (index, area, area))
            }
        };
        // An inline element that is on no line has only a place.
        let place = [out.x, out.y, out.x, out.y];
        Some(area.unwrap_or((out.parent, place, place)))
    }

    /// Starts to lay out a box out of the flow. Those in it are added to the ones
    /// that are still to do.
    fn open_out_of_the_flow(&mut self, out: Out) -> Option<OpenOut> {
        let (first, outs) = (self.boxes.len(), self.outs.len());
        let (parent, area, within) = self.area_of(out)?;
        let [left, top, right, bottom] = area;
        let [from_left, from_top, to_right, to_bottom] = within;
        let (width, height) = ((right - left).max(0.0), (bottom - top).max(0.0));
        // Where it would stand, from that area.
        let (mut x, mut y) = (out.x - left, out.y - top);
        let mut at = out.parent;
        while at != parent && at != 0 {
            let block = self.boxes.get(at)?;
            (x, y) = (x + block.x, y + block.y);
            at = block.parent;
        }
        // Its area is that of all parts of a box that is divided, as if it was not.
        if let Some(block) = self.boxes.get(parent).filter(|block| block.is_divided()) {
            (x, y) = block.place_in_whole((x + left, y + top));
            (x, y) = (x - left, y - top);
        }

        let style = self.style(out.flow);
        let mut sizing = self.sizing(out.flow, Some(width), Some(height));
        let margin = |side: usize| style.margin[side].definite(Some(width));
        let says = |align: Alignment| {
            let not = matches!(align.at, Align::Auto | Align::Normal);
            (!not).then_some(align)
        };
        let across = Along {
            before: style.offset[LEFT].definite(Some(width)),
            after: style.offset[RIGHT].definite(Some(width)),
            margins: [margin(LEFT), margin(RIGHT)],
            stands: x,
            room: out.room[0],
            align: says(style.flex.justify_self),
            whole: width,
            within: [from_left - left, to_right - left],
            edges: sizing.horizontal,
            // One that is too wide sticks out on the right.
            lowest: 0.0,
        };
        let down = Along {
            before: style.offset[TOP].definite(Some(height)),
            after: style.offset[BOTTOM].definite(Some(height)),
            margins: [margin(TOP), margin(BOTTOM)],
            stands: y,
            room: out.room[1],
            align: says(style.flex.align_self),
            whole: height,
            within: [from_top - top, to_bottom - top],
            edges: sizing.edge(TOP) + sizing.edge(BOTTOM),
            lowest: f32::NEG_INFINITY,
        };
        // A table does not stretch by itself.
        let table = self.is_table(out.flow);
        let wanted = sizing.width.unwrap_or_else(|| {
            if across.stretches() && (!table || across.is_stretched()) {
                across.free().max(0.0)
            } else if table {
                // As Chromium has it, its area does not grow by an offset below nothing.
                self.shrink(out.flow, across.free().min(width))
            } else {
                self.shrink(out.flow, across.free())
            }
        });
        // Set to fill its area, its height is known before its contents.
        if sizing.height.is_none() && down.stretches() && (!table || down.is_stretched()) {
            sizing.height = Some(down.free().max(0.0));
        }
        let used = sizing.clamp_width(wanted);
        let index = self.open_alone(&Ask {
            flow: out.flow,
            sizing: &sizing,
            width: used,
            containing: (width, Some(height)),
            again: false,
            repeats: false,
        });
        let mut steps = std::mem::take(&mut self.steps);
        push_contents(&mut steps, &self.tree, out.flow);
        self.steps = steps;
        Some(OpenOut {
            index,
            parent,
            corner: (left, top),
            across,
            down,
            first,
            outs,
        })
    }

    /// Places a box out of the flow once what is in it is laid out.
    fn close_out_of_the_flow(&mut self, open: &OpenOut) {
        self.close_alone();
        let corner = self.boxes.get(open.index).map(|block| {
            let (left, top) = open.corner;
            (
                left + open.across.start(block.width),
                top + open.down.start(block.height),
            )
        });
        // In a box that is divided it goes into the part that it is at.
        let around = self.boxes.get(open.parent);
        let around = around.filter(|around| around.is_divided());
        let corner = corner.map(|at| around.map_or(at, |around| around.place_in_parts(at)));
        self.finish(open.first, open.outs);
        if let Some(block) = self.boxes.get_mut(open.first)
            && let Some(corner) = corner
        {
            block.parent = open.parent;
            (block.x, block.y) = corner;
        }
    }

    /// Finishes the boxes from `first` on, which were laid out together: every
    /// position becomes relative to the parent box, and `position: relative`
    /// moves what it moves. A child always comes after its parent in the list, so
    /// going backwards turns each child relative while its parent still has its
    /// own place. An inline block goes where its line has it. `outs` is the first
    /// box out of the flow found in them.
    fn finish(&mut self, first: usize, outs: usize) {
        let centred = &self.centred;
        let origin = |boxes: &[BlockBox], alone: &[bool], index: usize| {
            let own = boxes
                .get(index)
                .filter(|_| alone.get(index) == Some(&false));
            let (x, y) = own.map_or((0.0, 0.0), |block| (block.x, block.y));
            (x, y - centred.get(&index).unwrap_or(&0.0))
        };
        for out in self.outs.iter_mut().skip(outs) {
            let (x, y) = origin(&self.boxes, &self.alone, out.parent);
            (out.x, out.y) = (out.x - x, out.y - y);
        }
        for index in (first..self.boxes.len()).rev() {
            let (x, y) = origin(&self.boxes, &self.alone, index);
            let mut lines = std::mem::take(&mut self.boxes[index].lines);
            for line in &mut lines {
                line.y -= y;
                for piece in line.pieces.iter() {
                    if let Piece::Block {
                        index,
                        x: left,
                        y: top,
                        ..
                    } = piece
                        && let Some(block) = self.boxes.get_mut(*index)
                    {
                        (block.x, block.y) = (line.x + left, line.y + top);
                    }
                }
            }
            self.boxes[index].lines = lines;
            let children = std::mem::take(&mut self.boxes[index].children);
            for &child in &children {
                if let Some(child) = self.boxes.get_mut(child) {
                    (child.x, child.y) = (child.x - x, child.y - y);
                }
            }
            self.boxes[index].children = children;
        }
        for (block, shift) in self.boxes.iter_mut().zip(&self.shifts).skip(first) {
            (block.x, block.y) = (block.x + shift.0, block.y + shift.1);
        }
        if self.tree.layers.len() > 1 {
            self.note_inline_areas(first);
        }
    }

    /// Notes where the positioned inline elements on the lines of the boxes from
    /// `first` on are: from the start of the first part to the end of the last.
    fn note_inline_areas(&mut self, first: usize) {
        for (index, block) in self.boxes.iter().enumerate().skip(first) {
            for line in &block.lines {
                for piece in line.pieces.iter() {
                    let Piece::Inline(shape) = piece else {
                        continue;
                    };
                    let own = shape.layer.filter(|&at| {
                        let layer = self.tree.layers.get(at);
                        layer.is_some_and(|layer| layer.source == shape.source)
                    });
                    let Some(at) = own else {
                        continue;
                    };
                    let (x, y) = (line.x + shape.x, line.y + shape.y);
                    let edge = |side: usize| shape.border[side].width;
                    let start = [x + edge(LEFT), y + edge(TOP), 0.0, 0.0];
                    let (_, area) = self.inline_areas.entry(at).or_insert((index, start));
                    area[2] = x + shape.width - edge(RIGHT);
                    area[3] = y + shape.height - edge(BOTTOM);
                }
            }
        }
    }
}

/// Whether a block or more text comes next in the same box. What floats or is out of the
/// flow does not count.
fn a_block_follows(walk: &[Walk]) -> bool {
    let next = walk.iter().rev().find(|step| {
        let skipped = matches!(
            step,
            Walk::Close | Walk::Out(_) | Walk::Float(_) | Walk::OpenShrunk(_)
        );
        !skipped
    });
    let follows = |step: &Walk| {
        matches!(
            step,
            Walk::Open(_) | Walk::OpenAlone(_) | Walk::Paragraph(..) | Walk::Lines(..)
        )
    };
    next.is_some_and(follows)
}

/// How wide a block's content box is and how far its border box is from the
/// left, in a content box `containing` wide (CSS 2 section 10.3.3, left to
/// right). `align` is that of the box around it, which may move blocks, and `own` what
/// [`FlowBox::aligned`] says.
fn block_width(
    style: &ComputedStyle,
    sizing: &Sizing,
    containing: f32,
    align: TextAlign,
    own: Option<Alignment>,
) -> (f32, f32) {
    let margin = |side: usize| style.margin[side].resolve(containing);
    let (left, right) = (margin(LEFT), margin(RIGHT));
    let auto = |side: usize| style.margin[side] == Size::Auto;
    let filling = (containing - left - right - sizing.horizontal).max(0.0);
    let wanted = sizing.width.unwrap_or(filling);
    let width = sizing.clamp_width(wanted);
    if sizing.width.is_none() && width == wanted {
        return (width, left);
    }
    let rest = containing - width - sizing.horizontal;
    let left = match (auto(LEFT), auto(RIGHT)) {
        (true, _) if rest - left - right < 0.0 => 0.0,
        (true, true) => rest / 2.0,
        (true, false) => rest - right,
        // Over-constrained: the right margin gives way.
        (false, true) => left,
        (false, false) if let Some(own) = own => {
            left + spread(own, rest - left - right, 1, false).0
        }
        (false, false) => {
            let share = align.share_of_blocks();
            left + (rest - left - right).max(0.0) * share
        }
    };
    (width, left)
}

/// What decides where a box out of the flow goes along one direction (CSS 2
/// sections 10.3.7 and 10.6.4). Places are from the start of its area.
#[derive(Clone, Copy)]
struct Along {
    /// `left` and `right`, or `top` and `bottom`.
    before: Option<f32>,
    after: Option<f32>,
    /// `None` for `auto`.
    margins: [Option<f32>; 2],
    /// Where it would stand in the flow, or where the room for it starts, and
    /// [`Out::room`].
    stands: f32,
    room: Space,
    /// Where it goes between both ends, if the page says so.
    align: Option<Alignment>,
    /// How long its area is.
    whole: f32,
    /// The ends of what it is kept in, if it can be, where it is aligned.
    within: [f32; 2],
    /// Its borders and padding.
    edges: f32,
    /// Two `auto` margins are never smaller than this.
    lowest: f32,
}

impl Along {
    fn margin(&self, side: usize) -> f32 {
        self.margins[side].unwrap_or(0.0)
    }

    /// Both ends are set: without a size it reaches from one to the other, unless it is
    /// aligned between them.
    fn stretches(&self) -> bool {
        let moved = self.align.is_some_and(|align| align.at != Align::Stretch);
        self.before.is_some() && self.after.is_some() && !moved
    }

    /// The page asks for that, which stretches a table too.
    fn is_stretched(&self) -> bool {
        self.stretches() && self.align.is_some()
    }

    /// The room there is for its contents.
    fn free(&self) -> f32 {
        let Space { length, share, .. } = self.room;
        if share > 0.0 && self.before.is_none() && self.after.is_none() {
            // It grows from its place in that room as far as the nearer edge.
            let middle = self.stands + length * share;
            let (left, right) = (middle / share, (self.whole - middle) / (1.0 - share));
            return left.min(right).max(0.0) - self.margin(0) - self.margin(1) - self.edges;
        }
        let before = match (self.before, self.after) {
            (None, None) => self.stands,
            (before, _) => before.unwrap_or(0.0),
        };
        let after = self.after.unwrap_or(0.0);
        let between = (self.whole - before - after).max(0.0);
        between - self.margin(0) - self.margin(1) - self.edges
    }

    /// Where its border box starts when that is `length` long.
    fn start(&self, length: f32) -> f32 {
        match (self.before, self.after) {
            (None, None) => {
                let rest = self.room.length - length - self.margin(0) - self.margin(1);
                let rest = if self.room.safe { rest.max(0.0) } else { rest };
                self.stands + self.margin(0) + rest * self.room.share
            }
            (None, Some(after)) => self.whole - after - self.margin(1) - length,
            (Some(before), None) => before + self.margin(0),
            (Some(before), Some(after)) => {
                let rest = self.whole - before - after - length;
                if let (Some(align), [Some(first), Some(second)]) = (self.align, self.margins) {
                    let rest = rest - first - second;
                    let outer = length + first + second;
                    let at = before + spread(align, rest, 1, false).0;
                    if align.safe || align.is_unsafe {
                        return at + first;
                    }
                    // It leaves neither its room nor what it is kept in for that, if it can.
                    let [from, to] = self.within;
                    let last = to.max(self.whole - after) - outer;
                    return at.min(last).max(before.min(from)) + first;
                }
                before
                    + match self.margins {
                        [None, None] => (rest / 2.0).max(self.lowest),
                        [None, Some(after)] => rest - after,
                        [Some(margin), _] => margin,
                    }
            }
        }
    }
}

/// Adds what a box of the flow tree holds to the walk, first things on top.
fn push_contents(walk: &mut Vec<Walk>, tree: &FlowTree, flow: usize) {
    let Some(holder) = tree.boxes.get(flow) else {
        return;
    };
    if let Some(items) = holder.items {
        walk.push(match items {
            Items::Flex => Walk::Flex(flex::Step::Start(flow)),
            Items::Grid => Walk::Grid(grid::Step::Start(flow)),
        });
        return;
    }
    if holder.table.is_some() {
        walk.push(Walk::Table(table::Step::Start(flow)));
        return;
    }
    for (at, content) in holder.contents.iter().enumerate().rev() {
        match content {
            Content::Block(block) => walk.push(Walk::Open(*block)),
            Content::Lines(_) => walk.push(Walk::Paragraph(flow, at)),
            Content::Float(float) => {
                walk.extend([Walk::Float(*float), Walk::OpenShrunk(*float)]);
            }
            Content::Out(out) => walk.push(Walk::Out(*out)),
        }
    }
}

/// A paragraph by its box in the flow tree and its place there.
fn paragraph(tree: &FlowTree, flow: usize, at: usize) -> Option<&Arc<Paragraph>> {
    match tree.boxes.get(flow)?.contents.get(at)? {
        Content::Lines(paragraph) => Some(paragraph),
        Content::Block(_) | Content::Float(_) | Content::Out(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::tests::opaque;
    use crate::{Page, PageFile, Resources, Viewport};
    use std::sync::LazyLock;

    fn resources() -> Resources {
        static FONTS: LazyLock<Fonts> = LazyLock::new(crate::font::shipped);
        Resources {
            fonts: FONTS.clone(),
            ..Resources::default()
        }
    }

    /// Each element box with an `id`: its border box on the page. `wide.png` is
    /// a picture of 40 by 20 pixels.
    pub(super) fn laid_out(page: &str, scale: f32) -> (LayoutTree, Vec<(String, [f32; 4])>) {
        let [width, height] = [800.0, 600.0].map(|side: f32| (side * scale) as u32);
        let area = Viewport {
            width,
            height,
            scale,
            scrollbar: 0,
        };
        laid_out_in(page, area)
    }

    pub(super) fn laid_out_in(page: &str, area: Viewport) -> (LayoutTree, Vec<(String, [f32; 4])>) {
        let wide = PageFile {
            address: "rust-browser:test/wide.png".into(),
            bytes: opaque(40, 20),
        };
        let resources = Resources {
            images: vec![wide],
            ..resources()
        };
        let mut page = Page::load(page.as_bytes(), "rust-browser:test/t", resources);
        assert!(page.set_viewport(area));
        page.lay_out();
        let tree = page.drawing.take().unwrap().tree;
        let document = page.document;
        let mut found = Vec::new();
        for (block, place) in tree.boxes.iter().zip(tree.places()) {
            if block.pseudo.is_none()
                && let Some(id) = document.element(block.node).and_then(|e| e.attribute("id"))
            {
                let rect = [place.left, place.top, block.width, block.height];
                found.push((id.to_owned(), rect));
            }
        }
        (tree, found)
    }

    /// The `id` of an element and where its box is: left, top, width and height.
    type Named = (&'static str, [f32; 4]);

    /// Checks where boxes are, all from one layout. The numbers are Edge's.
    pub(super) fn assert_rects(page: &str, expected: &[(&str, [f32; 4])]) {
        assert_rects_of(&format!("{BARE}{page}"), expected);
    }

    /// The same for a page without a doctype.
    pub(super) fn assert_quirks_rects(page: &str, expected: &[(&str, [f32; 4])]) {
        let bare = BARE.trim_start_matches("<!DOCTYPE html>");
        assert_rects_of(&format!("{bare}{page}"), expected);
    }

    fn assert_rects_of(page: &str, expected: &[(&str, [f32; 4])]) {
        let (_, found) = laid_out(page, 1.0);
        for (id, rect) in expected {
            let got = found.iter().find(|(name, _)| name == id);
            assert_eq!(got.map(|(_, rect)| rect), Some(rect), "#{id} in {page}");
            let times = found.iter().filter(|(name, _)| name == id).count();
            assert_eq!(times, 1, "#{id} in {page}");
        }
    }

    #[test]
    fn justify_self_moves_blocks_and_makes_them_as_wide_as_their_contents() {
        for (style, rect) in [
            (
                "justify-self: center; width: 50px",
                [125.0, 0.0, 50.0, 10.0],
            ),
            ("justify-self: end", [290.0, 0.0, 10.0, 10.0]),
            (
                "justify-self: center; margin-left: 20px; width: 50px",
                [135.0, 0.0, 50.0, 10.0],
            ),
            (
                "justify-self: center; margin-left: auto; width: 50px",
                [250.0, 0.0, 50.0, 10.0],
            ),
            ("justify-self: stretch; width: 50px", [0.0, 0.0, 50.0, 10.0]),
            (
                "justify-self: center; width: 350px",
                [-25.0, 0.0, 350.0, 10.0],
            ),
            (
                "justify-self: safe center; width: 350px",
                [0.0, 0.0, 350.0, 10.0],
            ),
            (
                "justify-self: center; display: flow-root",
                [145.0, 0.0, 10.0, 10.0],
            ),
            (
                "justify-self: end; float: left; width: 50px",
                [0.0, 0.0, 50.0, 10.0],
            ),
        ] {
            let page = format!(
                "<div style='width: 300px'><div id=x style='{style}'>\
                 <b class=t style='display: block'></b></div></div>"
            );
            assert_rects(&page, &[("x", rect)]);
        }
        for (inside, rect) in [
            ("<div id=x class=t></div>", [145.0, 0.0, 10.0, 10.0]),
            ("<table id=x><td class=t></table>", [142.0, 0.0, 16.0, 16.0]),
            (
                "<div id=x style='display: flex'><b class=t></b></div>",
                [145.0, 0.0, 10.0, 10.0],
            ),
            // The inline element between them has no `justify-items`.
            (
                "<span><div id=x class=t></div></span>",
                [0.0, 0.0, 10.0, 10.0],
            ),
            ("<i id=x></i>", [0.0, 0.0, 100.0, 10.0]),
            (
                "<div id=x style='min-width: 50px; height: 5px'></div>",
                [125.0, 0.0, 50.0, 5.0],
            ),
            (
                "<div class=l style='width: 100px; height: 50px'></div>\
                 <div id=x style='display: flow-root'><b class=t style='display: block'></b></div>",
                [195.0, 0.0, 10.0, 10.0],
            ),
        ] {
            let page = format!("<div style='width: 300px; justify-items: center'>{inside}</div>");
            assert_rects(&page, &[("x", rect)]);
        }
        assert_rects(
            "<table style='width: 300px; border-spacing: 0; justify-items: center'>\
             <caption id=x style='justify-self: center'><b class=t style='display: block'></b>\
             </caption><td></table>",
            &[("x", [0.0, 0.0, 300.0, 10.0])],
        );
    }

    #[test]
    fn boxes_out_of_the_flow_are_aligned_between_their_ends() {
        for (style, rect) in [
            (
                "left: 0; right: 0; justify-self: center; width: 20px",
                [90.0, 0.0, 20.0, 10.0],
            ),
            (
                "left: 0; right: 0; justify-self: center",
                [95.0, 0.0, 10.0, 10.0],
            ),
            (
                "left: 0; right: 0; justify-self: end; margin: auto; width: 20px",
                [90.0, 0.0, 20.0, 10.0],
            ),
            (
                "left: 10px; justify-self: center; width: 20px",
                [10.0, 0.0, 20.0, 10.0],
            ),
            ("justify-self: end; width: 20px", [180.0, 0.0, 20.0, 10.0]),
            (
                "top: 0; bottom: 0; align-self: center; width: 5px",
                [0.0, 25.0, 5.0, 10.0],
            ),
            // It does not leave its area if it can help it.
            (
                "left: 0; right: 0; width: 250px; justify-self: center",
                [0.0, 0.0, 250.0, 10.0],
            ),
            (
                "left: 0; right: 0; justify-self: stretch; width: 20px",
                [0.0, 0.0, 20.0, 10.0],
            ),
            (
                "left: 0; right: 0; justify-self: end; margin-left: auto",
                [190.0, 0.0, 10.0, 10.0],
            ),
            (
                "top: 0; bottom: 0; align-self: center; width: 5px; margin: 10px 20px 0",
                [20.0, 30.0, 5.0, 10.0],
            ),
        ] {
            let page = format!(
                "<div style='position: relative; width: 200px; height: 60px'>\
                 <div id=x class=a style='{style}'><b class=t style='display: block'></b></div></div>"
            );
            assert_rects(&page, &[("x", rect)]);
        }
        for (style, x, width) in [
            ("20px; right: 10px; justify-self: end", 0.0, 290.0),
            ("20px; right: 10px; justify-self: safe end", 20.0, 290.0),
            ("20px; right: 10px; justify-self: unsafe end", -30.0, 320.0),
            ("20px; right: 10px; justify-self: end", 0.0, 320.0),
            ("20px; right: 10px; justify-self: start", 10.0, 290.0),
            (
                "20px; right: 10px; justify-self: unsafe center",
                10.0,
                290.0,
            ),
            ("-20px; right: -10px; justify-self: end", -10.0, 320.0),
            ("-20px; right: -10px; justify-self: center", -20.0, 360.0),
        ] {
            let page = format!(
                "<div style='position: relative; width: 300px; height: 60px'>\
                 <b id=x class=a style='width: {width}px; height: 5px; left: {style}'></b></div>"
            );
            assert_rects(&page, &[("x", [x, 0.0, width, 5.0])]);
        }
        for (align, rect) in [
            ("stretch", [0.0, 0.0, 300.0, 16.0]),
            ("center", [142.0, 0.0, 16.0, 16.0]),
        ] {
            let page = format!(
                "<div style='position: relative; width: 300px; height: 60px'>\
                 <table id=x class=a style='left: 0; right: 0; justify-self: {align}'>\
                 <td class=t></table></div>"
            );
            assert_rects(&page, &[("x", rect)]);
        }
        assert_rects(
            "<div style='position: relative; width: 300px; justify-items: end'>\
             <div id=x class='a t'></div>\
             <div id=y class='a t' style='left: 0; right: 0'></div></div>",
            &[
                ("x", [290.0, 0.0, 10.0, 10.0]),
                ("y", [0.0, 0.0, 10.0, 10.0]),
            ],
        );
    }

    #[test]
    fn centred_elements_move_the_blocks_in_them() {
        for (page, rect) in [
            (
                "<center><div id=x class=t style='width: 100px'>",
                [350.0, 0.0, 100.0, 10.0],
            ),
            (
                "<center><div id=x class=t style='margin-left: 50px; width: 100px'>",
                [375.0, 0.0, 100.0, 10.0],
            ),
            (
                "<center><div id=x class=t style='margin: 0 50px 0 10px; width: 100px'>",
                [330.0, 0.0, 100.0, 10.0],
            ),
            (
                "<center><div id=x class=t style='margin-left: auto; width: 100px'>",
                [700.0, 0.0, 100.0, 10.0],
            ),
            (
                "<div align=right><div id=x class=t style='margin-right: 20px; width: 100px'>",
                [680.0, 0.0, 100.0, 10.0],
            ),
            (
                "<div align=right><div><div id=x class=t style='width: 100px'>",
                [700.0, 0.0, 100.0, 10.0],
            ),
            (
                "<div align=right><div align=left><div id=x class=t>",
                [0.0, 0.0, 10.0, 10.0],
            ),
            (
                "<div align=right><div align=justify><div id=x class=t>",
                [0.0, 0.0, 10.0, 10.0],
            ),
            // The CSS property moves only text.
            (
                "<center><div style='text-align: left'><div id=x class=t>",
                [0.0, 0.0, 10.0, 10.0],
            ),
            (
                "<div style='text-align: center'><div id=x class=t>",
                [0.0, 0.0, 10.0, 10.0],
            ),
            (
                "<center><div id=x class=t style='width: 1000px'>",
                [0.0, 0.0, 1000.0, 10.0],
            ),
            (
                "<center><div id=x class=t style='width: auto; max-width: 100px; margin: 0 7px'>",
                [350.0, 0.0, 100.0, 10.0],
            ),
            // Beside a float, in what is left of the room.
            (
                "<center><div class='l s'></div>\
                 <div id=x class=t style='overflow: hidden; width: 100px'>",
                [380.0, 0.0, 100.0, 10.0],
            ),
            (
                "<center><div style='display: flex'><div id=x class=t>",
                [0.0, 0.0, 10.0, 10.0],
            ),
            // What is out of the flow starts where a line would.
            ("<center><span id=x class='a s'>", [400.0, 0.0, 60.0, 20.0]),
            (
                "<div align=right><span id=x class='a s'>",
                [800.0, 0.0, 60.0, 20.0],
            ),
            ("<center><div id=x class='a s'>", [0.0, 0.0, 60.0, 20.0]),
        ] {
            assert_rects(page, &[("x", rect)]);
        }
    }

    #[test]
    fn tables_and_their_cells_align_what_is_in_them() {
        // A centred table does not centre what is in its cells.
        assert_rects(
            "<center><table id=t width=200 cellspacing=0 cellpadding=0>\
             <tr><td><div id=d class=t></div></table>",
            &[
                ("t", [300.0, 0.0, 200.0, 10.0]),
                ("d", [300.0, 0.0, 10.0, 10.0]),
            ],
        );
        assert_rects(
            "<div align=right><table id=x align=center width=100 cellspacing=0 cellpadding=0>\
             <tr><td><div class=t></div></table>",
            &[("x", [350.0, 0.0, 100.0, 10.0])],
        );
        assert_rects(
            "<table width=400 cellspacing=0 cellpadding=0><caption>\
             <div id=c class=t style='width: 50px'></div></caption>\
             <tr align=right><td><div id=d class=t style='width: 50px'></div></table>",
            &[
                ("c", [175.0, 0.0, 50.0, 10.0]),
                ("d", [350.0, 10.0, 50.0, 10.0]),
            ],
        );
        assert_rects(
            "<center><table id=x width=85%><tr><td><div class=t></div></table>",
            &[("x", [60.0, 0.0, 680.0, 16.0])],
        );
    }

    #[test]
    fn a_line_break_goes_below_the_floats_it_clears() {
        let float = "<div class='l s' style='height: 50px'></div>";
        for (page, height) in [
            (format!("<div id=x>{float}x<br clear=all></div>"), 50.0),
            (
                format!("<div id=x>{float}x<br style='clear: both'></div>"),
                50.0,
            ),
            (format!("<div id=x>{float}<br clear=all></div>"), 50.0),
            (format!("<div id=x>{float}x<br clear=right></div>"), 18.0),
            ("<div id=x>x<br clear=all></div>".to_owned(), 18.0),
            (format!("<div id=x>{float}x<br clear=all>y</div>"), 68.0),
            (
                format!("<div id=x>{float}<span>x<br clear=left></span></div>"),
                50.0,
            ),
        ] {
            let page = format!("{page}<p id=p style='margin: 5px 0'>x");
            assert_rects(
                &page,
                &[
                    ("x", [0.0, 0.0, 800.0, height]),
                    ("p", [0.0, height + 5.0, 800.0, 18.0]),
                ],
            );
        }
        // Only the floats at the side it names.
        assert_rects(
            "<div class=r style='height: 50px'>r</div><div class=l style='height: 30px'>l</div>\
             x<br clear=left><i id=x></i>",
            &[("x", [0.0, 30.0, 100.0, 10.0])],
        );
    }

    #[test]
    fn a_float_after_a_line_break_that_clears_starts_below_the_others() {
        let float = |id: &str, side: &str| {
            format!("<div id={id} class={side} style='width: 60px; height: 100px'></div>")
        };
        let (first, left, right) = (float("a", "l"), float("x", "l"), float("x", "r"));
        // Edge's numbers.
        for (page, x, p) in [
            (format!("{first}A<br clear=all>{left}"), [0.0, 100.0], 100.0),
            (
                format!("<div>{first}A<br clear=all>{right}</div>"),
                [740.0, 100.0],
                100.0,
            ),
            (format!("{first}A<br>{left}"), [60.0, 18.0], 18.0),
        ] {
            assert_rects(
                &format!("{page}<p id=p style='margin: 0'>B</p>"),
                &[
                    ("a", [0.0, 0.0, 60.0, 100.0]),
                    ("x", [x[0], x[1], 60.0, 100.0]),
                    ("p", [0.0, p, 800.0, 18.0]),
                ],
            );
        }
    }

    #[test]
    fn a_horizontal_rule_stands_beside_floats() {
        // Edge's numbers.
        for (rule, x) in [
            ("<hr id=x>", [60.0, 740.0]),
            ("<hr id=x width=50%>", [229.0, 402.0]),
            ("<hr id=x align=right width=100>", [698.0, 102.0]),
        ] {
            assert_rects(
                &format!("<div class=l style='width: 60px; height: 100px'></div>t{rule}"),
                &[("x", [x[0], 26.0, x[1], 2.0])],
            );
        }
    }

    #[test]
    fn replies_of_a_discussion_are_indented_by_their_level() {
        let page = include_str!("../pages/discussion.html");
        let (_, found) = laid_out(page, 1.0);
        let rects = |prefix: &str| -> Vec<[f32; 4]> {
            let named = found.iter().filter(|(id, _)| id.starts_with(prefix));
            named.map(|(_, rect)| *rect).collect()
        };
        let replies = rects("reply-");
        let level = |rect: &[f32; 4]| (rect[0] - replies[0][0]) / 40.0;
        let levels: Vec<f32> = replies.iter().map(level).collect();
        assert_eq!(levels, [0.0, 1.0, 2.0, 3.0, 1.0, 0.0, 1.0]);
        // One below the other.
        for pair in replies.windows(2) {
            assert!(pair[0][1] + pair[0][3] < pair[1][1], "{pair:?}");
        }
        // As wide as it says, and in the middle.
        let [x, _, width, _] = rects("page")[0];
        assert!((width - 784.0 * 0.85).abs() < 0.01, "{width}");
        assert!((x + width / 2.0 - 400.0).abs() < 0.01, "{x}");
    }

    #[test]
    fn pictures_stand_where_their_attributes_say() {
        for (attributes, rect) in [
            ("align=middle", [8.0, 4.0, 40.0, 20.0]),
            ("align=center", [8.0, 4.0, 40.0, 20.0]),
            ("align=top", [8.0, 0.0, 40.0, 20.0]),
            ("align=left", [0.0, 0.0, 40.0, 20.0]),
            ("align=right", [760.0, 0.0, 40.0, 20.0]),
            ("hspace=5 vspace=3", [13.0, 3.0, 40.0, 20.0]),
            ("hspace=10%", [88.0, 0.0, 40.0, 20.0]),
            ("border=2", [8.0, 0.0, 44.0, 24.0]),
        ] {
            let page = format!("x<img id=x src=wide.png width=40 height=20 {attributes}>");
            assert_rects(&page, &[("x", rect)]);
        }
        // In quirks mode text keeps three pixels away from a picture at its left.
        let page = "<img src=wide.png width=60 height=20 align=left><i id=x></i>";
        assert_rects(page, &[("x", [60.0, 0.0, 100.0, 10.0])]);
        assert_quirks_rects(page, &[("x", [63.0, 0.0, 100.0, 10.0])]);
    }

    /// The numbers are Edge's.
    #[test]
    fn a_clamped_box_ends_after_so_many_lines() {
        let old = "display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; \
            overflow: hidden; width: 30px";
        // What the box says besides, what is in it, and the top and height of each element.
        type Place<'a> = (&'a str, [f32; 2]);
        let cases: [(&str, &str, &[Place]); 38] = [
            ("", "aaa bbb ccc ddd", &[("x", [0.0, 20.0])]),
            ("", "aaa bbb", &[("x", [0.0, 20.0])]),
            ("", "aaa", &[("x", [0.0, 10.0])]),
            (
                "overflow: visible",
                "aaa bbb ccc",
                &[("x", [0.0, 20.0]), ("y", [20.0, 10.0])],
            ),
            (
                "padding: 3px; border: 1px solid",
                "aaa bbb ccc",
                &[("x", [0.0, 28.0])],
            ),
            ("height: 35px", "aaa bbb ccc", &[("x", [0.0, 35.0])]),
            ("min-height: 33px", "aaa bbb ccc", &[("x", [0.0, 33.0])]),
            ("max-height: 13px", "aaa bbb ccc", &[("x", [0.0, 13.0])]),
            (
                "-webkit-line-clamp: none",
                "aaa bbb ccc ddd",
                &[("x", [0.0, 40.0])],
            ),
            ("display: block", "aaa bbb ccc ddd", &[("x", [0.0, 40.0])]),
            // The lines of all blocks in it count, and each of those ends there too.
            (
                "",
                "<p id=a>aaa</p><p id=b>bbb ccc</p><p id=c>ddd</p>",
                &[
                    ("x", [0.0, 20.0]),
                    ("a", [0.0, 10.0]),
                    ("b", [10.0, 10.0]),
                    ("c", [20.0, 10.0]),
                ],
            ),
            (
                "",
                "<p id=a style='padding-bottom: 4px'>aaa bbb ccc</p><p id=b>ddd</p>",
                &[("x", [0.0, 24.0]), ("a", [0.0, 24.0]), ("b", [24.0, 10.0])],
            ),
            (
                "",
                "<div id=a><p id=b style='margin-bottom: 6px; border-bottom: 2px solid'>aaa bbb</p>\
                 </div><p id=c>ddd</p>",
                &[
                    ("x", [0.0, 22.0]),
                    ("a", [0.0, 22.0]),
                    ("b", [0.0, 22.0]),
                    ("c", [22.0, 10.0]),
                ],
            ),
            (
                "",
                "<p id=a style='margin: 5px 0'>aaa</p><p id=b style='margin: 5px 0'>bbb ccc</p>",
                &[("x", [0.0, 30.0]), ("a", [5.0, 10.0]), ("b", [20.0, 10.0])],
            ),
            ("", "aaa<br><br>bbb", &[("x", [0.0, 20.0])]),
            // It never grows for its floats.
            (
                "",
                "<div style='float: left; width: 5px; height: 50px'></div>aa",
                &[("x", [0.0, 10.0])],
            ),
            // The last margin only goes away if another block follows.
            (
                "",
                "<p id=a style='margin: 7px 0'>aaa bbb</p>",
                &[("x", [0.0, 34.0]), ("a", [7.0, 20.0])],
            ),
            (
                "",
                "<p id=a style='margin-bottom: 9px'>aaa bbb</p><p id=b></p>",
                &[("x", [0.0, 20.0]), ("a", [0.0, 20.0]), ("b", [29.0, 0.0])],
            ),
            (
                "",
                "<p style='margin-bottom: 9px'>aaa bbb</p><p style='float: left'>q</p>",
                &[("x", [0.0, 29.0])],
            ),
            (
                "",
                "<p style='margin-bottom: 9px'>aaa bbb</p><p style='position: absolute'>q</p>",
                &[("x", [0.0, 29.0])],
            ),
            (
                "",
                "<div id=a style='padding-bottom: 3px'><p style='margin-bottom: 9px'>aaa bbb</p>\
                 </div>",
                &[("x", [0.0, 32.0]), ("a", [0.0, 32.0])],
            ),
            (
                "",
                "<p style='margin-bottom: 9px'>aaa bbb</p><div style='display: flow-root'>q</div>",
                &[("x", [0.0, 20.0])],
            ),
            (
                "",
                "<p style='margin-bottom: 9px'>aaa bbb</p><div style='display: flex'></div>",
                &[("x", [0.0, 20.0])],
            ),
            (
                "",
                "<div style='padding-bottom: 3px'><p style='margin-bottom: 9px'>aaa bbb</p></div><p>q</p>",
                &[("x", [0.0, 23.0])],
            ),
            (
                "",
                "<p style='margin-bottom: 9px'>aaa bbb</p> <!-- --> ",
                &[("x", [0.0, 29.0])],
            ),
            ("", "aaa<br>bbb<br>", &[("x", [0.0, 20.0])]),
            (
                "",
                "aaa bbb<p style='margin: 9px 0'></p>",
                &[("x", [0.0, 20.0])],
            ),
            (
                "",
                "<p style='margin-bottom: 9px'>aaa bbb</p><p style='float: left'>q</p><p>q</p>",
                &[("x", [0.0, 20.0])],
            ),
            (
                "",
                "<p style='margin-bottom: 9px'>aaa bbb</p><p style='float: left'>q</p>q",
                &[("x", [0.0, 20.0])],
            ),
            (
                "",
                "<p style='margin-bottom: 9px'>aaa bbb</p><p style='position: absolute'>q</p><p>q</p>",
                &[("x", [0.0, 20.0])],
            ),
            (
                "",
                "<div><p style='margin-bottom: 9px'>aaa bbb</p><p style='float: left'>q</p></div><p>q</p>",
                &[("x", [0.0, 20.0])],
            ),
            (
                "",
                "<p style='margin-bottom: 9px'>aaa bbb</p><table><td>q</table>",
                &[("x", [0.0, 20.0])],
            ),
            // Not those of a box that is laid out on its own.
            (
                "",
                "<p id=a style='overflow: hidden'>aaa bbb ccc</p>ddd",
                &[("x", [0.0, 40.0]), ("a", [0.0, 30.0])],
            ),
            (
                "",
                "<p id=a style='display: flex'>aaa</p>bbb ccc ddd",
                &[("x", [0.0, 30.0]), ("a", [0.0, 10.0])],
            ),
            (
                "",
                "aaa bbb ccc <b id=a style='position: absolute; font: inherit'>zz</b>",
                &[("x", [0.0, 20.0]), ("a", [20.0, 10.0])],
            ),
            (
                "display: -webkit-inline-box; vertical-align: top",
                "aaa bbb ccc",
                &[("x", [0.0, 20.0])],
            ),
            // Without a clamp its contents are flex items, one below the other.
            (
                "-webkit-line-clamp: none",
                "aaa bbb<p id=a style='margin: 3px 0'>d</p>",
                &[("x", [0.0, 36.0]), ("a", [23.0, 10.0])],
            ),
            // Or beside each other.
            (
                "-webkit-box-orient: horizontal; width: 90px",
                "aaa bbb<p id=a style='margin: 3px'>d</p>",
                &[("x", [0.0, 16.0]), ("a", [3.0, 10.0])],
            ),
        ];
        for (more, contents, places) in cases {
            let page = format!(
                "{BARE}<style>p {{ margin: 0 }} #x {{ font: 10px/10px monospace; {old}; {more} }}\
                 </style><div id=x>{contents}</div><div id=y style='height: 10px'></div>"
            );
            for (id, place) in places {
                let [_, top, _, height] = rect(&page, id);
                assert_eq!([top, height], *place, "#{id} of {more} {contents}");
            }
        }
    }

    /// The sizes are Edge's.
    #[test]
    fn a_film_has_a_box_of_its_own_size() {
        let cases = [
            ("", [300.0, 150.0]),
            ("width=100", [100.0, 150.0]),
            ("width=50% height=100", [150.0, 100.0]),
            ("width=20 height=20 hspace=4 border=3", [20.0, 20.0]),
            ("style='width: 100px'", [100.0, 150.0]),
            ("style='height: 75px'", [300.0, 75.0]),
            ("style='max-width: 100px'", [100.0, 150.0]),
            ("style='min-height: 200px'", [300.0, 200.0]),
            (
                "width=5 height=7 style='display: block; width: 100px'",
                [100.0, 7.0],
            ),
            // One side follows from the other only by what both attributes say.
            (
                "width=100 height=50 style='width: 200px; height: auto'",
                [200.0, 100.0],
            ),
            (
                "width=200 height=50 style='max-width: 100px; height: auto'",
                [100.0, 25.0],
            ),
            ("width=200 height=50 style='width: auto'", [200.0, 50.0]),
            (
                "width=200 height=50 style='width: auto; height: auto'",
                [300.0, 75.0],
            ),
            ("width=50% height=50 style='height: auto'", [150.0, 150.0]),
            (
                "width=200 height=50 style='height: auto; padding: 3px; border: 1px solid'",
                [208.0, 58.0],
            ),
        ];
        for (attributes, size) in cases {
            for contents in ["", "<source src=a><p>words in its place</p>"] {
                let page = format!(
                    "{BARE}<div style='width: 300px'><video id=x {attributes}>{contents}</video>"
                );
                let [_, _, width, height] = rect(&page, "x");
                assert_eq!([width, height], size, "{attributes} {contents}");
            }
        }
        let flex = format!("{BARE}<div style='display: flex; width: 100px'><video id=x>");
        assert_eq!(rect(&flex, "x")[2..], [300.0, 150.0]);
    }

    /// The places are Edge's.
    #[test]
    fn a_transform_moves_a_box_and_all_in_it() {
        let size = "width: 100px; height: 20px";
        let small = "margin: 0; width: 5px; height: 5px; left: 0; top: 0";
        for (page, id, place) in [
            (
                format!("<p id=x style='{size}; transform: translateX(-50%)'>"),
                "x",
                [-50.0, 0.0, 100.0, 20.0],
            ),
            (
                format!(
                    "<p id=x style='{size}; padding: 5px; border: 1px solid; transform: translate(10%, 50%)'>"
                ),
                "x",
                [11.2, 16.0, 112.0, 32.0],
            ),
            (
                format!(
                    "<p id=x style='{size}; transform: translate(10px) translateY(4px) translateX(1em)'>"
                ),
                "x",
                [20.0, 4.0, 100.0, 20.0],
            ),
            // What follows it stays where it is.
            (
                format!(
                    "<p style='{size}; transform: translate(9px, 9px)'></p><p id=x style='{size}'>"
                ),
                "x",
                [0.0, 20.0, 100.0, 20.0],
            ),
            (
                format!("<p id=x style='{size}; transform: translate(calc(50% + 3px), 0)'>"),
                "x",
                [53.0, 0.0, 100.0, 20.0],
            ),
            (
                format!(
                    "<p id=x style='{size}; position: relative; left: 5px; transform: translate(7px)'>"
                ),
                "x",
                [12.0, 0.0, 100.0, 20.0],
            ),
            (
                format!("<p id=x style='{size}; transform: translate3d(7px, 8px, 0)'>"),
                "x",
                [7.0, 8.0, 100.0, 20.0],
            ),
            (
                "<p id=x style='position: absolute; left: 50%; width: 100px; margin: 0 auto; \
                  height: 9px; transform: translateX(-50%)'>"
                    .to_owned(),
                "x",
                [100.0, 0.0, 100.0, 9.0],
            ),
            // It contains the boxes in it that are out of the flow, fixed ones too.
            (
                format!(
                    "<p style='transform: translate(10px, 12px); height: 50px'><b id=x style='position: absolute; {small}'>"
                ),
                "x",
                [10.0, 12.0, 5.0, 5.0],
            ),
            (
                format!(
                    "<p style='transform: translate(10px, 12px); height: 50px'><b id=x style='position: fixed; {small}'>"
                ),
                "x",
                [10.0, 12.0, 5.0, 5.0],
            ),
            (
                format!(
                    "<p style='transform: translate(0); height: 50px; margin-left: 20px'><b id=x style='position: absolute; {small}'>"
                ),
                "x",
                [20.0, 0.0, 5.0, 5.0],
            ),
            (
                "<i id=x style='transform: translate(10px, 10px)'></i>".to_owned(),
                "x",
                [10.0, 10.0, 100.0, 10.0],
            ),
            // An element in text is not moved, and contains nothing.
            (
                format!(
                    "<p style='margin-left: 9px'><s style='transform: translate(9px)'>a<b id=x style='position: absolute; {small}'>"
                ),
                "x",
                [0.0, 0.0, 5.0, 5.0],
            ),
        ] {
            let page = format!(
                "{BARE}<style>p {{ margin: 0 }}</style>\
                 <div style='position: relative; width: 300px; font-size: 10px'>{page}"
            );
            let found = rect(&page, id);
            let is_near = found.iter().zip(place).all(|(a, b)| (a - b).abs() < 0.02);
            assert!(is_near, "{found:?} and not {place:?} in {page}");
        }
    }

    #[test]
    fn the_page_scrolls_to_a_moved_box() {
        let moved = "<p style='margin: 0; height: 10px; transform: translateY(300px)'></p>";
        assert_eq!(page_height(moved), 310.0);
        assert_eq!(page_height(&moved.replace("300", "-300")), 10.0);
    }

    /// Every space takes its room, also at the end of a line, and a line may end after each.
    /// The heights, widths and places are Edge's.
    #[test]
    fn break_spaces_gives_every_space_its_room() {
        let mono = "font: 10px/10px monospace; white-space: break-spaces";
        for (width, text, height) in [
            (21, "aaa bbbc", 20.0),
            (27, "aaa   bbbc", 30.0),
            (27, "aaa      c", 30.0),
            (27, "aa aaa c", 30.0),
            (21, "aaa \nbc", 20.0),
            (21, "aaa  \nbc", 30.0),
            (27, "aaa   ", 20.0),
            (27, "aaa \n", 10.0),
            (33, "a\tbc", 20.0),
            (63, "a\tbc", 10.0),
            (27, "  aaac", 20.0),
            (27, "aaa <br>bc", 20.0),
            (27, "aaa &nbsp; bc", 20.0),
        ] {
            let page = format!("{BARE}<div id=x style='{mono}; width: {width}px'>{text}</div>");
            assert_eq!(rect(&page, "x")[3], height, "{text:?} in {width}");
        }
        for (style, text, width, height) in [
            ("width: min-content", "aaa bb", 24.02, 20.0),
            ("width: min-content", "aaa  ", 24.02, 20.0),
            ("width: min-content", "  a", 6.02, 30.0),
            ("float: left", "aaa bb  ", 48.02, 10.0),
        ] {
            // The least width is that of a cell without room.
            let page = if style == "float: left" {
                format!("{BARE}<div id=x style='{mono}; {style}'>{text}</div>")
            } else {
                format!(
                    "{BARE}<table cellspacing=0 style='width: 0'><td id=x \
                     style='{mono}; padding: 0'>{text}</table>"
                )
            };
            let [_, _, right, down] = rect(&page, "x");
            assert!((right - width).abs() < 0.05, "{text:?}: {right}");
            assert_eq!(down, height, "{text:?}");
        }
        for (width, text, left) in [
            (27, "aaa <u id=y>b</u>", 20.98),
            (39, "aaa <u id=y>b</u>  c", 26.97),
        ] {
            let page = format!(
                "{BARE}<style>u {{ display: inline-block }}</style>\
                 <div style='{mono}; text-align: right; width: {width}px'>{text}</div>"
            );
            let x = rect(&page, "y")[0];
            assert!((x - left).abs() < 0.05, "{text:?}: {x}");
        }
    }

    /// Menus that open with a click stand on pages like this.
    #[test]
    fn a_closed_menu_makes_the_page_no_longer() {
        let menu = "<div style='position: absolute; height: 0; visibility: hidden; \
                    overflow: hidden auto'><div style='height: 9000px'>a</div></div>";
        assert_eq!(
            page_height(&format!("<div style='height: 50px'></div>{menu}")),
            50.0
        );
    }

    fn page_height(page: &str) -> f32 {
        laid_out(&format!("{BARE}{page}"), 1.0).0.reach[1]
    }

    pub(super) const BARE: &str = "<!DOCTYPE html><style>body { margin: 0 }\
        .l { float: left } .r { float: right } .a { position: absolute }\
        .s { width: 60px; height: 20px } .t { width: 10px; height: 10px }\
        i { display: inline-block; width: 100px; height: 10px; vertical-align: top }</style>";

    pub(super) fn rect(page: &str, id: &str) -> [f32; 4] {
        rect_at(page, id, 1.0)
    }

    fn rect_at(page: &str, id: &str, scale: f32) -> [f32; 4] {
        let (_, found) = laid_out(page, scale);
        found
            .into_iter()
            .find(|(name, _)| name == id)
            .unwrap_or_else(|| panic!("no box #{id}"))
            .1
    }

    const PAGE: &str = "<!DOCTYPE html><style>body { margin: 0 } div { height: 10px }</style>";

    #[test]
    fn the_page_area_is_the_least_height_of_the_root_and_the_body_in_quirks_mode() {
        let pages: &[(&str, &[Named])] = &[
            (
                "<html id=h><body id=b style='margin:10px'><div class=t></div>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [10.0, 10.0, 780.0, 580.0]),
                ],
            ),
            (
                "<html id=h style='height:200px'><body id=b style='margin:10px'><div id=x style='height:50%'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 200.0]),
                    ("b", [10.0, 10.0, 780.0, 180.0]),
                    ("x", [10.0, 10.0, 780.0, 90.0]),
                ],
            ),
            (
                "<html id=h style='margin:5px;border:3px solid;padding:2px'><body id=b style='border:1px solid;padding:4px'><div id=x style='height:50%'>",
                &[
                    ("h", [5.0, 5.0, 790.0, 590.0]),
                    ("b", [10.0, 10.0, 780.0, 580.0]),
                    ("x", [15.0, 15.0, 770.0, 285.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='max-height:100px'><div id=x style='height:50%'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 100.0]),
                    ("x", [0.0, 0.0, 800.0, 50.0]),
                ],
            ),
            (
                "<html id=h style='max-height:100px'><body id=b><div id=x style='height:50%'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 100.0]),
                    ("b", [0.0, 0.0, 800.0, 100.0]),
                    ("x", [0.0, 0.0, 800.0, 50.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='float:left'><div id=x style='height:50%;width:5px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 5.0, 300.0]),
                    ("x", [0.0, 0.0, 5.0, 300.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='position:absolute'><div id=x style='height:50%;width:5px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 5.0, 0.0]),
                    ("x", [0.0, 0.0, 5.0, 0.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='display:inline-block'><div id=x style='height:50%;width:5px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 5.0, 300.0]),
                    ("x", [0.0, 0.0, 5.0, 300.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='display:flex'><div id=x style='height:50%;width:5px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 600.0]),
                    ("x", [0.0, 0.0, 5.0, 300.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='display:flow-root;margin:9px'><div id=x style='height:50%;width:5px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [9.0, 9.0, 782.0, 582.0]),
                    ("x", [9.0, 9.0, 5.0, 291.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='margin:8px'><div id=x style='margin:30px 0;height:20px'></div>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [8.0, 30.0, 784.0, 540.0]),
                    ("x", [8.0, 30.0, 784.0, 20.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='box-sizing:border-box;padding:10px'><div id=x style='height:100%'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 600.0]),
                    ("x", [10.0, 10.0, 780.0, 580.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='position:relative'><div id=x style='position:relative;top:50%;height:20px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 600.0]),
                    ("x", [0.0, 300.0, 800.0, 20.0]),
                ],
            ),
            (
                "<html id=h><body id=b><div id=a><div id=x style='position:relative;top:50%;height:20px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 600.0]),
                    ("a", [0.0, 0.0, 800.0, 20.0]),
                    ("x", [0.0, 0.0, 800.0, 20.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='display:flex;align-items:center'><div id=x style='height:20px;width:5px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 600.0]),
                    ("x", [0.0, 290.0, 5.0, 20.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='display:grid'><div id=x style='width:5px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 600.0]),
                    ("x", [0.0, 0.0, 5.0, 600.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='display:table'><div id=x style='height:50%;width:5px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 5.0, 0.0]),
                    ("x", [0.0, 0.0, 5.0, 0.0]),
                ],
            ),
            (
                "<html id=h style='display:flex'><body id=b><div id=x style='height:50%;width:5px'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 5.0, 600.0]),
                    ("x", [0.0, 0.0, 5.0, 300.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='margin:0 0 30px'><p id=p style='margin:0 0 50px'>x",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 550.0]),
                    ("p", [0.0, 0.0, 800.0, 18.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='margin:0 0 30px;padding-bottom:1px'><p id=p style='margin:0 0 50px'>x",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 570.0]),
                    ("p", [0.0, 0.0, 800.0, 18.0]),
                ],
            ),
            (
                "<html id=h><body id=b style='columns:2;column-gap:0'><div id=x style='height:50%'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 600.0]),
                ],
            ),
            (
                "<html id=h><body id=b><fieldset id=a style='border:0;margin:0;padding:0'><div id=x style='height:50%'>",
                &[
                    ("h", [0.0, 0.0, 800.0, 600.0]),
                    ("b", [0.0, 0.0, 800.0, 600.0]),
                    ("a", [0.0, 0.0, 800.0, 300.0]),
                    ("x", [0.0, 0.0, 800.0, 300.0]),
                ],
            ),
        ];
        for (page, expected) in pages {
            assert_quirks_rects(page, expected);
        }
    }

    /// `quirks/percentage-height-quirk-min-height-002.html` of the public tests. Edge has
    /// it otherwise.
    #[test]
    fn only_a_height_looks_past_boxes_without_one_in_quirks_mode() {
        for limit in ["min-height", "max-height"] {
            let page = format!(
                "<div style='height:200px'><div><div id=x style='height:30px;{limit}:10%'>"
            );
            assert_quirks_rects(&page, &[("x", [0.0, 0.0, 800.0, 30.0])]);
        }
    }

    #[test]
    fn percentage_heights_in_flex_and_grid_items_look_past_them_in_quirks_mode() {
        // The style of the container and of the item, and how tall the item and what asks
        // for half in it are. An item of a column says itself how tall it is.
        const COLUMN: &str = "display:flex;flex-direction:column";
        const WRAPS: &str = "display:flex;flex-flow:column wrap";
        const ROW: &str = "display:flex;align-items:start";
        const GRID: &str = "display:grid;align-items:start";
        for (container, item, heights) in [
            (COLUMN, "", [0.0, 0.0]),
            (COLUMN, "flex:none", [0.0, 0.0]),
            (WRAPS, "", [0.0, 0.0]),
            (COLUMN, "flex:1", [200.0, 100.0]),
            (COLUMN, "min-height:30px", [30.0, 15.0]),
            (COLUMN, "height:40%", [80.0, 40.0]),
            (ROW, "", [100.0, 100.0]),
            (GRID, "", [100.0, 100.0]),
            (GRID, "min-height:10px", [100.0, 100.0]),
            (GRID, "min-height:10%", [100.0, 100.0]),
            (GRID, "min-height:80%", [160.0, 100.0]),
            (GRID, "max-height:90%", [100.0, 100.0]),
            (GRID, "max-height:20%", [40.0, 100.0]),
        ] {
            let page = format!(
                "<div style='height:200px;{container}'><div id=a style='width:9px;{item}'>\
                    <div id=x style='height:50%;width:5px'>"
            );
            let [a, x] = heights;
            let expected = [("a", [0.0, 0.0, 9.0, a]), ("x", [0.0, 0.0, 5.0, x])];
            assert_quirks_rects(&page, &expected);
        }
        let within = "<div id=a style='width:9px'><div><div id=x style='height:50%'>";
        let page = format!("<div style='height:200px;{COLUMN}'>{within}");
        assert_quirks_rects(
            &page,
            &[("a", [0.0, 0.0, 9.0, 0.0]), ("x", [0.0, 0.0, 9.0, 0.0])],
        );
        // The same in a body, which is as tall as the page area.
        for (body, item, height) in [
            (COLUMN, "", 24.0),
            (COLUMN, "flex:1", 24.0),
            (ROW, "", 600.0),
            (GRID, "", 600.0),
        ] {
            let page = format!(
                "<body style='{body}'><div id=a style='width:9px;{item}'>\
                    <table id=x cellspacing=0 cellpadding=0 height='100%'>\
                    <td style='width:5px'><div style='height:24px'>"
            );
            let expected = [
                ("a", [0.0, 0.0, 9.0, height]),
                ("x", [0.0, 0.0, 5.0, height]),
            ];
            assert_quirks_rects(&page, &expected);
        }
    }

    #[test]
    fn a_column_does_not_share_out_the_height_that_fills_the_page_in_quirks_mode() {
        // The style of the body and of the item, and where the item is in Edge.
        for (body, item, top, height) in [
            ("flex-direction:column", "flex:1", 0.0, 24.0),
            (
                "flex-direction:column;justify-content:center",
                "",
                0.0,
                24.0,
            ),
            (
                "flex-direction:column;justify-content:flex-end",
                "",
                0.0,
                24.0,
            ),
            ("flex-direction:column", "margin-top:auto", 0.0, 24.0),
            ("flex-direction:column-reverse", "", 0.0, 24.0),
            (
                "flex-flow:column wrap",
                "height:200px;flex:1 0 auto",
                0.0,
                200.0,
            ),
            // Its own least height it does share out, and percentages are of the page's.
            (
                "flex-direction:column;min-height:100px;justify-content:center",
                "",
                38.0,
                24.0,
            ),
            ("flex-direction:column", "height:50%", 0.0, 300.0),
            ("flex-direction:column", "flex-basis:50%", 0.0, 300.0),
            ("flex-direction:column", "min-height:50%", 0.0, 300.0),
            // Rows and grids go by the height of the page.
            ("align-items:center", "", 288.0, 24.0),
            ("flex-wrap:wrap;align-content:center", "", 288.0, 24.0),
            ("display:grid", "", 0.0, 600.0),
            ("display:grid;align-content:center", "", 288.0, 24.0),
            ("display:grid;grid-template-rows:50%", "", 0.0, 300.0),
        ] {
            let page = format!(
                "<body id=body style='display:flex;{body}'><div id=a style='width:9px;{item}'>\
                    <div style='height:24px'>"
            );
            let expected = [
                ("body", [0.0, 0.0, 800.0, 600.0]),
                ("a", [0.0, top, 9.0, height]),
            ];
            assert_quirks_rects(&page, &expected);
        }
    }

    #[test]
    fn only_what_is_on_a_line_makes_it_taller_in_quirks_mode() {
        // How tall the block is in Edge, at a line height of its own for each element.
        const STYLE: &str = "<style>body { margin: 0; font: 16px/20px serif }\
            i { display: inline-block; width: 10px; height: 10px; vertical-align: top }</style>";
        // An old doctype that asks for these lines only.
        const OLD: &str = "<!DOCTYPE HTML PUBLIC '-//W3C//DTD XHTML 1.0 Transitional//EN' \
            'http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd'>";
        for (height, page) in [
            (
                20.0,
                "<div id=a style='line-height:40px'><span style='line-height:20px'>x</span></div>",
            ),
            (
                40.0,
                "<div id=a style='line-height:40px'><span style='line-height:20px'>x</span> y</div>",
            ),
            (10.0, "<div id=a style='line-height:40px'><i></i></div>"),
            (
                40.0,
                "<div id=a style='line-height:40px'> <i></i> <i></i> </div>",
            ),
            (
                40.0,
                "<div id=a style='line-height:40px'><i></i>&nbsp;</div>",
            ),
            (40.0, "<div id=a style='line-height:40px'><br></div>"),
            (
                20.0,
                "<div id=a style='line-height:40px'><span style='line-height:20px'><br></span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:40px'><span style='line-height:20px'>x<br></span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:40px'><span style='line-height:20px'>x</span><br></div>",
            ),
            (
                40.0,
                "<div id=a style='line-height:40px'><span style='line-height:20px'>x</span><br><span style='line-height:20px'>x</span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px'><span style='line-height:20px'>x</span></span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px'></span>x</div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px;padding-left:1px'></span>x</div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px;padding-top:1px'></span>x</div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px;margin-left:1px'></span>x</div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px;border-left:1px solid'></span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px'>x<span style='line-height:60px'> </span></div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px'>x<span style='line-height:60px'> </span>y</div>",
            ),
            (
                40.0,
                "<div id=a style='line-height:20px;width:5px'>x<span style='line-height:60px'> </span>y</div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px'><br style='line-height:60px'></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px'>x<br style='line-height:60px'></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px'>x<i></i></span></div>",
            ),
            (
                100.0,
                "<pre id=a style='margin:0;line-height:60px'><span style='line-height:20px'>x</span>\n\n<span style='line-height:20px'>x</span></pre>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px;vertical-align:super'>x</span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px;vertical-align:top'><span style='line-height:20px;vertical-align:middle'>x</span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px;vertical-align:top'>x</span></div>",
            ),
            (
                10.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px'><i></i></span></div>",
            ),
            (
                10.0,
                "<div id=a style='line-height:60px'><i style='vertical-align:baseline'></i></div>",
            ),
            (
                10.0,
                "<div id=a style='line-height:60px'><i style='vertical-align:middle'></i></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px'><i></i><br><i></i></div>",
            ),
            (10.0, "<div id=a style='line-height:60px'><i></i><br></div>"),
            (60.0, "<div id=a style='line-height:60px'>&#x200b;</div>"),
            (
                60.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px'>x</span>&#x200b;</div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px'><span style='font-size:40px;line-height:normal'></span>x</div>",
            ),
            (
                10.0,
                "<table cellpadding=0 cellspacing=0><td id=a style='line-height:60px'><i></i></table>",
            ),
            (
                60.0,
                "<div id=a style='display:list-item;line-height:60px'><i></i></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px'></span><br></div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px;padding-left:1px'></span><br></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px'><b style='float:left'>x</b><br></div>",
            ),
            (
                80.0,
                "<div id=a style='line-height:20px;white-space:pre-wrap;width:9px'>x<span style='line-height:60px'> </span>y</div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px;white-space:pre'>x<span style='line-height:60px'> </span></div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px;white-space:pre'>x<span style='line-height:60px'>\n</span></div>",
            ),
            (
                80.0,
                "<div id=a style='line-height:20px;white-space:pre'>x<span style='line-height:60px'>\n</span>x</div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px;white-space:pre'><i></i><span style='line-height:60px'>\n</span></div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px;white-space:pre'><span style='line-height:60px'>\n</span></div>",
            ),
            (
                30.0,
                "<div id=a style='line-height:60px'><i style='vertical-align:top'></i><b style='display:inline-block;width:9px;height:30px;vertical-align:bottom'></b></div>",
            ),
            (
                30.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px;vertical-align:-10px'>x</span><span style='line-height:20px;'>x</span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px;vertical-align:10px'>x<i style='vertical-align:baseline'></i></span></div>",
            ),
            (
                30.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px;vertical-align:middle'><i style='vertical-align:baseline;height:30px'></i></span></div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px;vertical-align:text-top'><i style='vertical-align:baseline;height:30px'></i></span>x</div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px;vertical-align:top'><i style='vertical-align:baseline;height:30px'></i></span>x</div>",
            ),
            (
                90.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px;vertical-align:bottom'><i style='vertical-align:baseline;height:90px'></i></span><u id=u>x</u></div>",
            ),
            (
                10.0,
                "<div id=a style='line-height:60px'><i style='vertical-align:baseline'></i><i></i><br clear=all></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px'><button id=x style='padding:0;border:0;height:20px'></button></div>",
            ),
            (
                10.0,
                "<fieldset style='margin:0;padding:0;border:0;line-height:60px' id=a><i></i></fieldset>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px;border-right:1px solid'></span></div>",
            ),
            (
                120.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px;padding-right:1px'>x<br>x</span></div>",
            ),
            (
                120.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px;padding-right:1px'><i></i><br><i></i></span></div>",
            ),
            (
                70.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px;padding-left:1px'><i></i><br><i></i></span></div>",
            ),
            (
                60.0,
                "<ul><li id=a style='line-height:60px'><span style='line-height:20px'>x</span></ul>",
            ),
            (
                120.0,
                "<ul><li id=a style='line-height:60px;list-style:none'><span style='line-height:20px'>x<br>x</span></ul>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px'>x<span style='line-height:60px'><br></span></div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px'><i></i><span style='line-height:60px'><br></span></div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px'><i></i><br></span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px'><span style='line-height:20px'><i></i><br></span></div>",
            ),
            (
                40.0,
                "<div id=a style='line-height:20px'><span style='line-height:60px'><br style='line-height:40px'></span></div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px;white-space:pre'>x<span style='line-height:60px'>\n</span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px;white-space:pre'><span style='line-height:20px'>x</span>\n</div>",
            ),
            (
                10.0,
                "<div id=a style='line-height:60px;white-space:pre'><i></i>\n</div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px;white-space:pre'><span style='line-height:20px'>\n</span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:20px;white-space:pre'><span style='line-height:60px'><b style='line-height:20px'>x</b>\n</span></div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:20px;white-space:pre'><span style='line-height:60px'><i></i>\n</span></div>",
            ),
            (
                80.0,
                "<div id=a style='line-height:20px;white-space:pre'><span style='line-height:60px'><i></i>\n</span>\n</div>",
            ),
            (
                100.0,
                "<div id=a style='line-height:60px;white-space:pre'><span style='line-height:20px'>x</span>\n\n<span style='line-height:20px'>x</span></div>",
            ),
            (
                20.0,
                "<div id=a style='line-height:60px;white-space:pre-line'><span style='line-height:20px'>x</span>\n</div>",
            ),
            (
                60.0,
                "<div id=a style='line-height:60px;white-space:pre'><span style='line-height:20px'>x</span> \n</div>",
            ),
        ] {
            for doctype in ["", OLD] {
                let got = rect(&format!("{doctype}{STYLE}{page}"), "a")[3];
                assert_eq!(got, height, "{doctype}{page}");
            }
        }
    }

    #[test]
    fn percentage_heights_look_past_boxes_without_a_height_in_quirks_mode() {
        let pages: &[(&str, &[Named])] = &[
            (
                "<div style='height:200px'><div id=a style='margin:10px;padding:5px'><div id=x style='height:50%'>",
                &[
                    ("a", [10.0, 10.0, 780.0, 110.0]),
                    ("x", [15.0, 15.0, 770.0, 100.0]),
                ],
            ),
            (
                "<div style='height:200px'><div id=a><div id=c><div id=x style='height:50%'>",
                &[
                    ("a", [0.0, 0.0, 800.0, 100.0]),
                    ("c", [0.0, 0.0, 800.0, 100.0]),
                    ("x", [0.0, 0.0, 800.0, 100.0]),
                ],
            ),
            (
                "<div style='height:200px'><div id=a style='display:flow-root'><div id=x style='height:50%'>",
                &[
                    ("a", [0.0, 0.0, 800.0, 100.0]),
                    ("x", [0.0, 0.0, 800.0, 100.0]),
                ],
            ),
            (
                "<div style='height:200px'><div id=a style='float:left'><div id=x style='height:50%;width:5px'>",
                &[("a", [0.0, 0.0, 5.0, 100.0]), ("x", [0.0, 0.0, 5.0, 100.0])],
            ),
            (
                "<div style='height:200px'><div id=a style='display:inline-block;vertical-align:top'><div id=x style='height:50%;width:5px'>",
                &[("a", [0.0, 0.0, 5.0, 100.0]), ("x", [0.0, 0.0, 5.0, 100.0])],
            ),
            (
                "<div style='height:200px;position:relative'><div id=a style='position:absolute'><div id=x style='height:50%;width:5px'>",
                &[("a", [0.0, 0.0, 5.0, 0.0]), ("x", [0.0, 0.0, 5.0, 0.0])],
            ),
            (
                "<div style='height:200px'><div id=a style='display:flex'><div id=x style='height:50%;width:5px'>",
                &[("a", [0.0, 0.0, 800.0, 0.0]), ("x", [0.0, 0.0, 5.0, 0.0])],
            ),
            (
                "<div style='height:200px'><div id=a style='display:grid'><div id=x style='height:50%;width:5px'>",
                &[("a", [0.0, 0.0, 800.0, 0.0]), ("x", [0.0, 0.0, 5.0, 0.0])],
            ),
            (
                "<div style='height:200px;display:flex;align-items:start'><div id=a><div id=x style='height:50%;width:5px'>",
                &[("a", [0.0, 0.0, 5.0, 100.0]), ("x", [0.0, 0.0, 5.0, 100.0])],
            ),
            (
                "<div style='height:200px;display:grid;align-items:start'><div id=a><div id=x style='height:50%;width:5px'>",
                &[
                    ("a", [0.0, 0.0, 800.0, 100.0]),
                    ("x", [0.0, 0.0, 5.0, 100.0]),
                ],
            ),
            (
                "<div style='height:200px'><div id=a style='display:flex'><div id=c><div id=x style='height:50%;width:5px'>",
                &[
                    ("a", [0.0, 0.0, 800.0, 0.0]),
                    ("c", [0.0, 0.0, 5.0, 0.0]),
                    ("x", [0.0, 0.0, 5.0, 0.0]),
                ],
            ),
            (
                "<div style='height:200px'><div id=a><table id=x style='height:50%'><td>",
                &[
                    ("a", [0.0, 0.0, 800.0, 100.0]),
                    ("x", [0.0, 0.0, 6.0, 100.0]),
                ],
            ),
            (
                "<div style='height:200px'><table id=a cellpadding=0 cellspacing=0><td><div id=c><div id=x style='height:50%;width:5px'>",
                &[
                    ("a", [0.0, 0.0, 5.0, 0.0]),
                    ("c", [0.0, 0.0, 5.0, 0.0]),
                    ("x", [0.0, 0.0, 5.0, 0.0]),
                ],
            ),
            (
                "<div style='height:200px'><div id=a><b id=x style='float:left;height:50%;width:5px'></b>",
                &[("a", [0.0, 0.0, 800.0, 0.0]), ("x", [0.0, 0.0, 5.0, 100.0])],
            ),
            (
                "<div style='height:200px'><div id=a><div id=x style='position:relative;top:50%;height:20px'>",
                &[
                    ("a", [0.0, 0.0, 800.0, 20.0]),
                    ("x", [0.0, 0.0, 800.0, 20.0]),
                ],
            ),
            (
                "<div id=a><div id=c><div id=x style='height:50%'>",
                &[
                    ("a", [0.0, 0.0, 800.0, 300.0]),
                    ("c", [0.0, 0.0, 800.0, 300.0]),
                    ("x", [0.0, 0.0, 800.0, 300.0]),
                ],
            ),
            (
                "<div style='height:200px'><div id=a style='height:50%'><div id=c><div id=x style='height:50%'>",
                &[
                    ("a", [0.0, 0.0, 800.0, 100.0]),
                    ("c", [0.0, 0.0, 800.0, 50.0]),
                    ("x", [0.0, 0.0, 800.0, 50.0]),
                ],
            ),
            (
                "<div style='height:200px'><div id=a style='columns:2;column-gap:0'><div id=x style='height:50%'>",
                &[("a", [0.0, 0.0, 800.0, 0.0]), ("x", [0.0, 0.0, 400.0, 0.0])],
            ),
            (
                "<table cellpadding=0 cellspacing=0><td id=a style='height:200px;padding:0'><div id=c><div id=x style='height:50%;width:5px'>",
                &[
                    ("a", [0.0, 0.0, 5.0, 200.0]),
                    ("c", [0.0, 100.0, 5.0, 0.0]),
                    ("x", [0.0, 100.0, 5.0, 0.0]),
                ],
            ),
            (
                "<table cellpadding=0 cellspacing=0 style='height:200px'><td id=a><div id=x style='height:50%;width:5px'>",
                &[
                    ("a", [0.0, 0.0, 5.0, 200.0]),
                    ("x", [0.0, 50.0, 5.0, 100.0]),
                ],
            ),
            (
                "<table cellpadding=0 cellspacing=0 style='height:50%'><td id=a><div id=c><div id=x style='height:50%;width:5px'>",
                &[
                    ("a", [0.0, 0.0, 5.0, 300.0]),
                    ("c", [0.0, 150.0, 5.0, 0.0]),
                    ("x", [0.0, 150.0, 5.0, 0.0]),
                ],
            ),
        ];
        for (page, expected) in pages {
            assert_quirks_rects(page, expected);
        }
    }

    #[test]
    fn auto_widths_fill_the_containing_block_less_margins_border_and_padding() {
        let page = format!(
            "{PAGE}<div id=a style='margin: 0 10px 0 20px; padding: 0 5px; border: 3px solid'></div>"
        );
        assert_eq!(rect(&page, "a"), [20.0, 0.0, 770.0, 16.0]);
    }

    #[test]
    fn auto_margins_centre_and_too_much_takes_from_the_right_margin() {
        let page = format!(
            "{PAGE}<div id=c style='width: 200px; margin: 0 auto'></div>\
             <div id=r style='width: 200px; margin-left: auto'></div>\
             <div id=o style='width: 700px; margin: 0 200px 0 50px'></div>\
             <div id=w style='width: 900px; margin: 0 auto'></div>"
        );
        assert_eq!(rect(&page, "c")[0], 300.0);
        assert_eq!(rect(&page, "r")[0], 600.0);
        assert_eq!(rect(&page, "o")[0], 50.0);
        assert_eq!(rect(&page, "w")[0], 0.0);
    }

    #[test]
    fn minimums_win_over_maximums_and_box_sizing_counts_border_and_padding() {
        let page = format!(
            "{PAGE}<div id=m style='width: 100px; max-width: 50px; min-width: 80px'></div>\
             <div id=p style='width: 50%; max-width: 300px'></div>\
             <div id=b style='width: 100px; padding: 0 10px; border: 5px solid; box-sizing: border-box'></div>\
             <div id=c style='width: 100px; padding: 0 10px; border: 5px solid'></div>\
             <div id=t style='width: 10px; padding: 0 10px; box-sizing: border-box'></div>"
        );
        assert_eq!(rect(&page, "m")[2], 80.0);
        assert_eq!(rect(&page, "p")[2], 300.0);
        assert_eq!(rect(&page, "b")[2], 100.0);
        assert_eq!(rect(&page, "c")[2], 130.0);
        // The content cannot be narrower than nothing.
        assert_eq!(rect(&page, "t")[2], 20.0);
    }

    #[test]
    fn heights_and_their_limits() {
        let page = "<!DOCTYPE html><style>body { margin: 0 }</style>\
             <div id=h style='height: 30px; padding: 5px'></div>\
             <div id=min style='height: 10px; min-height: 40px'></div>\
             <div id=max style='height: 60px; max-height: 20px'></div>\
             <div id=auto><div style='height: 25px'></div></div>\
             <div id=percent style='height: 50%'></div>\
             <div style='height: 100px'><div id=inner style='height: 50%'></div></div>";
        assert_eq!(rect(page, "h")[3], 40.0);
        assert_eq!(rect(page, "min")[3], 40.0);
        assert_eq!(rect(page, "max")[3], 20.0);
        assert_eq!(rect(page, "auto")[3], 25.0);
        // The body's height is not known: the percentage is ignored.
        assert_eq!(rect(page, "percent")[3], 0.0);
        assert_eq!(rect(page, "inner")[3], 50.0);
    }

    #[test]
    fn percentages_of_the_viewport_from_the_root() {
        let page = "<!DOCTYPE html><style>html, body { height: 100%; margin: 0 }</style>\
                    <body id=body><div id=half style='height: 50%'></div>";
        assert_eq!(rect(page, "body")[3], 600.0);
        assert_eq!(rect(page, "half")[3], 300.0);
    }

    #[test]
    fn sibling_margins_collapse_to_the_largest_with_negatives_subtracted() {
        let page = format!(
            "{PAGE}<div id=a style='margin-bottom: 20px'></div>\
             <div id=b style='margin-top: 30px; margin-bottom: 30px'></div>\
             <div id=c style='margin-top: -10px'></div>\
             <div id=d style='margin: -5px 0'></div>\
             <div id=e style='margin-top: -8px'></div>"
        );
        assert_eq!(rect(&page, "a")[1], 0.0);
        assert_eq!(rect(&page, "b")[1], 40.0);
        assert_eq!(rect(&page, "c")[1], 70.0);
        assert_eq!(rect(&page, "d")[1], 75.0);
        // Only negative margins: the most negative.
        assert_eq!(rect(&page, "e")[1], 77.0);
    }

    #[test]
    fn a_first_childs_margin_goes_through_its_parent_unless_held() {
        let page = format!(
            "{PAGE}<section id=free><div id=c1 style='margin-top: 20px'></div></section>\
             <section id=held style='padding-top: 1px'><div id=c2 style='margin-top: 20px'></div></section>\
             <section id=root style='display: flow-root'><div id=c3 style='margin-top: 20px'></div></section>"
        );
        assert_eq!(rect(&page, "free")[1], 20.0);
        assert_eq!(rect(&page, "c1")[1], 20.0);
        assert_eq!(rect(&page, "free")[3], 10.0);
        assert_eq!(rect(&page, "held")[1], 30.0);
        assert_eq!(rect(&page, "c2")[1], 51.0);
        assert_eq!(rect(&page, "held")[3], 31.0);
        assert_eq!(rect(&page, "root")[1], 61.0);
        assert_eq!(rect(&page, "c3")[1], 81.0);
        assert_eq!(rect(&page, "root")[3], 30.0);
    }

    #[test]
    fn a_last_childs_margin_goes_through_an_auto_height_parent() {
        let page = format!(
            "{PAGE}<section id=p><div style='margin-bottom: 25px'></div></section>\
             <div id=after style='margin-top: 10px'></div>\
             <section id=q style='padding-bottom: 2px'><div style='margin-bottom: 25px'></div></section>\
             <div id=after2></div>"
        );
        assert_eq!(rect(&page, "p")[3], 10.0);
        assert_eq!(rect(&page, "after")[1], 35.0);
        assert_eq!(rect(&page, "q")[3], 37.0);
        assert_eq!(rect(&page, "after2")[1], 82.0);
    }

    #[test]
    fn empty_boxes_let_margins_collapse_through_them() {
        let page = "<!DOCTYPE html><style>body { margin: 0 } .s { height: 10px }</style>\
                    <div class=s id=a></div><div id=empty style='margin: 40px 0'></div>\
                    <div class=s id=b></div>\
                    <div id=tall style='margin: 40px 0; min-height: 1px'></div><div class=s id=c></div>";
        assert_eq!(rect(page, "b")[1], 50.0);
        assert_eq!(rect(page, "empty")[3], 0.0);
        assert_eq!(rect(page, "tall")[1], 100.0);
        assert_eq!(rect(page, "c")[1], 141.0);
    }

    #[test]
    fn the_root_elements_margins_never_collapse_with_its_children() {
        let page = "<!DOCTYPE html><style>html { margin-top: 5px } body { margin: 10px }</style>\
                    <body id=b><div id=d style='margin-top: 20px; height: 1px'></div>";
        assert_eq!(rect(page, "b")[1], 25.0);
        assert_eq!(rect(page, "d")[1], 25.0);
    }

    #[test]
    fn border_widths_snap_to_screen_pixels() {
        let page = format!(
            "{PAGE}<div id=half style='border: 0.5px solid; width: 10px'></div>\
             <div id=one style='border: 1.5px solid; width: 10px'></div>\
             <div id=none style='border: 5px none; width: 10px'></div>"
        );
        assert_eq!(rect(&page, "half")[2], 12.0);
        assert_eq!(rect_at(&page, "half", 2.0)[2], 11.0);
        assert_eq!(rect(&page, "one")[2], 12.0);
        assert_eq!(rect_at(&page, "one", 2.0)[2], 13.0);
        assert_eq!(rect(&page, "none")[2], 10.0);
    }

    #[test]
    fn positions_are_relative_to_the_parent_box() {
        let page = "<!DOCTYPE html><style>body { margin: 0 }</style>\
                    <div style='padding: 7px 0 0 9px; border: 1px solid'><div id=c style='height: 3px'></div></div>";
        let (tree, _) = laid_out(page, 1.0);
        let child = tree.boxes.iter().find(|b| b.height == 3.0).unwrap();
        assert_eq!((child.x, child.y), (10.0, 8.0));
    }

    #[test]
    fn the_canvas_takes_the_roots_background_or_else_the_bodys() {
        let canvas = |page: &str| laid_out(page, 1.0).0.canvas.color;
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        assert_eq!(canvas("<body>"), Color::TRANSPARENT);
        assert_eq!(canvas("<style>body { background: red }</style>"), red);
        assert_eq!(
            canvas("<style>html { background: red } body { background: blue }</style>"),
            red
        );
        // The body that gave the canvas its colour paints none of its own.
        let (tree, _) = laid_out("<style>body { background: red }</style><body>", 1.0);
        assert!(tree.boxes.iter().all(|b| b.background.a == 0));
    }

    #[test]
    fn floats_go_up_and_to_their_side_as_far_as_they_fit() {
        assert_rects(
            "<div id=w style='width: 100px'><div id=a class='l s'></div>\
             <div id=b class=l style='width: 50px; height: 10px'></div>\
             <div id=c class=l style='width: 30px; height: 10px'></div>\
             <div id=d class=r style='width: 20px; height: 10px'></div></div>",
            &[
                // Floats do not make the box around them taller.
                ("w", [0.0, 0.0, 100.0, 0.0]),
                ("a", [0.0, 0.0, 60.0, 20.0]),
                ("b", [0.0, 20.0, 50.0, 10.0]),
                ("c", [50.0, 20.0, 30.0, 10.0]),
                // There is room higher up, but `b` comes before it.
                ("d", [80.0, 20.0, 20.0, 10.0]),
            ],
        );
    }

    #[test]
    fn lines_go_between_floats_and_down_where_there_is_no_room() {
        assert_rects(
            "<div id=w style='width: 300px; line-height: 10px; font-size: 1px'>\
             <div class=l style='width: 50px; height: 30px; margin: 5px'></div>\
             <div class=r style='width: 60px; height: 15px'></div>\
             <i id=i1></i><i id=i2></i><i id=i3></i><i id=i4></i><i id=i5></i></div>",
            &[
                ("w", [0.0, 0.0, 300.0, 40.0]),
                ("i1", [60.0, 0.0, 100.0, 10.0]),
                ("i2", [60.0, 10.0, 100.0, 10.0]),
                ("i3", [60.0, 20.0, 100.0, 10.0]),
                ("i4", [160.0, 20.0, 100.0, 10.0]),
                ("i5", [60.0, 30.0, 100.0, 10.0]),
            ],
        );
    }

    #[test]
    fn an_empty_line_needs_no_room_but_goes_below_floats_that_reach_past_each_other() {
        let page = |floats: &str| {
            format!(
                "<div style='width: 150px; line-height: 12px; font-size: 1px'>{floats}\
                 <div id=b style='margin-left: 50px'><br></div></div>"
            )
        };
        let left = |width: u32| {
            format!(
                "<div class=r style='width: 60px; height: 4px'></div>\
                 <div class=l style='clear: right; width: {width}px; height: 14px'></div>"
            )
        };
        let wide = "<div class=l style='width: 160px; height: 14px'></div>";
        assert_rects(&page(wide), &[("b", [50.0, 0.0, 100.0, 12.0])]);
        // They only touch.
        assert_rects(&page(&left(90)), &[("b", [50.0, 0.0, 100.0, 12.0])]);
        assert_rects(&page(&left(91)), &[("b", [50.0, 0.0, 100.0, 16.0])]);
        // Beside one that covers everything, those further down count too.
        let below = format!(
            "{wide}<div class=l style='clear: left; width: 10px; height: 40px'></div>\
             <div class=r style='clear: left; width: 60px; height: 4px'></div>"
        );
        assert_rects(&page(&below), &[("b", [50.0, 0.0, 100.0, 26.0])]);
    }

    #[test]
    fn clear_goes_below_the_floats_it_names_unless_its_margin_goes_further() {
        assert_rects(
            "<div class='l s'></div>\
             <div id=b style='clear: left; height: 10px; margin-top: 5px'></div>\
             <div class=r style='width: 60px; height: 40px'></div>\
             <div id=d style='clear: left; height: 10px; margin-top: 5px'></div>\
             <div id=e style='clear: both; height: 10px; margin-top: 100px'></div>",
            &[
                ("b", [0.0, 20.0, 800.0, 10.0]),
                ("d", [0.0, 35.0, 800.0, 10.0]),
                ("e", [0.0, 145.0, 800.0, 10.0]),
            ],
        );
    }

    #[test]
    fn a_box_holds_its_floats_with_a_clearing_after_or_its_own_context() {
        assert_rects(
            "<style>.c::after { content: ''; display: block; clear: both }</style>\
             <div id=p class=c><div class='l s'></div></div>\
             <div id=q style='overflow: hidden'><div class='l s'></div></div>\
             <div id=r style='display: flow-root'><div class='l s'></div></div>",
            &[
                ("p", [0.0, 0.0, 800.0, 20.0]),
                ("q", [0.0, 20.0, 800.0, 20.0]),
                ("r", [0.0, 40.0, 800.0, 20.0]),
            ],
        );
    }

    #[test]
    fn a_block_with_its_own_context_goes_beside_floats_or_below_them() {
        assert_rects(
            "<div class='l s' style='margin-right: 10px'></div>\
             <div id=b style='display: flow-root; height: 5px'></div>\
             <div id=c style='overflow: hidden; width: 750px; height: 5px'></div>\
             <div id=d style='height: 5px'></div>",
            &[
                ("b", [70.0, 0.0, 730.0, 5.0]),
                ("c", [0.0, 20.0, 750.0, 5.0]),
                ("d", [0.0, 25.0, 800.0, 5.0]),
            ],
        );
        // It reaches down to a wider float only once its height is known.
        assert_rects(
            "<div class='l s'></div><div class=l style='clear: left; width: 200px; height: 50px'></div>\
             <div id=b style='overflow: hidden'><div style='height: 30px'></div></div>",
            &[("b", [200.0, 0.0, 600.0, 30.0])],
        );
    }

    #[test]
    fn a_block_beside_floats_never_lies_under_one_however_often_it_grows() {
        // Each time it is narrower it is taller, and reaches the next float.
        let floats = "<div class=l style='width: 50px; height: 20px; clear: left'></div>\
            <div class=l style='width: 200px; height: 40px; clear: left'></div>\
            <div class=l style='width: 300px; height: 100px; clear: left'></div>";
        let block = format!(
            "<div id=b style='display: flow-root; line-height: 20px; font-size: 1px'>{}</div>",
            "<i style='width: 90px; height: 20px'></i>".repeat(7)
        );
        let page = format!("<div style='width: 400px'>{floats}{block}</div>");
        assert_rects(&page, &[("b", [300.0, 0.0, 100.0, 140.0])]);
        // Nor when the block around it had to be laid out again too.
        let page = format!(
            "<div class=l style='width: 50px; height: 20px'></div>\
             <div class=l style='width: 100px; height: 400px; clear: left'></div>\
             <div style='display: flow-root; width: 400px'>{floats}{block}</div>"
        );
        assert_rects(&page, &[("b", [400.0, 0.0, 100.0, 140.0])]);
    }

    #[test]
    fn a_box_out_of_the_flow_stands_where_the_last_layout_of_what_it_is_in_has_it() {
        // The block first goes beside the narrow float, where all seven fit on a
        // line, and then beside the wide one, where the seventh does not.
        assert_rects(
            "<div class='l s'></div><div class=l style='clear: left; width: 200px; height: 50px'></div>\
             <div id=b style='overflow: hidden; line-height: 10px; font-size: 1px'>\
             <div style='height: 30px'></div><i></i><i></i><i></i><i></i><i></i><i></i><i></i>\
             <b id=o class='a t'></b></div>",
            &[
                ("b", [200.0, 0.0, 600.0, 50.0]),
                ("o", [300.0, 40.0, 10.0, 10.0]),
            ],
        );
        // One that ends below all floats, wider than before.
        assert_rects(
            "<div class='l s'></div><div class=l style='clear: left; width: 200px; height: 50px'></div>\
             <div id=b style='overflow: hidden; min-width: 650px; text-align: right'>\
             <div style='height: 30px'></div><b id=o class='a t'></b></div>",
            &[
                ("b", [0.0, 70.0, 800.0, 30.0]),
                ("o", [800.0, 100.0, 10.0, 10.0]),
            ],
        );
    }

    #[test]
    fn a_float_waits_for_the_margins_that_place_the_box_it_is_in() {
        assert_rects(
            "<div id=a style='margin-top: 30px'><div id=f class='l t'></div>\
             <div id=b style='margin-top: 50px; height: 5px'></div></div>",
            &[
                ("a", [0.0, 50.0, 800.0, 5.0]),
                ("f", [0.0, 50.0, 10.0, 10.0]),
                ("b", [0.0, 50.0, 800.0, 5.0]),
            ],
        );
    }

    #[test]
    fn a_new_context_that_cannot_go_beside_waiting_floats_leaves_them_its_margin() {
        // It would collapse its margin with theirs, but then it would not fit
        // beside them: they stay where the margins before it take them, and it
        // goes below them, its own margin left out (as in Chromium and Edge).
        let block = "overflow: hidden; width: 200px; height: 10px";
        assert_rects(
            &format!(
                "<div style='width: 200px'><div id=a><div><div id=f style='float: left; \
                 width: 200px; height: 200px'></div></div>\
                 <div id=b style='margin-top: 300px; {block}'></div></div></div>"
            ),
            &[
                ("a", [0.0, 0.0, 200.0, 210.0]),
                ("f", [0.0, 0.0, 200.0, 200.0]),
                ("b", [0.0, 200.0, 200.0, 10.0]),
            ],
        );
        // The margins before it still move the floats.
        assert_rects(
            &format!(
                "<div style='width: 200px'><div style='margin-top: 20px'><div id=f \
                 style='float: left; width: 200px; height: 50px'></div>\
                 <div id=b style='margin-top: 100px; {block}'></div></div></div>"
            ),
            &[
                ("f", [0.0, 20.0, 200.0, 50.0]),
                ("b", [0.0, 70.0, 200.0, 10.0]),
            ],
        );
        // One that fits beside them keeps its margin, and the floats wait for it.
        assert_rects(
            &format!(
                "<div style='width: 300px'><div><div id=f style='float: left; \
                 width: 100px; height: 50px'></div>\
                 <div id=b style='margin-top: 30px; {block}'></div></div></div>"
            ),
            &[
                ("f", [0.0, 30.0, 100.0, 50.0]),
                ("b", [100.0, 30.0, 200.0, 10.0]),
            ],
        );
    }

    #[test]
    fn floats_and_absolute_boxes_are_as_wide_as_their_contents() {
        for class in ["l", "a"] {
            assert_rects(
                &format!(
                    "<div id=a class={class}><div id=b style='width: 40px; height: 5px'></div>\
                     <div id=c style='height: 5px'></div></div>"
                ),
                &[("a", [0.0, 0.0, 40.0, 10.0]), ("c", [0.0, 5.0, 40.0, 5.0])],
            );
        }
    }

    #[test]
    fn relative_boxes_move_with_their_contents_and_leave_their_place() {
        assert_rects(
            "<div style='height: 60px'>\
             <div id=a style='position: relative; top: 10px; left: 20px; height: 10px'>\
             <div id=b style='height: 5px'></div></div>\
             <div id=c style='height: 10px; position: relative; bottom: 3px; right: 4px'></div>\
             <div id=d style='height: 10px; position: relative; top: 10%; left: 10%'></div></div>",
            &[
                ("a", [20.0, 10.0, 800.0, 10.0]),
                ("b", [20.0, 10.0, 800.0, 5.0]),
                ("c", [-4.0, 7.0, 800.0, 10.0]),
                ("d", [80.0, 26.0, 800.0, 10.0]),
            ],
        );
    }

    #[test]
    fn absolute_boxes_are_placed_in_the_padding_box_that_contains_them() {
        assert_rects(
            "<div id=p style='height: 50px; margin: 20px; position: relative; border: 5px solid; padding: 10px'>\
             <div><div id=a class='a t' style='top: 1px; left: 2px'></div></div>\
             <div id=b class='a t' style='bottom: 1px; right: 2px'></div>\
             <div id=c class=a style='top: 0; bottom: 0; left: 0; right: 0'></div>\
             <div id=d class=a style='width: 50%; height: 50%; margin: auto; top: 0; right: 0; bottom: 0; left: 0'></div>\
             <div id=e class='a t'></div></div>",
            &[
                ("p", [20.0, 20.0, 760.0, 80.0]),
                ("a", [27.0, 26.0, 10.0, 10.0]),
                ("b", [763.0, 84.0, 10.0, 10.0]),
                ("c", [25.0, 25.0, 750.0, 70.0]),
                ("d", [212.5, 42.5, 375.0, 35.0]),
                // Without offsets it is where it would stand in the flow.
                ("e", [35.0, 35.0, 10.0, 10.0]),
            ],
        );
    }

    #[test]
    fn a_positioned_inline_element_contains_absolute_boxes() {
        assert_rects(
            "<div style='line-height: 10px; font-size: 1px'><i></i>\
             <span style='position: relative'><i></i><i></i>\
             <b id=a class='a t' style='right: 0'></b>\
             <b id=b class='a t' style='left: 0'></b></span></div>",
            &[
                ("a", [290.0, 0.0, 10.0, 10.0]),
                ("b", [100.0, 0.0, 10.0, 10.0]),
            ],
        );
    }

    #[test]
    fn fixed_boxes_are_placed_in_the_page_area_and_do_not_make_the_page_longer() {
        let page = "<div style='height: 1000px; position: relative; top: 3px'>\
            <div id=f class=t style='position: fixed; right: 5px; bottom: 5px'>\
            <div id=in class='a t' style='top: 900px'></div></div></div>";
        assert_rects(
            page,
            &[
                ("f", [785.0, 585.0, 10.0, 10.0]),
                ("in", [785.0, 1485.0, 10.0, 10.0]),
            ],
        );
        assert_eq!(page_height(page), 1003.0);
    }

    #[test]
    fn the_page_is_as_long_as_what_shows() {
        let inner = "<div style='height: 1000px'></div>";
        assert_eq!(page_height(&format!("<div class=l>{inner}</div>")), 1000.0);
        let below = "<div class='a t' style='top: 700px'></div>";
        assert_eq!(page_height(below), 710.0);
        let cut = format!("<div style='height: 30px; overflow: hidden'>{inner}</div>");
        assert_eq!(page_height(&cut), 30.0);
        // On the root element it keeps the page from scrolling.
        let root = format!("<style>html {{ overflow: hidden }}</style>{inner}");
        assert_eq!(page_height(&root), 0.0);
    }

    /// Lays each page out in at most six times what 20,000 plain blocks take. Computers and
    /// builds differ too much for a limit in seconds, and one that is busy for a moment gets
    /// two more tries, each beside blocks of its own.
    fn lay_out_about_as_fast_as_blocks(pages: &[String]) {
        const MOST: u32 = 6;
        let time = |page: &str| {
            let start = std::time::Instant::now();
            let (tree, _) = laid_out(&format!("{BARE}{page}"), 1.0);
            assert!(!tree.painted().is_empty());
            start.elapsed()
        };
        let blocks = "<p style='margin: 0; height: 10px'></p>".repeat(20_000);
        let mut beside = time(&blocks);
        for page in pages {
            let mut took = time(page);
            for _ in 0..2 {
                if took < beside * MOST {
                    break;
                }
                beside = time(&blocks);
                took = time(page);
            }
            assert!(
                took < beside * MOST,
                "{took:?}, not {beside:?}: {}",
                &page[..90]
            );
        }
    }

    #[test]
    fn many_floats_and_positioned_boxes_lay_out_in_reasonable_time() {
        let many = |one: &str, count: usize| one.repeat(count);
        let tall = "<div class=l style='width: 5px; height: 9999999px'></div>";
        let pages = [
            many("<div class='l t'></div>", 20_000),
            // All beside a float that reaches past them.
            format!("{tall}{}", many("<div class='l t'></div>", 20_000)),
            format!(
                "{tall}{}",
                many("<div class='r t' style='clear: both'></div>", 20_000)
            ),
            format!(
                "{tall}{}",
                many(
                    "<div class='l t'></div><div style='overflow: hidden; height: 9px'></div>",
                    10_000
                )
            ),
            // All side by side, each ending above the one before it.
            (0..20_000)
                .map(|i| {
                    format!(
                        "<p class=l style='margin: 0; width: 0.01px; height: {}px'></p>",
                        30_000 - i
                    )
                })
                .collect(),
            // In one word.
            format!("a{}b", many("<b class='l t'></b>", 20_000)),
            // Waiting for the top of the box they are in.
            format!(
                "<div><p class=r></p>{}",
                many("<div style='clear: left'></div>", 20_000)
            ),
            many("<div class='a t' style='top: 1px'></div>", 20_000),
            // Each in the one before.
            many(
                "<div style='position: relative; top: 1px; overflow: hidden'>",
                2_000,
            ),
            many("<div class=l>", 2_000),
            many(
                "<div style='overflow: hidden'><div class='l t'></div>",
                1_000,
            ),
        ];
        lay_out_about_as_fast_as_blocks(&pages);
    }

    #[test]
    fn many_flex_items_lay_out_in_reasonable_time() {
        let items = |style: &dyn Fn(usize) -> String| {
            (0..20_000)
                .map(|at| format!("<p style='margin: 0; {}'></p>", style(at)))
                .collect::<String>()
        };
        let plain = items(&|_| "flex: 1 1 10px; height: 10px".into());
        let pages = [
            format!("<div style='display: flex'>{plain}</div>"),
            format!("<div style='display: flex; flex-wrap: wrap; gap: 1px'>{plain}</div>"),
            format!(
                "<div style='display: flex; flex-flow: column wrap; height: 90px'>{plain}</div>"
            ),
            // Each has the size it may not go past at another point.
            format!(
                "<div style='display: flex; width: 9999999px'>{}</div>",
                items(&|at| format!("flex: 1; max-width: {}px", at + 1))
            ),
            format!(
                "<div style='display: flex; align-items: baseline'>{}</div>",
                items(&|at| format!("order: {}; height: {}px", 20_000 - at, at % 50))
            ),
            format!(
                "<div style='display: flex; justify-content: center'>{}</div>",
                items(&|_| "position: absolute".into())
            ),
            // Text between elements, each an item.
            format!(
                "<div style='display: flex'>{}</div>",
                "a<b>b</b>".repeat(10_000)
            ),
            "<div style='display: flex'><p>a</p></div>".repeat(10_000),
        ];
        lay_out_about_as_fast_as_blocks(&pages);
    }

    #[test]
    fn nested_grids_are_not_laid_out_more_often_the_deeper_they_are() {
        // At most once as tall as its contents, and once as tall as its rows.
        for kind in NESTED_GRIDS {
            for trial in [NO_LIMIT, Trial::default()] {
                let made = [2, 4, 8, 16, 32, 128, 508]
                    .map(|depth| times_made(&nested(kind, depth, 1016 / depth), trial));
                assert!(
                    made.iter().all(|&times| times < 2.5),
                    "{kind}, {trial:?}: {made:?} times"
                );
            }
        }
        // Here every level gets another height whenever the one around it does.
        for style in [
            "height: 90%",
            "grid-template-rows: 1fr 30%; height: 100%",
            "grid-template-rows: 60% 40%",
        ] {
            let level = format!("<div style='display: grid; padding: 1px 2%; {style}'>a<p>b</p>");
            for levels in [4, 16, 64, 250] {
                let page = BARE.to_owned() + &level.repeat(levels);
                let made = times_made(&page, Trial::default());
                assert!(made < 2.0 + AGAIN as f32, "{levels} levels: {made} times");
            }
        }
    }

    #[test]
    fn many_grid_items_lay_out_in_reasonable_time() {
        let some_items = |count: usize, style: &dyn Fn(usize) -> String| {
            (0..count)
                .map(|at| format!("<p style='margin: 0; {}'></p>", style(at)))
                .collect::<String>()
        };
        let items = |style: &dyn Fn(usize) -> String| some_items(20_000, style);
        let plain = items(&|_| "height: 10px".into());
        let anywhere = |around: &str| format!("<div style='display: grid; {around}'>{plain}</div>");
        let pages = [
            anywhere("grid-template-columns: repeat(100, 1fr)"),
            anywhere("grid-template-columns: repeat(auto-fill, 1px); gap: 1px"),
            anywhere("grid-auto-flow: column dense; grid-template-rows: repeat(9000, auto)"),
            // Each over other tracks, some of them over all there are.
            format!(
                "<div style='display: grid; grid-auto-columns: auto'>{}</div>",
                some_items(10_000, &|at| format!(
                    "grid-area: {} / 1 / span 9000 / {}",
                    at % 1000 + 1,
                    at / 2 + 2
                ))
            ),
            // Every one looks for room between those before it.
            format!(
                "<div style='display: grid; grid-auto-flow: dense; \
                 grid-template-columns: repeat(1000, 1px)'>{}</div>",
                items(&|at| format!("grid-area: span {} / span {}", at % 7 + 1, at % 990 + 1))
            ),
            format!(
                "<div style='display: grid; grid-template-columns: repeat(2500, [a] 1px [b] auto \
                 [c] minmax(0, 1fr) fit-content(9px))'>{}</div>",
                items(&|at| format!("grid-column: b {} / span c", at % 4000 + 1))
            ),
            // Tall ones of any height in rows of a pixel.
            format!(
                "<div style='display: grid; grid-auto-flow: dense; grid-auto-rows: 1px; \
                 grid-template-columns: repeat(4, 1fr)'>{}</div>",
                items(&|at| format!("grid-row: span {}", at * 7919 % 400 + 50))
            ),
            // Every one over all of the tracks that the page wrote out.
            format!(
                "<div style='display: grid; grid-template-rows: {}'>{}</div>",
                "1px ".repeat(10_000),
                items(&|_| "grid-area: 1 / 1 / -1 / -1".into())
            ),
            format!(
                "<div style='display: grid; align-items: baseline'>{}</div>",
                items(&|at| format!("order: {}; height: {}px", 20_000 - at, at % 50))
            ),
            format!(
                "<div style='display: grid; position: relative; grid-template: repeat(9999, 1fr) \
                 / repeat(9999, [x] 1fr)'>{}</div>",
                items(&|at| format!("position: absolute; grid-area: {} / x {}", at + 1, at + 1))
            ),
            format!(
                "<div style='display: grid'>{}</div>",
                "a<b>b</b>".repeat(10_000)
            ),
            "<div style='display: grid'><p>a</p></div>".repeat(10_000),
            // Almost empty, and as large as a grid can be.
            "<div style='display: grid; grid-template: repeat(10000, auto) / repeat(10000, 1fr)'>\
             <p style='grid-area: 1 / 1 / -1 / -1'></p><p></p></div>"
                .repeat(1000),
        ];
        lay_out_about_as_fast_as_blocks(&pages);
    }

    #[test]
    fn nested_tables_are_not_laid_out_more_often_the_deeper_they_are() {
        // At most once as tall as its contents, and once as tall as its row.
        for kind in NESTED_TABLES {
            for trial in [NO_LIMIT, Trial::default()] {
                let made = [2, 4, 8, 16, 32, 128, 508]
                    .map(|depth| times_made(&nested(kind, depth, 1016 / depth), trial));
                assert!(
                    made.iter().all(|&times| times <= 2.0),
                    "{kind}, {trial:?}: {made:?} times"
                );
            }
        }
        // Here every level gets another height whenever the one around it does, as in
        // flex containers.
        for cell in ["height: 90px", "width: 50%", "height: 100%"] {
            let level = format!(
                "<div style='display: table; width: 100%; height: 100%'>\
                 <div style='display: table-cell; {cell}'>a"
            );
            for levels in [4, 16, 64, 250] {
                let page = BARE.to_owned() + &level.repeat(levels);
                let made = times_made(&page, Trial::default());
                assert!(made < 2.0 + AGAIN as f32, "{levels} levels: {made} times");
            }
        }
    }

    #[test]
    fn cells_taken_over_are_as_if_they_were_laid_out_again() {
        let styles = [&TABLE_STYLES[..], &TABLE_STYLES, &FLEX_STYLES, &STYLES].concat();
        let mut some = 0;
        for seed in 0..PAGES {
            let html = page_of_nested_boxes(seed, &styles);
            let area = (200 + seed % 7 * 50, [1.0, 1.25][seed as usize / 7 % 2]);
            let (same, taken) = taken_over(&html, area, NO_LIMIT);
            assert!(same, "page {seed}: {html}");
            some += u32::from(taken);
        }
        assert!(some > PAGES / 10, "{some}");
        for kind in NESTED_TABLES {
            for depth in [2, 4, 5, 6, 8] {
                let (same, _) = taken_over(&nested(kind, depth, 1), (800, 1.0), NO_LIMIT);
                assert!(same, "{depth} deep, {kind}");
            }
        }
    }

    #[test]
    fn many_table_cells_lay_out_in_reasonable_time() {
        let rows = |count: usize, row: &dyn Fn(usize) -> String| {
            let rows = (0..count).map(|at| format!("<tr>{}", row(at)));
            rows.collect::<String>()
        };
        let table = |style: &str, rows: String| format!("<table style='{style}'>{rows}</table>");
        let shared = "border-collapse: collapse";
        let cells = |count: usize| "<td>".repeat(count);
        let pages = [
            table("", rows(200, &|_| cells(100))),
            table(
                shared,
                rows(200, &|_| "<td style='border: 1px solid'>".repeat(100)),
            ),
            table("", rows(1, &|_| cells(20_000))),
            table("", rows(20_000, &|_| cells(1))),
            // Every cell goes down to the end, or over all columns.
            table("", rows(20_000, &|_| "<td rowspan=65534>a".into())),
            table(
                "",
                rows(20_000, &|at| {
                    format!("<td rowspan=65534 style='height: {}px'>", 60_000 + at)
                }),
            ),
            table(
                "height: 9999px",
                rows(20_000, &|_| {
                    "<td rowspan=65534 style='height: 30000px'>".into()
                }),
            ),
            table(
                shared,
                rows(20_000, &|_| {
                    "<td rowspan=65534 style='border: 1px solid'>".into()
                }),
            ),
            table(
                "",
                rows(1, &|_| cells(1000)) + &rows(20_000, &|_| "<td colspan=1000>a".into()),
            ),
            // Each spans other columns.
            table(
                "",
                rows(1, &|_| cells(1000))
                    + &rows(10_000, &|at| {
                        format!(
                            "<td colspan={}>a<td colspan={}>b",
                            at % 500 + 1,
                            at / 20 + 400
                        )
                    }),
            ),
            table(
                "table-layout: fixed; width: 900px",
                rows(20, &|_| "<td colspan=1000>".repeat(1000)),
            ),
            table("", rows(100, &|_| "<td colspan=1000>".repeat(200))),
            "<table><tr><td>a</table>".repeat(5000),
            "<table><td>".repeat(170),
        ];
        lay_out_about_as_fast_as_blocks(&pages);
    }

    /// A block that first goes beside a narrow float and, once it is as tall as its
    /// contents, has to make room for a wider one. Narrow enough for the page to
    /// have room for as many levels as it may have.
    const BESIDE: &str = "<div class=l style='width: 1px; height: 10px'></div><div class=l \
        style='clear: left; width: 2px; height: 9px'></div><div style='display: flow-root'>a";
    /// One that then has to go below the second float, as wide as before.
    const BELOW: &str = "<div class=l style='width: 1px; height: 10px'></div><div class=l \
        style='clear: left; width: 50px; height: 9px'></div>\
        <div style='overflow: hidden; width: 90px'>a";

    /// How many kinds of nested boxes there are.
    const NESTED: usize = 5;
    /// The kinds after those are flex containers in each other.
    const NESTED_FLEX: std::ops::Range<usize> = NESTED..NESTED + 9;
    /// And those after them tables in each other.
    const NESTED_TABLES: std::ops::Range<usize> = NESTED_FLEX.end..NESTED_FLEX.end + 7;
    /// And those after them grids, also with flex containers and tables between them.
    const NESTED_GRIDS: std::ops::Range<usize> = NESTED_TABLES.end..NESTED_TABLES.end + 8;

    /// Boxes laid out on their own, each in the one before, with blocks between them
    /// that are tried twice, until `depth` elements are open. All that as often as
    /// `copies`.
    fn nested(kind: usize, depth: usize, copies: usize) -> String {
        let inline_block = "style='display: inline-block'";
        let set = "style='display: inline-block; width: 100px'";
        let row = "style='display: flex'";
        let column = "style='display: flex; flex-direction: column'";
        let grows = "style='display: flex; flex: 1'";
        let whole = "style='display: flex; height: 100%'";
        let wraps = "style='display: flex; flex-flow: column wrap; align-items: center'";
        let part = "style='display: flex; flex-direction: column; flex: 1 1 50%; gap: 10%'";
        let inline = "style='display: inline-flex; align-items: baseline'";
        let table = "style='display: table'";
        let cell = "style='display: table-cell'";
        let half = "style='display: table-cell; width: 50%; vertical-align: middle'";
        let wide = "style='display: table; width: 100%'";
        let filled = "style='display: table; width: 100%; height: 100%'";
        let tall = "style='display: table-cell; height: 100%'";
        let shared = "style='display: table; border-collapse: collapse; border: 1px solid'";
        let bordered = "style='display: table-cell; border: 2px solid; vertical-align: bottom'";
        let fixed = "style='display: table; table-layout: fixed; width: 90%'";
        let beside = "a</div><div style='display: table-cell'>b";
        let grid = "style='display: grid'";
        let two = "style='display: grid; grid-template-columns: auto 1fr'";
        let mixed = "style='display: grid; gap: 2px; \
                     grid-template: 1fr auto / fit-content(40%) minmax(min-content, 2fr)'";
        let grid_whole = "style='display: grid; height: 100%'";
        let grid_inline = "style='display: inline-grid; align-items: baseline'";
        let grid_apart = "style='display: grid; justify-items: start; align-items: end'";
        let kinds: [&[(&str, &str)]; NESTED_GRIDS.end] = [
            &[(inline_block, BESIDE)],
            &[("class=l", BESIDE)],
            &[("class=r", BESIDE)],
            &[(set, BELOW)],
            &[
                (inline_block, BESIDE),
                ("class=l", "a"),
                (set, BELOW),
                ("class=r", BESIDE),
            ],
            &[(row, "a<p>b</p>")],
            &[(column, "a<p>b</p>")],
            &[(row, "a"), (column, "b")],
            &[(grows, "a"), (column, "b"), (grows, "<p>c</p>")],
            &[(whole, "a<p>b</p>")],
            &[(wraps, "a<p style='flex: none'>b</p>")],
            &[(part, "a<p>b</p>"), (row, "a")],
            &[(inline, "a"), ("", "b")],
            &[
                (row, "a"),
                (inline_block, BESIDE),
                (part, "b"),
                (set, BELOW),
            ],
            &[(table, ""), (cell, "a")],
            &[(cell, "a")],
            &[(wide, ""), (half, beside)],
            &[(filled, ""), (tall, "")],
            &[(shared, ""), (bordered, beside)],
            &[(fixed, ""), (cell, beside)],
            &[(row, "a"), (table, ""), (tall, beside)],
            &[(grid, "a<p>b</p>")],
            &[(two, "a<p>b</p>c")],
            &[(mixed, "a<p style='grid-column: span 2'>b</p>")],
            &[(grid_whole, "a<p>b</p>")],
            &[(grid_inline, "a"), ("", "b")],
            &[(grid_apart, "a<p>b</p>")],
            &[(two, "a"), (row, "b"), (grid, ""), (part, "c")],
            &[(mixed, "a"), (wide, ""), (half, beside), (grid_whole, "")],
        ];
        let (mut one, mut open) = (String::new(), 0);
        for (outer, inner) in kinds[kind].iter().cycle() {
            if open >= depth {
                break;
            }
            let level = format!("<div {outer}>{inner}");
            open += level.matches("<div").count() - level.matches("</div").count();
            one += &level;
        }
        let one = format!("<div class=root>{one}{}</div>", "</div>".repeat(open));
        format!(
            "{BARE}<style>.root {{ display: flow-root }}</style>{}",
            one.repeat(copies)
        )
    }

    /// How often each box and piece of text of a page is laid out, on average.
    fn times_made(html: &str, trial: Trial) -> f32 {
        let trial = lay_out(html, trial, (800, 1.0)).1;
        trial.laid_out as f32 / trial.on_page as f32
    }

    const NO_LIMIT: Trial = Trial {
        keep_nothing: false,
        no_limit: true,
        laid_out: 0,
        on_page: 0,
    };

    const NOTHING_KEPT: Trial = Trial {
        keep_nothing: true,
        ..NO_LIMIT
    };

    #[test]
    fn nested_boxes_are_not_laid_out_more_often_the_deeper_they_are() {
        for kind in 0..NESTED {
            // It is not the limit for the whole page that keeps the work down.
            for trial in [NO_LIMIT, Trial::default()] {
                // About as many boxes on every page, so that only the depth differs.
                // With those around them the deepest are at the limit of 512 levels.
                let made = [2, 4, 8, 16, 32, 128, 508]
                    .map(|depth| times_made(&nested(kind, depth, 1016 / depth), trial));
                // A block beside floats is laid out twice itself, but not all that is
                // in it.
                assert!(
                    made.iter().all(|&times| times < 1.5),
                    "{kind}, {trial:?}: {made:?} times"
                );
            }
            // These pages do ask for boxes again and again.
            let made = times_made(&nested(kind, 16, 4), NOTHING_KEPT);
            assert!(made > 20.0, "{kind}: {made} times");
        }
    }

    #[test]
    fn nested_flex_containers_are_not_laid_out_more_often_the_deeper_they_are() {
        for kind in NESTED_FLEX {
            for trial in [NO_LIMIT, Trial::default()] {
                let made = [2, 4, 8, 16, 32, 128, 508]
                    .map(|depth| times_made(&nested(kind, depth, 1016 / depth), trial));
                // An item with a percentage height in it is laid out at the height of
                // its contents first and then at the one it gets.
                assert!(
                    made.iter().all(|&times| times < 2.5),
                    "{kind}, {trial:?}: {made:?} times"
                );
            }
        }
        // Without what is kept, these double on every level.
        for kind in [NESTED_FLEX.start + 3, NESTED_FLEX.start + 6] {
            let made = times_made(&nested(kind, 10, 4), NOTHING_KEPT);
            assert!(made > 10.0, "{kind}: {made} times");
        }
        // Here every level gets another height whenever the one around it does, which
        // adds the same work per level until the limit for the whole page.
        let level = "<div style='display: flex; height: 90%; padding: 1px 2%'>a\
                     <div style='flex: 1 1 40%'>b";
        for levels in [4, 16, 64, 250] {
            let made = times_made(&(BARE.to_owned() + &level.repeat(levels)), Trial::default());
            assert!(made < 2.0 + AGAIN as f32, "{levels} levels: {made} times");
        }
    }

    /// Boxes as wide as their contents, which fill the width there is, so that each
    /// is another width whenever the one around it is.
    fn wrapping(levels: usize) -> String {
        let text = "some words that wrap ".repeat(12);
        let level = format!("<div style='display: inline-block'>{BESIDE} {text}");
        BARE.to_owned() + &level.repeat(levels)
    }

    /// Blocks beside floats in each other. Each is tried at its largest width first,
    /// whatever the width of the one around it, and then a little less wide than
    /// that one.
    fn limited(levels: usize) -> String {
        let level = |at: usize| {
            format!(
                "<div class='l t'></div><div class=l style='clear: left; width: 20px; height: 9px'>\
                 </div><div style='display: flow-root; max-width: {}px'><p style='margin: 0'>a</p>",
                800 - 19 * (at + 1)
            )
        };
        BARE.to_owned() + &(0..levels).map(level).collect::<String>()
    }

    #[test]
    fn boxes_at_another_width_on_every_level_do_not_double_the_work() {
        // Every width is a new one once, so each level adds something, but no more
        // than the first. The limited ones only as far as all their widths are kept.
        let check = |name: &str, page: fn(usize) -> String, most: usize| {
            let made: Vec<f32> = (1..=most)
                .map(|levels| times_made(&page(levels), NO_LIMIT))
                .collect();
            let added: Vec<f32> = made.windows(2).map(|two| two[1] - two[0]).collect();
            assert!(
                added.iter().all(|&more| more < 1.1 * added[0]),
                "{name}: {made:?} times"
            );
            let doubled = times_made(&page(10), NOTHING_KEPT);
            assert!(doubled > 50.0, "{name}: {doubled} times");
        };
        check("wrapping", wrapping, 24);
        check("limited", limited, 4);
    }

    #[test]
    fn a_cost_too_large_to_hold_stays_the_largest_number() {
        let mut cost = Cost::default();
        for _ in 0..100 {
            // As if every level asked twice for the one in it.
            cost.add(cost);
            cost.add(Cost {
                boxes: 3,
                repeats: 3,
            });
        }
        assert_eq!((cost.boxes, cost.repeats), (usize::MAX, usize::MAX));
    }

    #[test]
    fn a_box_at_another_height_is_not_the_same() {
        let mut style = ComputedStyle::initial();
        style.height = Size::Percent(0.5);
        style.min_height = Size::Percent(0.25);
        style.max_height = Size::Percent(0.75);
        let at = |height: Option<f32>| {
            Measures::new(&Sizing::of(&style, None, height, 1.0, None, [0.0; 2]), 10.0)
        };
        let (one, other) = (at(Some(100.0)), at(Some(200.0)));
        assert_eq!(one, at(Some(100.0)));
        assert_ne!(one.height, other.height);
        assert_ne!(one.min_height, other.min_height);
        assert_ne!(one.max_height, other.max_height);
        assert_ne!(one, at(None));
    }

    /// Lays a page out with the shipped fonts.
    fn lay_out(html: &str, trial: Trial, (width, scale): (u32, f32)) -> (LayoutTree, Trial) {
        let mut page = Page::load(html.as_bytes(), "rust-browser:test/t", resources());
        page.layout_cache.trial = trial;
        assert!(page.set_viewport(Viewport {
            width,
            height: 300,
            scale,
            scrollbar: 0
        }));
        page.lay_out();
        (page.drawing.take().unwrap().tree, page.layout_cache.trial)
    }

    /// Whether a page is laid out as if nothing had been taken over, and whether
    /// something was.
    fn taken_over(html: &str, area: (u32, f32), limit: Trial) -> (bool, bool) {
        let [(kept, few), (again, many)] = [false, true].map(|keep_nothing| {
            let trial = Trial {
                keep_nothing,
                ..limit
            };
            let (tree, trial) = lay_out(html, trial, area);
            (format!("{tree:?}"), trial.laid_out)
        });
        (kept == again, few < many)
    }

    const STYLES: [&str; 25] = [
        "display: inline-block",
        "display: flow-root",
        "overflow: hidden",
        "float: left",
        "float: right; clear: right",
        "position: absolute",
        "position: relative; left: 5%; top: 10%",
        "width: 60%",
        "width: 90px",
        "max-width: 150px",
        "padding: 0 3%",
        "padding-top: 4%",
        "border: 2px solid; margin: 3px 0 5px",
        "margin-left: 7%",
        "height: 40%",
        "height: 60px",
        "min-height: 30%",
        "max-height: 25%",
        "box-sizing: border-box; padding: 5px",
        "display: list-item; margin-left: 20px",
        "text-align: right",
        "text-align: center; line-height: 1.5",
        "text-align: justify; text-indent: 10%",
        "font-size: 11px; vertical-align: middle",
        "",
    ];

    const FLEX_STYLES: [&str; 15] = [
        "display: flex",
        "display: flex; gap: 5%",
        "display: flex; flex-direction: column",
        "display: flex; flex-flow: column wrap; height: 90px",
        "display: flex; flex-wrap: wrap; align-items: center",
        "display: flex; flex-wrap: wrap-reverse; align-items: baseline",
        "display: inline-flex; justify-content: space-between",
        "display: inline-flex; flex-direction: column-reverse",
        "flex: 1",
        "flex: 0 1 40%; min-width: 0",
        "flex: none; margin: auto",
        "align-self: last baseline; order: 1",
        "flex: 2 1 auto; align-self: flex-end",
        "display: flex; height: 100%",
        "display: flex; flex-direction: column; flex: 1; min-height: 50%",
    ];

    const GRID_STYLES: [&str; 14] = [
        "display: grid",
        "display: grid; gap: 5%; grid-template-columns: 1fr 1fr",
        "display: grid; grid-template-columns: auto minmax(20px, 1fr) 30%",
        "display: grid; grid-template: 20% auto 1fr / repeat(auto-fit, minmax(40px, 1fr))",
        "display: inline-grid; grid-auto-flow: column dense; align-items: baseline",
        "display: grid; grid-auto-rows: 0.5fr; justify-content: space-around",
        "display: grid; height: 100%; align-content: space-between",
        "grid-column: span 2; grid-row: 2",
        "grid-row: span 2; align-self: end",
        "justify-self: center; height: 50%",
        "justify-items: end; align-items: last baseline",
        "grid-area: 1 / -2; min-width: 0",
        "position: absolute; grid-column: 2; right: 0",
        "position: relative; top: 10%; max-height: 50%",
    ];

    const TABLE_STYLES: [&str; 14] = [
        "display: table",
        "display: table; width: 80%; border-spacing: 3px",
        "display: table; height: 100%",
        "display: table; border-collapse: collapse; border: 3px solid",
        "display: table; table-layout: fixed; width: 150px",
        "display: inline-table; vertical-align: top",
        "display: table-row",
        "display: table-row; height: 40px",
        "display: table-row-group; height: 50%",
        "display: table-caption; caption-side: bottom",
        "display: table-cell",
        "display: table-cell; vertical-align: middle; height: 60px",
        "display: table-cell; width: 40%; padding: 2%; border: 1px solid",
        "display: table-cell; vertical-align: bottom; height: 100%",
    ];

    /// Everything that can decide how a box comes out where it is laid out more
    /// than once.
    fn page_of_nested_boxes(seed: u32, styles: &[&str]) -> String {
        let mut state = seed.wrapping_mul(2_654_435_761) | 1;
        let mut below = |limit: usize| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as usize % limit
        };
        let mut page = String::from(BARE);
        let mut open = 0;
        for _ in 0..60 {
            match below(8) {
                0..3 => {
                    let [one, other] = [(); 2].map(|()| styles[below(styles.len())]);
                    page += &format!("<div style='{one}; {other}'>");
                    open += 1;
                }
                3 if open > 0 => {
                    page += "</div>";
                    open -= 1;
                }
                4 | 5 => {
                    let side = ["left", "right"][below(2)];
                    let (width, height) = (below(60) + 1, below(40) + 1);
                    page += &format!(
                        "<p style='float: {side}; clear: {side}; margin: 0; width: {width}px; \
                         height: {height}px'></p>"
                    );
                }
                _ => {
                    page += [
                        "a ",
                        "some words that wrap where the width asks for it ",
                        "<i></i>",
                        "<i style='width: 30px'></i><i style='width: 45px'></i>",
                    ][below(4)]
                }
            }
        }
        page
    }

    /// How many generated pages are tried: without optimisation, fewer.
    const PAGES: u32 = if cfg!(debug_assertions) { 300 } else { 3000 };

    #[test]
    fn boxes_taken_over_are_as_if_they_were_laid_out_again() {
        let mut some = 0;
        for seed in 0..PAGES {
            let html = page_of_nested_boxes(seed, &STYLES);
            let area = (200 + seed % 7 * 50, [1.0, 1.25][seed as usize / 7 % 2]);
            let (same, taken) = taken_over(&html, area, Trial::default());
            assert!(same, "page {seed}: {html}");
            some += u32::from(taken);
        }
        assert!(some > PAGES / 10, "{some}");
        // Also around the point where nothing more may be laid out again.
        for levels in (1..=12).chain([40]) {
            for page in [limited(levels), wrapping(levels)] {
                let (same, _) = taken_over(&page, (800, 1.0), Trial::default());
                assert!(same, "{levels} levels: {page}");
            }
        }
        for kind in 0..NESTED {
            for depth in [2, 4, 5, 6, 8, 10, 12, 20, 80] {
                for copies in [1, 3] {
                    let (same, _) =
                        taken_over(&nested(kind, depth, copies), (800, 1.0), Trial::default());
                    assert!(same, "{depth} deep, {kind}, {copies} times");
                }
            }
        }
    }

    /// Without the limit for the whole page: grids charge it only for what is really laid
    /// out again.
    #[test]
    fn grid_items_taken_over_are_as_if_they_were_laid_out_again() {
        let styles = [&GRID_STYLES[..], &GRID_STYLES, &FLEX_STYLES, &STYLES].concat();
        let mut some = 0;
        for seed in 0..PAGES {
            let html = page_of_nested_boxes(seed, &styles);
            let area = (200 + seed % 7 * 50, [1.0, 1.25][seed as usize / 7 % 2]);
            let (same, taken) = taken_over(&html, area, NO_LIMIT);
            assert!(same, "page {seed}: {html}");
            some += u32::from(taken);
        }
        assert!(some > PAGES / 10, "{some}");
        for kind in NESTED_GRIDS {
            for depth in [2, 4, 5, 6, 8] {
                let (same, _) = taken_over(&nested(kind, depth, 1), (800, 1.0), NO_LIMIT);
                assert!(same, "{depth} deep, {kind}");
            }
        }
    }

    /// Without the limit for the whole page: flex containers charge it only for what
    /// is really laid out again.
    #[test]
    fn flex_items_taken_over_are_as_if_they_were_laid_out_again() {
        let styles = [&FLEX_STYLES[..], &FLEX_STYLES, &STYLES].concat();
        let mut some = 0;
        for seed in 0..PAGES {
            let html = page_of_nested_boxes(seed, &styles);
            let area = (200 + seed % 7 * 50, [1.0, 1.25][seed as usize / 7 % 2]);
            let (same, taken) = taken_over(&html, area, NO_LIMIT);
            assert!(same, "page {seed}: {html}");
            some += u32::from(taken);
        }
        assert!(some > PAGES / 10, "{some}");
        for kind in NESTED_FLEX {
            for depth in [2, 4, 5, 6, 8] {
                let (same, _) = taken_over(&nested(kind, depth, 1), (800, 1.0), NO_LIMIT);
                assert!(same, "{depth} deep, {kind}");
            }
        }
    }

    #[test]
    fn very_deep_pages_lay_out_without_recursion() {
        let mut page = String::from("<!DOCTYPE html>");
        for _ in 0..600 {
            page.push_str("<div style='margin-top: 1px; padding-left: 1px'>");
        }
        page.push('x');
        let (tree, _) = laid_out(&page, 1.0);
        assert!(tree.boxes.len() > 500);
    }
}
