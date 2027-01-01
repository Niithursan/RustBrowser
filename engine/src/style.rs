//! Computed styles: the cascade of the browser's default style sheet, the
//! page's style sheets and `style` attributes, with inheritance.
//!
//! Styles live in their own table, written only here: equal styles are stored
//! once, and each node points at one by number. Matching reads only the
//! structure, the style sheets and the parent's computed style, in document
//! order.

mod attributes;
pub mod columns;
pub mod grid;
pub(crate) mod matching;
pub mod media;
pub mod sheets;
mod sources;
mod supports;
pub mod transform;
pub mod values;
pub mod variables;

pub use values::{Color, Display};

use crate::Viewport;
use crate::address::Base;
use crate::bars::{ACROSS, DOWN};
use crate::controls::{self, Control};
use crate::corners::Corners;
use crate::css::color as css_color;
use crate::css::math::{self, Area, Math, Unit, Units};
use crate::css::selector::{MissingPart, PseudoElement};
use crate::dom::{Document, Element, Namespace, NodeData, NodeId};
use crate::embedded::{self, Embedded};
use crate::flow::table::{self, Kind};
use crate::font::{self, Face, Family, Fonts};
use crate::image::{ImageId, Images, Missing, Seen};
use crate::pace::{Pace, Progress};
use crate::shapes::Quick;
use columns::ColumnStyle;
pub use grid::GridStyle;
use matching::{Context, Positions, Siblings};
use media::Sides;
use sheets::{Block, InArea, RuleSet, Written};
use sources::SourceMedia;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};
use transform::Moves;
pub use values::{
    Align, AlignKeyword, Alignment, BorderStyle, BoxSizing, BulletShape, Clear, ContentPart,
    CounterList, DecorationLines, FlexDirection, FlexWrap, Float, ListStyle, Overflow,
    OverflowWrap, Position, Quotes, Repeat, TextAlign, TextTransform, WhiteSpace, WordBreak,
};
use values::{
    Content, Declared, FlexBasisValue, FontSize, FontWeight, Length, LengthOrAuto, LineHeightValue,
    Property, SizeValue, VerticalAlignValue,
};
use variables::{Map, Pending, Variables};

/// The sides of a box, in the order CSS lists them.
pub const TOP: usize = 0;
pub const RIGHT: usize = 1;
pub const BOTTOM: usize = 2;
pub const LEFT: usize = 3;

/// A size as computed: percentages wait for layout to know what they are of.
/// For margins, `width` and `height`, `Auto` is `auto`; for the minimums it
/// is `auto` (0 for block boxes), and for the maximums `none`.
#[derive(Clone, Debug, PartialEq)]
pub enum Size {
    Px(f32),
    Percent(f32),
    Auto,
    /// Worked out from a percentage and something else.
    Math(Arc<MathSize>),
}

/// `calc()` and the like that wait for what their percentages are of: no unit of a font is
/// left in them.
#[derive(Debug, PartialEq)]
pub struct MathSize {
    math: Math,
    /// Tells it apart from all others of the page ([`Styles::keep_math`]), or 0 before
    /// that.
    number: u32,
}

/// No size is larger than this many CSS pixels, about what other browsers
/// keep: percentages of percentages grow without end otherwise.
pub const LARGEST_SIZE: f32 = 33_554_432.0;

fn percentage(p: f32, of: f32) -> f32 {
    (of * p / 100.0).clamp(-LARGEST_SIZE, LARGEST_SIZE)
}

impl Size {
    /// The size in CSS pixels, a percentage being of `of`. `auto` is 0.
    pub fn resolve(&self, of: f32) -> f32 {
        match self {
            Size::Px(px) => *px,
            Size::Percent(p) => percentage(*p, of),
            Size::Auto => 0.0,
            Size::Math(size) => {
                let largest = f64::from(LARGEST_SIZE);
                size.math.size(of.into()).clamp(-largest, largest) as f32
            }
        }
    }

    /// The size in CSS pixels if it is definite: `auto` is not, and neither is
    /// a percentage of something that is not.
    pub fn definite(&self, of: Option<f32>) -> Option<f32> {
        match self {
            Size::Px(px) => Some(*px),
            Size::Percent(_) | Size::Math(_) => of.map(|of| self.resolve(of)),
            Size::Auto => None,
        }
    }

    pub fn has_percentage(&self) -> bool {
        matches!(self, Size::Percent(_) | Size::Math(_))
    }

    pub(crate) fn bits(&self) -> [u32; 2] {
        match self {
            Size::Px(px) => [0, bits(*px)],
            Size::Percent(p) => [1, bits(*p)],
            Size::Auto => [2, 0],
            Size::Math(size) => {
                debug_assert!(size.number != 0, "a size without its number");
                [3, size.number]
            }
        }
    }
}

/// One side's border as computed: the width is 0 when the style draws none,
/// and the colour is absolute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: f32,
    pub style: BorderStyle,
    pub color: Color,
}

/// A box's background picture as computed.
#[derive(Clone, Debug, PartialEq)]
pub struct BackgroundImage {
    pub image: Option<ImageId>,
    pub repeat: Repeat,
    /// How far from the left and from the top; a percentage is of the room that
    /// the picture leaves. Never `Auto`.
    pub position: [Size; 2],
    /// It stays where it is in the page area when the page scrolls.
    pub fixed: bool,
}

impl BackgroundImage {
    pub const NONE: BackgroundImage = BackgroundImage {
        image: None,
        repeat: Repeat::BOTH,
        position: [const { Size::Percent(0.0) }; 2],
        fixed: false,
    };
}

/// Which vertical margins of an element are the usual ones of its kind, and are left
/// out at the edges of a cell or the body in quirks mode, as old browsers did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct QuirkyMargins {
    pub top: bool,
    pub bottom: bool,
}

/// `line-height` as computed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    /// What the font asks for.
    Normal,
    /// A factor of the font size, which children inherit as it is.
    Number(f32),
    Px(f32),
}

/// `vertical-align` as computed.
#[derive(Clone, Debug, PartialEq)]
pub enum VerticalAlign {
    Keyword(AlignKeyword),
    /// Raised by this much; a percentage is of the line height.
    Raised(Size),
}

/// What a style says about flexbox, with the alignment and gaps that grid shares with it.
/// As a container, how its items go; as an item, how it shares the room.
#[derive(Clone, Debug)]
pub struct FlexStyle {
    pub direction: FlexDirection,
    pub wrap: FlexWrap,
    pub justify_content: Alignment,
    pub align_content: Alignment,
    /// Never [`Align::Auto`].
    pub align_items: Alignment,
    /// Between items, or lines of them, above each other, and between those side by
    /// side. `Auto` is `normal`: nothing here, and 1em between columns of text.
    pub row_gap: Size,
    pub column_gap: Size,
    pub grow: f32,
    pub shrink: f32,
    /// `None` is `content`.
    pub basis: Option<Size>,
    pub order: i32,
    pub align_self: Alignment,
    /// Of grid items. Never [`Align::Auto`].
    pub justify_items: Alignment,
    pub justify_self: Alignment,
}

impl FlexStyle {
    const INITIAL: FlexStyle = FlexStyle {
        direction: FlexDirection {
            column: false,
            reverse: false,
        },
        wrap: FlexWrap {
            wraps: false,
            reverse: false,
        },
        justify_content: Alignment::NORMAL,
        align_content: Alignment::NORMAL,
        align_items: Alignment::NORMAL,
        row_gap: Size::Auto,
        column_gap: Size::Auto,
        grow: 0.0,
        shrink: 1.0,
        basis: Some(Size::Auto),
        order: 0,
        align_self: Alignment::AUTO,
        justify_items: Alignment::NORMAL,
        justify_self: Alignment::AUTO,
    };

    /// All of it, with lengths by their bits.
    fn key(&self) -> [u32; 12] {
        let align = |alignment: Alignment| {
            let Alignment {
                at,
                safe,
                is_unsafe,
            } = alignment;
            at as u32 | u32::from(safe) << 4 | u32::from(is_unsafe) << 5
        };
        let [row, row_gap] = self.row_gap.bits();
        let [column, column_gap] = self.column_gap.bits();
        let [basis, basis_size] = self.basis.as_ref().map_or([4, 0], Size::bits);
        [
            u32::from(self.direction.column)
                | u32::from(self.direction.reverse) << 1
                | u32::from(self.wrap.wraps) << 2
                | u32::from(self.wrap.reverse) << 3,
            align(self.justify_content) | align(self.align_content) << 8,
            align(self.align_items)
                | align(self.align_self) << 8
                | align(self.justify_items) << 16
                | align(self.justify_self) << 24,
            row,
            row_gap,
            column,
            column_gap,
            bits(self.grow),
            bits(self.shrink),
            basis,
            basis_size,
            self.order.cast_unsigned(),
        ]
    }
}

/// What a style says about tables. All but `fixed` is inherited.
#[derive(Clone, Copy, Debug)]
pub struct TableStyle {
    /// Cells share their borders.
    pub collapses: bool,
    /// Between cells side by side, and between those above each other.
    pub spacing: [f32; 2],
    /// As a caption, it stands below the table.
    pub caption_below: bool,
    /// An empty cell shows neither borders nor a background.
    pub hides_empty: bool,
    /// The widths of the columns do not depend on what is in them.
    pub fixed: bool,
    /// `visibility: collapse`: a row, column or group takes no room.
    pub gone: bool,
}

impl TableStyle {
    const INITIAL: TableStyle = TableStyle {
        collapses: false,
        spacing: [0.0; 2],
        caption_below: false,
        hides_empty: false,
        fixed: false,
        gone: false,
    };

    fn key(&self) -> [u32; 3] {
        [
            u32::from(self.collapses)
                | u32::from(self.caption_below) << 1
                | u32::from(self.hides_empty) << 2
                | u32::from(self.fixed) << 3
                | u32::from(self.gone) << 4,
            bits(self.spacing[0]),
            bits(self.spacing[1]),
        ]
    }
}

/// Lengths are in CSS pixels.
#[derive(Clone, Debug)]
pub struct ComputedStyle {
    pub display: Display,
    pub family: Family,
    /// The family came from the generic `monospace` alone, whose `medium` is
    /// 13px in browsers.
    pub monospace_only: bool,
    pub font_size: f32,
    /// While the size comes from a keyword such as `medium` (or from `em` of
    /// one), the keyword's factor: the size then follows the family's
    /// `medium`, as in browsers.
    pub keyword_size: Option<f32>,
    /// 1 to 1000.
    pub weight: u16,
    pub italic: bool,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    /// Never `Auto`.
    pub text_indent: Size,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub text_transform: TextTransform,
    pub white_space: WhiteSpace,
    pub word_break: WordBreak,
    pub overflow_wrap: OverflowWrap,
    /// The lines this element draws along its text, and their colour. Not
    /// inherited: layout passes them on to what is inside.
    pub decoration: DecorationLines,
    pub decoration_color: Color,
    pub vertical_align: VerticalAlign,
    pub color: Color,
    /// By side: [`TOP`], [`RIGHT`], [`BOTTOM`], [`LEFT`].
    pub margin: [Size; 4],
    /// Of the vertical ones, those that a cell or the body does not have at its edges
    /// in quirks mode.
    pub quirky: QuirkyMargins,
    /// By side; never `Auto`.
    pub padding: [Size; 4],
    /// As used: no width where the style is `none` or `hidden`.
    pub border: [Border; 4],
    /// The border widths as computed, which children inherit: a width stays
    /// whatever the style (CSS Backgrounds 3 since 2025, and Chromium).
    border_widths: [f32; 4],
    /// Where the border colour computes to `currentcolor`, which children
    /// inherit as itself (CSS Color 4): their own colour.
    border_current: [bool; 4],
    pub width: Size,
    pub height: Size,
    pub min_width: Size,
    pub min_height: Size,
    pub max_width: Size,
    pub max_height: Size,
    pub box_sizing: BoxSizing,
    /// `None` if all are square.
    pub corners: Option<Arc<Corners>>,
    /// `None` where it has no `transform`; one that moves the box by nothing is not the
    /// same.
    pub moves: Option<Arc<Moves>>,
    /// After how many lines the box ends, where `-webkit-line-clamp` says so.
    pub clamp: Option<u32>,
    pub background: Color,
    /// The background colour computes to `currentcolor`, which inherits as
    /// itself.
    background_current: bool,
    pub background_image: BackgroundImage,
    pub position: Position,
    /// How far a positioned box is from each side of its containing block.
    pub offset: [Size; 4],
    /// `None` is `auto`.
    pub z_index: Option<i32>,
    /// The room above it when a link leads to it.
    pub scroll_margin: f32,
    /// Never set together with a position that takes the box out of the flow.
    pub float: Float,
    pub clear: Clear,
    /// 0 to 1.
    pub opacity: f32,
    pub visible: bool,
    /// A person can mark its text: `user-select` is not `none`.
    pub selectable: bool,
    /// Across and down, as computed.
    pub overflow: [Overflow; 2],
    /// It cuts its contents, in both directions: by its `overflow` or because it is a control.
    /// Tables do only with `hidden`, and `clip` beside `visible` cuts nothing.
    pub clips: bool,
    /// The box would stand on a line if `position` or `float` had not made it
    /// a block.
    pub from_line: bool,
    /// What marks a list item, and whether that is in its first line instead
    /// of beside it.
    pub list_style: ListStyle,
    pub marker_inside: bool,
    pub content: Content,
    pub quotes: Quotes,
    pub counter_reset: CounterList,
    pub counter_increment: CounterList,
    pub flex: FlexStyle,
    /// `None` where it says nothing about grids.
    pub grid: Option<Arc<GridStyle>>,
    pub table: TableStyle,
    pub columns: ColumnStyle,
}

impl PartialEq for ComputedStyle {
    fn eq(&self, other: &Self) -> bool {
        let grid = |style: &Self| style.grid.as_deref().map(GridStyle::key);
        self.generated() == other.generated()
            && self.key() == other.key()
            && grid(self) == grid(other)
            && self.corners_key() == other.corners_key()
            && self.moves_key() == other.moves_key()
    }
}

impl Eq for ComputedStyle {}

impl Hash for ComputedStyle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key().hash(state);
        self.generated().hash(state);
        self.grid.as_deref().map(GridStyle::key).hash(state);
        self.corners_key().hash(state);
        self.moves_key().hash(state);
    }
}

/// How many numbers [`ComputedStyle::key`] gives.
const KEY_LENGTH: usize = 124;

/// A length's bits, with a negative zero made positive.
fn bits(value: f32) -> u32 {
    (value + 0.0).to_bits()
}

fn packed(color: Color) -> u32 {
    u32::from_be_bytes([color.r, color.g, color.b, color.a])
}

impl ComputedStyle {
    pub const INITIAL_FONT_SIZE: f32 = 16.0;

    /// `overflow: clip` cuts the contents and does nothing else: the box holds no floats and
    /// is no smaller among flex items.
    pub fn only_clips(&self) -> bool {
        self.overflow == [Overflow::Clip; 2]
    }

    /// Whether a person may scroll its contents across and down.
    pub fn scrolls(&self) -> [bool; 2] {
        let scrolls = |way| matches!(way, Overflow::Auto | Overflow::Scroll);
        self.overflow.map(scrolls)
    }

