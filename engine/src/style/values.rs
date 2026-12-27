//! The properties the engine supports so far, read from declarations, and
//! their computed values.
//!
//! A property or value the engine does not support is treated as if the page
//! never wrote it, as the CSS standard does with invalid ones; the reader says
//! which, for the page's list of what it ignored. Properties arrive here only
//! when layout and drawing honour them: `display` (`block`, `flow-root`,
//! `list-item`, `inline`, `inline-block`, `flex`, `inline-flex`, `grid`, `inline-grid`,
//! tables and their parts, `none`), `color`, the font
//! (`font-family`,
//! `font-size`, `font-weight`, `font-style`, `line-height` and `font`), text
//! (`text-align` with the `-webkit-` values that also move blocks, `text-indent`, `letter-spacing`, `word-spacing`,
//! `text-transform`, solid `text-decoration` lines, `white-space`, `word-break`,
//! `overflow-wrap`, `vertical-align`), the box model (`width`, `height` and their minimums and
//! maximums, margins, padding, borders, `border-radius`, `box-sizing`), positioning (`position`
//! with a `sticky` that never moves, `top`, `right`, `bottom`, `left`, `z-index`, `float`,
//! `clear`), `opacity`, `visibility`, `overflow` and its two longhands,
//! backgrounds with CSS 2's values (a colour and one picture, its repeat,
//! position and attachment), lists
//! (`list-style` with CSS 2's types, but no picture), `counter-reset`,
//! `counter-increment`, `quotes`, flexbox (`flex-direction`, `flex-wrap`, `flex` and its
//! parts, `order`, the `justify-` and `align-` properties and `gap`), grid ([`super::grid`])
//! and, for `::before` and `::after`, `content`
//! made of strings, counters, quotes and attributes.
//!
//! Names that go by the direction of the text, such as `margin-inline-start`, are other
//! names of the physical ones, as all text runs from left to right in lines from top to
//! bottom.
//!
//! Lengths, percentages and numbers may be worked out with `calc()` and its like
//! ([`crate::css::math`]). What has a `var()` in it waits until the variables are known
//! ([`super::variables`]).

use super::columns::{self, Break};
use super::grid::{self, Areas, GridFlow, GridLine, TrackList, TrackSize};
use super::transform;
use super::variables::Pending;
use super::{BOTTOM, LEFT, RIGHT, TOP};
use crate::css::color;
use crate::css::math::{self, Math, Read, Unit};
use crate::css::parser::{Declaration, Sibling, Value, component_values, siblings, to_text};
use crate::css::tokenizer::Token;
use crate::font::Family;
use crate::image::ImageId;
use std::borrow::Cow;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Display {
    Block,
    /// A block that starts its own block formatting context.
    FlowRoot,
    /// A block with a marker.
    ListItem,
    Inline,
    /// A block container that sits on a line like a letter.
    InlineBlock,
    /// A block whose children are laid out in rows or columns that share out the
    /// room there is.
    Flex,
    /// The same on a line, like a letter.
    InlineFlex,
    /// A block whose children are laid out in the rows and columns of a grid.
    Grid,
    /// The same on a line, like a letter.
    InlineGrid,
    Table,
    /// The same on a line, like a letter.
    InlineTable,
    RowGroup,
    /// A row group that comes before all others in its table.
    HeaderGroup,
    /// One that comes after all others.
    FooterGroup,
    Row,
    /// Columns only say how the cells in them are.
    ColumnGroup,
    Column,
    Cell,
    Caption,
    None,
}

impl Display {
    /// Lays its children out as flex items.
    pub fn is_flex(self) -> bool {
        matches!(self, Display::Flex | Display::InlineFlex)
    }

    /// Lays its children out as grid items.
    pub fn is_grid(self) -> bool {
        matches!(self, Display::Grid | Display::InlineGrid)
    }

    /// Lays its children out as items of one or the other.
    pub fn holds_items(self) -> bool {
        self.is_flex() || self.is_grid()
    }

    pub fn is_table(self) -> bool {
        matches!(self, Display::Table | Display::InlineTable)
    }

    /// Belongs in a table.
    pub fn is_table_part(self) -> bool {
        matches!(self, Display::Row | Display::Cell | Display::Caption)
            || self.is_row_group()
            || self.is_column()
    }

    /// Whether it places what is directly in it itself, so that white space there does not
    /// count.
    pub fn places_children(self) -> bool {
        self.holds_items() || self.is_table() || self.is_row_group() || self == Display::Row
    }

    pub fn is_row_group(self) -> bool {
        matches!(
            self,
            Display::RowGroup | Display::HeaderGroup | Display::FooterGroup
        )
    }

    /// A column, or a group of them.
    pub fn is_column(self) -> bool {
        matches!(self, Display::Column | Display::ColumnGroup)
    }