    pub fn initial() -> ComputedStyle {
        let border = Border {
            width: 0.0,
            style: BorderStyle::None,
            color: Color::BLACK,
        };
        ComputedStyle {
            display: Display::Inline,
            family: Family::Serif,
            monospace_only: false,
            font_size: Self::INITIAL_FONT_SIZE,
            keyword_size: Some(1.0),
            weight: 400,
            italic: false,
            line_height: LineHeight::Normal,
            text_align: TextAlign::Start,
            text_indent: Size::Px(0.0),
            letter_spacing: 0.0,
            word_spacing: 0.0,
            text_transform: TextTransform::None,
            white_space: WhiteSpace::Normal,
            word_break: WordBreak::Normal,
            overflow_wrap: OverflowWrap::Normal,
            decoration: DecorationLines::default(),
            decoration_color: Color::BLACK,
            vertical_align: VerticalAlign::Keyword(AlignKeyword::Baseline),
            color: Color::BLACK,
            margin: [const { Size::Px(0.0) }; 4],
            quirky: QuirkyMargins::default(),
            padding: [const { Size::Px(0.0) }; 4],
            border: [border; 4],
            border_widths: [values::MEDIUM_BORDER; 4],
            border_current: [true; 4],
            background_current: false,
            width: Size::Auto,
            height: Size::Auto,
            min_width: Size::Auto,
            min_height: Size::Auto,
            max_width: Size::Auto,
            max_height: Size::Auto,
            box_sizing: BoxSizing::ContentBox,
            background: Color::TRANSPARENT,
            corners: None,
            moves: None,
            clamp: None,
            background_image: BackgroundImage::NONE,
            position: Position::Static,
            offset: [const { Size::Auto }; 4],
            z_index: None,
            scroll_margin: 0.0,
            float: Float::None,
            clear: Clear::default(),
            opacity: 1.0,
            visible: true,
            selectable: true,
            overflow: [Overflow::Visible; 2],
            clips: false,
            from_line: false,
            list_style: ListStyle::Disc,
            marker_inside: false,
            content: Content::Normal,
            quotes: Quotes::Auto,
            counter_reset: None,
            counter_increment: None,
            flex: FlexStyle::INITIAL,
            grid: None,
            table: TableStyle::INITIAL,
            columns: ColumnStyle::INITIAL,
        }
    }

    /// What decides the text an element generates, told apart by the
    /// declaration it came from and not by what that says: a page can make
    /// these values long and give them to every element.
    fn generated(&self) -> [usize; 4] {
        fn place<T>(list: &Arc<[T]>) -> usize {
            Arc::as_ptr(list).cast::<()>().addr()
        }
        [
            match &self.content {
                Content::Normal => 0,
                Content::None => 1,
                Content::Parts(parts) => place(parts),
            },
            match &self.quotes {
                Quotes::Auto => 0,
                Quotes::Pairs(pairs) => place(pairs),
            },
            self.counter_reset.as_ref().map_or(0, place),
            self.counter_increment.as_ref().map_or(0, place),
        ]
    }

    fn corners_key(&self) -> Option<[[[u32; 2]; 2]; 4]> {
        self.corners.as_deref().map(Corners::key)
    }

    fn moves_key(&self) -> Option<Vec<[[u32; 2]; 2]>> {
        self.moves.as_deref().map(Moves::key)
    }

    /// Every size in it, but for those in [`ComputedStyle::corners`] and
    /// [`ComputedStyle::moves`].
    fn sizes_mut(&mut self) -> impl Iterator<Item = &mut Size> {
        let boxes = self.margin.iter_mut().chain(&mut self.padding);
        let raised = match &mut self.vertical_align {
            VerticalAlign::Raised(by) => Some(by),
            VerticalAlign::Keyword(_) => None,
        };
        let sizes = [
            &mut self.width,
            &mut self.height,
            &mut self.min_width,
            &mut self.min_height,
            &mut self.max_width,
            &mut self.max_height,
            &mut self.text_indent,
            &mut self.flex.row_gap,
            &mut self.flex.column_gap,
        ];
        boxes
            .chain(&mut self.offset)
            .chain(&mut self.background_image.position)
            .chain(sizes)
            .chain(raised)
            .chain(&mut self.flex.basis)
    }

    /// Everything but [`ComputedStyle::generated`], [`ComputedStyle::grid`],
    /// [`ComputedStyle::corners`] and [`ComputedStyle::moves`], with lengths by their bits: computed values are never NaN, and a negative zero is made
    /// positive before it is kept.
    fn key(&self) -> [u32; KEY_LENGTH] {
        let mut key = [0u32; KEY_LENGTH];
        let mut at = 0;
        let mut put = |value: u32| {
            debug_assert!(at < KEY_LENGTH, "the key is too short");
            if let Some(slot) = key.get_mut(at) {
                *slot = value;
            }
            at += 1;
        };
        put(self.display as u32);
        put(self.clamp.unwrap_or(0));
        put(self.family as u32);
        put(u32::from(self.monospace_only));
        put(bits(self.font_size));
        put(u32::from(self.keyword_size.is_some()));
        put(self.keyword_size.map_or(0, bits));
        put(u32::from(self.weight));
        put(u32::from(self.italic));
        let [kind, value] = match self.line_height {
            LineHeight::Normal => [0, 0],
            LineHeight::Number(n) => [1, bits(n)],
            LineHeight::Px(px) => [2, bits(px)],
        };
        put(kind);
        put(value);
        put(self.text_align as u32);
        let [kind, value] = self.text_indent.bits();
        put(kind);
        put(value);
        put(bits(self.letter_spacing));
        put(bits(self.word_spacing));
        put(self.text_transform as u32);
        put(self.white_space as u32
            | (self.word_break as u32) << 8
            | (self.overflow_wrap as u32) << 16);
        put(u32::from(self.decoration.underline)
            | u32::from(self.decoration.overline) << 1
            | u32::from(self.decoration.through) << 2);
        put(packed(self.decoration_color));
        let [kind, value] = match &self.vertical_align {
            VerticalAlign::Keyword(keyword) => [4, *keyword as u32],
            VerticalAlign::Raised(by) => by.bits(),
        };
        put(kind);
        put(value);
        put(packed(self.color));
        let boxes = self.margin.iter().chain(&self.padding).chain(&self.offset);
        for size in boxes.chain([
            &self.width,
            &self.height,
            &self.min_width,
            &self.min_height,
            &self.max_width,
            &self.max_height,
        ]) {
            let [kind, value] = size.bits();
            put(kind);
            put(value);
        }
        put(u32::from(self.quirky.top) | u32::from(self.quirky.bottom) << 1);
        for (&width, &current) in self.border_widths.iter().zip(&self.border_current) {
            put(bits(width));
            put(u32::from(current));
        }
        for border in &self.border {
            put(bits(border.width));
            put(border.style as u32);
            put(packed(border.color));
        }
        put(self.box_sizing as u32);
        put(packed(self.background));
        put(u32::from(self.background_current));
        let picture = &self.background_image;
        put(u32::from(picture.image.is_some())
            | u32::from(picture.repeat.across) << 1
            | u32::from(picture.repeat.down) << 2
            | u32::from(picture.fixed) << 3);
        put(picture.image.map_or(0, ImageId::number));
        for [kind, value] in picture.position.each_ref().map(Size::bits) {
            put(kind);
            put(value);
        }
        put(self.position as u32);
        put(u32::from(self.z_index.is_some()));
        put(self.z_index.unwrap_or(0).cast_unsigned());
        put(bits(self.scroll_margin));
        put(self.float as u32);
        put(u32::from(self.clear.left) | u32::from(self.clear.right) << 1);
        put(bits(self.opacity));
        put(u32::from(self.visible) | u32::from(self.selectable) << 1);
        put(u32::from(self.clips)
            | (self.overflow[0] as u32) << 1
            | (self.overflow[1] as u32) << 4);
        put(u32::from(self.from_line));
        put(self.list_style as u32);
        put(u32::from(self.marker_inside));
        let flex = self.flex.key().into_iter();
        for value in flex.chain(self.table.key()).chain(self.columns.key()) {
            put(value);
        }
        key
    }

    /// A text node's style: what it inherits from `parent`, the rest initial.
    fn inherited_from(parent: &ComputedStyle) -> ComputedStyle {
        ComputedStyle {
            family: parent.family,
            monospace_only: parent.monospace_only,
            font_size: parent.font_size,
            keyword_size: parent.keyword_size,
            weight: parent.weight,
            italic: parent.italic,
            line_height: parent.line_height,
            text_align: parent.text_align,
            text_indent: parent.text_indent.clone(),
            letter_spacing: parent.letter_spacing,
            word_spacing: parent.word_spacing,
            text_transform: parent.text_transform,
            white_space: parent.white_space,
            word_break: parent.word_break,
            overflow_wrap: parent.overflow_wrap,
            color: parent.color,
            visible: parent.visible,
            selectable: parent.selectable,
            list_style: parent.list_style,
            marker_inside: parent.marker_inside,
            quotes: parent.quotes.clone(),
            table: TableStyle {
                fixed: false,
                ..parent.table
            },
            columns: parent.columns.inherited(),
            ..ComputedStyle::initial()
        }
    }

    /// The style of a list item's marker: what it inherits, but for what the
    /// CSS standard sets for every marker.
    fn marker(item: &ComputedStyle) -> ComputedStyle {
        ComputedStyle {
            white_space: WhiteSpace::Pre,
            text_transform: TextTransform::None,
            text_indent: Size::Px(0.0),
            text_align: TextAlign::Left,
            ..ComputedStyle::inherited_from(item)
        }
    }

    /// Is a list item with a marker.
    pub fn has_marker(&self) -> bool {
        self.display == Display::ListItem && self.list_style != ListStyle::None
    }

    /// Whether a word in it that a whole line is too short for is broken, and how.
    pub fn breaks_words(&self) -> OverflowWrap {
        if !self.white_space.wraps() {
            OverflowWrap::Normal
        } else if self.word_break == WordBreak::BreakWord {
            OverflowWrap::Anywhere
        } else {
            self.overflow_wrap
        }
    }

    /// Has a position other than `static`.
    pub fn positioned(&self) -> bool {
        self.position != Position::Static
    }

    /// Has a `transform`, which a column of a table and an element in text ignore. The
    /// caller knows whether it has a box of its own.
    pub fn is_moved_box(&self) -> bool {
        self.moves.is_some() && !self.display.is_column()
    }

    /// The font its text is drawn in. Each family comes regular and bold: CSS
    /// picks the bold one for weights over 500.
    pub fn face(&self) -> Face {
        Face {
            family: self.family,
            bold: self.weight > 500,
            italic: self.italic,
        }
    }

    /// What the text of a `::before` or `::after` is made of, if it has a box.
    pub fn generates(&self) -> Option<&[ContentPart]> {
        match (&self.content, self.display) {
            (_, Display::None) => None,
            (Content::Parts(parts), _) => Some(parts),
            _ => None,
        }
    }
}

/// How a box shows that holds everything in it, floats included.
fn on_its_own(display: Display) -> Display {
    match display {
        Display::Inline => Display::InlineBlock,
        Display::Block | Display::ListItem | Display::Table => Display::FlowRoot,
        Display::InlineTable => Display::InlineBlock,
        part if part.is_table_part() => Display::FlowRoot,
        display => display,
    }
}

/// The same for a control or a picture whose parts are the engine's own: they are
/// not laid out as flex or grid items.
fn on_its_own_without_items(display: Display) -> Display {
    match on_its_own(display) {
        Display::Flex | Display::Grid => Display::FlowRoot,
        Display::InlineFlex | Display::InlineGrid => Display::InlineBlock,
        display => display,
    }
}

/// The side of the icon for a picture that is not there, and the colour of the
/// frame around it.
const ICON: f32 = 16.0;
const FRAME: Color = Color {
    r: 192,
    g: 192,
    b: 192,
    a: 255,
};

/// The link to an embedded page.
const LINK_SIZE: f32 = 13.0;
const LINK: Color = Color {
    r: 0,
    g: 0,
    b: 238,
    a: 255,
};

/// The line around a control, a button, and the words that say what to type, in
/// Edge's colours.
pub const CONTROL_LINE: Color = Color {
    r: 118,
    g: 118,
    b: 118,
    a: 255,
};
const BUTTON: Color = Color {
    r: 240,
    g: 240,
    b: 240,
    a: 255,
};
const PLACEHOLDER: Color = Color {
    r: 117,
    g: 117,
    b: 117,
    a: 255,
};

/// Index into [`Styles::shared`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StyleId(u32);

#[derive(Clone, Debug, Default)]
pub struct Styles {
    shared: Vec<Arc<ComputedStyle>>,
    interned: HashMap<Arc<ComputedStyle>, StyleId>,
    /// Every different size that is worked out in the layout.
    math: HashMap<Math, Arc<MathSize>>,
    /// How many bytes those take.
    math_memory: usize,
    /// One did not fit, which the ignored list does not say yet.
    math_left_out: bool,
    /// By node slot; `None` for a node without a style (the document, a stale slot).
    by_node: Vec<Option<StyleId>>,
    /// The `::before`, `::after` and markers of elements that have them, and what
    /// stands for pictures that are not there.
    pseudo: HashMap<(NodeId, PseudoElement), StyleId>,
    /// The `<source>` of each picture that does not show its own file.
    sources: HashMap<NodeId, NodeId>,
    /// See [`Styles::memory`].
    memory: usize,
    made_for: MadeFor,
}

/// The page area that styles were made for, and what of it they go by.
#[derive(Clone, Debug)]
struct MadeFor {
    viewport: Viewport,
    /// Which of the page's rules count in it.
    counting: InArea,
    /// The sides that units in what counted for any element go by.
    sides: Sides,
    /// What the sources of pictures go by.
    sources: SourceMedia,
}

impl Default for MadeFor {
    fn default() -> MadeFor {
        MadeFor {
            viewport: Viewport::ASSUMED,
            counting: InArea::default(),
            sides: Sides::default(),
            sources: SourceMedia::default(),
        }
    }
}

impl MadeFor {
    fn new(rules: &RuleSet, viewport: Viewport) -> MadeFor {
        MadeFor {
            viewport,
            counting: rules.in_area(viewport),
            sides: Sides::default(),
            sources: SourceMedia::default(),
        }
    }

    /// Whether what was made is the same for another page area.
    fn suits(&self, rules: &RuleSet, viewport: Viewport) -> bool {
        viewport == self.viewport
            || (self.sides.same_in(self.viewport, viewport)
                && self.sources.same_in(viewport)
                && self.counting.is_same_with(&rules.media_in(viewport)))
    }
}

/// About the most each different style takes: here, where styles are looked up, and what the
/// declarations it is made from say. One that says something about grids takes [`GRID_STYLE_MEMORY`] more.
const STYLE_MEMORY: usize = 2000;
const GRID_STYLE_MEMORY: usize = 800;
/// The same for round corners.
const CORNERS_MEMORY: usize = 300;
/// The same for the longest `transform`.
const MOVES_MEMORY: usize = 1200;
/// The most that sizes to be worked out in the layout may take. One past that is `auto`.
const MOST_MATH: usize = 64 << 20;

impl Styles {
    /// About the most that the different styles take.
    pub fn memory(&self) -> usize {
        self.memory + self.made_for.sources.memory()
    }

    pub fn of(&self, node: NodeId) -> Option<&ComputedStyle> {
        self.shared(self.id_of(node)?).map(Arc::as_ref)
    }

    fn id_of(&self, node: NodeId) -> Option<StyleId> {
        *self.by_node.get(node.index())?
    }

    fn shared(&self, id: StyleId) -> Option<&Arc<ComputedStyle>> {
        self.shared.get(id.0 as usize)
    }

    /// The style of an element's `::before`, `::after` or marker, if it has one.
    pub fn of_pseudo(&self, node: NodeId, pseudo: PseudoElement) -> Option<&ComputedStyle> {
        let id = self.pseudo.get(&(node, pseudo))?;
        self.shared(*id).map(Arc::as_ref)
    }

    /// Whether they are the same for a page area of this size. `rules` are the page's.
    pub fn suit(&self, rules: &RuleSet, viewport: Viewport) -> bool {
        self.made_for.suits(rules, viewport)
    }

    /// Whether they were made for this page area, or are the same for every one.
    pub fn are_for(&self, viewport: Viewport) -> bool {
        self.made_for.viewport == viewport || !self.go_by_area()
    }

    /// Whether another page area can make them different.
    pub fn go_by_area(&self) -> bool {
        self.made_for.sides != Sides::default()
            || self.made_for.counting.goes_by_area()
            || self.made_for.sources.go_by_area()
    }

    /// The `<source>` whose file the picture at `node` shows.
    fn source<'a>(&self, document: &'a Document, node: NodeId) -> Option<&'a Element> {
        document.element(*self.sources.get(&node)?)
    }

    /// The address of the file that the picture `element` at `node` shows, as written.
    pub fn picture_address<'a>(
        &self,
        document: &'a Document,
        node: NodeId,
        element: &'a Element,
    ) -> Option<&'a str> {
        let source = self.source(document, node);
        let own = || {
            element
                .attribute("src")
                .filter(|src| !src.trim().is_empty())
        };
        source.and_then(sources::address).or_else(own)
    }

    /// The width and height of the picture `element` at `node` in pixels, if the page says
    /// both in attributes.
    pub fn stated_size(
        &self,
        document: &Document,
        node: NodeId,
        element: &Element,
    ) -> Option<(f32, f32)> {
        stated_size(self.sized_by(document, node, element))
    }

    /// The element whose `width` and `height` are the picture's.
    fn sized_by<'a>(
        &self,
        document: &'a Document,
        node: NodeId,
        element: &'a Element,
    ) -> &'a Element {
        let source = self.source(document, node);
        let has_size = |source: &&Element| {
            source.attribute("width").is_some() || source.attribute("height").is_some()
        };
        source.filter(has_size).unwrap_or(element)
    }

    #[cfg(test)]
    pub fn distinct(&self) -> usize {
        self.shared.len()
    }

    /// Keeps the style of the marker of `item`, an element or its `::before` or
    /// `::after`, if that has one.
    fn add_marker(&mut self, node: NodeId, item: Option<PseudoElement>, style: &ComputedStyle) {
        if style.has_marker()
            && let Some(at) = self.intern(ComputedStyle::marker(style))
        {
            let marker = PseudoElement::marker_of(item);
            self.pseudo.insert((node, marker), at);
        }
    }

    /// Keeps the style of the items that text right inside `container` makes, if that is
    /// a flex or grid container: an element or its `::before` or `::after`.
    fn add_text_item(
        &mut self,
        node: NodeId,
        container: Option<PseudoElement>,
        style: &ComputedStyle,
    ) {
        if style.display.holds_items() {
            let item = ComputedStyle {
                display: Display::Block,
                ..ComputedStyle::inherited_from(style)
            };
            self.add_pseudo(node, PseudoElement::text_item_of(container), item);
        }
    }

    /// Keeps the styles of the boxes that a table needs between `holder` (an element,
    /// or its `::before` or `::after`) and what is `inside` it, if the page left any
    /// out. All of them take after the holder.
    fn add_missing_parts(
        &mut self,
        node: NodeId,
        holder: Option<PseudoElement>,
        style: &ComputedStyle,
        inside: Display,
    ) {
        let missing = table::missing(style.display, Kind::of(inside));
        let fits = style.display.holds_items() || missing.is_none_or(<[_]>::is_empty);
        let part = |part| PseudoElement::missing(part, holder);
        if fits
            || inside == Display::None
            || self.pseudo.contains_key(&(node, part(MissingPart::Cell)))
        {
            return;
        }
        for (missing, display) in [
            (MissingPart::Table, Display::Table),
            (MissingPart::InlineTable, Display::InlineTable),
            (MissingPart::Group, Display::RowGroup),
            (MissingPart::Row, Display::Row),
            (MissingPart::Cell, Display::Cell),
        ] {
            let made = ComputedStyle {
                display,
                ..ComputedStyle::inherited_from(style)
            };
            self.add_pseudo(node, part(missing), made);
        }
    }

    /// Makes the style of a picture that shows, once the headers of all were read: one
    /// that is not there has what stands for it instead, unless it `stands_empty`. A
    /// picture that is lost after that can be given here again.
    pub fn set_picture(
        &mut self,
        picture: &ShownPicture,
        document: &Document,
        images: &Images,
        stands_empty: bool,
    ) {
        let id = picture.node;
        let (Some(style), Some(element)) = (self.of(id), document.element(id)) else {
            return;
        };
        let mut style = style.clone();
        style.display = picture.display;
        match images.of_element(id) {
            Seen::Picture(..) => style.display = on_its_own_without_items(style.display),
            Seen::Awaited => style.display = on_its_own_without_items(style.display),
            _ if stands_empty => style.display = on_its_own_without_items(style.display),
            Seen::Missing(Missing::Space(_)) => {
                let sized = self.stated_size(document, id, element).is_some();
                self.keep_space(id, &mut style, element, sized);
            }
            Seen::Missing(Missing::Broken) => {
                self.break_picture(id, &mut style, element, picture.named);
            }
        }
        self.by_node[id.index()] = self.intern(style);
    }

    /// The same as [`Styles::break_picture`] for a picture that keeps the space it would
    /// have: nothing stands in it but the words that the page has for it, with an icon.
    fn keep_space(
        &mut self,
        node: NodeId,
        style: &mut ComputedStyle,
        element: &Element,
        sized: bool,
    ) {
        style.display = on_its_own_without_items(style.display);
        if picture_text(element).is_some_and(|text| !text.is_empty()) {
            style.clips |= style.width != Size::Auto || style.height != Size::Auto || sized;
            self.add_icon_and_words(node, style, true);
        }
    }

    /// Keeps the styles of the icon and the words that stand for a missing picture.
    fn add_icon_and_words(&mut self, node: NodeId, style: &ComputedStyle, words: bool) {
        let inner = ComputedStyle {
            display: Display::Block,
            ..ComputedStyle::inherited_from(style)
        };
        let icon = ComputedStyle {
            float: Float::Left,
            width: Size::Px(ICON),
            height: Size::Px(ICON),
            ..inner.clone()
        };
        self.add_pseudo(node, PseudoElement::PictureIcon, icon);
        if words {
            self.add_pseudo(node, PseudoElement::PictureText, inner);
        }
    }

    /// Keeps the styles of what stands for the picture of the `<img>` at `node`,
    /// whose own is `style`: an icon and the words it has. Without an `alt`, one
    /// with both its sizes set is a frame of that size around them. Any other is
    /// as large as they need when it stands in text, whatever it asks for, and
    /// else cuts them to its size. The standard leaves most of this open; it is
    /// what Chromium does. `named` is whether it has an address.
    fn break_picture(
        &mut self,
        node: NodeId,
        style: &mut ComputedStyle,
        element: &Element,
        named: bool,
    ) {
        let text = picture_text(element);
        let has_words = text.is_some_and(|text| !text.is_empty());
        let described = element.attribute("alt").is_some_and(|alt| !alt.is_empty());
        let (width, height) = (style.width != Size::Auto, style.height != Size::Auto);
        let framed = width && height && !described;
        let in_text = style.display == Display::Inline;
        style.display = on_its_own_without_items(style.display);
        if framed {
            let small = |size: &Size| matches!(size, Size::Px(px) if *px <= ICON);
            if small(&style.width) || small(&style.height) {
                return;
            }
            let line = Border {
                width: 1.0,
                style: BorderStyle::Solid,
                color: FRAME,
            };
            let frame = ComputedStyle {
                display: Display::Block,
                width: Size::Percent(100.0),
                height: Size::Percent(100.0),
                box_sizing: BoxSizing::BorderBox,
                border: [line; 4],
                padding: [const { Size::Px(1.0) }; 4],
                clips: true,
                ..ComputedStyle::inherited_from(style)
            };
            self.add_pseudo(node, PseudoElement::PictureFrame, frame);
        } else if in_text {
            (style.width, style.height) = (Size::Auto, Size::Auto);
        } else {
            style.clips |= width || height;
        }
        if has_words || (named && (framed || text != Some(""))) {
            self.add_icon_and_words(node, style, has_words);
        }
    }

    /// Makes the box of the form control at `node`, whose own style is `style`,
    /// and keeps the style of what it says. `plain` is whether the page left its
    /// border and background alone: then its two pixels of border are one line
    /// and room inside it, as in other browsers.
    fn dress_control(
        &mut self,
        node: NodeId,
        style: &mut ComputedStyle,
        (control, label): (Control, Option<controls::Label<'_>>),
        plain: bool,
    ) {
        style.display = if control == Control::Button {
            on_its_own(style.display)
        } else {
            on_its_own_without_items(style.display)
        };
        if plain {
            for side in [TOP, RIGHT, BOTTOM, LEFT] {
                if style.border[side].width != 2.0 {
                    continue;
                }
                style.border[side] = Border {
                    width: 1.0,
                    style: BorderStyle::Solid,
                    color: CONTROL_LINE,
                };
                if let Size::Px(room) = style.padding[side] {
                    style.padding[side] = Size::Px(room + 1.0);
                }
            }
        }
        style.clips |= control.cuts();
        // What is typed or chosen there is no part of the page's text.
        style.selectable &= !matches!(control, Control::TextArea | Control::List);
        if control == Control::List {
            if let Size::Px(room) = style.padding[RIGHT] {
                style.padding[RIGHT] = Size::Px(room + controls::SCROLLBAR);
            }
            if style.vertical_align == VerticalAlign::Keyword(AlignKeyword::Baseline) {
                style.vertical_align = VerticalAlign::Keyword(AlignKeyword::TextBottom);
            }
        }
        let Some(label) = label else {
            return;
        };
        let inherited = ComputedStyle::inherited_from(style);
        let mut own = ComputedStyle {
            display: Display::Block,
            white_space: WhiteSpace::Pre,
            clips: true,
            ..inherited
        };
        if label.placeholder {
            own.color = PLACEHOLDER;
        }
        match control {
            Control::DropDown => {
                let [left, right] = controls::OPTION_ROOM.map(Size::Px);
                own.margin = [Size::Px(1.0), right, Size::Px(1.0), left];
            }
            Control::TextArea => own.white_space = style.white_space,
            Control::File => {
                own.display = Display::InlineBlock;
                let line = Border {
                    width: 1.0,
                    style: BorderStyle::Solid,
                    color: CONTROL_LINE,
                };
                let button = ComputedStyle {
                    border: [line; 4],
                    padding: [2.0, 7.0, 2.0, 7.0].map(Size::Px),
                    margin: [0.0, 4.0, 0.0, 0.0].map(Size::Px),
                    background: BUTTON,
                    ..own.clone()
                };
                self.add_pseudo(node, PseudoElement::FileButton, button);
            }
            _ => {}
        }
        self.add_pseudo(node, PseudoElement::Label, own);
    }

    /// Makes the box of an embedded page, whose own style is `style`, and keeps
    /// the style of the link in it. That is always readable: pages hide the text
    /// around such boxes with a font size of 0.
    fn dress_embedded(&mut self, node: NodeId, style: &mut ComputedStyle, embedded: &Embedded) {
        style.display = on_its_own_without_items(style.display);
        style.clips = true;
        if embedded.words.is_none() {
            return;
        }
        let link = ComputedStyle {
            display: Display::Block,
            family: Family::Sans,
            font_size: LINK_SIZE,
            color: if embedded.address.is_some() {
                LINK
            } else {
                Color::BLACK
            },
            decoration: DecorationLines {
                underline: embedded.address.is_some(),
                ..DecorationLines::default()
            },
            decoration_color: LINK,
            background: Color::WHITE,
            margin: [const { Size::Px(2.0) }; 4],
            padding: [const { Size::Px(2.0) }; 4],
            visible: style.visible,
            ..ComputedStyle::initial()
        };
        self.add_pseudo(node, PseudoElement::Label, link);
    }

    fn add_pseudo(&mut self, node: NodeId, pseudo: PseudoElement, style: ComputedStyle) {
        if let Some(at) = self.intern(style) {
            self.pseudo.insert((node, pseudo), at);
        }
    }

    /// The one size of the page that is worked out like this, so that styles can tell
    /// them apart by their numbers. `None` if there are too many.
    fn keep_math(&mut self, math: &Math) -> Option<Arc<MathSize>> {
        if let Some(kept) = self.math.get(math) {
            return Some(Arc::clone(kept));
        }
        // Here twice.
        let takes = 2 * math.memory();
        if self.math_memory + takes > MOST_MATH {
            self.math_left_out = true;
            return None;
        }
        self.math_memory += takes;
        self.memory = self.memory.saturating_add(takes);
        let kept = Arc::new(MathSize {
            math: math.clone(),
            number: u32::try_from(self.math.len() + 1).ok()?,
        });
        self.math.insert(math.clone(), Arc::clone(&kept));
        Some(kept)
    }

    fn intern(&mut self, mut style: ComputedStyle) -> Option<StyleId> {
        let mut keep = |size: &mut Size| {
            if let Size::Math(math) = size
                && math.number == 0
            {
                *size = self.keep_math(&math.math).map_or(Size::Auto, Size::Math);
            }
        };
        style.sizes_mut().for_each(&mut keep);
        if let Some(corners) = &mut style.corners
            && corners
                .0
                .iter()
                .flatten()
                .any(|size| matches!(size, Size::Math(_)))
        {
            Arc::make_mut(corners)
                .0
                .iter_mut()
                .flatten()
                .for_each(&mut keep);
        }
        if let Some(moves) = &mut style.moves {
            Arc::make_mut(moves).0.iter_mut().flatten().for_each(keep);
        }
        if let Some(&id) = self.interned.get(&style) {
            return Some(id);
        }
        let id = StyleId(u32::try_from(self.shared.len()).ok()?);
        let grid = style
            .grid
            .as_ref()
            .map_or(0, |grid| GRID_STYLE_MEMORY + grid.memory());
        let corners = style.corners.as_ref().map_or(0, |_| CORNERS_MEMORY);
        let moves = style.moves.as_ref().map_or(0, |_| MOVES_MEMORY);
        let more = grid + corners + moves;
        self.memory = self.memory.saturating_add(STYLE_MEMORY + more);
        let style = Arc::new(style);
        self.shared.push(Arc::clone(&style));
        self.interned.insert(style, id);
        Some(id)
    }
}