    /// The same box where only a block can stand: a float, a box out of the flow, a
    /// flex or grid item (CSS 2 section 9.7).
    pub fn as_block(self) -> Display {
        match self {
            Display::Inline | Display::InlineBlock => Display::Block,
            Display::InlineFlex => Display::Flex,
            Display::InlineGrid => Display::Grid,
            Display::InlineTable => Display::Table,
            part if part.is_table_part() => Display::Block,
            display => display,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BorderStyle {
    None,
    Hidden,
    Dotted,
    Dashed,
    Solid,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextAlign {
    /// The left, as text goes from left to right in every box. A header cell takes
    /// it as leave to be centred.
    Start,
    Left,
    Right,
    Center,
    Justify,
    /// As `<center>` and old `align` attributes have it: blocks that are narrower than
    /// their room go to that side too, and not only the lines of text.
    BlocksLeft,
    BlocksRight,
    BlocksCenter,
}

impl TextAlign {
    pub fn moves_blocks(self) -> bool {
        matches!(
            self,
            TextAlign::BlocksLeft | TextAlign::BlocksRight | TextAlign::BlocksCenter
        )
    }

    /// How much of the room that a block leaves is on its left.
    pub fn share_of_blocks(self) -> f32 {
        match self {
            TextAlign::BlocksCenter => 0.5,
            TextAlign::BlocksRight => 1.0,
            _ => 0.0,
        }
    }

    /// How much of the room that a line leaves is on its left.
    pub fn share_of_line(self) -> f32 {
        match self {
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.0,
            TextAlign::Start | TextAlign::Left | TextAlign::Justify => 0.0,
            blocks => blocks.share_of_blocks(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextTransform {
    None,
    Capitalize,
    Uppercase,
    Lowercase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WhiteSpace {
    Normal,
    Pre,
    NoWrap,
    PreWrap,
    PreLine,
    /// Like `PreWrap`, but spaces also take their room at the end of a line, and a line
    /// may end after each of them.
    BreakSpaces,
}

impl WhiteSpace {
    /// Runs of spaces and tabs show as one space.
    pub fn collapses(self) -> bool {
        !matches!(
            self,
            WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::BreakSpaces
        )
    }

    /// A line feed in the text ends the line.
    pub fn keeps_line_feeds(self) -> bool {
        !matches!(self, WhiteSpace::Normal | WhiteSpace::NoWrap)
    }

    /// Lines break to fit.
    pub fn wraps(self) -> bool {
        !matches!(self, WhiteSpace::Pre | WhiteSpace::NoWrap)
    }
}

impl Overflow {
    pub fn name(self) -> &'static str {
        match self {
            Overflow::Visible => "visible",
            Overflow::Hidden => "hidden",
            Overflow::Clip => "clip",
            Overflow::Scroll => "scroll",
            Overflow::Auto => "auto",
        }
    }
}

/// Where a line may end inside words, and whether it may between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WordBreak {
    Normal,
    /// Between any two letters, as between Chinese ones.
    BreakAll,
    /// Not between Chinese, Japanese and Korean letters either.
    KeepAll,
    /// The old name for `overflow-wrap: anywhere`.
    BreakWord,
}

/// What becomes of the contents that reach out of a box in one direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    /// As hidden, but the box does nothing else that one that hides does.
    Clip,
    Scroll,
    /// They can be scrolled to if there are any.
    Auto,
}

/// Whether a word that a whole line is too short for is broken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OverflowWrap {
    Normal,
    /// It is, but boxes as wide as their contents make room for it if they can.
    BreakWord,
    Anywhere,
}

/// The lines `text-decoration` draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DecorationLines {
    pub underline: bool,
    pub overline: bool,
    pub through: bool,
}

impl DecorationLines {
    pub fn any(self) -> bool {
        self.underline || self.overline || self.through
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlignKeyword {
    Baseline,
    Sub,
    Super,
    Top,
    TextTop,
    Middle,
    /// The middle of the box is on the baseline, as `align=middle` has it. No style
    /// sheet can say so.
    MiddleOnBaseline,
    Bottom,
    TextBottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BoxSizing {
    ContentBox,
    BorderBox,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    /// The box stays where it is in the page, whatever its offsets say.
    Sticky,
}

impl Position {
    /// Takes no room where it stands in the page.
    pub fn out_of_flow(self) -> bool {
        matches!(self, Position::Absolute | Position::Fixed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Float {
    None,
    Left,
    Right,
}

/// How a list item's marker or a counter shows its number: CSS 2's list of
/// `list-style-type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ListStyle {
    None,
    Disc,
    Circle,
    Square,
    Decimal,
    DecimalLeadingZero,
    LowerRoman,
    UpperRoman,
    LowerGreek,
    LowerLatin,
    UpperLatin,
    Armenian,
    Georgian,
}

impl ListStyle {
    /// The shape its marker is, if that is not a number.
    pub fn bullet(self) -> Option<BulletShape> {
        match self {
            ListStyle::Disc => Some(BulletShape::Disc),
            ListStyle::Circle => Some(BulletShape::Circle),
            ListStyle::Square => Some(BulletShape::Square),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BulletShape {
    Disc,
    Circle,
    Square,
}

/// What `content` is made of, in order.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ContentPart {
    Text(Arc<str>),
    /// An attribute's value, by its name.
    Attribute(Arc<str>),
    /// The innermost counter of this name.
    Counter(Arc<str>, ListStyle),
    /// All counters of this name, outermost first, with a text between them.
    Counters(Arc<str>, Arc<str>, ListStyle),
    OpenQuote,
    CloseQuote,
    /// These only change how deep the quotes are nested.
    NoOpenQuote,
    NoCloseQuote,
}

/// `quotes`: the marks around a quote and around the ones nested in it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Quotes {
    /// English marks, whatever the page's language.
    Auto,
    /// An opening and a closing mark for each level; the last pair is for all
    /// deeper ones. `none` is an empty list.
    Pairs(Arc<[(Arc<str>, Arc<str>)]>),
}

/// The counters `counter-reset` or `counter-increment` names, each with its
/// number. `None` is `none`.
pub type CounterList = Option<Arc<[(Arc<str>, i32)]>>;

/// Which ways a background picture goes on past its first tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Repeat {
    pub across: bool,
    pub down: bool,
}

impl Repeat {
    pub const BOTH: Repeat = Repeat {
        across: true,
        down: true,
    };
}

/// `flex-direction`: which way the items of a flex container go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FlexDirection {
    /// Down the page instead of across it.
    pub column: bool,
    /// From the other end.
    pub reverse: bool,
}

/// `flex-wrap`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FlexWrap {
    /// Items that do not fit go on another line.
    pub wraps: bool,
    /// Each line goes before the one before it.
    pub reverse: bool,
}

/// Where something goes in the room there is for it, for the `justify-` and `align-`
/// properties. Each allows some of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    /// What the container's `align-items` or `justify-items` says.
    Auto,
    Normal,
    Stretch,
    Baseline,
    LastBaseline,
    /// The left or the top, whatever direction items go in.
    Start,
    End,
    /// The side that items start at.
    FlexStart,
    FlexEnd,
    Center,
    Left,
    Right,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// An [`Align`] with `safe` (what is too large for its room starts where that does) or
/// `unsafe`, which says more than nothing only for boxes out of the flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Alignment {
    pub at: Align,
    pub safe: bool,
    pub is_unsafe: bool,
}

impl Alignment {
    pub const AUTO: Alignment = Alignment::at(Align::Auto);
    pub const NORMAL: Alignment = Alignment::at(Align::Normal);

    /// This, or what is said `around` it if it is `auto`.
    pub fn or(self, around: Alignment) -> Alignment {
        if self == Alignment::AUTO {
            around
        } else {
            self
        }
    }

    const fn at(at: Align) -> Alignment {
        Alignment {
            at,
            safe: false,
            is_unsafe: false,
        }
    }
}

/// Which floats a box goes below.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Clear {
    pub left: bool,
    pub right: bool,
}

impl Clear {
    pub const BOTH: Clear = Clear {
        left: true,
        right: true,
    };

    pub fn any(self) -> bool {
        self.left || self.right
    }
}

/// An sRGB colour with alpha, 0 to 255 each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const WHITE: Color = Color {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Property {
    Display,
    Color,
    FontFamily,
    FontSize,
    MarginTop,
    MarginRight,
    MarginBottom,
    MarginLeft,
    Content,
    Width,
    Height,
    MinWidth,
    MaxWidth,
    MinHeight,
    MaxHeight,
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    PaddingLeft,
    BorderTopWidth,
    BorderRightWidth,
    BorderBottomWidth,
    BorderLeftWidth,
    BorderTopStyle,
    BorderRightStyle,
    BorderBottomStyle,
    BorderLeftStyle,
    BorderTopColor,
    BorderRightColor,
    BorderBottomColor,
    BorderLeftColor,
    BorderTopLeftRadius,
    BorderTopRightRadius,
    BorderBottomRightRadius,
    BorderBottomLeftRadius,
    BoxSizing,
    BackgroundColor,
    BackgroundImage,
    BackgroundRepeat,
    BackgroundPosition,
    BackgroundAttachment,
    FontWeight,
    FontStyle,
    LineHeight,
    TextAlign,
    TextIndent,
    LetterSpacing,
    WordSpacing,
    TextTransform,
    TextDecorationLine,
    TextDecorationColor,
    WhiteSpace,
    WordBreak,
    OverflowWrap,
    VerticalAlign,
    Position,
    Top,
    Right,
    Bottom,
    Left,
    ZIndex,
    ScrollMarginTop,
    Float,
    Clear,
    Opacity,
    Transform,
    BoxOrient,
    LineClamp,
    Visibility,
    UserSelect,
    OverflowX,
    OverflowY,
    ListStyleType,
    ListStylePosition,
    Quotes,
    CounterReset,
    CounterIncrement,
    FlexDirection,
    FlexWrap,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    Order,
    JustifyContent,
    AlignContent,
    AlignItems,
    AlignSelf,
    RowGap,
    ColumnGap,
    JustifyItems,
    JustifySelf,
    GridTemplateColumns,
    GridTemplateRows,
    GridTemplateAreas,
    GridAutoColumns,
    GridAutoRows,
    GridAutoFlow,
    GridRowStart,
    GridRowEnd,
    GridColumnStart,
    GridColumnEnd,
    BorderCollapse,
    BorderSpacing,
    CaptionSide,
    EmptyCells,
    TableLayout,
    ColumnCount,
    ColumnWidth,
    ColumnFill,
    ColumnRuleWidth,
    ColumnRuleStyle,
    ColumnRuleColor,
    BreakBefore,
    BreakAfter,
    BreakInside,
    Orphans,
    Widows,
}

/// `top`, `right`, `bottom` and `left`, by side.
pub const OFFSETS: [Property; 4] = [
    Property::Top,
    Property::Right,
    Property::Bottom,
    Property::Left,
];
pub const MARGINS: [Property; 4] = [
    Property::MarginTop,
    Property::MarginRight,
    Property::MarginBottom,
    Property::MarginLeft,
];
pub const PADDINGS: [Property; 4] = [
    Property::PaddingTop,
    Property::PaddingRight,
    Property::PaddingBottom,
    Property::PaddingLeft,
];
pub const BORDER_WIDTHS: [Property; 4] = [
    Property::BorderTopWidth,
    Property::BorderRightWidth,
    Property::BorderBottomWidth,
    Property::BorderLeftWidth,
];
pub const BORDER_STYLES: [Property; 4] = [
    Property::BorderTopStyle,
    Property::BorderRightStyle,
    Property::BorderBottomStyle,
    Property::BorderLeftStyle,
];
const FLEX: [Property; 3] = [
    Property::FlexGrow,
    Property::FlexShrink,
    Property::FlexBasis,
];
const FLEX_FLOW: [Property; 2] = [Property::FlexDirection, Property::FlexWrap];
const OVERFLOWS: [Property; 2] = [Property::OverflowX, Property::OverflowY];
const GAPS: [Property; 2] = [Property::RowGap, Property::ColumnGap];
const PLACE_ITEMS: [Property; 2] = [Property::AlignItems, Property::JustifyItems];
const PLACE_SELF: [Property; 2] = [Property::AlignSelf, Property::JustifySelf];
const BACKGROUNDS: [Property; 5] = [
    Property::BackgroundColor,
    Property::BackgroundImage,
    Property::BackgroundRepeat,
    Property::BackgroundPosition,
    Property::BackgroundAttachment,
];
pub const BORDER_COLORS: [Property; 4] = [
    Property::BorderTopColor,
    Property::BorderRightColor,
    Property::BorderBottomColor,
    Property::BorderLeftColor,
];

/// From the top left corner round to the bottom left one.
pub const RADII: [Property; 4] = [
    Property::BorderTopLeftRadius,
    Property::BorderTopRightRadius,
    Property::BorderBottomRightRadius,
    Property::BorderBottomLeftRadius,
];

impl Property {
    pub const COUNT: usize = 117;

    pub fn index(self) -> usize {
        self as usize
    }

    /// A border or background property, which takes a form control's usual look
    /// from it in other browsers.
    pub fn draws_box(self) -> bool {
        matches!(self, Property::BackgroundColor | Property::BackgroundImage)
            || BORDER_WIDTHS.contains(&self)
            || BORDER_STYLES.contains(&self)
            || BORDER_COLORS.contains(&self)
    }

    pub fn inherited(self) -> bool {
        matches!(
            self,
            Property::Color
                | Property::FontFamily
                | Property::FontSize
                | Property::FontWeight
                | Property::FontStyle
                | Property::LineHeight
                | Property::TextAlign
                | Property::TextIndent
                | Property::LetterSpacing
                | Property::WordSpacing
                | Property::TextTransform
                | Property::WhiteSpace
                | Property::WordBreak
                | Property::OverflowWrap
                | Property::Visibility
                | Property::UserSelect
                | Property::ListStyleType
                | Property::ListStylePosition
                | Property::Quotes
                | Property::BorderCollapse
                | Property::BorderSpacing
                | Property::CaptionSide
                | Property::EmptyCells
                | Property::Orphans
                | Property::Widows
        )
    }
}

/// A length as written.
#[derive(Clone, Debug, PartialEq)]
pub enum Length {
    Px(f32),
    Relative(f32, Unit),
    Percent(f32),
    /// `calc()` and the like with more than one unit in it.
    Math(Arc<Math>),
}

impl Length {
    pub fn has_percentage(&self) -> bool {
        match self {
            Length::Percent(_) => true,
            Length::Math(math) => math.has_percentage(),
            _ => false,
        }
    }

    /// Goes by a font or the page area.
    pub fn is_relative(&self) -> bool {
        match self {
            Length::Px(_) | Length::Percent(_) => false,
            Length::Math(math) => math.is_relative(),
            _ => true,
        }
    }
}

impl From<math::Length> for Length {
    fn from(length: math::Length) -> Length {
        match length {
            math::Length::Px(n) => Length::Px(cut(n)),
            math::Length::Relative(n, unit) => Length::Relative(cut(n), unit),
            math::Length::Percent(n) => Length::Percent(cut(n)),
            math::Length::Math(math) => Length::Math(Arc::new(math)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LengthOrAuto {
    Length(Length),
    Auto,
}

/// `width`, `height` and their minimums and maximums as written.
#[derive(Clone, Debug, PartialEq)]
pub enum SizeValue {
    Auto,
    /// `none`, for the maximums.
    None,
    Length(Length),
}

/// `flex-basis` as written.
#[derive(Clone, Debug, PartialEq)]
pub enum FlexBasisValue {
    /// As large as its contents, whatever `width` or `height` says.
    Content,
    /// `auto` is what `width` or `height` says.
    Size(LengthOrAuto),
}

/// `medium`, the initial border width.
pub const MEDIUM_BORDER: f32 = 3.0;

/// `font-size` as written.
#[derive(Clone, Debug, PartialEq)]
pub enum FontSize {
    /// `xx-small` to `xxx-large`: a factor of `medium`.
    Keyword(f32),
    /// `smaller`, `larger`, `em` and percentages: a factor of the parent's.
    Relative(f32),
    Length(Length),
}

/// `font-weight` as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontWeight {
    /// 1 to 1000; `normal` is 400 and `bold` 700.
    Number(u16),
    Bolder,
    Lighter,
}

/// `line-height` as written.
#[derive(Clone, Debug, PartialEq)]
pub enum LineHeightValue {
    Normal,
    /// A factor of the font size, also of each child's.
    Number(f32),
    Length(Length),
}

/// `vertical-align` as written: a keyword, or how far to raise the box.
#[derive(Clone, Debug, PartialEq)]
pub enum VerticalAlignValue {
    Keyword(AlignKeyword),
    Length(Length),
}

/// `font-family` as read: the first family the engine has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontFamily {
    pub family: Family,
    /// The list was the generic `monospace` alone, which browsers give a
    /// smaller `medium` (13px instead of 16px).
    pub monospace_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Content {
    Normal,
    None,
    Parts(Arc<[ContentPart]>),
}

/// A declared value, keywords that apply to every property included.
#[derive(Clone, Debug, PartialEq)]
pub enum Declared {
    Inherit,
    Initial,
    Unset,
    /// It has a `var()` in it.
    Pending(Arc<Pending>),
    Display(Display),
    Color(color::Color),
    FontFamily(FontFamily),
    FontSize(FontSize),
    /// A margin, how far a positioned box is from an edge, or a gap, `auto` being its
    /// `normal`.
    Margin(LengthOrAuto),
    Content(Content),
    Size(SizeValue),
    /// A padding, a border width, an indent or a spacing.
    Length(Length),
    FontWeight(FontWeight),
    /// `italic` or `oblique`, which the shipped fonts draw alike.
    FontStyle {
        italic: bool,
    },
    LineHeight(LineHeightValue),
    TextAlign(TextAlign),
    TextTransform(TextTransform),
    DecorationLines(DecorationLines),
    WhiteSpace(WhiteSpace),
    WordBreak(WordBreak),
    OverflowWrap(OverflowWrap),
    VerticalAlign(VerticalAlignValue),
    BorderStyle(BorderStyle),
    BoxSizing(BoxSizing),
    /// How far a round corner goes across and down.
    Radius([Length; 2]),
    /// `None` is `none`.
    BackgroundImage(Option<ImageId>),
    Repeat(Repeat),
    /// How far from the left and from the top.
    BackgroundPosition([Length; 2]),
    /// `background-attachment`.
    BackgroundFixed(bool),
    Position(Position),
    /// `None` is `auto`.
    ZIndex(Option<i32>),
    Float(Float),
    Clear(Clear),
    /// 0 to 1.
    Opacity(f32),
    /// `display: -webkit-box` or `-webkit-inline-box`: what it is depends on other properties.
    OldBox {
        is_inline: bool,
    },
    /// `-webkit-box-orient`.
    BoxOrient {
        vertical: bool,
    },
    /// `-webkit-line-clamp`, `None` for `none`.
    LineClamp(Option<u32>),
    /// How far each function of a `transform` moves the box to the right and down.
    Moves(Option<Vec<[Length; 2]>>),
    Visibility {
        visible: bool,
        /// `collapse`: a row or column takes no room.
        collapses: bool,
    },
    /// Whether a person can mark the text. `None` is `auto`: as around it.
    UserSelect(Option<bool>),
    /// In one direction.
    Overflow(Overflow),
    ListStyle(ListStyle),
    /// `list-style-position`.
    MarkerInside(bool),
    Quotes(Quotes),
    Counters(CounterList),
    FlexDirection(FlexDirection),
    FlexWrap(FlexWrap),
    /// `flex-grow` or `flex-shrink`; not negative.
    Factor(f32),
    FlexBasis(FlexBasisValue),
    Order(i32),
    Align(Alignment),
    /// `None` is `none`.
    GridTemplate(Option<Arc<TrackList>>),
    GridAreas(Option<Arc<Areas>>),
    GridAuto(Arc<[TrackSize]>),
    GridFlow(GridFlow),
    GridLine(GridLine),
    /// `border-collapse`.
    BorderCollapse(bool),
    /// Across and down.
    BorderSpacing([Length; 2]),
    CaptionSide {
        bottom: bool,
    },
    EmptyCells {
        hidden: bool,
    },
    TableLayout {
        fixed: bool,
    },
    /// `None` is `auto`.
    ColumnCount(Option<u32>),
    ColumnWidth(Option<Length>),
    /// `column-fill`, `auto` where it fills one column after the other.
    ColumnFill {
        fills: bool,
    },
    /// `break-before`, `break-after` and `break-inside`.
    Break(Break),
    /// `orphans` and `widows`.
    Lines(u32),
}

impl Declared {
    /// About how much memory its lists take, which can be many times what was written.
    /// Everything else is small.
    pub fn memory(&self) -> usize {
        match self {
            Declared::GridTemplate(Some(tracks)) => tracks.memory(),
            Declared::GridAreas(Some(areas)) => areas.memory(),
            Declared::GridAuto(sizes) => grid::auto_memory(sizes),
            Declared::Content(Content::Parts(parts)) => parts.len() * LISTED_MEMORY,
            Declared::Quotes(Quotes::Pairs(pairs)) => 2 * pairs.len() * LISTED_MEMORY,
            _ => 0,
        }
    }
}

/// About how much memory a part of `content` or a quote mark takes besides its text.
const LISTED_MEMORY: usize = 100;

/// Why a declaration was dropped, for the developer list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dropped {
    /// A property the engine does not support (or that does not exist).
    Property(String),
    /// A value the engine does not support (or that is invalid).
    Value(String),
}

impl Dropped {
    pub fn of_value(name: &str, declaration: &Declaration) -> Dropped {
        let value = to_text(&declaration.value, DROPPED_TEXT);
        Dropped::Value(format!("{name}: {value}"))
    }
}

/// The longest text of a dropped value kept for the developer list.
const DROPPED_TEXT: usize = 80;

/// Gives the picture at an address in a declaration its number.
pub type ImageAt<'a> = &'a mut dyn FnMut(&str) -> ImageId;

/// The name of a side or size for one that goes by the direction of the text, which is
/// from left to right and down in every page: `margin-inline-start` is `margin-left`.
/// What is no such name comes back as it is.
fn physical(name: &str) -> Cow<'_, str> {
    let other = match name {
        "border-start-start-radius" => "border-top-left-radius",
        "border-start-end-radius" => "border-top-right-radius",
        "border-end-end-radius" => "border-bottom-right-radius",
        "border-end-start-radius" => "border-bottom-left-radius",
        "overflow-inline" => "overflow-x",
        "overflow-block" => "overflow-y",
        _ => "",
    };
    if !other.is_empty() {
        return Cow::Borrowed(other);
    }
    // What they were called before the standard had them.
    let old = ["-webkit-margin-", "-webkit-padding-", "-webkit-border-"];
    let is_old = old.iter().any(|start| name.starts_with(start));
    let sides: &[(&str, &str)] = if is_old {
        &[
            ("-before", "-top"),
            ("-after", "-bottom"),
            ("-start", "-left"),
            ("-end", "-right"),
        ]
    } else {
        &[
            ("-block-start", "-top"),
            ("-block-end", "-bottom"),
            ("-inline-start", "-left"),
            ("-inline-end", "-right"),
        ]
    };
    let of_box = ["margin-", "padding-", "border-", "inset-", "scroll-margin-"];
    if is_old || of_box.iter().any(|start| name.starts_with(start)) {
        let named = sides.iter().find(|(side, _)| name.contains(side));
        return named.map_or(Cow::Borrowed(name), |(side, by)| {
            let name = name.trim_start_matches("-webkit").replacen(side, by, 1);
            let name = name.trim_start_matches('-').trim_start_matches("inset-");
            Cow::Owned(name.to_owned())
        });
    }
    Cow::Borrowed(match name {
        "inline-size" | "-webkit-logical-width" => "width",
        "block-size" | "-webkit-logical-height" => "height",
        "min-inline-size" | "-webkit-min-logical-width" => "min-width",
        "min-block-size" | "-webkit-min-logical-height" => "min-height",
        "max-inline-size" | "-webkit-max-logical-width" => "max-width",
        "max-block-size" | "-webkit-max-logical-height" => "max-height",
        _ => name,
    })
}

/// Reads the value of one side.
type ReadSide = fn(&[Value]) -> Option<Declared>;

/// The two properties that a shorthand such as `padding-inline` sets, and what reads each.
fn logical_pair(name: &str) -> Option<([Property; 2], ReadSide)> {
    let (of, axis) = match name.split_once("-block") {
        Some((of, rest)) => ((of, rest), [TOP, BOTTOM]),
        None => (name.split_once("-inline")?, [LEFT, RIGHT]),
    };
    let (sides, read): (_, ReadSide) = match of {
        ("margin", "") => (MARGINS, margin_value),
        ("padding", "") => (PADDINGS, padding),
        ("inset", "") => (OFFSETS, margin_value),
        ("border", "-width") => (BORDER_WIDTHS, border_width),
        ("border", "-style") => (BORDER_STYLES, border_style),
        ("border", "-color") => (BORDER_COLORS, border_color),
        _ => return None,
    };
    Some((axis.map(|side| sides[side]), read))
}

/// Reads one declaration into the properties it sets: a shorthand sets
/// several.
pub fn read(
    declaration: &Declaration,
    image: ImageAt<'_>,
) -> Result<Vec<(Property, Declared)>, Dropped> {
    let name = declaration.name.to_ascii_lowercase();
    // The names flexbox, columns, round corners and `transform` had at first, and the one most pages still use
    // for `user-select`.
    let name = match name.strip_prefix("-webkit-") {
        Some(
            plain @ ("flex"
            | "flex-basis"
            | "flex-direction"
            | "flex-flow"
            | "flex-grow"
            | "flex-shrink"
            | "flex-wrap"
            | "order"
            | "justify-content"
            | "align-content"
            | "align-items"
            | "align-self"
            | "transform"
            | "user-select"
            | "border-top-left-radius"
            | "border-top-right-radius"
            | "border-bottom-right-radius"
            | "border-bottom-left-radius"
            | "columns"
            | "column-count"
            | "column-width"
            | "column-gap"
            | "column-rule"
            | "column-rule-width"
            | "column-rule-style"
            | "column-rule-color"),
        ) => plain.to_owned(),
        _ => name,
    };
    let values: Vec<(&Value, &[Value])> = siblings(&declaration.value)
        .filter(|(v, _)| !v.is_whitespace())
        .collect();
    let dropped = || Dropped::of_value(&name, declaration);
    let property = match &*physical(&name) {
        "display" => Property::Display,
        "color" => Property::Color,
        "font-family" => Property::FontFamily,
        "font-size" => Property::FontSize,
        "margin-top" => Property::MarginTop,
        "margin-right" => Property::MarginRight,
        "margin-bottom" => Property::MarginBottom,
        "margin-left" => Property::MarginLeft,
        "content" => Property::Content,
        "width" => Property::Width,
        "height" => Property::Height,
        "min-width" => Property::MinWidth,
        "max-width" => Property::MaxWidth,
        "min-height" => Property::MinHeight,
        "max-height" => Property::MaxHeight,
        "padding-top" => Property::PaddingTop,
        "padding-right" => Property::PaddingRight,
        "padding-bottom" => Property::PaddingBottom,
        "padding-left" => Property::PaddingLeft,
        "border-top-width" => Property::BorderTopWidth,
        "border-right-width" => Property::BorderRightWidth,
        "border-bottom-width" => Property::BorderBottomWidth,
        "border-left-width" => Property::BorderLeftWidth,
        "border-top-style" => Property::BorderTopStyle,
        "border-right-style" => Property::BorderRightStyle,
        "border-bottom-style" => Property::BorderBottomStyle,
        "border-left-style" => Property::BorderLeftStyle,
        "border-top-color" => Property::BorderTopColor,
        "border-right-color" => Property::BorderRightColor,
        "border-bottom-color" => Property::BorderBottomColor,
        "border-left-color" => Property::BorderLeftColor,
        "border-top-left-radius" => Property::BorderTopLeftRadius,
        "border-top-right-radius" => Property::BorderTopRightRadius,
        "border-bottom-right-radius" => Property::BorderBottomRightRadius,
        "border-bottom-left-radius" => Property::BorderBottomLeftRadius,
        "box-sizing" => Property::BoxSizing,
        "background-color" => Property::BackgroundColor,
        "background-image" => Property::BackgroundImage,
        "background-repeat" => Property::BackgroundRepeat,
        "background-position" => Property::BackgroundPosition,
        "background-attachment" => Property::BackgroundAttachment,
        "font-weight" => Property::FontWeight,
        "font-style" => Property::FontStyle,
        "line-height" => Property::LineHeight,
        "text-align" => Property::TextAlign,
        "text-indent" => Property::TextIndent,
        "letter-spacing" => Property::LetterSpacing,
        "word-spacing" => Property::WordSpacing,
        "text-transform" => Property::TextTransform,
        "text-decoration-line" => Property::TextDecorationLine,
        "text-decoration-color" => Property::TextDecorationColor,
        "white-space" => Property::WhiteSpace,
        "word-break" => Property::WordBreak,
        "overflow-wrap" | "word-wrap" => Property::OverflowWrap,
        "vertical-align" => Property::VerticalAlign,
        "position" => Property::Position,
        "top" => Property::Top,
        "right" => Property::Right,
        "bottom" => Property::Bottom,
        "left" => Property::Left,
        "z-index" => Property::ZIndex,
        "scroll-margin-top" => Property::ScrollMarginTop,
        "float" => Property::Float,
        "clear" => Property::Clear,
        "opacity" => Property::Opacity,
        "transform" => Property::Transform,
        "-webkit-box-orient" => Property::BoxOrient,
        "-webkit-line-clamp" => Property::LineClamp,
        "visibility" => Property::Visibility,
        "user-select" => Property::UserSelect,
        "overflow-x" => Property::OverflowX,
        "overflow-y" => Property::OverflowY,
        "list-style-type" => Property::ListStyleType,
        "list-style-position" => Property::ListStylePosition,
        "quotes" => Property::Quotes,
        "counter-reset" => Property::CounterReset,
        "counter-increment" => Property::CounterIncrement,
        "flex-direction" => Property::FlexDirection,
        "flex-wrap" => Property::FlexWrap,
        "flex-grow" => Property::FlexGrow,
        "flex-shrink" => Property::FlexShrink,
        "flex-basis" => Property::FlexBasis,
        "order" => Property::Order,
        "justify-content" => Property::JustifyContent,
        "align-content" => Property::AlignContent,
        "align-items" => Property::AlignItems,
        "align-self" => Property::AlignSelf,
        "row-gap" | "grid-row-gap" => Property::RowGap,
        "column-gap" | "grid-column-gap" => Property::ColumnGap,
        "justify-items" => Property::JustifyItems,
        "justify-self" => Property::JustifySelf,
        "grid-template-columns" => Property::GridTemplateColumns,
        "grid-template-rows" => Property::GridTemplateRows,
        "grid-template-areas" => Property::GridTemplateAreas,
        "grid-auto-columns" => Property::GridAutoColumns,
        "grid-auto-rows" => Property::GridAutoRows,
        "grid-auto-flow" => Property::GridAutoFlow,
        "grid-row-start" => Property::GridRowStart,
        "grid-row-end" => Property::GridRowEnd,
        "grid-column-start" => Property::GridColumnStart,
        "grid-column-end" => Property::GridColumnEnd,
        "border-collapse" => Property::BorderCollapse,
        "border-spacing" => Property::BorderSpacing,
        "caption-side" => Property::CaptionSide,
        "empty-cells" => Property::EmptyCells,
        "table-layout" => Property::TableLayout,
        "column-count" => Property::ColumnCount,
        "column-width" => Property::ColumnWidth,
        "column-fill" => Property::ColumnFill,
        "column-rule-width" => Property::ColumnRuleWidth,
        "column-rule-style" => Property::ColumnRuleStyle,
        "column-rule-color" => Property::ColumnRuleColor,
        "break-before" | "page-break-before" | "-webkit-column-break-before" => {
            Property::BreakBefore
        }
        "break-after" | "page-break-after" | "-webkit-column-break-after" => Property::BreakAfter,
        "break-inside" | "page-break-inside" | "-webkit-column-break-inside" => {
            Property::BreakInside
        }
        "orphans" => Property::Orphans,
        "widows" => Property::Widows,
        // Pictures for markers are not supported, so there is nothing to set.
        "list-style-image"
            if global_keyword(&values).is_some()
                || single(&values).is_some_and(|v| keyword(v) == "none") =>
        {
            return Ok(Vec::new());
        }
        "list-style-image" => return Err(dropped()),
        "list-style"
        | "font"
        | "text-decoration"
        | "margin"
        | "padding"
        | "border-width"
        | "border-style"
        | "border-color"
        | "border"
        | "border-top"
        | "border-right"
        | "border-bottom"
        | "border-left"
        | "background"
        | "flex"
        | "flex-flow"
        | "overflow"
        | "gap"
        | "grid-gap"
        | "place-content"
        | "place-items"
        | "place-self"
        | "grid"
        | "grid-area"
        | "grid-row"
        | "grid-column"
        | "grid-template"
        | "inset"
        | "scroll-margin"
        | "scroll-margin-block"
        | "border-block"
        | "border-inline"
        | "border-radius"
        | "columns"
        | "column-rule"
        | "-webkit-border-radius" => {
            let name = physical(&name);
            return shorthand(&name, &declaration.value, image).ok_or_else(dropped);
        }
        pair if logical_pair(pair).is_some() => {
            return shorthand(pair, &declaration.value, image).ok_or_else(dropped);
        }
        _ => return Err(Dropped::Property(name)),
    };
    if let Some(keyword) = global_keyword(&values) {
        return Ok(vec![(property, keyword)]);
    }
    let value = match property {
        Property::Display => display(&values),
        Property::Color => color::parse(&declaration.value).map(Declared::Color),
        Property::FontFamily => font_family(&values),
        Property::FontSize => font_size(&values),
        Property::MarginTop
        | Property::MarginRight
        | Property::MarginBottom
        | Property::MarginLeft
        | Property::Top
        | Property::Right
        | Property::Bottom
        | Property::Left => one(&values).and_then(length_or_auto).map(Declared::Margin),
        Property::Content => content(&values),
        Property::Width | Property::Height | Property::MinWidth | Property::MinHeight => {
            one(&values).and_then(|v| size(v, "auto"))
        }
        Property::MaxWidth | Property::MaxHeight => one(&values).and_then(|v| size(v, "none")),
        Property::PaddingTop
        | Property::PaddingRight
        | Property::PaddingBottom
        | Property::PaddingLeft => items(&declaration.value)
            .first()
            .filter(|_| values.len() == 1)
            .and_then(|v| padding(v)),
        Property::BorderTopWidth
        | Property::BorderRightWidth
        | Property::BorderBottomWidth
        | Property::BorderLeftWidth
        | Property::ColumnRuleWidth => items(&declaration.value)
            .first()
            .filter(|_| values.len() == 1)
            .and_then(|v| border_width(v)),
        Property::BorderTopStyle
        | Property::BorderRightStyle
        | Property::BorderBottomStyle
        | Property::BorderLeftStyle
        | Property::ColumnRuleStyle => items(&declaration.value)
            .first()
            .filter(|_| values.len() == 1)
            .and_then(|v| border_style(v)),
        Property::BorderTopColor
        | Property::BorderRightColor
        | Property::BorderBottomColor
        | Property::BorderLeftColor
        | Property::ColumnRuleColor
        | Property::TextDecorationColor
        | Property::BackgroundColor => color::parse(&declaration.value).map(Declared::Color),
        Property::BorderTopLeftRadius
        | Property::BorderTopRightRadius
        | Property::BorderBottomRightRadius
        | Property::BorderBottomLeftRadius => radius(&values),
        Property::BackgroundImage => items(&declaration.value)
            .first()
            .filter(|_| values.len() == 1)
            .and_then(|v| background_image(v, image)),
        Property::BackgroundRepeat => single(&values).and_then(background_repeat),
        Property::BackgroundPosition => background_position(&items(&declaration.value)),
        Property::BackgroundAttachment => single(&values).and_then(background_fixed),
        Property::BoxSizing => {
            single(&values).and_then(|v| match ident(v)?.to_ascii_lowercase().as_str() {
                "content-box" => Some(Declared::BoxSizing(BoxSizing::ContentBox)),
                "border-box" => Some(Declared::BoxSizing(BoxSizing::BorderBox)),
                _ => None,
            })
        }
        Property::FontWeight => one(&values).and_then(font_weight),
        Property::FontStyle => single(&values).and_then(font_style),
        Property::LineHeight => one(&values).and_then(line_height),
        Property::TextAlign => single(&values).and_then(text_align),
        Property::TextIndent => one(&values).and_then(length).map(Declared::Length),
        Property::LetterSpacing | Property::WordSpacing => one(&values).and_then(spacing),
        Property::TextTransform => single(&values).and_then(text_transform),
        Property::TextDecorationLine => decoration(&items(&declaration.value))
            .filter(|read| read.only_lines)
            .map(|read| Declared::DecorationLines(read.lines)),
        Property::WhiteSpace => single(&values).and_then(white_space),
        Property::WordBreak => single(&values).and_then(word_break),
        Property::OverflowWrap => single(&values).and_then(overflow_wrap),
        Property::VerticalAlign => one(&values).and_then(vertical_align),
        Property::Position => single(&values).and_then(position),
        Property::ZIndex => one(&values).and_then(z_index),
        Property::ScrollMarginTop => one(&values).and_then(scroll_margin),
        Property::Float => single(&values).and_then(float),
        Property::Clear => single(&values).and_then(clear),
        Property::Opacity => one(&values).and_then(opacity),
        Property::Transform => transform::read(&values),
        Property::BoxOrient => single(&values).and_then(box_orient),
        Property::LineClamp => one(&values).and_then(line_clamp),
        Property::Visibility => single(&values).and_then(visibility),
        Property::UserSelect => single(&values).and_then(user_select),
        Property::OverflowX | Property::OverflowY => {
            single(&values).and_then(overflow).map(Declared::Overflow)
        }
        Property::ListStyleType => single(&values)
            .and_then(list_style)
            .map(Declared::ListStyle),
        Property::ListStylePosition => single(&values).and_then(marker_inside),
        Property::Quotes => quotes(&values),
        Property::CounterReset => counter_list(&values, 0),
        Property::CounterIncrement => counter_list(&values, 1),
        Property::FlexDirection => single(&values).and_then(flex_direction),
        Property::FlexWrap => single(&values).and_then(flex_wrap),
        Property::FlexGrow | Property::FlexShrink => {
            one(&values).and_then(factor).map(Declared::Factor)
        }
        Property::FlexBasis => one(&values).and_then(flex_basis),
        Property::Order => one(&values).and_then(integer).map(Declared::Order),
        Property::JustifyContent
        | Property::AlignContent
        | Property::AlignItems
        | Property::AlignSelf
        | Property::JustifyItems
        | Property::JustifySelf => alignment(property, &values).map(Declared::Align),
        Property::GridTemplateColumns
        | Property::GridTemplateRows
        | Property::GridTemplateAreas
        | Property::GridAutoColumns
        | Property::GridAutoRows
        | Property::GridAutoFlow
        | Property::GridRowStart
        | Property::GridRowEnd
        | Property::GridColumnStart
        | Property::GridColumnEnd => grid::read(property, &declaration.value),
        Property::RowGap | Property::ColumnGap => one(&values).and_then(gap),
        Property::BorderSpacing => border_spacing(&values),
        Property::BorderCollapse
        | Property::CaptionSide
        | Property::EmptyCells
        | Property::TableLayout => single(&values).and_then(|v| of_table(property, &keyword(v))),
        Property::ColumnCount
        | Property::ColumnWidth
        | Property::ColumnFill
        | Property::BreakBefore
        | Property::BreakAfter
        | Property::BreakInside
        | Property::Orphans
        | Property::Widows => columns::read(property, &name, &values),
    };
    value.map(|v| vec![(property, v)]).ok_or_else(dropped)
}

/// The only value with what is in it.
fn one<'v>(values: &[Sibling<'v>]) -> Option<Sibling<'v>> {
    match values {
        [only] => Some(*only),
        _ => None,
    }
}

fn single<'v>(values: &[(&'v Value, &[Value])]) -> Option<&'v Value> {
    match values {
        [(only, _)] => Some(only),
        _ => None,
    }
}