/// What a page had that the engine ignored, for developers: each kind once,
/// sorted, at most [`Ignored::LIMIT`] of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ignored {
    kinds: BTreeSet<String>,
    more: bool,
}

impl Ignored {
    pub const LIMIT: usize = 200;

    pub fn note_dropped(&mut self, dropped: values::Dropped) {
        self.note(match dropped {
            values::Dropped::Property(name) => format!("property {name}"),
            values::Dropped::Value(text) => format!("value {text}"),
        });
    }

    pub fn note(&mut self, kind: String) {
        if self.kinds.len() < Self::LIMIT {
            self.kinds.insert(kind);
        } else if !self.kinds.contains(&kind) {
            self.more = true;
        }
    }

    /// Notes a declared encoding that does not exist.
    pub fn note_encoding(&mut self, encoding: Option<&str>) {
        if let Some(encoding) = encoding
            && crate::encoding::named(encoding).is_none()
        {
            self.note(format!("encoding {encoding}"));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty() && !self.more
    }

    /// The kinds, with a last line when some were left off.
    pub fn list(&self) -> Vec<String> {
        let mut list: Vec<String> = self.kinds.iter().cloned().collect();
        if self.more {
            list.push("(more not listed)".to_owned());
        }
        list
    }
}

/// `overflow-x` and `overflow-y` as computed: next to one that makes a box scroll or hide,
/// the other cannot let contents out.
fn both_overflows(written: [Overflow; 2]) -> [Overflow; 2] {
    let holds = |overflow| !matches!(overflow, Overflow::Visible | Overflow::Clip);
    if !written.into_iter().any(holds) {
        return written;
    }
    written.map(|overflow| match overflow {
        Overflow::Visible => Overflow::Auto,
        Overflow::Clip => Overflow::Hidden,
        other => other,
    })
}

/// HTML elements that need more than the styles the engine has: they show what
/// is inside them, or nothing.
const NOT_DRAWN: [&str; 10] = [
    "audio", "canvas", "dialog", "fieldset", "frameset", "marquee", "meter", "progress", "ruby",
    "video",
];

/// The browser's default rules, read once.
fn default_rules() -> &'static RuleSet {
    static RULES: OnceLock<RuleSet> = OnceLock::new();
    RULES.get_or_init(sheets::default_rules)
}

/// The ones that a page in quirks mode has besides.
fn quirks_rules() -> &'static RuleSet {
    static RULES: OnceLock<RuleSet> = OnceLock::new();
    RULES.get_or_init(sheets::quirks_rules)
}

/// The cascade's origins and importance, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    DefaultNormal,
    PageNormal,
    PageImportant,
    DefaultImportant,
}

/// The `style` attribute wins over every selector.
const STYLE_ATTRIBUTE: u32 = u32::MAX;

/// Computes every node's style from its parent's, in document order, and asks for
/// the pictures that show.
pub struct Computing {
    styles: Styles,
    positions: Positions,
    siblings: Siblings,
    quirks: bool,
    order: Vec<(NodeId, usize)>,
    at: usize,
    initial: Arc<ComputedStyle>,
    repeats: Repeats,
    root_font_size: f32,
    body: attributes::BodyColors,
    /// What the attributes of tables say about their cells.
    tables: attributes::Tables,
    variables: Variables,
    ancestors: Ancestors,
    /// What `display: none` hides, with everything inside it.
    hidden: Vec<bool>,
    /// The pictures that show, and whether each has an address.
    pictures: Vec<(NodeId, bool)>,
}

/// Styles worked out before, for what gets the same one again: most of a page.
#[derive(Default)]
struct Repeats {
    /// Of the text in an element, by the element's style.
    text: Vec<Option<StyleId>>,
    /// Of elements that nothing but declarations decides about.
    elements: HashMap<MadeOf, StyleId, Quick>,
}

/// How many styles of elements are remembered before all are forgotten.
const MOST_REPEATS: usize = 4096;
/// The style of an element that more rules are about is not, so that remembering them takes
/// little memory.
const MOST_RULES_REPEATED: usize = 500;

/// What a style is made from: the one around it, the number of the variables there, and the
/// declarations, by where they are in the rules.
#[derive(PartialEq, Eq, Hash)]
struct MadeOf {
    parent: Option<StyleId>,
    variables: u64,
    declarations: Vec<usize>,
    quirky: QuirkyMargins,
}

impl Repeats {
    fn of_text(&mut self, styles: &mut Styles, parent: Option<StyleId>) -> Option<StyleId> {
        let parent = parent?;
        let at = parent.0 as usize;
        if let Some(Some(known)) = self.text.get(at) {
            return Some(*known);
        }
        let made = ComputedStyle::inherited_from(styles.shared(parent)?);
        let id = styles.intern(made)?;
        if self.text.len() <= at {
            self.text.resize(at + 1, None);
        }
        self.text[at] = Some(id);
        Some(id)
    }

    fn of(&self, made_of: &MadeOf) -> Option<StyleId> {
        self.elements.get(made_of).copied()
    }

    fn remember(&mut self, made_of: MadeOf, id: StyleId) {
        if self.elements.len() >= MOST_REPEATS {
            self.elements.clear();
        }
        self.elements.insert(made_of, id);
    }
}

/// An `<img>` that is not hidden.
#[derive(Clone, Copy, Debug)]
pub struct ShownPicture {
    pub node: NodeId,
    /// It has an address.
    named: bool,
    /// What the page asks for.
    display: Display,
}

/// What styles are computed from.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub document: &'a Document,
    pub page_rules: &'a RuleSet,
    pub base: &'a Base,
    pub fonts: &'a Fonts,
}

impl Computing {
    /// Starts to compute the styles for a page area.
    pub fn new(document: &Document, rules: &RuleSet, viewport: Viewport) -> Computing {
        Computing {
            styles: Styles {
                by_node: vec![None; document.nodes.len()],
                made_for: MadeFor::new(rules, viewport),
                ..Styles::default()
            },
            positions: Positions::build(document),
            siblings: Siblings::default(),
            quirks: document.in_quirks_mode(),
            order: document.in_order(),
            at: 0,
            initial: Arc::new(ComputedStyle::initial()),
            repeats: Repeats::default(),
            root_font_size: ComputedStyle::INITIAL_FONT_SIZE,
            body: attributes::BodyColors::default(),
            tables: attributes::Tables::default(),
            variables: Variables::default(),
            ancestors: Ancestors::default(),
            hidden: vec![false; document.nodes.len()],
            pictures: Vec::new(),
        }
    }

    /// Computes as far as the pace allows. The sources are the same ones every time, where
    /// they were before: what matching remembers goes by the place of the rules.
    pub fn compute(
        &mut self,
        sources: Sources<'_>,
        images: &mut Images,
        ignored: &mut Ignored,
        pace: &mut Pace,
    ) -> Progress {
        while let Some(&(id, depth)) = self.order.get(self.at) {
            if pace.ends_before_long_step() {
                return Progress::More;
            }
            self.at += 1;
            self.add(id, depth, sources, images, ignored);
        }
        Progress::Done
    }

    /// Goes on for a page area of another size. False, changing nothing, if that makes a
    /// difference to what is computed already.
    pub fn go_on_for(&mut self, rules: &RuleSet, viewport: Viewport) -> bool {
        let suits = self.styles.made_for.suits(rules, viewport);
        if suits {
            self.styles.made_for.viewport = viewport;
        }
        suits
    }

    /// [`Styles::memory`] of those there are so far.
    pub fn memory(&self) -> usize {
        self.styles.memory()
    }

    /// The styles, but for those of the pictures that show, which
    /// [`Styles::set_picture`] makes.
    pub fn finish(self) -> (Styles, Vec<ShownPicture>) {
        let display = |id| self.styles.of(id).map(|style| style.display);
        let pictures = self.pictures.iter().filter_map(|&(node, named)| {
            let display = display(node)?;
            Some(ShownPicture {
                node,
                named,
                display,
            })
        });
        let pictures = pictures.collect();
        (self.styles, pictures)
    }

    fn add(
        &mut self,
        id: NodeId,
        depth: usize,
        sources: Sources<'_>,
        images: &mut Images,
        ignored: &mut Ignored,
    ) {
        let Sources {
            document,
            page_rules,
            base,
            fonts,
        } = sources;
        let Computing {
            styles,
            positions,
            siblings,
            initial,
            repeats,
            root_font_size,
            ancestors,
            hidden,
            quirks,
            body,
            tables,
            variables,
            ..
        } = self;
        let mut context = Context {
            document,
            positions,
            siblings,
            quirks: *quirks,
        };
        ancestors.leave_to(depth);
        variables.leave_to(depth);
        let Some(node) = document.nodes.get(id) else {
            return;
        };
        let parent_id = node.parent.and_then(|p| styles.id_of(p));
        let parent = parent_id.and_then(|p| styles.shared(p)).unwrap_or(initial);
        let parent = Arc::clone(parent);
        let mut hints = Vec::new();
        hidden[id.index()] = node.parent.is_some_and(|parent| hidden[parent.index()]);
        // What the style is made from and is then, unless something else changes it.
        let (mut made_of, mut known) = (None, None);
        let style = match &node.data {
            NodeData::Element(element) if element.namespace == Namespace::Html => {
                hints = sheets::hints_of(element);
                let parent_is_document = node
                    .parent
                    .and_then(|p| document.nodes.get(p))
                    .is_some_and(|p| matches!(p.data, NodeData::Document { .. }));
                let picture = is_picture(element);
                if picture {
                    let made_for = &mut styles.made_for;
                    let (area, media) = (made_for.viewport, &mut made_for.sources);
                    let source = sources::chosen(document, id, area, media, ignored);
                    styles.sources.extend(source.map(|source| (id, source)));
                }
                let in_area = &styles.made_for.counting;
                let mut cascade =
                    Cascade::new(&mut context, ancestors, (page_rules, in_area), (id, &hints));
                // The words in a header cell are in the middle unless something around
                // it says where text goes.
                if element.name == "th" && parent.text_align == TextAlign::Start {
                    let centred = Declared::TextAlign(TextAlign::Center);
                    cascade
                        .hints
                        .properties
                        .push((Property::TextAlign, centred));
                }
                let mut page = attributes::Surroundings {
                    document,
                    quirks: *quirks,
                    body: *body,
                    tables,
                    sized_by: styles.sized_by(document, id, element),
                };
                let written = attributes::hints(&mut page, id, element, base, images);
                cascade.hints.properties.extend(written);
                if let Some(text) = element.attribute("style") {
                    cascade.attribute = sheets::read_style_attribute(text, base, images, ignored);
                }
                styles.made_for.sides = styles.made_for.sides.with(cascade.sides());
                let of = Basis {
                    rem: if parent_is_document {
                        ComputedStyle::INITIAL_FONT_SIZE
                    } else {
                        *root_font_size
                    },
                    area: styles.made_for.viewport.css_area(),
                };
                let around = variables.around();
                let mut resolving = Resolving {
                    variables,
                    images,
                    ignored,
                };
                let quirky = if *quirks {
                    cascade.quirky_margins(&element.name)
                } else {
                    QuirkyMargins::default()
                };
                // What the root element says decides how large a rem is.
                made_of = (!parent_is_document)
                    .then(|| cascade.made_of(parent_id, around.number(), quirky))
                    .flatten();
                known = made_of.as_ref().and_then(|of| repeats.of(of));
                let (mut style, own) = match known.and_then(|id| styles.shared(id)) {
                    Some(style) => (Arc::clone(style), Arc::clone(&around)),
                    None => {
                        let (mut style, own) =
                            cascade.computed(None, (&parent, &around), of, fonts, &mut resolving);
                        style.quirky = quirky;
                        (Arc::new(style), own)
                    }
                };
                // One that sets variables counts toward how many there may be.
                made_of = made_of.filter(|_| own.number() == around.number());
                let before = Arc::clone(&style);
                // A table stands where such an alignment says, but does not pass it on.
                if element.name == "table" && style.text_align.moves_blocks() {
                    Arc::make_mut(&mut style).text_align = TextAlign::Start;
                }
                if element.name == "body" {
                    *body = attributes::BodyColors::new(element, style.color);
                }
                if parent_is_document {
                    *root_font_size = style.font_size;
                    if style.display.is_table_part() || style.display.is_table() {
                        let style = Arc::make_mut(&mut style);
                        style.display = style.display.as_block();
                    }
                }
                // What is not made of boxes is no table and no part of one.
                if picture && (style.display.is_table_part() || style.display.is_table()) {
                    let style = Arc::make_mut(&mut style);
                    style.display = on_its_own(style.display);
                }
                hidden[id.index()] |= style.display == Display::None;
                let shown = !hidden[id.index()];
                if shown && NOT_DRAWN.contains(&element.name.as_str()) {
                    ignored.note(format!("element {}", element.name));
                }
                // The page area may take what the body says from it.
                let of_page = parent_is_document
                    || (element.name == "body" && parent.overflow == [Overflow::Visible; 2]);
                // What is cut in one direction only and never scrolls.
                let [across, down] = style.overflow;
                let is_drawn = across == down || style.scrolls() != [false; 2];
                if shown && !of_page && !is_drawn {
                    let [across, down] = style.overflow.map(Overflow::name);
                    ignored.note(format!("box with overflow {across} {down}"));
                }
                if let Some(image) = style.background_image.image.filter(|_| shown) {
                    images.want(image);
                }
                for pseudo in [PseudoElement::Before, PseudoElement::After] {
                    // Without `content` there is none.
                    if !cascade.is_about(pseudo) {
                        continue;
                    }
                    let mut resolving = Resolving {
                        variables,
                        images,
                        ignored,
                    };
                    let around = (&*style, &own);
                    let (generated, _) =
                        cascade.computed(Some(pseudo), around, of, fonts, &mut resolving);
                    if generated.generates().is_none() {
                        continue;
                    }
                    if let Some(image) = generated.background_image.image.filter(|_| shown) {
                        images.want(image);
                    }
                    styles.add_marker(id, Some(pseudo), &generated);
                    styles.add_text_item(id, Some(pseudo), &generated);
                    styles.add_missing_parts(id, None, &style, generated.display);
                    styles.add_missing_parts(id, Some(pseudo), &generated, Display::Inline);
                    if let Some(at) = styles.intern(generated) {
                        styles.pseudo.insert((id, pseudo), at);
                    }
                }
                if let Some(control) = Control::of(element).filter(|_| shown) {
                    let plain = !cascade.page_sets(Property::draws_box);
                    let label = control.label(document, id, element);
                    styles.dress_control(id, Arc::make_mut(&mut style), (control, label), plain);
                    hidden[id.index()] |= !control.shows_contents();
                    if control == Control::Blank {
                        let kind = element.attribute("type").unwrap_or_default();
                        ignored.note(format!("element input type={}", kind.to_lowercase()));
                    }
                }
                if shown && let Some(embedded) = Embedded::of(document, id, base) {
                    styles.dress_embedded(id, Arc::make_mut(&mut style), &embedded);
                    // What is in it only shows in browsers that know no such boxes.
                    hidden[id.index()] = true;
                }
                if shown && embedded::is_film(element) {
                    let style = Arc::make_mut(&mut style);
                    style.display = on_its_own_without_items(style.display);
                    style.clips = true;
                }
                if controls::option_label(element).is_some() {
                    let label = ComputedStyle::inherited_from(&style);
                    styles.add_pseudo(id, PseudoElement::Label, label);
                }
                styles.add_marker(id, None, &style);
                styles.add_text_item(id, None, &style);
                if picture && shown {
                    let source = styles.picture_address(document, id, element);
                    if let Some(source) = source {
                        images.want_for(id, base, source);
                    }
                    self.pictures.push((id, source.is_some()));
                }
                variables.enter(depth, &own);
                if !Arc::ptr_eq(&style, &before) {
                    (made_of, known) = (None, None);
                }
                style
            }
            // SVG and MathML are read but not drawn yet.
            NodeData::Element(element) => {
                if !hidden[id.index()] {
                    ignored.note(format!("element {}", element.name));
                }
                hidden[id.index()] = true;
                Arc::new(ComputedStyle {
                    display: Display::None,
                    ..ComputedStyle::inherited_from(&parent)
                })
            }
            NodeData::Text(text) => {
                let shows = |c: char| !matches!(c, ' ' | '\t' | '\n' | '\r');
                if let Some(holder) = node.parent.filter(|_| text.contains(shows)) {
                    styles.add_missing_parts(holder, None, &parent, Display::Inline);
                }
                styles.by_node[id.index()] = repeats.of_text(styles, parent_id);
                return;
            }
            // Not drawn, so without a style.
            NodeData::Document { .. }
            | NodeData::Doctype { .. }
            | NodeData::Comment(_)
            | NodeData::ProcessingInstruction { .. }
            | NodeData::DocumentFragment => return,
        };
        if let Some(holder) = node.parent.filter(|_| document.element(id).is_some()) {
            styles.add_missing_parts(holder, None, &parent, style.display);
        }
        let at = known.or_else(|| styles.intern(Arc::unwrap_or_clone(style)));
        styles.by_node[id.index()] = at;
        if let (Some(made_of), None, Some(at)) = (made_of, known, at) {
            repeats.remember(made_of, at);
        }
        if std::mem::take(&mut styles.math_left_out) {
            ignored.note("sizes to work out past the limit".to_owned());
        }
        if self.siblings.gave_up() {
            ignored.note("searches among siblings past the limit".to_owned());
        }
        if let Some(element) = document.element(id) {
            // Those of SVG and MathML have no style of their own to look for.
            if hints.is_empty() {
                hints = sheets::hints_of(element);
            }
            ancestors.enter(depth, hints);
        }
    }
}

/// All styles at once, with every picture missing.
#[cfg(test)]
pub fn compute(
    document: &Document,
    page_rules: &RuleSet,
    base: &Base,
    fonts: &Fonts,
    images: &mut Images,
    ignored: &mut Ignored,
) -> Styles {
    let sources = Sources {
        document,
        page_rules,
        base,
        fonts,
    };
    let mut computing = Computing::new(document, page_rules, Viewport::ASSUMED);
    let done = computing.compute(sources, images, ignored, &mut Pace::unlimited());
    assert_eq!(done, Progress::Done);
    let (mut styles, pictures) = computing.finish();
    for picture in &pictures {
        styles.set_picture(picture, document, images, false);
    }
    styles
}

/// An element that shows a picture: an `<img>`, or a button that is one.
pub fn is_picture(element: &Element) -> bool {
    let button = || {
        let kind = element.attribute("type").unwrap_or_default();
        element.is(Namespace::Html, "input") && kind.eq_ignore_ascii_case("image")
    };
    element.is(Namespace::Html, "img") || button()
}

/// What an `<img>` says in words: its `alt`, or else its `title`.
pub fn picture_text(element: &Element) -> Option<&str> {
    let text = element.attribute("alt");
    text.or_else(|| element.attribute("title"))
}

/// The width and height of a picture in pixels, if its attributes say both.
fn stated_size(element: &Element) -> Option<(f32, f32)> {
    let side = |name| match attributes::dimension(element.attribute(name)?)? {
        Length::Px(px) if px > 0.0 => Some(px),
        _ => None,
    };
    Some((side("width")?, side("height")?))
}

/// The IDs, classes and types of the elements around the one being styled,
/// counted, so that rules needing an ancestor that is not there are skipped.
#[derive(Default)]
struct Ancestors {
    counts: HashMap<u64, u32, Quick>,
    /// (depth, the element's hints)
    open: Vec<(usize, Vec<u64>)>,
}

impl Ancestors {
    /// Forgets the elements that are not ancestors of a node at `depth`.
    fn leave_to(&mut self, depth: usize) {
        while self.open.last().is_some_and(|(at, _)| *at >= depth) {
            let Some((_, hints)) = self.open.pop() else {
                break;
            };
            for hint in hints {
                if let Some(count) = self.counts.get_mut(&hint) {
                    *count -= 1;
                    if *count == 0 {
                        self.counts.remove(&hint);
                    }
                }
            }
        }
    }

    /// Goes into an element with these hints.
    fn enter(&mut self, depth: usize, hints: Vec<u64>) {
        for &hint in &hints {
            *self.counts.entry(hint).or_default() += 1;
        }
        self.open.push((depth, hints));
    }

    fn may_have(&self, hints: &[u64]) -> bool {
        hints.iter().all(|hint| self.counts.contains_key(hint))
    }
}

/// The declarations that apply to one element, from lowest priority to
/// highest.
struct Cascade<'a> {
    found: Vec<Found<'a>>,
    /// The sides of the page area that units in those go by.
    sides: Sides,
    /// What other attributes ask for, which every rule of the page wins over.
    hints: Written,
    /// The `style` attribute's declarations, read.
    attribute: Block,
}

/// Declarations of one matching rule, with what orders them.
struct Found<'a> {
    tier: Tier,
    specificity: u32,
    order: (u32, u32),
    pseudo: Option<PseudoElement>,
    declarations: &'a Written,
}

impl<'a> Cascade<'a> {
    fn new(
        context: &mut Context,
        ancestors: &Ancestors,
        (page_rules, in_area): (&'a RuleSet, &InArea),
        (id, hints): (NodeId, &[u64]),
    ) -> Cascade<'a> {
        let mut found = Vec::new();
        let mut sides = Sides::default();
        let quirks = context.quirks.then(quirks_rules);
        let default = [Some(default_rules()), quirks].into_iter().flatten();
        let default =
            default.map(|rules| (rules, None, Tier::DefaultNormal, Tier::DefaultImportant));
        let page = (
            page_rules,
            Some(in_area),
            Tier::PageNormal,
            Tier::PageImportant,
        );
        for (rules, in_area, normal, important) in default.chain([page]) {
            for index in rules.candidates(hints) {
                let Some(rule) = rules.rules.get(index as usize) else {
                    continue;
                };
                // The browser's own rules always count, as they are written.
                let order = in_area.map_or(Some((0, index)), |area| area.order_of(rule, index));
                let Some(order) = order else {
                    continue;
                };
                if !ancestors.may_have(&rule.ancestor_hints) || !context.matches(&rule.selector, id)
                {
                    continue;
                }
                let Some(block) = rules.blocks.get(rule.block as usize) else {
                    continue;
                };
                sides = sides.with(block.sides);
                let pseudo = rule.selector.pseudo_element;
                for (tier, declarations) in [(normal, &block.normal), (important, &block.important)]
                {
                    found.push(Found {
                        tier,
                        specificity: rule.selector.specificity,
                        order,
                        pseudo,
                        declarations,
                    });
                }
            }
        }
        found.sort_by_key(|f| (f.tier, f.specificity, f.order));
        Cascade {
            found,
            sides,
            hints: Written::default(),
            attribute: Block::default(),
        }
    }

    /// What the element's style is made from, if that is only rules.
    fn made_of(
        &self,
        parent: Option<StyleId>,
        variables: u64,
        quirky: QuirkyMargins,
    ) -> Option<MadeOf> {
        let own = [
            &self.hints,
            &self.attribute.normal,
            &self.attribute.important,
        ];
        let rules = self.found.iter().filter(|found| found.pseudo.is_none());
        let is_only_rules = own.iter().all(|written| written.is_empty());
        (is_only_rules && self.found.len() <= MOST_RULES_REPEATED).then(|| MadeOf {
            parent,
            variables,
            quirky,
            declarations: rules
                .map(|found| std::ptr::from_ref(found.declarations).addr())
                .collect(),
        })
    }

    /// Whether any rule is for this pseudo-element.
    fn is_about(&self, pseudo: PseudoElement) -> bool {
        self.found.iter().any(|found| found.pseudo == Some(pseudo))
    }

    /// The sides of the page area that units in any declaration here go by.
    fn sides(&self) -> Sides {
        self.sides.with(self.attribute.sides)
    }

    /// Hands on the declarations for `pseudo` (or the element itself) from lowest
    /// priority to highest.
    fn in_order<'s>(&'s self, pseudo: Option<PseudoElement>, mut next: impl FnMut(&'s Written)) {
        let own = [
            // Before every rule of its tier, and the attribute after them.
            ((Tier::PageNormal, 0), &self.hints),
            ((Tier::PageNormal, STYLE_ATTRIBUTE), &self.attribute.normal),
            (
                (Tier::PageImportant, STYLE_ATTRIBUTE),
                &self.attribute.important,
            ),
        ];
        let rules = self
            .found
            .iter()
            .filter(|found| found.pseudo == pseudo)
            .map(|found| ((found.tier, found.specificity), found.declarations));
        let mut own = own.into_iter().filter(|_| pseudo.is_none()).peekable();
        for (at, written) in rules {
            while let Some((_, written)) = own.next_if(|(own, _)| *own <= at) {
                next(written);
            }
            next(written);
        }
        own.for_each(|(_, written)| next(written));
    }

    /// Whether the page sets such a property of the element itself.
    fn page_sets(&self, property: impl Fn(Property) -> bool) -> bool {
        let rules = self.found.iter().filter(|found| {
            let page = matches!(found.tier, Tier::PageNormal | Tier::PageImportant);
            page && found.pseudo.is_none()
        });
        let own = [&self.attribute.normal, &self.attribute.important];
        rules
            .map(|found| found.declarations)
            .chain(own)
            .flat_map(|written| &written.properties)
            .any(|(set, _)| property(*set))
    }

    /// Chromium's list of the margins that quirks mode leaves out, unless the page
    /// sets them itself.
    fn quirky_margins(&self, name: &str) -> QuirkyMargins {
        let both = matches!(name, "p" | "pre" | "listing" | "xmp" | "plaintext");
        let top = matches!(
            name,
            "h1" | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "ul"
                | "ol"
                | "menu"
                | "dir"
                | "dl"
                | "blockquote"
        );
        let kept = |property| !self.page_sets(|set| set == property);
        QuirkyMargins {
            top: (both || top) && kept(Property::MarginTop),
            bottom: both && kept(Property::MarginBottom),
        }
    }

    /// The style and the variables of the element or `pseudo`, inside something with
    /// that style and those variables.
    fn computed(
        &self,
        pseudo: Option<PseudoElement>,
        (parent, around): (&ComputedStyle, &Arc<Map>),
        of: Basis,
        fonts: &Fonts,
        resolving: &mut Resolving<'_>,
    ) -> (ComputedStyle, Arc<Map>) {
        let Resolving {
            variables,
            images,
            ignored,
        } = resolving;
        // The last declaration of each wins.
        let mut winners = [None; Property::COUNT];
        let mut sets = Vec::new();
        let mut waits = false;
        self.in_order(pseudo, |written| {
            for (property, value) in &written.properties {
                winners[property.index()] = Some(value);
                waits |= matches!(value, Declared::Pending(_));
            }
            sets.extend(written.variables.clone());
        });
        let own = variables.declare(around, sets, ignored);
        if !waits {
            return (compute_style(&winners, parent, of, fonts), own);
        }
        let mut outcomes: Vec<(&Arc<Pending>, _)> = Vec::new();
        for winner in winners.iter().flatten() {
            if let Declared::Pending(pending) = winner
                // A shorthand is there once for each property that it sets.
                && !outcomes.iter().any(|(done, _)| Arc::ptr_eq(done, pending))
            {
                outcomes.push((pending, variables.outcome(pending, &own, images, ignored)));
            }
        }
        for (index, winner) in winners.iter_mut().enumerate() {
            if let Some(Declared::Pending(pending)) = winner {
                let outcome = outcomes.iter().find(|(done, _)| Arc::ptr_eq(done, pending));
                let mut sets = outcome.into_iter().flat_map(|(_, outcome)| outcome.iter());
                // One that turned out to be not valid is as if it said `unset`.
                let set = sets.rfind(|(set, _)| set.index() == index);
                *winner = set.map(|(_, value)| value);
            }
        }
        (compute_style(&winners, parent, of, fonts), own)
    }
}

/// What it takes to work out the variables in a declaration.
struct Resolving<'a> {
    variables: &'a mut Variables,
    images: &'a mut Images,
    ignored: &'a mut Ignored,
}

/// What a declaration means for one property: its own value, or the parent's
/// or the initial one.
enum Source<'a> {
    Own(&'a Declared),
    Parent,
    Initial,
}

fn source(property: Property, declared: Option<&Declared>) -> Source<'_> {
    match declared {
        Some(Declared::Inherit) => Source::Parent,
        Some(Declared::Initial) => Source::Initial,
        Some(Declared::Unset | Declared::Pending(_)) | None if property.inherited() => {
            Source::Parent
        }
        Some(Declared::Unset | Declared::Pending(_)) | None => Source::Initial,
        Some(own) => Source::Own(own),
    }
}

/// The largest font size kept; larger ones are cut to it.
const MAX_FONT_SIZE: f32 = 100_000.0;