/// Each value at the list's own level, with its contents, whitespace left
/// out: what one colour or length is read from.
fn items(values: &[Value]) -> Vec<&[Value]> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(value) = values.get(at) {
        let end = (at + value.span()).min(values.len());
        if !value.is_whitespace() {
            out.push(&values[at..end]);
        }
        at = end;
    }
    out
}

/// A length or percentage where none may be negative: one that is worked out is cut to
/// 0, and any other is not valid.
pub fn length_from_zero(item: Sibling<'_>) -> Option<Length> {
    let least = |n: f32| {
        if math::is_math(item.0) {
            Some(n.max(0.0))
        } else {
            (n >= 0.0).then_some(n)
        }
    };
    Some(match length(item)? {
        Length::Px(n) => Length::Px(least(n)?),
        Length::Relative(n, unit) => Length::Relative(least(n)?, unit),
        Length::Percent(n) => Length::Percent(least(n)?),
        Length::Math(math) => Length::Math(Arc::new(Arc::unwrap_or_clone(math).not_negative())),
    })
}

/// `width`, `height` and their limits: a length or percentage that is not
/// negative, or the keyword that means "no size given".
fn size(item: Sibling<'_>, keyword: &str) -> Option<Declared> {
    if ident(item.0).is_some_and(|word| word.eq_ignore_ascii_case(keyword)) {
        return Some(Declared::Size(if keyword == "none" {
            SizeValue::None
        } else {
            SizeValue::Auto
        }));
    }
    Some(Declared::Size(SizeValue::Length(length_from_zero(item)?)))
}