fn compute_style(
    winners: &[Option<&Declared>; Property::COUNT],
    parent: &ComputedStyle,
    of: Basis,
    fonts: &Fonts,
) -> ComputedStyle {
    let initial = ComputedStyle::initial();
    let get = |property: Property| source(property, winners[property.index()]);
    let mut style = initial.clone();

    (style.family, style.monospace_only) = match get(Property::FontFamily) {
        Source::Own(Declared::FontFamily(f)) => (f.family, f.monospace_only),
        Source::Parent => (parent.family, parent.monospace_only),
        _ => (initial.family, initial.monospace_only),
    };
    let medium = if style.monospace_only { 13.0 } else { 16.0 };
    // Relative font sizes take the parent's font.
    let parent_font =
        |length: &Length| resolve(length, of, parent, fonts).resolve(parent.font_size);
    (style.font_size, style.keyword_size) = match get(Property::FontSize) {
        Source::Own(Declared::FontSize(FontSize::Keyword(k))) => (k * medium, Some(*k)),
        Source::Own(Declared::FontSize(FontSize::Relative(m))) => match parent.keyword_size {
            Some(k) => (k * m * medium, Some(k * m)),
            None => (parent.font_size * m, None),
        },
        Source::Own(Declared::FontSize(FontSize::Length(length))) => (parent_font(length), None),
        Source::Initial => (medium, Some(1.0)),
        _ => match parent.keyword_size {
            Some(k) => (k * medium, Some(k)),
            None => (parent.font_size, None),
        },
    };
    style.font_size = style.font_size.clamp(0.0, MAX_FONT_SIZE);

    style.weight = match get(Property::FontWeight) {
        Source::Own(Declared::FontWeight(FontWeight::Number(n))) => *n,
        // CSS Fonts 4, section 2.2.1.
        Source::Own(Declared::FontWeight(FontWeight::Bolder)) => match parent.weight {
            ..350 => 400,
            350..550 => 700,
            550..900 => 900,
            heavier => heavier,
        },
        Source::Own(Declared::FontWeight(FontWeight::Lighter)) => match parent.weight {
            lighter @ ..100 => lighter,
            100..550 => 100,
            550..750 => 400,
            750.. => 700,
        },
        Source::Parent => parent.weight,
        _ => initial.weight,
    };
    style.italic = match get(Property::FontStyle) {
        Source::Own(Declared::FontStyle { italic }) => *italic,
        Source::Parent => parent.italic,
        _ => initial.italic,
    };

    style.color = match get(Property::Color) {
        // `currentcolor` in `color` is the parent's colour.
        Source::Own(Declared::Color(c)) => absolute(c, parent.color),
        Source::Own(_) | Source::Parent => parent.color,
        Source::Initial => initial.color,
    };
    style.display = match get(Property::Display) {
        Source::Own(Declared::Display(display)) => *display,
        Source::Parent => parent.display,
        _ => initial.display,
    };
    let old_box = OldBox::of(parent, &get);
    if let Some(old_box) = &old_box {
        (style.display, style.clamp) = (old_box.display, old_box.clamp);
    }
    let own_font = style.clone();
    // Lengths in the element's own font; percentages are kept for layout.
    let length = |length: &Length| resolve(length, of, &own_font, fonts);
    for side in [TOP, RIGHT, BOTTOM, LEFT] {
        style.margin[side] = match get(values::MARGINS[side]) {
            Source::Own(Declared::Margin(LengthOrAuto::Auto)) => Size::Auto,
            Source::Own(Declared::Margin(LengthOrAuto::Length(l))) => length(l),
            Source::Parent => parent.margin[side].clone(),
            _ => Size::Px(0.0),
        };
        style.padding[side] = match get(values::PADDINGS[side]) {
            Source::Own(Declared::Length(l)) => length(l),
            Source::Parent => parent.padding[side].clone(),
            _ => Size::Px(0.0),
        };
        let border_style = match get(values::BORDER_STYLES[side]) {
            Source::Own(Declared::BorderStyle(s)) => *s,
            Source::Parent => parent.border[side].style,
            _ => BorderStyle::None,
        };
        let width = match get(values::BORDER_WIDTHS[side]) {
            Source::Own(Declared::Length(l)) => length(l).resolve(0.0).max(0.0),
            Source::Parent => parent.border_widths[side],
            _ => values::MEDIUM_BORDER,
        };
        style.border_widths[side] = width;
        let (color, current) = match get(values::BORDER_COLORS[side]) {
            Source::Own(Declared::Color(c)) => (
                absolute(c, style.color),
                *c == css_color::Color::CurrentColor,
            ),
            Source::Parent if !parent.border_current[side] => (parent.border[side].color, false),
            _ => (style.color, true),
        };
        style.border_current[side] = current;
        style.border[side] = Border {
            width: match border_style {
                BorderStyle::None | BorderStyle::Hidden => 0.0,
                _ => width,
            },
            style: border_style,
            color,
        };
    }
    style.line_height = match get(Property::LineHeight) {
        Source::Own(Declared::LineHeight(LineHeightValue::Number(n))) => LineHeight::Number(*n),
        Source::Own(Declared::LineHeight(LineHeightValue::Length(l))) => {
            LineHeight::Px(length(l).resolve(style.font_size))
        }
        Source::Parent => parent.line_height,
        _ => initial.line_height,
    };
    style.text_align = match get(Property::TextAlign) {
        Source::Own(Declared::TextAlign(align)) => *align,
        Source::Parent => parent.text_align,
        _ => initial.text_align,
    };
    style.text_indent = match get(Property::TextIndent) {
        Source::Own(Declared::Length(l)) => length(l),
        Source::Parent => parent.text_indent.clone(),
        _ => Size::Px(0.0),
    };
    let spacing = |property: Property, parent_spacing: f32| match get(property) {
        Source::Own(Declared::Length(l)) => length(l).resolve(0.0),
        Source::Parent => parent_spacing,
        _ => 0.0,
    };
    style.letter_spacing = spacing(Property::LetterSpacing, parent.letter_spacing);
    style.word_spacing = spacing(Property::WordSpacing, parent.word_spacing);
    style.text_transform = match get(Property::TextTransform) {
        Source::Own(Declared::TextTransform(transform)) => *transform,
        Source::Parent => parent.text_transform,
        _ => initial.text_transform,
    };
    style.white_space = match get(Property::WhiteSpace) {
        Source::Own(Declared::WhiteSpace(white_space)) => *white_space,
        Source::Parent => parent.white_space,
        _ => initial.white_space,
    };
    style.word_break = match get(Property::WordBreak) {
        Source::Own(Declared::WordBreak(word_break)) => *word_break,
        Source::Parent => parent.word_break,
        _ => initial.word_break,
    };
    style.overflow_wrap = match get(Property::OverflowWrap) {
        Source::Own(Declared::OverflowWrap(overflow_wrap)) => *overflow_wrap,
        Source::Parent => parent.overflow_wrap,
        _ => initial.overflow_wrap,
    };
    style.decoration = match get(Property::TextDecorationLine) {
        Source::Own(Declared::DecorationLines(lines)) => *lines,
        Source::Parent => parent.decoration,
        _ => initial.decoration,
    };
    style.decoration_color = match get(Property::TextDecorationColor) {
        Source::Own(Declared::Color(c)) => absolute(c, style.color),
        Source::Parent => parent.decoration_color,
        _ => style.color,
    };
    style.vertical_align = match get(Property::VerticalAlign) {
        Source::Own(Declared::VerticalAlign(VerticalAlignValue::Keyword(keyword))) => {
            VerticalAlign::Keyword(*keyword)
        }
        Source::Own(Declared::VerticalAlign(VerticalAlignValue::Length(l))) => {
            VerticalAlign::Raised(length(l))
        }
        Source::Parent => parent.vertical_align.clone(),
        _ => VerticalAlign::Keyword(AlignKeyword::Baseline),
    };
    let size = |property: Property, parent_size: &Size| match get(property) {
        Source::Own(Declared::Size(SizeValue::Length(l))) => length(l),
        Source::Parent => parent_size.clone(),
        _ => Size::Auto,
    };
    style.width = size(Property::Width, &parent.width);
    style.height = size(Property::Height, &parent.height);
    style.min_width = size(Property::MinWidth, &parent.min_width);
    style.min_height = size(Property::MinHeight, &parent.min_height);
    style.max_width = size(Property::MaxWidth, &parent.max_width);
    style.max_height = size(Property::MaxHeight, &parent.max_height);
    style.box_sizing = match get(Property::BoxSizing) {
        Source::Own(Declared::BoxSizing(sizing)) => *sizing,
        Source::Parent => parent.box_sizing,
        _ => BoxSizing::ContentBox,
    };
    (style.background, style.background_current) = match get(Property::BackgroundColor) {
        Source::Own(Declared::Color(c)) => (
            absolute(c, style.color),
            *c == css_color::Color::CurrentColor,
        ),
        Source::Parent if parent.background_current => (style.color, true),
        Source::Parent => (parent.background, false),
        _ => (Color::TRANSPARENT, false),
    };
    let radii = values::RADII.map(&get);
    let is_set = |radius: &Source<'_>| match radius {
        Source::Own(Declared::Radius(radius)) => radius.iter().any(|l| *l != Length::Px(0.0)),
        Source::Parent => parent.corners.is_some(),
        _ => false,
    };
    style.corners = radii.iter().any(is_set).then(|| {
        let corner = |at: usize| match (&radii[at], &parent.corners) {
            (Source::Own(Declared::Radius(radius)), _) => radius.each_ref().map(length),
            (Source::Parent, Some(corners)) => corners.0[at].clone(),
            _ => [Size::Px(0.0), Size::Px(0.0)],
        };
        Arc::new(Corners(std::array::from_fn(corner)))
    });
    style.moves = match get(Property::Transform) {
        Source::Own(Declared::Moves(Some(moves))) => {
            let one = |by: &[Length; 2]| by.each_ref().map(length);
            Some(Arc::new(Moves(moves.iter().map(one).collect())))
        }
        Source::Parent => parent.moves.clone(),
        _ => None,
    };
    let around = &parent.background_image;
    style.background_image = BackgroundImage {
        image: match get(Property::BackgroundImage) {
            Source::Own(Declared::BackgroundImage(image)) => *image,
            Source::Parent => around.image,
            _ => BackgroundImage::NONE.image,
        },
        repeat: match get(Property::BackgroundRepeat) {
            Source::Own(Declared::Repeat(repeat)) => *repeat,
            Source::Parent => around.repeat,
            _ => BackgroundImage::NONE.repeat,
        },
        position: match get(Property::BackgroundPosition) {
            Source::Own(Declared::BackgroundPosition(position)) => position.each_ref().map(length),
            Source::Parent => around.position.clone(),
            _ => BackgroundImage::NONE.position,
        },
        fixed: match get(Property::BackgroundAttachment) {
            Source::Own(Declared::BackgroundFixed(fixed)) => *fixed,
            Source::Parent => around.fixed,
            _ => BackgroundImage::NONE.fixed,
        },
    };
    style.position = match get(Property::Position) {
        Source::Own(Declared::Position(position)) => *position,
        Source::Parent => parent.position,
        _ => initial.position,
    };
    for side in [TOP, RIGHT, BOTTOM, LEFT] {
        style.offset[side] = match get(values::OFFSETS[side]) {
            Source::Own(Declared::Margin(LengthOrAuto::Length(l))) => length(l),
            Source::Parent => parent.offset[side].clone(),
            _ => Size::Auto,
        };
    }
    style.z_index = match get(Property::ZIndex) {
        Source::Own(Declared::ZIndex(index)) => *index,
        Source::Parent => parent.z_index,
        _ => initial.z_index,
    };
    style.scroll_margin = match get(Property::ScrollMarginTop) {
        Source::Own(Declared::Margin(LengthOrAuto::Length(l))) => length(l).resolve(0.0),
        Source::Parent => parent.scroll_margin,
        _ => initial.scroll_margin,
    };
    style.float = match get(Property::Float) {
        Source::Own(Declared::Float(float)) => *float,
        Source::Parent => parent.float,
        _ => initial.float,
    };
    style.clear = match get(Property::Clear) {
        Source::Own(Declared::Clear(clear)) => *clear,
        Source::Parent => parent.clear,
        _ => initial.clear,
    };
    style.opacity = match get(Property::Opacity) {
        Source::Own(Declared::Opacity(opacity)) => *opacity,
        Source::Parent => parent.opacity,
        _ => initial.opacity,
    };
    (style.visible, style.table.gone) = match get(Property::Visibility) {
        Source::Own(Declared::Visibility { visible, collapses }) => (*visible, *collapses),
        Source::Parent => (parent.visible, parent.table.gone),
        _ => (initial.visible, false),
    };
    // `auto` goes by the element around it, so nothing in between has to say `none` again.
    style.selectable = match get(Property::UserSelect) {
        Source::Own(Declared::UserSelect(Some(selectable))) => *selectable,
        _ => parent.selectable,
    };
    table_style(&mut style.table, &get, &parent.table, &length);
    style.columns = columns::computed(&get, &parent.columns, style.color, &length);
    let overflow = |property, side: usize| match get(property) {
        Source::Own(Declared::Overflow(overflow)) => *overflow,
        Source::Parent => parent.overflow[side],
        _ => initial.overflow[side],
    };
    style.overflow = both_overflows([
        overflow(Property::OverflowX, ACROSS),
        overflow(Property::OverflowY, DOWN),
    ]);
    // Where one direction scrolls or is `hidden`, the other one is no longer `visible`, so
    // both cut. A table never scrolls, whatever it says.
    let holds = style.overflow == [Overflow::Hidden; 2]
        || (style.scrolls() != [false; 2] && !style.display.is_table());
    style.clips = holds || style.only_clips();
    // CSS 2 section 9.7.
    if style.position.out_of_flow() {
        style.float = Float::None;
    }
    // Nothing floats among flex or grid items, and none stands on a line.
    let item = parent.display.holds_items();
    if item {
        style.float = Float::None;
        style.clear = Clear::default();
    }
    if item || style.position.out_of_flow() || style.float != Float::None {
        let block = style.display.as_block();
        style.from_line = !item && block != style.display;
        style.display = block;
    }
    // Only what holds other boxes than those of a table cuts them.
    if style.display.is_table_part() && !matches!(style.display, Display::Cell | Display::Caption) {
        style.clips = false;
    }
    // An element's own `content` is always `normal` (CSS 2 section 12.2), so
    // `inherit` finds nothing else.
    style.content = match get(Property::Content) {
        Source::Own(Declared::Content(content)) => content.clone(),
        _ => Content::Normal,
    };
    style.list_style = match get(Property::ListStyleType) {
        Source::Own(Declared::ListStyle(list_style)) => *list_style,
        Source::Parent => parent.list_style,
        _ => initial.list_style,
    };
    style.marker_inside = match get(Property::ListStylePosition) {
        Source::Own(Declared::MarkerInside(inside)) => *inside,
        Source::Parent => parent.marker_inside,
        _ => initial.marker_inside,
    };
    style.quotes = match get(Property::Quotes) {
        Source::Own(Declared::Quotes(quotes)) => quotes.clone(),
        Source::Parent => parent.quotes.clone(),
        _ => initial.quotes,
    };
    let counters = |property: Property, parent: &CounterList| match get(property) {
        Source::Own(Declared::Counters(list)) => list.clone(),
        Source::Parent => parent.clone(),
        _ => None,
    };
    style.flex = flex_style(&get, &parent.flex, &length);
    if let Some(old_box) = old_box {
        (style.flex.direction, style.flex.wrap) = (old_box.direction, FlexStyle::INITIAL.wrap);
    }
    let units = || units(of, &style, fonts);
    style.grid = grid::computed(&get, parent.grid.as_deref(), &units);
    style.counter_reset = counters(Property::CounterReset, &parent.counter_reset);
    style.counter_increment = counters(Property::CounterIncrement, &parent.counter_increment);
    style
}

/// What `display: -webkit-box` makes of a box: with `-webkit-line-clamp` and vertical, one
/// that ends after so many lines, as pages still ask for it. Otherwise a flex container.
struct OldBox {
    display: Display,
    clamp: Option<u32>,
    direction: FlexDirection,
}

impl OldBox {
    fn of<'d>(parent: &ComputedStyle, get: &impl Fn(Property) -> Source<'d>) -> Option<OldBox> {
        let Source::Own(&Declared::OldBox { is_inline }) = get(Property::Display) else {
            return None;
        };
        let column = match get(Property::BoxOrient) {
            Source::Own(Declared::BoxOrient { vertical }) => *vertical,
            Source::Parent => parent.flex.direction.column,
            _ => false,
        };
        let clamp = match get(Property::LineClamp) {
            Source::Own(Declared::LineClamp(clamp)) => *clamp,
            Source::Parent => parent.clamp,
            _ => None,
        };
        let clamp = clamp.filter(|_| column);
        Some(OldBox {
            display: match (clamp, is_inline) {
                (Some(_), false) => Display::FlowRoot,
                (Some(_), true) => Display::InlineBlock,
                (None, false) => Display::Flex,
                (None, true) => Display::InlineFlex,
            },
            clamp,
            direction: FlexDirection {
                column,
                reverse: false,
            },
        })
    }
}