/// The value's keyword in lower case, or nothing.
pub fn keyword(value: &Value) -> String {
    ident(value)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

/// A number from `least` to `most`: one that is worked out is cut to them, and any other
/// past them is not valid.
fn number((value, inner): Sibling<'_>, least: f32, most: f32) -> Option<f32> {
    match value {
        Value::Token(Token::Number(n)) => finite(n.value).filter(|n| (least..=most).contains(n)),
        _ => match math::read(value, inner)? {
            Read::Number(n) => Some(cut(n).clamp(least, most)),
            _ => None,
        },
    }
}

fn font_weight(item: Sibling<'_>) -> Option<Declared> {
    Some(Declared::FontWeight(match keyword(item.0).as_str() {
        "normal" => FontWeight::Number(400),
        "bold" => FontWeight::Number(700),
        "bolder" => FontWeight::Bolder,
        "lighter" => FontWeight::Lighter,
        _ => FontWeight::Number(number(item, 1.0, 1000.0)?.round() as u16),
    }))
}

fn font_style(value: &Value) -> Option<Declared> {
    let italic = match keyword(value).as_str() {
        "normal" => false,
        "italic" | "oblique" => true,
        _ => return None,
    };
    Some(Declared::FontStyle { italic })
}

fn line_height(item: Sibling<'_>) -> Option<Declared> {
    Some(Declared::LineHeight(if keyword(item.0) == "normal" {
        LineHeightValue::Normal
    } else if let Some(n) = factor(item) {
        LineHeightValue::Number(n)
    } else {
        LineHeightValue::Length(length_from_zero(item)?)
    }))
}

/// `end` is the right side of left-to-right text, the only direction the engine
/// draws.
fn text_align(value: &Value) -> Option<Declared> {
    Some(Declared::TextAlign(match keyword(value).as_str() {
        "start" => TextAlign::Start,
        "left" => TextAlign::Left,
        "right" | "end" => TextAlign::Right,
        "center" => TextAlign::Center,
        "justify" => TextAlign::Justify,
        // Other browsers have these too, and pages use them.
        "-webkit-left" => TextAlign::BlocksLeft,
        "-webkit-right" => TextAlign::BlocksRight,
        "-webkit-center" => TextAlign::BlocksCenter,
        _ => return None,
    }))
}

/// `letter-spacing` and `word-spacing`: `normal` adds nothing.
fn spacing(item: Sibling<'_>) -> Option<Declared> {
    if keyword(item.0) == "normal" {
        return Some(Declared::Length(Length::Px(0.0)));
    }
    let length = length(item)?;
    (!length.has_percentage()).then_some(Declared::Length(length))
}

fn text_transform(value: &Value) -> Option<Declared> {
    Some(Declared::TextTransform(match keyword(value).as_str() {
        "none" => TextTransform::None,
        "capitalize" => TextTransform::Capitalize,
        "uppercase" => TextTransform::Uppercase,
        "lowercase" => TextTransform::Lowercase,
        _ => return None,
    }))
}

fn word_break(value: &Value) -> Option<Declared> {
    Some(Declared::WordBreak(match keyword(value).as_str() {
        "normal" => WordBreak::Normal,
        "break-all" => WordBreak::BreakAll,
        "keep-all" => WordBreak::KeepAll,
        "break-word" => WordBreak::BreakWord,
        _ => return None,
    }))
}

fn overflow_wrap(value: &Value) -> Option<Declared> {
    Some(Declared::OverflowWrap(match keyword(value).as_str() {
        "normal" => OverflowWrap::Normal,
        "break-word" => OverflowWrap::BreakWord,
        "anywhere" => OverflowWrap::Anywhere,
        _ => return None,
    }))
}

fn white_space(value: &Value) -> Option<Declared> {
    Some(Declared::WhiteSpace(match keyword(value).as_str() {
        "normal" => WhiteSpace::Normal,
        "pre" => WhiteSpace::Pre,
        "nowrap" => WhiteSpace::NoWrap,
        "pre-wrap" => WhiteSpace::PreWrap,
        "pre-line" => WhiteSpace::PreLine,
        "break-spaces" => WhiteSpace::BreakSpaces,
        _ => return None,
    }))
}

fn vertical_align(item: Sibling<'_>) -> Option<Declared> {
    let keyword = match keyword(item.0).as_str() {
        "baseline" => AlignKeyword::Baseline,
        "sub" => AlignKeyword::Sub,
        "super" => AlignKeyword::Super,
        "top" => AlignKeyword::Top,
        "text-top" => AlignKeyword::TextTop,
        "middle" => AlignKeyword::Middle,
        "bottom" => AlignKeyword::Bottom,
        "text-bottom" => AlignKeyword::TextBottom,
        _ => {
            let by = VerticalAlignValue::Length(length(item)?);
            return Some(Declared::VerticalAlign(by));
        }
    };
    Some(Declared::VerticalAlign(VerticalAlignValue::Keyword(
        keyword,
    )))
}

fn position(value: &Value) -> Option<Declared> {
    Some(Declared::Position(match keyword(value).as_str() {
        "static" => Position::Static,
        "relative" => Position::Relative,
        "absolute" => Position::Absolute,
        "fixed" => Position::Fixed,
        "sticky" | "-webkit-sticky" => Position::Sticky,
        _ => return None,
    }))
}

/// `auto` or a whole number; one too large to keep is cut to the largest.
fn z_index(item: Sibling<'_>) -> Option<Declared> {
    if keyword(item.0) == "auto" {
        return Some(Declared::ZIndex(None));
    }
    integer(item).map(|index| Declared::ZIndex(Some(index)))
}

/// A whole number; one too large to keep is cut to the largest, and one that is worked
/// out is rounded.
pub fn integer((value, inner): Sibling<'_>) -> Option<i32> {
    match value {
        Value::Token(Token::Number(n)) if n.integer => Some(n.value as i32),
        _ => match math::read(value, inner)? {
            Read::Number(n) => Some((n + 0.5).floor() as i32),
            _ => None,
        },
    }
}

fn box_orient(value: &Value) -> Option<Declared> {
    let vertical = match keyword(value).as_str() {
        "horizontal" | "inline-axis" => false,
        "vertical" | "block-axis" => true,
        _ => return None,
    };
    Some(Declared::BoxOrient { vertical })
}

fn line_clamp(value: Sibling<'_>) -> Option<Declared> {
    if keyword(value.0) == "none" {
        return Some(Declared::LineClamp(None));
    }
    let lines = u32::try_from(integer(value)?).ok()?;
    (lines > 0).then_some(Declared::LineClamp(Some(lines)))
}

fn flex_direction(value: &Value) -> Option<Declared> {
    let (column, reverse) = match keyword(value).as_str() {
        "row" => (false, false),
        "row-reverse" => (false, true),
        "column" => (true, false),
        "column-reverse" => (true, true),
        _ => return None,
    };
    Some(Declared::FlexDirection(FlexDirection { column, reverse }))
}

fn flex_wrap(value: &Value) -> Option<Declared> {
    let (wraps, reverse) = match keyword(value).as_str() {
        "nowrap" => (false, false),
        "wrap" => (true, false),
        "wrap-reverse" => (true, true),
        _ => return None,
    };
    Some(Declared::FlexWrap(FlexWrap { wraps, reverse }))
}

/// `flex-grow`, `flex-shrink` or a number of `fr`.
pub fn factor(item: Sibling<'_>) -> Option<f32> {
    number(item, 0.0, f32::MAX)
}

fn flex_basis(item: Sibling<'_>) -> Option<Declared> {
    Some(Declared::FlexBasis(match keyword(item.0).as_str() {
        "content" => FlexBasisValue::Content,
        "auto" => FlexBasisValue::Size(LengthOrAuto::Auto),
        _ => FlexBasisValue::Size(LengthOrAuto::Length(length_from_zero(item)?)),
    }))
}

/// `flex`: `none`, or how much an item grows and shrinks and its basis, in either
/// order, each left out or not.
fn flex(values: &[Sibling<'_>]) -> Option<Vec<(Property, Declared)>> {
    let auto = FlexBasisValue::Size(LengthOrAuto::Auto);
    let all = |grow: f32, shrink: f32, basis: Declared| {
        let factors = [grow, shrink].map(Declared::Factor);
        let [grow, shrink] = factors;
        Some(FLEX.into_iter().zip([grow, shrink, basis]).collect())
    };
    if single(values).is_some_and(|v| keyword(v) == "none") {
        return all(0.0, 0.0, Declared::FlexBasis(auto));
    }
    let (factors, basis) = match values {
        [] => return None,
        // A number is a factor, also a zero that could be a length, unless two
        // factors come before it.
        [first, rest @ ..] if factor(*first).is_none() => (rest, Some(flex_basis(*first)?)),
        [rest @ .., last] if rest.len() == 2 || factor(*last).is_none() => {
            (rest, Some(flex_basis(*last)?))
        }
        factors => (factors, None),
    };
    let factors: Vec<f32> = factors.iter().map(|v| factor(*v)).collect::<Option<_>>()?;
    let zero = FlexBasisValue::Size(LengthOrAuto::Length(Length::Percent(0.0)));
    match factors.as_slice() {
        [] => all(1.0, 1.0, basis?),
        [grow] => all(*grow, 1.0, basis.unwrap_or(Declared::FlexBasis(zero))),
        [grow, shrink] => all(*grow, *shrink, basis.unwrap_or(Declared::FlexBasis(zero))),
        _ => None,
    }
}

/// `flex-flow`: a direction and whether items wrap, in either order.
fn flex_flow(values: &[Sibling<'_>]) -> Option<Vec<(Property, Declared)>> {
    let (mut direction, mut wrap) = (None, None);
    for (value, _) in values {
        match (flex_direction(value), flex_wrap(value)) {
            (Some(read), _) if direction.is_none() => direction = Some(read),
            (_, Some(read)) if wrap.is_none() => wrap = Some(read),
            _ => return None,
        }
    }
    if values.is_empty() {
        return None;
    }
    let direction = direction.unwrap_or(Declared::FlexDirection(FlexDirection::default()));
    let wrap = wrap.unwrap_or(Declared::FlexWrap(FlexWrap::default()));
    Some(FLEX_FLOW.into_iter().zip([direction, wrap]).collect())
}

fn scroll_margin(item: Sibling<'_>) -> Option<Declared> {
    let length = length(item)?;
    (!matches!(length, Length::Percent(_)))
        .then_some(Declared::Margin(LengthOrAuto::Length(length)))
}

/// `scroll-margin` and `scroll-margin-block`: only the top one counts here, but all have to
/// be right.
fn scroll_margins(name: &str, values: &[Value]) -> Option<Vec<(Property, Declared)>> {
    let most = if name.ends_with("-block") { 2 } else { 4 };
    let values = siblings(values).filter(|(value, _)| !value.is_whitespace());
    let read: Vec<Declared> = values.map(scroll_margin).collect::<Option<_>>()?;
    let top = read.first().filter(|_| read.len() <= most)?;
    Some(vec![(Property::ScrollMarginTop, top.clone())])
}

/// `normal` is no gap between flex or grid items.
fn gap(item: Sibling<'_>) -> Option<Declared> {
    if keyword(item.0) == "normal" {
        return Some(Declared::Margin(LengthOrAuto::Auto));
    }
    Some(Declared::Margin(LengthOrAuto::Length(length_from_zero(
        item,
    )?)))
}

/// Reads one of the alignment properties by its own list of keywords.
fn alignment(property: Property, values: &[Sibling<'_>]) -> Option<Alignment> {
    let words: Vec<String> = values.iter().map(|(value, _)| keyword(value)).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let content = matches!(property, Property::JustifyContent | Property::AlignContent);
    let across = matches!(
        property,
        Property::JustifyContent | Property::JustifyItems | Property::JustifySelf
    );
    let position = |word: &str| {
        Some(match word {
            "center" => Align::Center,
            "start" => Align::Start,
            "end" => Align::End,
            // Text goes from left to right in every box.
            "self-start" if !content => Align::Start,
            "self-end" if !content => Align::End,
            "flex-start" => Align::FlexStart,
            "flex-end" => Align::FlexEnd,
            "left" if across => Align::Left,
            "right" if across => Align::Right,
            _ => return None,
        })
    };
    let at = match words.as_slice() {
        ["safe", word] => {
            return Some(Alignment {
                safe: true,
                ..Alignment::at(position(word)?)
            });
        }
        ["unsafe", word] => {
            return Some(Alignment {
                is_unsafe: true,
                ..Alignment::at(position(word)?)
            });
        }
        ["baseline"] | ["first", "baseline"] | ["baseline", "first"]
            if property != Property::JustifyContent =>
        {
            Align::Baseline
        }
        ["last", "baseline"] | ["baseline", "last"] if property != Property::JustifyContent => {
            Align::LastBaseline
        }
        ["auto"] if matches!(property, Property::AlignSelf | Property::JustifySelf) => Align::Auto,
        ["legacy"] if property == Property::JustifyItems => Align::Normal,
        ["legacy", word @ ("left" | "right" | "center")]
        | [word @ ("left" | "right" | "center"), "legacy"]
            if property == Property::JustifyItems =>
        {
            position(word)?
        }
        ["normal"] => Align::Normal,
        ["stretch"] => Align::Stretch,
        ["space-between"] if content => Align::SpaceBetween,
        ["space-around"] if content => Align::SpaceAround,
        ["space-evenly"] if content => Align::SpaceEvenly,
        [word] => position(word)?,
        _ => return None,
    };
    Some(Alignment::at(at))
}

/// `place-content`: `align-content` and then `justify-content`, which is the same
/// when it is left out.
fn place_content(values: &[Sibling<'_>]) -> Option<Vec<(Property, Declared)>> {
    let (align, justify) = (Property::AlignContent, Property::JustifyContent);
    let both = |first: Alignment, second: Alignment| {
        Some(vec![
            (align, Declared::Align(first)),
            (justify, Declared::Align(second)),
        ])
    };
    if let Some(first) = alignment(align, values) {
        let baseline = matches!(first.at, Align::Baseline | Align::LastBaseline);
        let start = Alignment::at(Align::Start);
        return both(first, if baseline { start } else { first });
    }
    (1..values.len()).find_map(|at| {
        let (first, second) = values.split_at(at);
        both(alignment(align, first)?, alignment(justify, second)?)
    })
}

/// `place-items` and `place-self`: the alignment down and then the one across, which is
/// the same when it is left out.
fn place_item(
    [down, across]: [Property; 2],
    values: &[Sibling<'_>],
) -> Option<Vec<(Property, Declared)>> {
    let both = |first: Alignment, second: Alignment| {
        Some(vec![
            (down, Declared::Align(first)),
            (across, Declared::Align(second)),
        ])
    };
    if let Some(first) = alignment(down, values) {
        return both(first, first);
    }
    (1..values.len()).find_map(|at| {
        let (first, second) = values.split_at(at);
        both(alignment(down, first)?, alignment(across, second)?)
    })
}

fn float(value: &Value) -> Option<Declared> {
    Some(Declared::Float(match keyword(value).as_str() {
        "none" => Float::None,
        "left" | "inline-start" => Float::Left,
        "right" | "inline-end" => Float::Right,
        _ => return None,
    }))
}

fn clear(value: &Value) -> Option<Declared> {
    let (left, right) = match keyword(value).as_str() {
        "none" => (false, false),
        "left" | "inline-start" => (true, false),
        "right" | "inline-end" => (false, true),
        "both" => (true, true),
        _ => return None,
    };
    Some(Declared::Clear(Clear { left, right }))
}

/// A number or a percentage; one outside 0 to 1 is cut to it.
fn opacity(item: Sibling<'_>) -> Option<Declared> {
    let n = match (item.0, math::read(item.0, item.1)) {
        (Value::Token(Token::Percentage(n)), _) => finite(n.value)? / 100.0,
        (_, Some(Read::Percentage(n))) => cut(n) / 100.0,
        _ => number(item, f32::MIN, f32::MAX)?,
    };
    Some(Declared::Opacity(n.clamp(0.0, 1.0)))
}

/// `collapse` is `hidden` for everything but the rows and columns of tables.
fn visibility(value: &Value) -> Option<Declared> {
    let (visible, collapses) = match keyword(value).as_str() {
        "visible" => (true, false),
        "hidden" => (false, false),
        "collapse" => (false, true),
        _ => return None,
    };
    Some(Declared::Visibility { visible, collapses })
}

/// `all`, which marks an element as a whole, is not supported.
fn user_select(value: &Value) -> Option<Declared> {
    Some(Declared::UserSelect(match keyword(value).as_str() {
        "auto" => None,
        "text" => Some(true),
        "none" => Some(false),
        _ => return None,
    }))
}

/// How far one corner goes: both ways, or across and then down.
fn radius(values: &[Sibling<'_>]) -> Option<Declared> {
    let (across, down) = match values {
        [both] => (*both, *both),
        [across, down] => (*across, *down),
        _ => return None,
    };
    let [across, down] = [across, down].map(length_from_zero);
    Some(Declared::Radius([across?, down?]))
}

/// `border-radius`: one to four corners across and, after a `/`, down. The old name has
/// one corner across and down without it.
fn border_radius(values: &[Sibling<'_>], old: bool) -> Option<Vec<(Property, Declared)>> {
    let four = |values: &[Sibling<'_>]| {
        let read = |value: &Sibling<'_>| length_from_zero(*value);
        let read: Vec<Length> = values.iter().map(read).collect::<Option<_>>()?;
        let at = match read.len() {
            1 => [0; 4],
            2 => [0, 1, 0, 1],
            3 => [0, 1, 2, 1],
            4 => [0, 1, 2, 3],
            _ => return None,
        };
        Some(at.map(|at| read[at].clone()))
    };
    let slash = values
        .iter()
        .position(|(v, _)| matches!(v, Value::Token(Token::Delim('/'))));
    let (across, down) = match (slash, values) {
        (Some(at), _) => (four(&values[..at])?, four(&values[at + 1..])?),
        (None, [across, down]) if old => (four(&[*across])?, four(&[*down])?),
        _ => (four(values)?, four(values)?),
    };
    let corners = across.into_iter().zip(down);
    let corners = corners.map(|(across, down)| Declared::Radius([across, down]));
    Some(RADII.into_iter().zip(corners).collect())
}

/// `border-spacing`: across and down, or one length for both.
fn border_spacing(values: &[Sibling<'_>]) -> Option<Declared> {
    let read = |item: Sibling<'_>| length_from_zero(item).filter(|length| !length.has_percentage());
    let (across, down) = match values {
        [both] => (*both, *both),
        [across, down] => (*across, *down),
        _ => return None,
    };
    Some(Declared::BorderSpacing([read(across)?, read(down)?]))
}

/// The other properties of tables, which are a keyword each.
fn of_table(property: Property, keyword: &str) -> Option<Declared> {
    Some(match (property, keyword) {
        (Property::BorderCollapse, "separate") => Declared::BorderCollapse(false),
        (Property::BorderCollapse, "collapse") => Declared::BorderCollapse(true),
        (Property::CaptionSide, "top") => Declared::CaptionSide { bottom: false },
        (Property::CaptionSide, "bottom") => Declared::CaptionSide { bottom: true },
        (Property::EmptyCells, "show") => Declared::EmptyCells { hidden: false },
        (Property::EmptyCells, "hide") => Declared::EmptyCells { hidden: true },
        (Property::TableLayout, "auto") => Declared::TableLayout { fixed: false },
        (Property::TableLayout, "fixed") => Declared::TableLayout { fixed: true },
        _ => return None,
    })
}

fn overflow(value: &Value) -> Option<Overflow> {
    Some(match keyword(value).as_str() {
        "visible" => Overflow::Visible,
        "hidden" => Overflow::Hidden,
        "clip" => Overflow::Clip,
        "scroll" => Overflow::Scroll,
        // The second is an old name for it.
        "auto" | "overlay" => Overflow::Auto,
        _ => return None,
    })
}

fn list_style(value: &Value) -> Option<ListStyle> {
    Some(match keyword(value).as_str() {
        "none" => ListStyle::None,
        "disc" => ListStyle::Disc,
        "circle" => ListStyle::Circle,
        "square" => ListStyle::Square,
        "decimal" => ListStyle::Decimal,
        "decimal-leading-zero" => ListStyle::DecimalLeadingZero,
        "lower-roman" => ListStyle::LowerRoman,
        "upper-roman" => ListStyle::UpperRoman,
        "lower-greek" => ListStyle::LowerGreek,
        "lower-latin" | "lower-alpha" => ListStyle::LowerLatin,
        "upper-latin" | "upper-alpha" => ListStyle::UpperLatin,
        "armenian" => ListStyle::Armenian,
        "georgian" => ListStyle::Georgian,
        _ => return None,
    })
}

fn marker_inside(value: &Value) -> Option<Declared> {
    Some(Declared::MarkerInside(match keyword(value).as_str() {
        "inside" => true,
        "outside" => false,
        _ => return None,
    }))
}

/// `list-style`: a type, a position and `none` for the picture, in any order.
/// A `none` is the picture's when the type is given, and otherwise both.
fn list_style_shorthand(values: &[Value]) -> Option<Vec<(Property, Declared)>> {
    let (mut kind, mut inside, mut nones) = (None, None, 0);
    let found = items(values);
    for item in &found {
        let value = item.first()?;
        match (list_style(value), marker_inside(value)) {
            (Some(ListStyle::None), _) => nones += 1,
            (Some(read), _) if kind.is_none() => kind = Some(read),
            (_, Some(read)) if inside.is_none() => inside = Some(read),
            _ => return None,
        }
    }
    if found.is_empty() || nones + usize::from(kind.is_some()) > 2 {
        return None;
    }
    let left_out = if nones > 0 {
        ListStyle::None
    } else {
        ListStyle::Disc
    };
    Some(vec![
        (
            Property::ListStyleType,
            Declared::ListStyle(kind.unwrap_or(left_out)),
        ),
        (
            Property::ListStylePosition,
            inside.unwrap_or(Declared::MarkerInside(false)),
        ),
    ])
}

fn string(value: &Value) -> Option<Arc<str>> {
    match value {
        Value::Token(Token::String { value, .. }) => Some(value.as_str().into()),
        _ => None,
    }
}

/// `auto`, `none`, or pairs of strings.
fn quotes(values: &[Sibling<'_>]) -> Option<Declared> {
    let pairs = match single(values).map(keyword).as_deref() {
        Some("auto") => return Some(Declared::Quotes(Quotes::Auto)),
        Some("none") => Vec::new(),
        _ => {
            let read = |pair: &[Sibling<'_>]| match pair {
                [(open, _), (close, _)] => Some((string(open)?, string(close)?)),
                _ => None,
            };
            let pairs: Vec<_> = values.chunks(2).map(read).collect::<Option<_>>()?;
            if pairs.is_empty() {
                return None;
            }
            pairs
        }
    };
    Some(Declared::Quotes(Quotes::Pairs(pairs.into())))
}

/// The most counters one `counter-reset` or `counter-increment` may name, and
/// the longest name in bytes: every element the rule matches goes through them.
const MOST_COUNTERS: usize = 100;
const LONGEST_COUNTER_NAME: usize = 256;

/// A counter's name: any identifier that is not a keyword for a whole value.
fn counter_name(value: &Value) -> Option<Arc<str>> {
    let reserved = ["none", "inherit", "initial", "unset", "default"];
    let name = ident(value)?;
    let reserved = reserved.iter().any(|word| name.eq_ignore_ascii_case(word));
    (!reserved && name.len() <= LONGEST_COUNTER_NAME).then(|| name.into())
}

/// `none`, or names, each perhaps with a whole number; without one it is
/// `number`.
fn counter_list(values: &[Sibling<'_>], number: i32) -> Option<Declared> {
    if single(values).is_some_and(|v| keyword(v) == "none") {
        return Some(Declared::Counters(None));
    }
    let mut list: Vec<(Arc<str>, i32)> = Vec::new();
    let mut named = false;
    for item in values {
        if let Some(number) = integer(*item).filter(|_| named) {
            list.last_mut()?.1 = number;
            named = false;
        } else {
            list.push((counter_name(item.0)?, number));
            named = true;
        }
    }
    (1..=MOST_COUNTERS)
        .contains(&list.len())
        .then(|| Declared::Counters(Some(list.into())))
}

/// `text-decoration` as read.
struct Decoration {
    lines: DecorationLines,
    color: color::Color,
    /// Nothing but lines, or `none`, was written.
    only_lines: bool,
}

/// `none` or lines, a colour and `solid`, in any order, each at most once.
/// Other styles are not drawn, so a value with one is dropped.
fn decoration(items: &[&[Value]]) -> Option<Decoration> {
    let mut read = Decoration {
        lines: DecorationLines::default(),
        color: color::Color::CurrentColor,
        only_lines: true,
    };
    let (mut none, mut solid, mut coloured) = (false, false, false);
    for item in items {
        let seen = match keyword(item.first()?).as_str() {
            "none" => &mut none,
            "underline" => &mut read.lines.underline,
            "overline" => &mut read.lines.overline,
            "line-through" => &mut read.lines.through,
            "solid" => {
                read.only_lines = false;
                &mut solid
            }
            _ => {
                read.color = color::parse(item)?;
                read.only_lines = false;
                &mut coloured
            }
        };
        if std::mem::replace(seen, true) {
            return None;
        }
    }
    (!items.is_empty() && !(none && read.lines.any())).then_some(read)
}

/// `font`: style and weight in any order (each may be left out or `normal`),
/// the size, perhaps with `/` and a line height, and the families. What is
/// left out takes its initial value. System fonts and small capitals are not
/// supported.
fn font(values: &[Value]) -> Option<Vec<(Property, Declared)>> {
    let values: Vec<(&Value, &[Value])> = siblings(values)
        .filter(|(v, _)| !v.is_whitespace())
        .collect();
    let (mut style, mut weight) = (None, None);
    let mut at = 0;
    let size = loop {
        let this = values.get(at..at + 1)?;
        let value = this.first()?.0;
        at += 1;
        if let Some(size) = font_size(this) {
            break size;
        }
        // Style, weight, variant and width.
        if at > 4 {
            return None;
        }
        if keyword(value) == "normal" {
            continue;
        }
        match (font_style(value), font_weight(*this.first()?)) {
            (Some(read), _) if style.is_none() => style = Some(read),
            (_, Some(read)) if weight.is_none() => weight = Some(read),
            _ => return None,
        }
    };
    let mut line = Declared::LineHeight(LineHeightValue::Normal);
    if matches!(values.get(at)?.0, Value::Token(Token::Delim('/'))) {
        line = line_height(*values.get(at + 1)?)?;
        at += 2;
    }
    Some(vec![
        (
            Property::FontStyle,
            style.unwrap_or(Declared::FontStyle { italic: false }),
        ),
        (
            Property::FontWeight,
            weight.unwrap_or(Declared::FontWeight(FontWeight::Number(400))),
        ),
        (Property::FontSize, size),
        (Property::LineHeight, line),
        (Property::FontFamily, font_family(values.get(at..)?)?),
    ])
}

fn padding(item: &[Value]) -> Option<Declared> {
    Some(Declared::Length(length_from_zero(item.split_first()?)?))
}

fn border_width(item: &[Value]) -> Option<Declared> {
    let item = item.split_first()?;
    if let Some(word) = ident(item.0) {
        let px = match word.to_ascii_lowercase().as_str() {
            "thin" => 1.0,
            "medium" => MEDIUM_BORDER,
            "thick" => 5.0,
            _ => return None,
        };
        return Some(Declared::Length(Length::Px(px)));
    }
    let width = length_from_zero(item)?;
    (!width.has_percentage()).then_some(Declared::Length(width))
}

fn border_style(item: &[Value]) -> Option<Declared> {
    Some(Declared::BorderStyle(
        match ident(item.first()?)?.to_ascii_lowercase().as_str() {
            "none" => BorderStyle::None,
            "hidden" => BorderStyle::Hidden,
            "dotted" => BorderStyle::Dotted,
            "dashed" => BorderStyle::Dashed,
            "solid" => BorderStyle::Solid,
            "double" => BorderStyle::Double,
            "groove" => BorderStyle::Groove,
            "ridge" => BorderStyle::Ridge,
            "inset" => BorderStyle::Inset,
            "outset" => BorderStyle::Outset,
            _ => return None,
        },
    ))
}

fn border_color(item: &[Value]) -> Option<Declared> {
    color::parse(item).map(Declared::Color)
}

fn margin_value(item: &[Value]) -> Option<Declared> {
    length_or_auto(item.split_first()?).map(Declared::Margin)
}

/// One to four values for the top, right, bottom and left sides.
fn four_sides(
    values: &[Value],
    read: ReadSide,
    sides: [Property; 4],
) -> Option<Vec<(Property, Declared)>> {
    let read: Vec<Declared> = items(values).into_iter().map(read).collect::<Option<_>>()?;
    let [top, right, bottom, left] = match read.as_slice() {
        [all] => [all, all, all, all],
        [vertical, horizontal] => [vertical, horizontal, vertical, horizontal],
        [top, horizontal, bottom] => [top, horizontal, bottom, horizontal],
        [top, right, bottom, left] => [top, right, bottom, left],
        _ => return None,
    };
    Some(
        sides
            .into_iter()
            .zip([top, right, bottom, left])
            .map(|(p, v)| (p, v.clone()))
            .collect(),
    )
}

/// One or two values for the sides of a shorthand such as `padding-inline`.
fn two_sides(
    values: &[Value],
    read: ReadSide,
    sides: [Property; 2],
) -> Option<Vec<(Property, Declared)>> {
    let read: Vec<Declared> = items(values).into_iter().map(read).collect::<Option<_>>()?;
    let (start, end) = match read.as_slice() {
        [both] => (both, both),
        [start, end] => (start, end),
        _ => return None,
    };
    Some(
        sides
            .into_iter()
            .zip([start.clone(), end.clone()])
            .collect(),
    )
}

/// `border` and its sides: a width, a style and a colour in any order, each
/// at most once; the ones left out take their initial values.
fn border_side(values: &[Value]) -> Option<[Declared; 3]> {
    let (mut width, mut style, mut colour) = (None, None, None);
    let found = items(values);
    if found.is_empty() {
        return None;
    }
    for item in found {
        if width.is_none()
            && let Some(read) = border_width(item)
        {
            width = Some(read);
        } else if style.is_none()
            && let Some(read) = border_style(item)
        {
            style = Some(read);
        } else if colour.is_none()
            && let Some(read) = border_color(item)
        {
            colour = Some(read);
        } else {
            return None;
        }
    }
    Some([
        width.unwrap_or(Declared::Length(Length::Px(MEDIUM_BORDER))),
        style.unwrap_or(Declared::BorderStyle(BorderStyle::None)),
        colour.unwrap_or(Declared::Color(color::Color::CurrentColor)),
    ])
}

/// The address in a `url()`, with or without quotes. `inner` is what is in it
/// when it is a function.
pub fn url<'v>(value: &'v Value, inner: &'v [Value]) -> Option<&'v str> {
    match value {
        Value::Token(Token::Url { value, .. }) => Some(value),
        Value::Function { name, .. } if name.eq_ignore_ascii_case("url") => {
            let mut inner = inner.iter().filter(|v| !v.is_whitespace());
            match (inner.next(), inner.next()) {
                (Some(Value::Token(Token::String { value, .. })), None) => Some(value),
                _ => None,
            }
        }
        _ => None,
    }
}

/// `none` or one picture from a file.
fn background_image(item: &[Value], image: ImageAt<'_>) -> Option<Declared> {
    let (value, inner) = item.split_first()?;
    if keyword(value) == "none" {
        return Some(Declared::BackgroundImage(None));
    }
    Some(Declared::BackgroundImage(Some(image(url(value, inner)?))))
}

fn background_repeat(value: &Value) -> Option<Declared> {
    let (across, down) = match keyword(value).as_str() {
        "repeat" => (true, true),
        "repeat-x" => (true, false),
        "repeat-y" => (false, true),
        "no-repeat" => (false, false),
        _ => return None,
    };
    Some(Declared::Repeat(Repeat { across, down }))
}

fn background_fixed(value: &Value) -> Option<Declared> {
    Some(Declared::BackgroundFixed(match keyword(value).as_str() {
        "scroll" => false,
        "fixed" => true,
        _ => return None,
    }))
}

/// One or two values: how far from the left and then from the top, where two
/// keywords can come in either order. Without a second one that is the middle.
fn background_position(items: &[&[Value]]) -> Option<Declared> {
    /// One value, and whether it can be from the left or from the top.
    struct Place {
        at: Length,
        left: bool,
        top: bool,
        keyword: bool,
    }
    let read = |item: &&[Value]| {
        let item = item.split_first()?;
        let place = |percent: f32, left: bool, top: bool| Place {
            at: Length::Percent(percent),
            left,
            top,
            keyword: true,
        };
        Some(match keyword(item.0).as_str() {
            "left" => place(0.0, true, false),
            "right" => place(100.0, true, false),
            "top" => place(0.0, false, true),
            "bottom" => place(100.0, false, true),
            "center" => place(50.0, true, true),
            _ => Place {
                at: length(item)?,
                left: true,
                top: true,
                keyword: false,
            },
        })
    };
    let middle = Length::Percent(50.0);
    let position = match items {
        [only] => match read(only)? {
            only if only.left => [only.at, middle],
            only => [middle, only.at],
        },
        [first, second] => {
            let (first, second) = (read(first)?, read(second)?);
            let keywords = first.keyword && second.keyword;
            if first.left && second.top {
                [first.at, second.at]
            } else if keywords && first.top && second.left {
                [second.at, first.at]
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(Declared::BackgroundPosition(position))
}

/// `background`: a colour, a picture, its repeat, attachment and position in
/// any order, each at most once; the ones left out take their initial values.
fn background(values: &[Value], image: ImageAt<'_>) -> Option<Vec<(Property, Declared)>> {
    let found = items(values);
    let mut read: Vec<(Property, Declared)> = Vec::new();
    let mut at = 0;
    while let Some(&item) = found.get(at) {
        let pair = found.get(at..at + 2).and_then(background_position);
        let two = pair.is_some();
        let (property, value) = if let Some(value) = background_image(item, image) {
            (Property::BackgroundImage, value)
        } else if let Some(value) = background_repeat(&item[0]) {
            (Property::BackgroundRepeat, value)
        } else if let Some(value) = pair.or_else(|| background_position(&[item])) {
            (Property::BackgroundPosition, value)
        } else if let Some(value) = background_fixed(&item[0]) {
            (Property::BackgroundAttachment, value)
        } else {
            (Property::BackgroundColor, border_color(item)?)
        };
        if read.iter().any(|(other, _)| *other == property) {
            return None;
        }
        at += if two && property == Property::BackgroundPosition {
            2
        } else {
            1
        };
        read.push((property, value));
    }
    if found.is_empty() {
        return None;
    }
    let initial = |property: Property| match property {
        Property::BackgroundImage => Declared::BackgroundImage(None),
        Property::BackgroundRepeat => Declared::Repeat(Repeat::BOTH),
        Property::BackgroundPosition => {
            Declared::BackgroundPosition([const { Length::Percent(0.0) }; 2])
        }
        Property::BackgroundAttachment => Declared::BackgroundFixed(false),
        _ => Declared::Color(color::Color::Rgba {
            r: 0,
            g: 0,
            b: 0,
            alpha: 0.0,
        }),
    };
    let value = |property: Property| {
        let at = read.iter().position(|(other, _)| *other == property);
        let value = at.map(|at| read.swap_remove(at).1);
        (property, value.unwrap_or_else(|| initial(property)))
    };
    Some(BACKGROUNDS.into_iter().map(value).collect())
}

/// The longhands a shorthand sets, a keyword for all of them included.
fn shorthand(
    name: &str,
    values: &[Value],
    image: ImageAt<'_>,
) -> Option<Vec<(Property, Declared)>> {
    let sides = |side: usize| {
        [
            BORDER_WIDTHS[side],
            BORDER_STYLES[side],
            BORDER_COLORS[side],
        ]
    };
    let longhands: Vec<Property> = match name {
        "margin" => MARGINS.to_vec(),
        "padding" => PADDINGS.to_vec(),
        "border-width" => BORDER_WIDTHS.to_vec(),
        "border-style" => BORDER_STYLES.to_vec(),
        "border-color" => BORDER_COLORS.to_vec(),
        "border-top" => sides(0).to_vec(),
        "border-right" => sides(1).to_vec(),
        "border-bottom" => sides(2).to_vec(),
        "border-left" => sides(3).to_vec(),
        "border" => (0..4).flat_map(sides).collect(),
        "border-block" => [TOP, BOTTOM].into_iter().flat_map(sides).collect(),
        "border-inline" => [LEFT, RIGHT].into_iter().flat_map(sides).collect(),
        "inset" => OFFSETS.to_vec(),
        "scroll-margin" | "scroll-margin-block" => vec![Property::ScrollMarginTop],
        "border-radius" | "-webkit-border-radius" => RADII.to_vec(),
        "background" => BACKGROUNDS.to_vec(),
        "font" => vec![
            Property::FontStyle,
            Property::FontWeight,
            Property::FontSize,
            Property::LineHeight,
            Property::FontFamily,
        ],
        "text-decoration" => vec![Property::TextDecorationLine, Property::TextDecorationColor],
        "list-style" => vec![Property::ListStyleType, Property::ListStylePosition],
        "flex" => FLEX.to_vec(),
        "flex-flow" => FLEX_FLOW.to_vec(),
        "overflow" => OVERFLOWS.to_vec(),
        "gap" | "grid-gap" => GAPS.to_vec(),
        "columns" => columns::COLUMNS.to_vec(),
        "column-rule" => columns::RULE.to_vec(),
        "place-content" => vec![Property::AlignContent, Property::JustifyContent],
        "place-items" => PLACE_ITEMS.to_vec(),
        "place-self" => PLACE_SELF.to_vec(),
        _ => match logical_pair(name) {
            Some((sides, _)) => sides.to_vec(),
            None => grid::longhands(name)?,
        },
    };
    let whole: Vec<(&Value, &[Value])> = siblings(values)
        .filter(|(v, _)| !v.is_whitespace())
        .collect();
    if let Some(keyword) = global_keyword(&whole) {
        return Some(
            longhands
                .into_iter()
                .map(|p| (p, keyword.clone()))
                .collect(),
        );
    }
    match name {
        "margin" => four_sides(values, margin_value, MARGINS),
        "padding" => four_sides(values, padding, PADDINGS),
        "inset" => four_sides(values, margin_value, OFFSETS),
        "scroll-margin" | "scroll-margin-block" => scroll_margins(name, values),
        "border-width" => four_sides(values, border_width, BORDER_WIDTHS),
        "border-style" => four_sides(values, border_style, BORDER_STYLES),
        "border-color" => four_sides(values, border_color, BORDER_COLORS),
        "border-radius" | "-webkit-border-radius" => border_radius(&whole, name.starts_with('-')),
        "font" => font(values),
        "list-style" => list_style_shorthand(values),
        "text-decoration" => {
            let read = decoration(&items(values))?;
            Some(vec![
                (
                    Property::TextDecorationLine,
                    Declared::DecorationLines(read.lines),
                ),
                (Property::TextDecorationColor, Declared::Color(read.color)),
            ])
        }
        "background" => background(values, image),
        "flex" => flex(&whole),
        "flex-flow" => flex_flow(&whole),
        "columns" => columns::shorthand(&whole),
        "gap" | "grid-gap" => {
            let read: Vec<Declared> = whole.iter().map(|v| gap(*v)).collect::<Option<_>>()?;
            let (row, column) = match read.as_slice() {
                [both] => (both, both),
                [row, column] => (row, column),
                _ => return None,
            };
            Some(
                GAPS.into_iter()
                    .zip([row.clone(), column.clone()])
                    .collect(),
            )
        }
        "overflow" => {
            let (across, down) = match whole[..] {
                [(both, _)] => (both, both),
                [(across, _), (down, _)] => (across, down),
                _ => return None,
            };
            let values = [overflow(across)?, overflow(down)?].map(Declared::Overflow);
            Some(OVERFLOWS.into_iter().zip(values).collect())
        }
        "place-content" => place_content(&whole),
        "place-items" => place_item(PLACE_ITEMS, &whole),
        "place-self" => place_item(PLACE_SELF, &whole),
        "grid" | "grid-area" | "grid-row" | "grid-column" | "grid-template" => {
            grid::shorthand(name, values)
        }
        _ if let Some((sides, read)) = logical_pair(name) => two_sides(values, read, sides),
        _ => {
            let read = border_side(values)?;
            Some(
                longhands
                    .chunks(3)
                    .flat_map(|side| side.iter().copied().zip(read.iter().cloned()))
                    .collect(),
            )
        }
    }
}

fn ident(value: &Value) -> Option<&str> {
    match value {
        Value::Token(Token::Ident(name)) => Some(name),
        _ => None,
    }
}

fn global_keyword(values: &[Sibling<'_>]) -> Option<Declared> {
    let [only] = values else {
        return None;
    };
    match ident(only.0)?.to_ascii_lowercase().as_str() {
        "inherit" => Some(Declared::Inherit),
        "initial" => Some(Declared::Initial),
        "unset" => Some(Declared::Unset),
        _ => None,
    }
}

fn display(values: &[Sibling<'_>]) -> Option<Declared> {
    let [only] = values else {
        let words: Vec<String> = values.iter().map(|(value, _)| keyword(value)).collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        return Some(Declared::Display(match words.as_slice() {
            ["block", "flex"] | ["flex", "block"] => Display::Flex,
            ["inline", "flex"] | ["flex", "inline"] => Display::InlineFlex,
            ["block", "grid"] | ["grid", "block"] => Display::Grid,
            ["inline", "grid"] | ["grid", "inline"] => Display::InlineGrid,
            ["block", "table"] | ["table", "block"] => Display::Table,
            ["inline", "table"] | ["table", "inline"] => Display::InlineTable,
            _ => return None,
        }));
    };
    Some(Declared::Display(
        match ident(only.0)?.to_ascii_lowercase().as_str() {
            "block" => Display::Block,
            "flow-root" => Display::FlowRoot,
            "list-item" => Display::ListItem,
            "inline" => Display::Inline,
            "inline-block" => Display::InlineBlock,
            "flex" | "-webkit-flex" => Display::Flex,
            "inline-flex" | "-webkit-inline-flex" => Display::InlineFlex,
            "-webkit-box" => return Some(Declared::OldBox { is_inline: false }),
            "-webkit-inline-box" => return Some(Declared::OldBox { is_inline: true }),
            "grid" => Display::Grid,
            "inline-grid" => Display::InlineGrid,
            "table" => Display::Table,
            "inline-table" => Display::InlineTable,
            "table-row-group" => Display::RowGroup,
            "table-header-group" => Display::HeaderGroup,
            "table-footer-group" => Display::FooterGroup,
            "table-row" => Display::Row,
            "table-column-group" => Display::ColumnGroup,
            "table-column" => Display::Column,
            "table-cell" => Display::Cell,
            "table-caption" => Display::Caption,
            "none" => Display::None,
            _ => return None,
        },
    ))
}

/// A length, a percentage, or a unitless zero.
pub fn length((value, inner): Sibling<'_>) -> Option<Length> {
    match value {
        Value::Token(Token::Number(n)) if n.value == 0.0 => Some(Length::Px(0.0)),
        Value::Token(Token::Percentage(n)) => Some(Length::Percent(finite(n.value)?)),
        Value::Token(Token::Dimension { number, unit }) => {
            let n = finite(number.value)?;
            if let Some(px) = math::absolute(unit) {
                return Some(Length::Px(finite(f64::from(n) * px)?));
            }
            Some(Length::Relative(n, Unit::named(unit)?))
        }
        _ => match math::read(value, inner)? {
            Read::Number(_) => None,
            Read::Percentage(n) => Some(Length::Percent(cut(n))),
            Read::Length(length) => Some(length.into()),
        },
    }
}

/// Values beyond this many pixels are refused, so that sums of them stay
/// finite and exact enough.
pub const LARGEST: f64 = 1.0e7;

pub fn finite(value: impl Into<f64>) -> Option<f32> {
    let value = value.into();
    (value.is_finite() && value.abs() <= LARGEST).then_some(value as f32)
}

/// What was worked out, no further from 0 than [`LARGEST`]. What is no number is 0.
pub fn cut(value: f64) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(-LARGEST, LARGEST) as f32
    }
}

fn length_or_auto(item: Sibling<'_>) -> Option<LengthOrAuto> {
    if ident(item.0).is_some_and(|word| word.eq_ignore_ascii_case("auto")) {
        return Some(LengthOrAuto::Auto);
    }
    length(item).map(LengthOrAuto::Length)
}

/// `xx-small` to `xxx-large`.
pub fn font_size_keyword(word: &str) -> Option<FontSize> {
    let factor = match word {
        "xx-small" => 3.0 / 5.0,
        "x-small" => 3.0 / 4.0,
        "small" => 8.0 / 9.0,
        "medium" => 1.0,
        "large" => 6.0 / 5.0,
        "x-large" => 3.0 / 2.0,
        "xx-large" => 2.0,
        "xxx-large" => 3.0,
        _ => return None,
    };
    Some(FontSize::Keyword(factor))
}

fn font_size(values: &[Sibling<'_>]) -> Option<Declared> {
    let [only] = values else {
        return None;
    };
    if let Some(word) = ident(only.0) {
        let size = match word.to_ascii_lowercase().as_str() {
            "smaller" => FontSize::Relative(1.0 / 1.2),
            "larger" => FontSize::Relative(1.2),
            word => font_size_keyword(word)?,
        };
        return Some(Declared::FontSize(size));
    }
    Some(Declared::FontSize(match length_from_zero(*only)? {
        Length::Relative(n, Unit::Em) => FontSize::Relative(n),
        Length::Percent(n) => FontSize::Relative(n / 100.0),
        other => FontSize::Length(other),
    }))
}

/// The family a name stands for, if the engine has one like it. The shipped
/// Liberation fonts have the widths of Times New Roman, Arial and Courier New.
fn family_named(name: &str) -> Option<Family> {
    match name.to_ascii_lowercase().as_str() {
        "liberation serif" | "times new roman" | "times" => Some(Family::Serif),
        "liberation sans" | "arial" | "helvetica" | "helvetica neue" => Some(Family::Sans),
        "liberation mono" | "courier new" | "courier" => Some(Family::Mono),
        #[cfg(feature = "layout-tests")]
        "ahem" => Some(Family::Ahem),
        _ => None,
    }
}

/// The `font-family` that a list outside a style sheet asks for.
pub fn families(text: &str) -> Option<Declared> {
    let values = component_values(text);
    let values: Vec<(&Value, &[Value])> = siblings(&values)
        .filter(|(value, _)| !value.is_whitespace())
        .collect();
    font_family(&values)
}

fn font_family(values: &[Sibling<'_>]) -> Option<Declared> {
    // Families separated by commas: one string, or identifiers joined by
    // spaces. `generic` marks a lone identifier, which may name a generic.
    let mut families: Vec<(String, bool)> = Vec::new();
    for group in values.split(|(v, _)| matches!(v, Value::Token(Token::Comma))) {
        let family = match group {
            [(Value::Token(Token::String { value, .. }), _)] => (value.clone(), false),
            [(only, _)] => (ident(only)?.to_owned(), true),
            [] => return None,
            _ => {
                let words: Vec<&str> =
                    group.iter().map(|(v, _)| ident(v)).collect::<Option<_>>()?;
                if words.iter().any(|w| is_generic(w)) {
                    return None;
                }
                (words.join(" "), false)
            }
        };
        families.push(family);
    }
    let monospace_only =
        matches!(families.as_slice(), [(name, true)] if name.eq_ignore_ascii_case("monospace"));
    let family = families
        .iter()
        .find_map(|(name, lone)| {
            if *lone {
                match name.to_ascii_lowercase().as_str() {
                    "serif" => return Some(Family::Serif),
                    "sans-serif" => return Some(Family::Sans),
                    "monospace" => return Some(Family::Mono),
                    _ => {}
                }
            }
            family_named(name)
        })
        // None of them: the default family, as for a missing font.
        .unwrap_or(Family::Serif);
    Some(Declared::FontFamily(FontFamily {
        family,
        monospace_only,
    }))
}

fn is_generic(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "serif"
            | "sans-serif"
            | "monospace"
            | "cursive"
            | "fantasy"
            | "system-ui"
            | "math"
            | "emoji"
            | "fangsong"
            | "ui-serif"
            | "ui-sans-serif"
            | "ui-monospace"
            | "ui-rounded"
            | "inherit"
            | "initial"
            | "unset"
            | "default"
    )
}

/// `content`: `normal`, `none`, or strings, counters, quotes and attributes.
/// Pictures are not supported.
fn content(values: &[Sibling<'_>]) -> Option<Declared> {
    match single(values).map(keyword).as_deref() {
        Some("normal") => return Some(Declared::Content(Content::Normal)),
        Some("none") => return Some(Declared::Content(Content::None)),
        _ => {}
    }
    let parts = values
        .iter()
        .map(|&(value, inner)| content_part(value, inner));
    let parts: Vec<ContentPart> = parts.collect::<Option<_>>()?;
    (!parts.is_empty()).then(|| Declared::Content(Content::Parts(parts.into())))
}

fn content_part(value: &Value, inner: &[Value]) -> Option<ContentPart> {
    if let Some(text) = string(value) {
        return Some(ContentPart::Text(text));
    }
    let Value::Function { name, .. } = value else {
        return Some(match keyword(value).as_str() {
            "open-quote" => ContentPart::OpenQuote,
            "close-quote" => ContentPart::CloseQuote,
            "no-open-quote" => ContentPart::NoOpenQuote,
            "no-close-quote" => ContentPart::NoCloseQuote,
            _ => return None,
        });
    };
    let arguments: Vec<&Value> = siblings(inner)
        .map(|(argument, _)| argument)
        .filter(|argument| !argument.is_whitespace())
        .collect();
    let comma = |value: &Value| matches!(value, Value::Token(Token::Comma));
    let name = name.to_ascii_lowercase();
    Some(match (name.as_str(), arguments.as_slice()) {
        // Attributes of HTML elements have names in lower case.
        ("attr", [only]) => ContentPart::Attribute(ident(only)?.to_ascii_lowercase().into()),
        ("counter", [counter]) => ContentPart::Counter(counter_name(counter)?, ListStyle::Decimal),
        ("counter", [counter, bar, style]) if comma(bar) => {
            ContentPart::Counter(counter_name(counter)?, list_style(style)?)
        }
        ("counters", [counter, bar, between]) if comma(bar) => {
            let (counter, between) = (counter_name(counter)?, string(between)?);
            ContentPart::Counters(counter, between, ListStyle::Decimal)
        }
        ("counters", [counter, bar, between, second, style]) if comma(bar) && comma(second) => {
            let (counter, between) = (counter_name(counter)?, string(between)?);
            ContentPart::Counters(counter, between, list_style(style)?)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::parser::one_declaration;

    fn parse(text: &str) -> Result<Vec<(Property, Declared)>, Dropped> {
        // Every address is as long as its picture's number.
        read(&one_declaration(text).unwrap(), &mut |address| {
            ImageId::numbered(address.len() as u32)
        })
    }

    fn one(text: &str) -> Declared {
        let mut read = parse(text).unwrap();
        assert_eq!(read.len(), 1, "{text}");
        read.remove(0).1
    }

    #[test]
    fn corners_are_read_one_by_one_and_together() {
        let corner = |across: f32, down: f32| Declared::Radius([across, down].map(Length::Px));
        assert_eq!(one("border-top-left-radius: 3px"), corner(3.0, 3.0));
        assert_eq!(one("border-end-start-radius: 3px 4px"), corner(3.0, 4.0));
        let all = |text: &str| {
            let read = parse(text).unwrap();
            let (names, values): (Vec<_>, Vec<_>) = read.into_iter().unzip();
            assert_eq!(names, RADII, "{text}");
            values
        };
        let of = |corners: [(f32, f32); 4]| corners.map(|(across, down)| corner(across, down));
        assert_eq!(all("border-radius: 1px"), of([(1.0, 1.0); 4]));
        assert_eq!(
            all("border-radius: 1px 2px 3px / 4px 5px"),
            of([(1.0, 4.0), (2.0, 5.0), (3.0, 4.0), (2.0, 5.0)])
        );
        assert_eq!(
            all("border-radius: 1px 2px"),
            of([(1.0, 1.0), (2.0, 2.0), (1.0, 1.0), (2.0, 2.0)])
        );
        // The old name takes two as one corner's, as Edge does.
        assert_eq!(all("-webkit-border-radius: 1px 2px"), of([(1.0, 2.0); 4]));
        for wrong in [
            "border-radius: -1px",
            "border-radius: 1px /",
            "border-radius: / 1px",
            "border-radius: 1px / 2px / 3px",
            "border-radius: 1px 1px 1px 1px 1px",
            "border-radius: 3",
            "border-top-left-radius: 1px / 2px",
            "border-top-left-radius: auto",
        ] {
            assert!(parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn supported_values_are_read() {
        assert_eq!(one("display: BLOCK"), Declared::Display(Display::Block));
        assert_eq!(one("color: inherit"), Declared::Inherit);
        assert_eq!(
            one("margin-top: 2em"),
            Declared::Margin(LengthOrAuto::Length(Length::Relative(2.0, Unit::Em)))
        );
        assert_eq!(
            one("margin-left: auto"),
            Declared::Margin(LengthOrAuto::Auto)
        );
        assert_eq!(
            one("margin-left: 0"),
            Declared::Margin(LengthOrAuto::Length(Length::Px(0.0)))
        );
        assert_eq!(
            one("margin-left: 1in"),
            Declared::Margin(LengthOrAuto::Length(Length::Px(96.0)))
        );
        assert_eq!(
            one("margin-left: 12pt"),
            Declared::Margin(LengthOrAuto::Length(Length::Px(16.0)))
        );
        assert_eq!(
            one("font-size: 150%"),
            Declared::FontSize(FontSize::Relative(1.5))
        );
        assert_eq!(
            one("font-size: larger"),
            Declared::FontSize(FontSize::Relative(1.2))
        );
        assert_eq!(
            one("font-size: x-large"),
            Declared::FontSize(FontSize::Keyword(1.5))
        );
        assert_eq!(
            one("content: 'a' \"b\""),
            Declared::Content(Content::Parts(
                [ContentPart::Text("a".into()), ContentPart::Text("b".into())].into()
            ))
        );
    }

    #[test]
    fn the_margin_shorthand_sets_four_sides() {
        let read = parse("margin: 1px 2px 3px").unwrap();
        let px = |n| Declared::Margin(LengthOrAuto::Length(Length::Px(n)));
        assert_eq!(
            read,
            [
                (Property::MarginTop, px(1.0)),
                (Property::MarginRight, px(2.0)),
                (Property::MarginBottom, px(3.0)),
                (Property::MarginLeft, px(2.0)),
            ]
        );
        assert_eq!(parse("margin: initial").unwrap().len(), 4);
        assert!(parse("margin: 1px 2px 3px 4px 5px").is_err());
        assert!(parse("margin: 1px inherit").is_err());
    }

    #[test]
    fn border_shorthands_set_width_style_and_colour_of_each_side() {
        let read = parse("border: solid 2px red").unwrap();
        assert_eq!(read.len(), 12);
        assert!(read.contains(&(
            Property::BorderLeftStyle,
            Declared::BorderStyle(BorderStyle::Solid)
        )));
        assert!(read.contains(&(Property::BorderTopWidth, Declared::Length(Length::Px(2.0)))));
        // Left out: medium, none and currentcolor.
        let read = parse("border-top: dashed").unwrap();
        assert_eq!(
            read,
            [
                (
                    Property::BorderTopWidth,
                    Declared::Length(Length::Px(MEDIUM_BORDER))
                ),
                (
                    Property::BorderTopStyle,
                    Declared::BorderStyle(BorderStyle::Dashed)
                ),
                (
                    Property::BorderTopColor,
                    Declared::Color(color::Color::CurrentColor)
                ),
            ]
        );
        assert_eq!(
            parse("border-width: thin thick").unwrap()[1],
            (
                Property::BorderRightWidth,
                Declared::Length(Length::Px(5.0))
            )
        );
        assert!(parse("border: solid solid").is_err());
        assert!(parse("border: 10%").is_err());
        assert!(parse("border-top-width: -1px").is_err());
        assert!(parse("border-style: wavy").is_err());
    }

    #[test]
    fn sizes_padding_and_backgrounds_are_read() {
        assert_eq!(one("width: auto"), Declared::Size(SizeValue::Auto));
        assert_eq!(one("max-width: none"), Declared::Size(SizeValue::None));
        assert_eq!(
            one("min-height: 50%"),
            Declared::Size(SizeValue::Length(Length::Percent(50.0)))
        );
        assert!(parse("width: none").is_err());
        assert!(parse("max-width: auto").is_err());
        assert!(parse("height: -3px").is_err());
        assert_eq!(parse("padding: 1px 2%").unwrap().len(), 4);
        assert!(parse("padding: auto").is_err());
        assert!(parse("padding-left: -1px").is_err());
        assert_eq!(
            one("box-sizing: Border-Box"),
            Declared::BoxSizing(BoxSizing::BorderBox)
        );
        assert_eq!(
            one("display: flow-root"),
            Declared::Display(Display::FlowRoot)
        );
        assert!(matches!(
            parse("background: #fff").unwrap()[0].1,
            Declared::Color(_)
        ));
    }

    #[test]
    fn background_pictures_are_placed_by_lengths_percentages_and_keywords() {
        let picture = |address: &str| {
            let number = ImageId::numbered(address.len() as u32);
            Declared::BackgroundImage(Some(number))
        };
        for text in ["url(a.png)", "url( \"a.png\" )", "URL('a.png')"] {
            assert_eq!(one(&format!("background-image: {text}")), picture("a.png"));
        }
        assert_eq!(
            one("background-image: none"),
            Declared::BackgroundImage(None)
        );
        assert_eq!(
            one("background-repeat: repeat-y"),
            Declared::Repeat(Repeat {
                across: false,
                down: true
            })
        );
        assert_eq!(
            one("background-attachment: fixed"),
            Declared::BackgroundFixed(true)
        );
        let (zero, half, whole) = (0.0, 50.0, 100.0);
        for (text, across, down) in [
            ("left", zero, half),
            ("bottom", half, whole),
            ("center", half, half),
            ("top right", whole, zero),
            ("right top", whole, zero),
            ("center left", zero, half),
            ("center bottom", half, whole),
            ("100%", whole, half),
            ("0% bottom", zero, whole),
        ] {
            assert_eq!(
                one(&format!("background-position: {text}")),
                Declared::BackgroundPosition([across, down].map(Length::Percent)),
                "{text}"
            );
        }
        assert_eq!(
            one("background-position: 3px -1em"),
            Declared::BackgroundPosition([Length::Px(3.0), Length::Relative(-1.0, Unit::Em)])
        );
        for text in [
            "background-position: left right",
            "background-position: top bottom",
            "background-position: top 3px",
            "background-position: 3px left",
            "background-position: right 3px top 4px",
            "background-image: linear-gradient(red, blue)",
            "background-image: url(a.png), url(b.png)",
            "background-image: url(a.png) none",
            "background-repeat: space",
            "background-attachment: local",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn the_background_shorthand_sets_five_properties() {
        let read = |text: &str| -> Vec<Declared> {
            let read = parse(text).unwrap();
            let properties: Vec<Property> = read.iter().map(|(property, _)| *property).collect();
            assert_eq!(properties, BACKGROUNDS);
            read.into_iter().map(|(_, value)| value).collect()
        };
        let clear = color::Color::Rgba {
            r: 0,
            g: 0,
            b: 0,
            alpha: 0.0,
        };
        let initial = [
            Declared::Color(clear),
            Declared::BackgroundImage(None),
            Declared::Repeat(Repeat::BOTH),
            Declared::BackgroundPosition([const { Length::Percent(0.0) }; 2]),
            Declared::BackgroundFixed(false),
        ];
        assert_eq!(read("background: none"), initial);
        let all = read("background: fixed url(a.png) right 3px no-repeat #000");
        assert_eq!(
            all[1..],
            [
                Declared::BackgroundImage(Some(ImageId::numbered(5))),
                Declared::Repeat(Repeat {
                    across: false,
                    down: false
                }),
                Declared::BackgroundPosition([Length::Percent(100.0), Length::Px(3.0)]),
                Declared::BackgroundFixed(true),
            ]
        );
        assert_ne!(all[0], initial[0]);
        assert_eq!(read("background: inherit"), vec![Declared::Inherit; 5]);
        for text in [
            "red blue",
            "url(a.png) none",
            "left red top",
            "url(a.png) 0 0 / cover",
            "",
        ] {
            assert!(parse(&format!("background: {text}")).is_err(), "{text}");
        }
    }

    #[test]
    fn families_pick_the_first_the_engine_has() {
        let family = |text: &str| match one(text) {
            Declared::FontFamily(f) => f,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            family("font-family: Nope, Arial, serif").family,
            Family::Sans
        );
        assert_eq!(family("font-family: 'Courier New'").family, Family::Mono);
        assert_eq!(family("font-family: Times New Roman").family, Family::Serif);
        assert_eq!(
            family("font-family: cursive, monospace").family,
            Family::Mono
        );
        assert_eq!(family("font-family: Unknown").family, Family::Serif);
        assert!(family("font-family: monospace").monospace_only);
        assert!(!family("font-family: monospace, monospace").monospace_only);
        assert!(parse("font-family: serif sans-serif").is_err());
        assert!(parse("font-family: a,").is_err());
        assert!(parse("font-family: 'a' b").is_err());
        assert_eq!(family("font-family: Liberation  Sans").family, Family::Sans);
    }

    #[test]
    fn text_properties_are_read() {
        assert_eq!(
            one("font-weight: BOLD"),
            Declared::FontWeight(FontWeight::Number(700))
        );
        assert_eq!(
            one("font-weight: 350"),
            Declared::FontWeight(FontWeight::Number(350))
        );
        assert_eq!(
            one("font-style: oblique"),
            Declared::FontStyle { italic: true }
        );
        assert_eq!(
            one("line-height: 1.5"),
            Declared::LineHeight(LineHeightValue::Number(1.5))
        );
        assert_eq!(
            one("line-height: 120%"),
            Declared::LineHeight(LineHeightValue::Length(Length::Percent(120.0)))
        );
        assert_eq!(
            one("text-align: end"),
            Declared::TextAlign(TextAlign::Right)
        );
        assert_eq!(
            one("text-indent: -2em"),
            Declared::Length(Length::Relative(-2.0, Unit::Em))
        );
        assert_eq!(
            one("letter-spacing: normal"),
            Declared::Length(Length::Px(0.0))
        );
        assert_eq!(
            one("white-space: pre-line"),
            Declared::WhiteSpace(WhiteSpace::PreLine)
        );
        assert_eq!(
            one("vertical-align: 50%"),
            Declared::VerticalAlign(VerticalAlignValue::Length(Length::Percent(50.0)))
        );
        assert_eq!(
            one("display: inline-block"),
            Declared::Display(Display::InlineBlock)
        );
        for dropped in [
            "font-weight: 0",
            "font-weight: 1001",
            "font-style: slanted",
            "line-height: -1",
            "text-align: justify-all",
            "text-indent: 1em hanging",
            "letter-spacing: 10%",
            "text-transform: full-width",
            "white-space: break-words",
            "transform: rotate(9deg)",
            "transform: translate(5px) scale(2)",
            "transform: translate(5px, 5px, 5px)",
            "transform: translate(5px 5px)",
            "transform: translate()",
            "transform: translateX(5)",
            "transform: translate(auto)",
            "transform: 5px",
            "-webkit-line-clamp: 0",
            "-webkit-line-clamp: 2px",
            "-webkit-box-orient: up",
            "vertical-align: upper",
        ] {
            assert!(parse(dropped).is_err(), "{dropped}");
        }
    }

    #[test]
    fn decorations_are_lines_with_a_colour() {
        let lines = |underline, overline, through| {
            Declared::DecorationLines(DecorationLines {
                underline,
                overline,
                through,
            })
        };
        let read = parse("text-decoration: overline #fff underline").unwrap();
        assert_eq!(
            read[0],
            (Property::TextDecorationLine, lines(true, true, false))
        );
        assert!(matches!(
            read[1],
            (
                Property::TextDecorationColor,
                Declared::Color(color::Color::Rgba { .. })
            )
        ));
        assert_eq!(
            parse("text-decoration: none").unwrap()[0].1,
            lines(false, false, false)
        );
        assert_eq!(
            one("text-decoration-line: line-through"),
            lines(false, false, true)
        );
        for dropped in [
            "text-decoration: underline wavy",
            "text-decoration: underline underline",
            "text-decoration: none underline",
            "text-decoration-line: underline red",
            "text-decoration:",
        ] {
            assert!(parse(dropped).is_err(), "{dropped}");
        }
    }

    #[test]
    fn the_font_shorthand_sets_five_properties() {
        let read = parse("font: italic bold 12px/1.5 Arial, serif").unwrap();
        assert_eq!(
            read,
            [
                (Property::FontStyle, Declared::FontStyle { italic: true }),
                (
                    Property::FontWeight,
                    Declared::FontWeight(FontWeight::Number(700))
                ),
                (
                    Property::FontSize,
                    Declared::FontSize(FontSize::Length(Length::Px(12.0)))
                ),
                (
                    Property::LineHeight,
                    Declared::LineHeight(LineHeightValue::Number(1.5))
                ),
                (
                    Property::FontFamily,
                    Declared::FontFamily(FontFamily {
                        family: Family::Sans,
                        monospace_only: false
                    })
                ),
            ]
        );
        // What is left out goes back to its initial value.
        let read = parse("font: 300 large Times New Roman").unwrap();
        assert_eq!(read[0].1, Declared::FontStyle { italic: false });
        assert_eq!(read[1].1, Declared::FontWeight(FontWeight::Number(300)));
        assert_eq!(read[3].1, Declared::LineHeight(LineHeightValue::Normal));
        assert_eq!(parse("font: inherit").unwrap().len(), 5);
        assert!(parse("font: 0/0 a").is_ok());
        for dropped in [
            "font: 12px",
            "font: bold Arial",
            "font: small-caps 12px Arial",
            "font: bold bold 12px Arial",
            "font: 12px/ Arial",
            "font: caption",
            "font: 12 Arial",
        ] {
            assert!(parse(dropped).is_err(), "{dropped}");
        }
    }

    #[test]
    fn positioning_properties_are_read() {
        assert_eq!(one("position: Fixed"), Declared::Position(Position::Fixed));
        assert_eq!(
            one("left: -10%"),
            Declared::Margin(LengthOrAuto::Length(Length::Percent(-10.0)))
        );
        assert_eq!(one("z-index: auto"), Declared::ZIndex(None));
        assert_eq!(one("z-index: -3"), Declared::ZIndex(Some(-3)));
        assert_eq!(
            one("z-index: 99999999999"),
            Declared::ZIndex(Some(i32::MAX))
        );
        assert_eq!(one("float: right"), Declared::Float(Float::Right));
        assert_eq!(
            one("clear: left"),
            Declared::Clear(Clear {
                left: true,
                right: false
            })
        );
        assert_eq!(one("opacity: 40%"), Declared::Opacity(0.4));
        assert_eq!(one("opacity: 7"), Declared::Opacity(1.0));
        assert_eq!(
            one("visibility: collapse"),
            Declared::Visibility {
                visible: false,
                collapses: true
            }
        );
        for dropped in [
            "top: 3",
            "z-index: 1.5",
            "z-index: 1px",
            "float: center",
            "clear: all",
            "opacity: half",
            "overflow: none",
            "overflow: auto auto auto",
            "overflow-x: auto hidden",
        ] {
            assert!(parse(dropped).is_err(), "{dropped}");
        }
    }

    #[test]
    fn overflow_is_said_for_both_directions_or_each() {
        let read = |text: &str| parse(text).unwrap();
        let of = |x, y| {
            let [x, y] = [x, y].map(Declared::Overflow);
            vec![(Property::OverflowX, x), (Property::OverflowY, y)]
        };
        use Overflow::{Auto, Clip, Hidden, Scroll, Visible};
        assert_eq!(read("overflow: hidden"), of(Hidden, Hidden));
        assert_eq!(read("overflow: visible scroll"), of(Visible, Scroll));
        assert_eq!(read("overflow: clip overlay"), of(Clip, Auto));
        assert_eq!(read("overflow-x: auto"), of(Auto, Auto)[..1]);
        assert_eq!(read("overflow-y: hidden"), of(Hidden, Hidden)[1..]);
        assert_eq!(read("overflow-inline: auto"), read("overflow-x: auto"));
        assert_eq!(read("overflow-block: clip"), read("overflow-y: clip"));
    }

    #[test]
    fn flex_shorthands_set_what_they_stand_for() {
        // What each says, written out.
        for (short, long) in [
            ("flex: none", "0 0 auto"),
            ("flex: auto", "1 1 auto"),
            // Without a basis it is a percentage, as in Edge.
            ("flex: 2", "2 1 0%"),
            ("flex: 2 3", "2 3 0%"),
            ("flex: 30px", "1 1 30px"),
            ("flex: 2 30%", "2 1 30%"),
            ("flex: 30px 2 0", "2 0 30px"),
            ("flex: 2 3 0", "2 3 0"),
            ("flex: content", "1 1 content"),
        ] {
            let mut parts = long.splitn(3, ' ');
            let mut long = ["flex-grow", "flex-shrink", "flex-basis"]
                .map(|name| {
                    parse(&format!("{name}: {}", parts.next().unwrap())).unwrap()[0].clone()
                })
                .to_vec();
            let mut short_read = parse(short).unwrap();
            let by_name = |one: &(Property, Declared)| one.0 as usize;
            long.sort_by_key(by_name);
            short_read.sort_by_key(by_name);
            assert_eq!(short_read, long, "{short}");
        }
        for (short, long) in [
            (
                "flex-flow: wrap column",
                "flex-direction: column; flex-wrap: wrap",
            ),
            (
                "flex-flow: row-reverse",
                "flex-direction: row-reverse; flex-wrap: nowrap",
            ),
            ("gap: 1px 2%", "row-gap: 1px; column-gap: 2%"),
            ("grid-gap: 3px", "row-gap: 3px; column-gap: 3px"),
            (
                "place-content: center",
                "align-content: center; justify-content: center",
            ),
        ] {
            let mut read = parse(short).unwrap();
            for one in long.split("; ") {
                let one = parse(one).unwrap().remove(0);
                let at = read.iter().position(|read| *read == one);
                read.remove(at.unwrap_or_else(|| panic!("{short}: {read:?}")));
            }
            assert!(read.is_empty(), "{short}: {read:?}");
        }
    }

    /// As `CSS.supports` answers in Edge, but for what is not built: `column-span`.
    #[test]
    fn values_for_columns_are_those_that_edge_reads() {
        for (name, kept, dropped) in [
            (
                "column-count",
                "1|auto|calc(2)|calc(1.6)|calc(0)",
                "0|2.5|-1",
            ),
            ("column-width", "0|0px|auto|3em", "10%|-1px|3"),
            (
                "columns",
                "auto|0|2|3em|2 3em|3em 2|auto 3em|auto auto",
                "2 2|3em 3em|2 3em auto",
            ),
            ("column-fill", "auto|balance", "none"),
            (
                "column-rule",
                "solid|1px solid red|red|thin red dotted|none|0",
                "solid solid|1px 2px",
            ),
            ("column-gap", "normal|2em|10%", "auto|-1px"),
            (
                "break-before",
                "auto|avoid|avoid-page|page|left|right|recto|verso|avoid-column|column",
                "always",
            ),
            (
                "break-inside",
                "auto|avoid|avoid-page|avoid-column",
                "column|always",
            ),
            (
                "page-break-after",
                "auto|avoid|always|left|right",
                "column|page",
            ),
            ("page-break-inside", "auto|avoid", "always"),
            ("-webkit-column-break-after", "auto|avoid|always", "column"),
            ("-webkit-column-break-inside", "auto|avoid", "always"),
            ("-webkit-columns", "3|3em", "2 2"),
            ("-webkit-column-count", "3", "0"),
            ("-webkit-column-rule", "1px solid", "1px 2px"),
            ("orphans", "1|3", "0|-1|1.5|auto"),
            ("widows", "1|3", "0|-1|1.5|auto"),
            ("column-span", "", "all|none"),
            ("-webkit-column-fill", "", "auto"),
        ] {
            for value in kept.split('|').filter(|value| !value.is_empty()) {
                assert!(
                    parse(&format!("{name}: {value}")).is_ok(),
                    "{name}: {value}"
                );
            }
            for value in dropped.split('|') {
                assert!(
                    parse(&format!("{name}: {value}")).is_err(),
                    "{name}: {value}"
                );
            }
        }
    }

    #[test]
    fn flex_values_that_do_not_exist_are_dropped() {
        for kept in [
            "display: flex",
            "display: inline-flex",
            "justify-content: safe center",
            "align-items: last baseline",
            "align-self: unsafe end",
            "order: -2",
            "row-gap: normal",
        ] {
            assert_eq!(parse(kept).map(|read| read.len()), Ok(1), "{kept}");
        }
        for dropped in [
            "flex: 1 2 3",
            "flex: -1",
            "flex: 1 30px 2",
            "flex-grow: -1",
            "flex-shrink: 1px",
            "flex-basis: -1px",
            "flex-flow: row column",
            "flex-wrap: yes",
            "order: 1.5",
            "gap: -1px",
            "gap: 1px 2px 3px",
            "gap: auto",
            "justify-content: baseline",
            "justify-content: safe space-between",
            "align-items: left",
            "align-items: auto",
            "align-self: center safe",
            "place-items: center nonsense",
            "place-items: auto",
            "display: flex flex",
            "-webkit-gap: 1px",
        ] {
            assert!(parse(dropped).is_err(), "{dropped}");
        }
    }

    #[test]
    fn list_styles_are_a_type_and_a_position() {
        let both = |kind, inside| {
            [
                (Property::ListStyleType, Declared::ListStyle(kind)),
                (Property::ListStylePosition, Declared::MarkerInside(inside)),
            ]
        };
        for (text, kind, inside) in [
            ("inside Square", ListStyle::Square, true),
            ("lower-alpha", ListStyle::LowerLatin, false),
            ("inside", ListStyle::Disc, true),
            ("none", ListStyle::None, false),
            ("none none", ListStyle::None, false),
            ("none inside", ListStyle::None, true),
            ("none upper-roman outside", ListStyle::UpperRoman, false),
        ] {
            let read = parse(&format!("list-style: {text}")).unwrap();
            assert_eq!(read, both(kind, inside), "{text}");
        }
        assert_eq!(parse("list-style: inherit").unwrap().len(), 2);
        assert_eq!(
            one("display: list-item"),
            Declared::Display(Display::ListItem)
        );
        // No picture is what every list item has.
        assert_eq!(parse("list-style-image: none"), Ok(vec![]));
        for dropped in [
            "list-style: disc disc",
            "list-style: none none disc",
            "list-style: inside outside",
            "list-style: url(x.png) square",
            "list-style:",
            "list-style-image: url(x.png)",
            "list-style-type: hebrew",
            "list-style-type: disc circle",
            "list-style-position: middle",
        ] {
            assert!(parse(dropped).is_err(), "{dropped}");
        }
    }

    #[test]
    fn counters_have_names_and_numbers() {
        let list = |pairs: &[(&str, i32)]| {
            let pairs: Vec<(Arc<str>, i32)> =
                pairs.iter().map(|&(name, n)| (name.into(), n)).collect();
            Declared::Counters(Some(pairs.into()))
        };
        assert_eq!(
            one("counter-reset: a b -3 A"),
            list(&[("a", 0), ("b", -3), ("A", 0)])
        );
        assert_eq!(one("counter-increment: a b 2"), list(&[("a", 1), ("b", 2)]));
        assert_eq!(
            one("counter-reset: a 99999999999"),
            list(&[("a", i32::MAX)])
        );
        assert_eq!(one("counter-increment: None"), Declared::Counters(None));
        assert_eq!(one("counter-increment: inherit"), Declared::Inherit);
        for dropped in [
            "counter-reset: 3",
            "counter-reset: a 1 2",
            "counter-reset: a 1.5",
            "counter-reset: a none",
            "counter-reset: a inherit",
            "counter-reset: 'a'",
            "counter-reset: a, b",
            "counter-reset:",
        ] {
            assert!(parse(dropped).is_err(), "{dropped}");
        }
        let longest = "a".repeat(LONGEST_COUNTER_NAME);
        assert!(parse(&format!("counter-reset: {longest}")).is_ok());
        assert!(parse(&format!("counter-reset: {longest}a")).is_err());
        assert!(parse(&format!("content: counter({longest}a)")).is_err());
        let most = "a ".repeat(MOST_COUNTERS);
        assert!(parse(&format!("counter-increment: {most}")).is_ok());
        assert!(parse(&format!("counter-increment: {most} a")).is_err());
    }

    #[test]
    fn quotes_come_in_pairs() {
        let pairs = |pairs: &[(&str, &str)]| {
            let pairs: Vec<(Arc<str>, Arc<str>)> =
                pairs.iter().map(|&(a, b)| (a.into(), b.into())).collect();
            Declared::Quotes(Quotes::Pairs(pairs.into()))
        };
        assert_eq!(
            one("quotes: '<' '>' '[' ']'"),
            pairs(&[("<", ">"), ("[", "]")])
        );
        assert_eq!(one("quotes: none"), pairs(&[]));
        assert_eq!(one("quotes: auto"), Declared::Quotes(Quotes::Auto));
        for dropped in [
            "quotes: '<'",
            "quotes: '<' '>' '['",
            "quotes: a b",
            "quotes:",
        ] {
            assert!(parse(dropped).is_err(), "{dropped}");
        }
    }

    #[test]
    fn content_is_made_of_parts() {
        let Declared::Content(Content::Parts(parts)) = one(
            "content: 'a' attr(Data-X) counter(c) COUNTER( c , lower-roman ) counters(c, '.') \
             counters(c, '-', none) open-quote close-quote no-open-quote no-close-quote",
        ) else {
            panic!();
        };
        assert_eq!(
            parts[..],
            [
                ContentPart::Text("a".into()),
                ContentPart::Attribute("data-x".into()),
                ContentPart::Counter("c".into(), ListStyle::Decimal),
                ContentPart::Counter("c".into(), ListStyle::LowerRoman),
                ContentPart::Counters("c".into(), ".".into(), ListStyle::Decimal),
                ContentPart::Counters("c".into(), "-".into(), ListStyle::None),
                ContentPart::OpenQuote,
                ContentPart::CloseQuote,
                ContentPart::NoOpenQuote,
                ContentPart::NoCloseQuote,
            ]
        );
        for dropped in [
            "content: 'a' none",
            "content: 'a' normal",
            "content: counter()",
            "content: counter('c')",
            "content: counter(none)",
            "content: counter(c, wavy)",
            "content: counter(c,)",
            "content: counters(c)",
            "content: counters(c, d)",
            "content: attr('x')",
            "content: attr(x, y)",
            "content: open-quotes",
            "content:",
        ] {
            assert!(parse(dropped).is_err(), "{dropped}");
        }
    }

    #[test]
    fn unsupported_properties_and_values_say_what_they_were() {
        assert_eq!(
            parse("column-span: all"),
            Err(Dropped::Property("column-span".into()))
        );
        assert_eq!(
            parse("display: ruby"),
            Err(Dropped::Value("display: ruby".into()))
        );
        assert_eq!(
            parse("margin-top: 10"),
            Err(Dropped::Value("margin-top: 10".into()))
        );
        assert_eq!(
            parse("content: url(x.png)"),
            Err(Dropped::Value("content: url(x.png)".into()))
        );
        assert!(parse("font-size: -1px").is_err());
        assert!(parse("margin-top: 1e30px").is_err());
        assert!(parse("color: notacolor").is_err());
    }
}