/// What the winning declarations say about flexbox. Nothing of it is inherited unless
/// the page asks for that.
fn flex_style<'d>(
    get: &impl Fn(Property) -> Source<'d>,
    parent: &FlexStyle,
    length: &impl Fn(&Length) -> Size,
) -> FlexStyle {
    let initial = FlexStyle::INITIAL;
    let align = |property, parent: Alignment, initial: Alignment| match get(property) {
        Source::Own(Declared::Align(alignment)) => *alignment,
        Source::Parent => parent,
        _ => initial,
    };
    let gap = |property, parent: &Size| match get(property) {
        Source::Own(Declared::Margin(LengthOrAuto::Length(gap))) => length(gap),
        Source::Parent => parent.clone(),
        _ => Size::Auto,
    };
    let factor = |property, parent: f32, initial: f32| match get(property) {
        Source::Own(Declared::Factor(factor)) => *factor,
        Source::Parent => parent,
        _ => initial,
    };
    FlexStyle {
        direction: match get(Property::FlexDirection) {
            Source::Own(Declared::FlexDirection(direction)) => *direction,
            Source::Parent => parent.direction,
            _ => initial.direction,
        },
        wrap: match get(Property::FlexWrap) {
            Source::Own(Declared::FlexWrap(wrap)) => *wrap,
            Source::Parent => parent.wrap,
            _ => initial.wrap,
        },
        justify_content: align(
            Property::JustifyContent,
            parent.justify_content,
            initial.justify_content,
        ),
        align_content: align(
            Property::AlignContent,
            parent.align_content,
            initial.align_content,
        ),
        align_items: align(
            Property::AlignItems,
            parent.align_items,
            initial.align_items,
        ),
        row_gap: gap(Property::RowGap, &parent.row_gap),
        column_gap: gap(Property::ColumnGap, &parent.column_gap),
        grow: factor(Property::FlexGrow, parent.grow, initial.grow),
        shrink: factor(Property::FlexShrink, parent.shrink, initial.shrink),
        basis: match get(Property::FlexBasis) {
            Source::Own(Declared::FlexBasis(FlexBasisValue::Content)) => None,
            Source::Own(Declared::FlexBasis(FlexBasisValue::Size(size))) => Some(match size {
                LengthOrAuto::Auto => Size::Auto,
                LengthOrAuto::Length(l) => length(l),
            }),
            Source::Parent => parent.basis.clone(),
            _ => initial.basis,
        },
        order: match get(Property::Order) {
            Source::Own(Declared::Order(order)) => *order,
            Source::Parent => parent.order,
            _ => initial.order,
        },
        align_self: align(Property::AlignSelf, parent.align_self, initial.align_self),
        justify_items: align(
            Property::JustifyItems,
            parent.justify_items,
            initial.justify_items,
        ),
        justify_self: align(
            Property::JustifySelf,
            parent.justify_self,
            initial.justify_self,
        ),
    }
}

/// Sets what the winning declarations say about tables, but for `visibility`.
fn table_style<'d>(
    table: &mut TableStyle,
    get: &impl Fn(Property) -> Source<'d>,
    parent: &TableStyle,
    length: &impl Fn(&Length) -> Size,
) {
    let initial = TableStyle::INITIAL;
    table.collapses = match get(Property::BorderCollapse) {
        Source::Own(Declared::BorderCollapse(collapses)) => *collapses,
        Source::Parent => parent.collapses,
        _ => initial.collapses,
    };
    table.spacing = match get(Property::BorderSpacing) {
        Source::Own(Declared::BorderSpacing(spacing)) => spacing
            .each_ref()
            .map(|between| length(between).resolve(0.0)),
        Source::Parent => parent.spacing,
        _ => initial.spacing,
    };
    table.caption_below = match get(Property::CaptionSide) {
        Source::Own(Declared::CaptionSide { bottom }) => *bottom,
        Source::Parent => parent.caption_below,
        _ => initial.caption_below,
    };
    table.hides_empty = match get(Property::EmptyCells) {
        Source::Own(Declared::EmptyCells { hidden }) => *hidden,
        Source::Parent => parent.hides_empty,
        _ => initial.hides_empty,
    };
    table.fixed = match get(Property::TableLayout) {
        Source::Own(Declared::TableLayout { fixed }) => *fixed,
        Source::Parent => parent.fixed,
        _ => initial.fixed,
    };
}

/// A colour as computed: `currentcolor` is `current`.
fn absolute(color: &css_color::Color, current: Color) -> Color {
    match color {
        css_color::Color::CurrentColor => current,
        css_color::Color::Rgba { r, g, b, alpha } => Color {
            r: *r,
            g: *g,
            b: *b,
            a: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
        },
    }
}

/// What relative units go by that is the same all over an element.
#[derive(Clone, Copy, Debug)]
struct Basis {
    /// The font size of the root element.
    rem: f32,
    area: Area,
}

/// What the relative units are in the font of `font_of`.
fn units(of: Basis, font_of: &ComputedStyle, fonts: &Fonts) -> Units {
    Units {
        em: font_of.font_size,
        rem: of.rem,
        ex: font::x_height(fonts, font_of.face(), font_of.font_size),
        ch: font::zero_width(fonts, font_of.face(), font_of.font_size),
        area: of.area,
    }
}

/// A length as computed in the font of `font_of`: pixels, or something that waits for what
/// a percentage in it is of.
fn resolve(length: &Length, of: Basis, font_of: &ComputedStyle, fonts: &Fonts) -> Size {
    let of_font = || units(of, font_of, fonts);
    let value = match length {
        Length::Px(px) => *px,
        Length::Relative(n, Unit::Em) => n * font_of.font_size,
        Length::Relative(n, Unit::Rem) => n * of.rem,
        Length::Relative(n, unit) => n * of_font().of(*unit),
        Length::Percent(p) => return Size::Percent(*p),
        Length::Math(math) => match math.with_units(&if math.is_relative() {
            of_font()
        } else {
            Units::default()
        }) {
            math::Length::Math(math) => {
                return Size::Math(Arc::new(MathSize { math, number: 0 }));
            }
            math::Length::Percent(p) => return Size::Percent(values::cut(p)),
            math::Length::Px(px) => values::cut(px),
            // No relative unit is left.
            _ => 0.0,
        },
    };
    Size::Px(if value.is_finite() {
        value.clamp(-LARGEST_SIZE, LARGEST_SIZE)
    } else {
        0.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html;
    use crate::pace::grows_with;

    pub(super) fn styled(page: &str) -> (Document, Styles, Ignored) {
        let document = html::read(page.as_bytes()).document;
        let mut ignored = Ignored::default();
        let mut images = Images::default();
        let base = Base::at("rust-browser:test/t");
        let rules = sheets::page_rules(&document, &base, &[], &mut images, &mut ignored);
        let fonts = Fonts::default();
        let styles = compute(&document, &rules, &base, &fonts, &mut images, &mut ignored);
        (document, styles, ignored)
    }

    pub(super) fn style_of<'s>(
        document: &Document,
        styles: &'s Styles,
        id_attr: &str,
    ) -> &'s ComputedStyle {
        let (id, _) = document
            .in_order()
            .into_iter()
            .find(|&(id, _)| document.element(id).and_then(|e| e.attribute("id")) == Some(id_attr))
            .unwrap();
        styles.of(id).unwrap()
    }

    const GREEN: Color = Color {
        r: 0,
        g: 128,
        b: 0,
        a: 255,
    };

    #[test]
    fn elements_that_are_not_drawn_as_they_should_be_are_listed_once() {
        let (_, _, ignored) = styled(
            "<table><tr><td>a<td>b</table><table></table><video>none</video><p>text</p>
             <svg><rect/><g><rect/></g></svg><math></math><x-new>new</x-new>
             <div hidden><canvas></canvas><svg></svg></div><audio></audio><input type=hidden>",
        );
        assert_eq!(
            ignored.list(),
            [
                "element audio",
                "element math",
                "element svg",
                "element video"
            ]
        );
    }

    #[test]
    fn grids_that_share_the_tracks_of_others_and_masonry_are_listed() {
        let (document, styles, ignored) = styled(
            "<style>#a { display: grid; grid-template-columns: 10px;
             grid-template-columns: subgrid [a] / 1fr; grid-template-columns: subgrid;
             grid-template-rows: subgrid [a] [b]; grid-template-rows: masonry }
             #a { grid: subgrid / 1fr; grid-template: none / subgrid; grid-auto-flow: pack }
             #a { display: grid-lanes; display: inline-grid-lanes }</style><p id=a>",
        );
        assert_eq!(
            ignored.list(),
            [
                "value display: grid-lanes",
                "value display: inline-grid-lanes",
                "value grid-auto-flow: pack",
                "value grid-template-columns: subgrid",
                "value grid-template-columns: subgrid [a] / 1fr",
                "value grid-template-rows: masonry",
                "value grid-template-rows: subgrid [a] [b]",
                "value grid-template: none / subgrid",
                "value grid: subgrid / 1fr",
            ]
        );
        // What was there before them counts.
        let style = style_of(&document, &styles, "a");
        assert_eq!(style.display, Display::Grid);
        let grid = style.grid.as_ref().unwrap();
        assert_eq!(grid.template.each_ref().map(Option::is_some), [true, false]);
    }

    #[test]
    fn headings_scale_from_their_parent_and_equal_styles_are_shared() {
        let (document, styles, _) = styled("<body><h1 id=h>A</h1><p>B</p><p>C</p></body>");
        let h1 = style_of(&document, &styles, "h");
        assert_eq!(h1.font_size, 32.0);
        assert_eq!(h1.display, Display::Block);
        assert_eq!(h1.margin[TOP], Size::Px(32.0 * 0.67));
        // html, head, body, h1, p and the texts (two kinds) need few
        // distinct styles.
        assert!(styles.distinct() <= 7, "{}", styles.distinct());
    }

    #[test]
    fn borders_compute_their_widths_and_colours() {
        let (document, styles, _) = styled(
            "<div id=a style='color: green; border: 2px solid'></div>\
             <div id=b style='border-width: 4px'></div>\
             <div id=c style='border: thin dotted red; border-left-style: hidden'></div>\
             <div id=d style='font-size: 10px; border: 0.5em solid; border-top-width: inherit'></div>\
             <div style='color: red; border-left-color: blue'><div id=e style='color: green; border: solid; border-color: inherit'></div></div>",
        );
        let a = style_of(&document, &styles, "a");
        assert_eq!(a.border[LEFT].width, 2.0);
        assert_eq!(a.border[LEFT].color, GREEN);
        // No style: no width.
        assert_eq!(style_of(&document, &styles, "b").border[TOP].width, 0.0);
        let c = style_of(&document, &styles, "c");
        assert_eq!(c.border[TOP].width, 1.0);
        assert_eq!(c.border[TOP].style, BorderStyle::Dotted);
        assert_eq!(c.border[LEFT].width, 0.0);
        let d = style_of(&document, &styles, "d");
        assert_eq!(d.border[RIGHT].width, 5.0);
        // The body's width, which it does not use without a style: `medium`.
        assert_eq!(d.border[TOP].width, 3.0);
        // `currentcolor` inherits as itself, and is the child's colour there.
        let e = style_of(&document, &styles, "e");
        assert_eq!(e.border[TOP].color, GREEN);
        assert_eq!(
            e.border[LEFT].color,
            Color {
                r: 0,
                g: 0,
                b: 255,
                a: 255
            }
        );
    }

    #[test]
    fn a_background_of_currentcolor_inherits_as_itself() {
        let (document, styles, _) = styled(
            "<div style='color: red; background-color: currentcolor'>\
             <div style='background-color: inherit'>\
             <div id=a style='color: green; background-color: inherit'></div></div></div>",
        );
        assert_eq!(style_of(&document, &styles, "a").background, GREEN);
    }

    #[test]
    fn sizes_and_padding_keep_percentages_for_layout() {
        let (document, styles, _) = styled(
            "<div id=a style='font-size: 10px; width: 3em; height: 25%; max-width: none; \
             min-height: 2rem; padding: 1em 10%; box-sizing: border-box; background: blue'></div>",
        );
        let a = style_of(&document, &styles, "a");
        assert_eq!(a.width, Size::Px(30.0));
        assert_eq!(a.height, Size::Percent(25.0));
        assert_eq!(a.max_width, Size::Auto);
        assert_eq!(a.min_height, Size::Px(32.0));
        assert_eq!(
            a.padding,
            [
                Size::Px(10.0),
                Size::Percent(10.0),
                Size::Px(10.0),
                Size::Percent(10.0)
            ]
        );
        assert_eq!(a.box_sizing, BoxSizing::BorderBox);
        assert_eq!(a.background.b, 255);
        assert_eq!(a.height.definite(None), None);
        assert_eq!(a.height.definite(Some(200.0)), Some(50.0));
    }

    #[test]
    fn weights_step_from_the_parents() {
        let (document, styles, _) = styled(
            "<b id=bold><b id=bolder><b id=heaviest></b></b>\
             <i id=light style='font-weight: lighter'></i></b>\
             <p style='font-weight: 900'><i id=l style='font-weight: lighter'></i></p>\
             <h2 id=h>",
        );
        let weight = |id| style_of(&document, &styles, id).weight;
        assert_eq!(
            ["bold", "bolder", "heaviest", "light", "l", "h"].map(weight),
            [700, 900, 900, 400, 700, 700]
        );
        assert!(style_of(&document, &styles, "light").italic);
        assert!(!style_of(&document, &styles, "light").face().bold);
    }

    #[test]
    fn line_heights_inherit_factors_but_compute_lengths() {
        let (document, styles, _) = styled(
            "<div style='font-size: 10px; line-height: 1.5'><p id=n style='font-size: 20px'></div>\
             <div style='font-size: 10px; line-height: 150%'><p id=p style='font-size: 20px'></div>",
        );
        assert_eq!(
            style_of(&document, &styles, "n").line_height,
            LineHeight::Number(1.5)
        );
        assert_eq!(
            style_of(&document, &styles, "p").line_height,
            LineHeight::Px(15.0)
        );
    }

    #[test]
    fn text_properties_inherit_but_decorations_and_vertical_alignment_do_not() {
        let (document, styles, _) = styled(
            "<div style='text-align: right; text-indent: 10%; letter-spacing: 1px; \
             word-spacing: 2px; text-transform: uppercase; white-space: pre; \
             text-decoration: underline; vertical-align: 2px; color: green'><p id=p>",
        );
        let p = style_of(&document, &styles, "p");
        assert_eq!(p.text_align, TextAlign::Right);
        assert_eq!(p.text_indent, Size::Percent(10.0));
        assert_eq!((p.letter_spacing, p.word_spacing), (1.0, 2.0));
        assert_eq!(p.text_transform, TextTransform::Uppercase);
        assert_eq!(p.white_space, WhiteSpace::Pre);
        assert!(!p.decoration.any());
        // `currentcolor`.
        assert_eq!(p.decoration_color, GREEN);
        assert_eq!(
            p.vertical_align,
            VerticalAlign::Keyword(AlignKeyword::Baseline)
        );
    }

    #[test]
    fn text_that_cannot_be_marked_says_so_for_what_is_in_it() {
        let (document, styles, _) = styled(
            "<div style='user-select: none'><p id=in><i id=text style='-webkit-user-select: text'>\
             <b id=deeper>x</b></i><i id=auto style='user-select: auto'>x</i>\
             <i id=initial style='user-select: initial'>x</i></p></div><p id=beside \
             style='user-select: none; user-select: all'>x</p><p id=plain>x</p>",
        );
        let selectable = |id| style_of(&document, &styles, id).selectable;
        for id in ["text", "deeper", "plain"] {
            assert!(selectable(id), "{id}");
        }
        // `all` is not supported, so what stands before it holds.
        for id in ["in", "auto", "initial", "beside"] {
            assert!(!selectable(id), "{id}");
        }
    }

    #[test]
    fn floats_and_positioned_boxes_become_blocks() {
        let (document, styles, _) = styled(
            "<b id=f style='float: left; visibility: hidden'><i id=i>x</i></b>\
             <b id=a style='position: absolute; float: left; display: inline-block; top: 1em'>x</b>\
             <b id=r style='position: relative; z-index: 2'>x</b>\
             <div id=d style='position: fixed'></div>",
        );
        let f = style_of(&document, &styles, "f");
        assert_eq!((f.display, f.float), (Display::Block, Float::Left));
        assert!(f.from_line && !f.visible);
        // Visibility is inherited; a float is not.
        let i = style_of(&document, &styles, "i");
        assert_eq!((i.visible, i.float), (false, Float::None));
        let a = style_of(&document, &styles, "a");
        assert_eq!((a.display, a.float), (Display::Block, Float::None));
        assert_eq!(a.offset[TOP], Size::Px(16.0));
        assert_eq!(a.offset[LEFT], Size::Auto);
        let r = style_of(&document, &styles, "r");
        assert_eq!((r.display, r.z_index), (Display::Inline, Some(2)));
        assert!(!style_of(&document, &styles, "d").from_line);
    }

    /// Styles are taken over from elements that the same rules match, unless something else
    /// than the rules makes a difference.
    #[test]
    fn elements_that_the_same_rules_match_differ_by_what_else_there_is() {
        let (document, styles, _) = styled(
            "<style>.a { width: 1em; color: var(--c, green) } .b { --c: red }
                .c { font-size: 20px } i:not([title]) { left: 1px }</style>
            <div class=c><i class=a id=large></i></div>
            <div><i class=a id=plain></i><i class=a id=again></i>
                <i class=a id=own style='width: 5px'></i><i class=a id=titled title=t></i></div>
            <div class=b><i class=a id=red></i></div>
            <p id=p>a</p><div id=block>b</div><table><td id=cell nowrap><td id=wraps></table>",
        );
        let of = |id| style_of(&document, &styles, id);
        let width = |id| of(id).width.clone();
        assert_eq!(width("large"), Size::Px(20.0));
        assert_eq!(width("plain"), Size::Px(16.0));
        assert_eq!(width("own"), Size::Px(5.0));
        assert!(of("plain") == of("again"));
        assert!(of("plain") != of("titled"));
        assert!(of("red").color != of("plain").color);
        assert!(of("p").quirky != of("block").quirky);
        assert!(of("cell").white_space != of("wraps").white_space);
    }

    #[test]
    fn a_negative_zero_is_the_same_style() {
        let (_, styles, _) =
            styled("<p style='margin-left: -0px'>a</p><p style='margin-left: 0px'>b</p>");
        let (_, plain, _) = styled("<p>a</p><p>b</p>");
        assert_eq!(styles.distinct(), plain.distinct());
    }

    #[test]
    fn hidden_elements_do_not_display() {
        let (document, styles, _) = styled("<head><title id=t>T</title></head><p hidden id=p>");
        assert_eq!(style_of(&document, &styles, "t").display, Display::None);
        assert_eq!(style_of(&document, &styles, "p").display, Display::None);
    }

    #[test]
    fn the_cascade_orders_origin_importance_specificity_and_place() {
        let page = "<style>\
            p { color: red } .b.c { color: green } .b { color: red }\
            #d { color: green !important } #d { color: red }\
            p#e { color: green } p { color: red }\
            #g { display: inline } p.f { color: red }\
            </style>\
            <p id=a class='b c'>a</p><p id=d style='color: red'>d</p>\
            <p id=e>e</p><p id=f class=f style='color: green'>f</p>\
            <p id=g>g</p>";
        let (document, styles, ignored) = styled(page);
        assert!(ignored.is_empty(), "{:?}", ignored.list());
        assert_eq!(style_of(&document, &styles, "a").color, GREEN);
        assert_eq!(style_of(&document, &styles, "d").color, GREEN);
        assert_eq!(style_of(&document, &styles, "e").color, GREEN);
        assert_eq!(style_of(&document, &styles, "f").color, GREEN);
        // The page's normal declarations beat the browser's.
        assert_eq!(style_of(&document, &styles, "g").display, Display::Inline);
    }

    #[test]
    fn the_browsers_important_declarations_beat_the_page() {
        let (document, styles, _) =
            styled("<style>input { display: inline !important }</style><input id=i type=HIDDEN>");
        assert_eq!(style_of(&document, &styles, "i").display, Display::None);
    }

    #[test]
    fn important_in_the_style_attribute_beats_important_rules() {
        let page = "<style>#a { color: red !important }</style>\
                    <p id=a style='color: green !important'>";
        let (document, styles, _) = styled(page);
        assert_eq!(style_of(&document, &styles, "a").color, GREEN);
    }

    #[test]
    fn inherit_initial_and_unset_follow_the_standard() {
        let page = "<style>div { color: green; margin-left: 5px; font-size: 20px }\
                    #i { color: red; color: inherit; margin-left: inherit }\
                    #n { color: initial; font-size: initial }\
                    #u { color: red; color: unset; margin-left: 3px; margin-left: unset }</style>\
                    <div><p id=i></p><p id=n></p><p id=u></p></div>";
        let (document, styles, _) = styled(page);
        let i = style_of(&document, &styles, "i");
        assert_eq!((i.color, i.margin[LEFT].clone()), (GREEN, Size::Px(5.0)));
        let n = style_of(&document, &styles, "n");
        assert_eq!((n.color, n.font_size), (Color::BLACK, 16.0));
        let u = style_of(&document, &styles, "u");
        assert_eq!((u.color, u.margin[LEFT].clone()), (GREEN, Size::Px(0.0)));
    }

    #[test]
    fn lengths_compute_from_their_font_sizes() {
        let page = "<!DOCTYPE html><html style='font-size: 10px'><body>\
                    <div style='font-size: 2em'><p id=p style='font-size: 150%; margin-left: 2em; \
                    margin-right: 2rem; margin-top: 10%; margin-bottom: auto'>";
        let (document, styles, _) = styled(page);
        let p = style_of(&document, &styles, "p");
        assert_eq!(p.font_size, 30.0);
        assert_eq!(p.margin[LEFT], Size::Px(60.0));
        assert_eq!(p.margin[RIGHT], Size::Px(20.0));
        assert_eq!(p.margin[TOP], Size::Percent(10.0));
        assert_eq!(p.margin[BOTTOM], Size::Auto);
        assert_eq!(p.margin[TOP].resolve(200.0), 20.0);
    }

    #[test]
    fn monospace_alone_uses_the_smaller_medium() {
        let page = "<p id=p><code id=c>x</code><tt style='font-family: monospace, monospace' id=m>\
                    </tt><code id=s style='font-size: 20px'></code><code id=e style='font-size: 2em'>\
                    </code></p>";
        let (document, styles, _) = styled(page);
        assert_eq!(style_of(&document, &styles, "c").font_size, 13.0);
        assert_eq!(style_of(&document, &styles, "c").family, Family::Mono);
        assert_eq!(style_of(&document, &styles, "m").font_size, 16.0);
        assert_eq!(style_of(&document, &styles, "s").font_size, 20.0);
        assert_eq!(style_of(&document, &styles, "e").font_size, 26.0);
        assert_eq!(style_of(&document, &styles, "p").font_size, 16.0);
    }

    #[test]
    fn before_and_after_get_their_own_styles_when_they_generate_text() {
        let page = "<style>p::before { content: 'B'; color: green } p:after { content: none }\
                    #x::after { content: 'A' }</style>\
                    <p id=x style='color: blue'>t</p>";
        let (document, styles, _) = styled(page);
        let (id, _) = document
            .in_order()
            .into_iter()
            .find(|&(id, _)| document.element_name(id) == Some("p"))
            .unwrap();
        let before = styles.of_pseudo(id, PseudoElement::Before).unwrap();
        assert_eq!(before.color, GREEN);
        let text = |text: &str| [ContentPart::Text(text.into())];
        assert_eq!(before.generates(), Some(&text("B")[..]));
        let after = styles.of_pseudo(id, PseudoElement::After).unwrap();
        assert_eq!(after.generates(), Some(&text("A")[..]));
        // It inherits from its element.
        assert_eq!(
            after.color,
            Color {
                r: 0,
                g: 0,
                b: 255,
                a: 255
            }
        );
        let (_, styles, _) = styled("<style>p::before { content: 'B'; display: none }</style><p>t");
        assert!(styles.pseudo.is_empty());
        // `content` on an element is always `normal`, so there is nothing to take.
        let (_, styles, _) =
            styled("<style>p { content: 'B' } p::before { content: inherit }</style><p>t");
        assert!(styles.pseudo.is_empty());
    }

    #[test]
    fn lists_get_their_default_markers() {
        let (document, styles, _) = styled(
            "<ul><li id=a><ul><li id=b><menu><li id=c><ol><li id=d></ol></menu></ul></ul>\
             <ol type=A><li id=e><li id=f type=i><li id=g type=I></ol><ul type=SQUARE><li id=h></ul>\
             <ol style='list-style: inside georgian'><li id=i></ol><ol><li id=j><ul><li id=k></ol>",
        );
        for (id, list_style) in [
            ("a", ListStyle::Disc),
            ("b", ListStyle::Circle),
            ("c", ListStyle::Square),
            ("d", ListStyle::Decimal),
            ("e", ListStyle::UpperLatin),
            ("f", ListStyle::LowerRoman),
            ("g", ListStyle::UpperRoman),
            ("h", ListStyle::Square),
            ("i", ListStyle::Georgian),
            ("j", ListStyle::Decimal),
            ("k", ListStyle::Circle),
        ] {
            let style = style_of(&document, &styles, id);
            assert_eq!(style.list_style, list_style, "{id}");
            assert_eq!((style.has_marker(), style.marker_inside), (true, id == "i"));
        }
    }

    #[test]
    fn a_marker_inherits_from_its_list_item() {
        let (document, styles, _) = styled(
            "<style>p::before { display: list-item; content: 'x'; font-size: 20px }</style>\
             <ul><li style='color: green; white-space: normal; text-transform: uppercase; \
             margin-left: 5px'></ul><ul style='list-style: none'><li></ul><p>",
        );
        let of = |name: &str, nth: usize, pseudo| {
            let found = document.in_order().into_iter().map(|(id, _)| id);
            let mut named = found.filter(|&id| document.element_name(id) == Some(name));
            styles.of_pseudo(named.nth(nth).unwrap(), pseudo)
        };
        let marker = of("li", 0, PseudoElement::Marker).unwrap();
        assert_eq!(
            (marker.color, marker.margin[LEFT].clone()),
            (GREEN, Size::Px(0.0))
        );
        assert_eq!(marker.white_space, WhiteSpace::Pre);
        assert_eq!(marker.text_transform, TextTransform::None);
        assert!(of("li", 1, PseudoElement::Marker).is_none());
        let before = of("p", 0, PseudoElement::MarkerOfBefore).unwrap();
        assert_eq!(before.font_size, 20.0);
    }

    #[test]
    fn links_get_the_link_colour() {
        let (document, styles, _) = styled("<a id=a href=x>x</a><a id=b>y</a>");
        assert_eq!(
            style_of(&document, &styles, "a").color,
            Color {
                r: 0,
                g: 0,
                b: 0xEE,
                a: 255
            }
        );
        assert_eq!(style_of(&document, &styles, "b").color, Color::BLACK);
    }

    #[test]
    fn colours_with_transparency_compute_to_bytes() {
        let (document, styles, _) = styled("<p id=p style='color: rgba(0, 128, 0, 0.5)'>");
        assert_eq!(style_of(&document, &styles, "p").color.a, 128);
    }

    /// See [`grows_with`].
    fn check_growth(few: usize, page: impl Fn(usize) -> String) {
        grows_with(few, |elements| {
            let page = page(elements);
            let start = std::time::Instant::now();
            let (_, styles, _) = styled(&page);
            assert!(styles.distinct() < 10);
            start.elapsed()
        });
    }

    #[test]
    fn sources_are_not_read_again_for_every_picture() {
        // Pictures and what the source says both grow: reading all of it for each picture
        // would take 64 times as long.
        let time = |many: usize| {
            let source = |srcset: &str, media: &str| {
                let picture = "<img>".repeat(many);
                format!("<picture><source srcset='{srcset}' media='{media}'>{picture}</picture>")
            };
            let page = source(&"a 2x, ".repeat(many), "") + &source("a", &"print, ".repeat(many));
            let start = std::time::Instant::now();
            styled(&page);
            start.elapsed()
        };
        let least = (0..3).map(|_| time(1000)).min().unwrap_or_default();
        let many = time(8000);
        assert!(many < least * 24, "{least:?} became {many:?}");
    }

    #[test]
    fn many_elements_and_rules_style_in_reasonable_time() {
        // Many rules to try for each element.
        check_growth(1_250, |elements| {
            let mut page = String::from("<!DOCTYPE html><style>");
            for n in 0..500 {
                page.push_str(&format!(
                    ".c{n} p:nth-child(2n+1) {{ color: red }} #i{n} {{ color: green }}\n"
                ));
            }
            page.push_str("</style>");
            for n in 0..elements {
                page.push_str(&format!(
                    "<div class=c{}><p id=i{}>x</p></div>",
                    n % 500,
                    n % 700
                ));
            }
            page
        });
        // Many siblings to count for each element.
        check_growth(5_000, |elements| {
            let rule = "<!DOCTYPE html><style>p:nth-child(2n+1) { color: red }</style>";
            format!("{rule}{}", "<p>x</p>".repeat(elements))
        });
    }

    #[test]
    fn many_siblings_style_in_reasonable_time() {
        // Many siblings to look for something among that is not there.
        check_growth(500, |elements| {
            let selector = "z".to_owned() + &" ~ .a".repeat(60);
            let rule = format!("<!DOCTYPE html><style>{selector} {{ color: red }}</style>");
            format!("{rule}{}", "<i class=a></i>".repeat(elements))
        });
        // Many comments between two siblings that many elements ask about.
        check_growth(1_500, |elements| {
            let rule = "<!DOCTYPE html><style>.a + .b i { color: red }</style><p class=c></p>";
            let comments = "<!---->".repeat(elements);
            let inside = "<i></i>".repeat(elements);
            format!("{rule}{comments}<p class=b>{inside}</p>")
        });
    }
}
