//! What a style says about columns (CSS Multi-column Layout) and about where text may be
//! divided between them (CSS Fragmentation).
//!
//! `column-span` is not read, so that `@supports` and the ignored list say that nothing goes
//! over several columns here.

use super::values::{self, Declared, Length, Property};
use super::{Border, BorderStyle, Color, Size, Source, absolute, bits, packed};
use crate::css::parser::Sibling;

/// Whether a box may be divided somewhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Break {
    #[default]
    Auto,
    Avoid,
    /// A new column starts there. Never for `break-inside`.
    Column,
}

/// Only `orphans` and `widows` are inherited.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnStyle {
    /// `None` is `auto`. At least 1.
    pub count: Option<u32>,
    pub width: Option<f32>,
    /// `column-fill: auto`: one column is filled after the other.
    pub fills: bool,
    /// The line between two columns, as used: no width where its style is `none`.
    pub rule: Border,
    pub before: Break,
    pub after: Break,
    pub inside: Break,
    /// The fewest lines of a paragraph at the end of a column, and at the start of one.
    pub orphans: u32,
    pub widows: u32,
}

impl ColumnStyle {
    pub(super) const INITIAL: ColumnStyle = ColumnStyle {
        count: None,
        width: None,
        fills: false,
        rule: Border {
            width: 0.0,
            style: BorderStyle::None,
            color: Color::BLACK,
        },
        before: Break::Auto,
        after: Break::Auto,
        inside: Break::Auto,
        orphans: 2,
        widows: 2,
    };

    /// What is inside a box takes only the numbers of lines from it.
    pub(super) fn inherited(&self) -> ColumnStyle {
        ColumnStyle {
            orphans: self.orphans,
            widows: self.widows,
            ..ColumnStyle::INITIAL
        }
    }

    /// Whether a box that can have columns has them, be it only one.
    pub fn divides(&self) -> bool {
        self.count.is_some() || self.width.is_some()
    }

    pub(super) fn key(&self) -> [u32; 7] {
        [
            self.count.unwrap_or(0),
            u32::from(self.width.is_some())
                | u32::from(self.fills) << 1
                | (self.before as u32) << 2
                | (self.after as u32) << 4
                | (self.inside as u32) << 6
                | (self.rule.style as u32) << 8,
            self.width.map_or(0, bits),
            bits(self.rule.width),
            packed(self.rule.color),
            self.orphans,
            self.widows,
        ]
    }
}

/// `columns` sets the first two.
pub(super) const COLUMNS: [Property; 2] = [Property::ColumnWidth, Property::ColumnCount];
pub(super) const RULE: [Property; 3] = [
    Property::ColumnRuleWidth,
    Property::ColumnRuleStyle,
    Property::ColumnRuleColor,
];

/// Reads one of these properties by the name it was written with.
pub(super) fn read(property: Property, name: &str, values: &[Sibling<'_>]) -> Option<Declared> {
    let [item] = values else {
        return None;
    };
    let word = values::keyword(item.0);
    match property {
        Property::ColumnCount => count(*item),
        Property::ColumnWidth => width(*item),
        Property::ColumnFill => match word.as_str() {
            "auto" => Some(Declared::ColumnFill { fills: true }),
            "balance" => Some(Declared::ColumnFill { fills: false }),
            _ => None,
        },
        Property::Orphans | Property::Widows => {
            let lines = u32::try_from(values::integer(*item)?).ok()?;
            (lines > 0).then_some(Declared::Lines(lines))
        }
        _ => {
            let read = breaks(name, &word)?;
            let inside = property == Property::BreakInside;
            let is_avoid = word == "auto" || word.starts_with("avoid");
            (!inside || is_avoid).then_some(Declared::Break(read))
        }
    }
}

/// The old names have words of their own. There are no pages here, so that words about those
/// change nothing.
fn breaks(name: &str, word: &str) -> Option<Break> {
    Some(match (name, word) {
        (_, "auto") => Break::Auto,
        (_, "avoid") => Break::Avoid,
        ("-webkit-column-break-before" | "-webkit-column-break-after", "always") => Break::Column,
        ("page-break-before" | "page-break-after", "always" | "left" | "right") => Break::Auto,
        ("break-before" | "break-after" | "break-inside", word) => match word {
            "column" => Break::Column,
            "avoid-column" => Break::Avoid,
            "avoid-page" | "page" | "left" | "right" | "recto" | "verso" => Break::Auto,
            _ => return None,
        },
        _ => return None,
    })
}

fn count(item: Sibling<'_>) -> Option<Declared> {
    if values::keyword(item.0) == "auto" {
        return Some(Declared::ColumnCount(None));
    }
    let count = values::integer(item)?;
    // One that is worked out is cut to what there can be.
    let count = if crate::css::math::is_math(item.0) {
        count.max(1)
    } else {
        count
    };
    let count = u32::try_from(count).ok().filter(|&count| count > 0)?;
    Some(Declared::ColumnCount(Some(count)))
}

fn width(item: Sibling<'_>) -> Option<Declared> {
    if values::keyword(item.0) == "auto" {
        return Some(Declared::ColumnWidth(None));
    }
    let width = values::length_from_zero(item)?;
    (!width.has_percentage()).then_some(Declared::ColumnWidth(Some(width)))
}

/// `columns`: a width and a number, in either order.
pub(super) fn shorthand(values: &[Sibling<'_>]) -> Option<Vec<(Property, Declared)>> {
    let is_auto = |item: &Sibling<'_>| values::keyword(item.0) == "auto";
    if values.is_empty() || values.len() > 2 {
        return None;
    }
    let (mut wide, mut many) = (None, None);
    for item in values.iter().filter(|item| !is_auto(item)) {
        let slot = if let Some(read) = count(*item) {
            (&mut many, read)
        } else {
            (&mut wide, width(*item)?)
        };
        if slot.0.replace(slot.1).is_some() {
            return None;
        }
    }
    let both = [
        wide.unwrap_or(Declared::ColumnWidth(None)),
        many.unwrap_or(Declared::ColumnCount(None)),
    ];
    Some(COLUMNS.into_iter().zip(both).collect())
}

/// What the winning declarations say about columns.
pub(super) fn computed<'d>(
    get: &impl Fn(Property) -> Source<'d>,
    parent: &ColumnStyle,
    color: Color,
    length: &impl Fn(&Length) -> Size,
) -> ColumnStyle {
    let initial = ColumnStyle::INITIAL;
    let breaks = |property, parent: Break| match get(property) {
        Source::Own(Declared::Break(says)) => *says,
        Source::Parent => parent,
        _ => Break::Auto,
    };
    let lines = |property, parent: u32, initial: u32| match get(property) {
        Source::Own(Declared::Lines(lines)) => *lines,
        Source::Parent => parent,
        _ => initial,
    };
    let style = match get(Property::ColumnRuleStyle) {
        Source::Own(Declared::BorderStyle(style)) => *style,
        Source::Parent => parent.rule.style,
        _ => initial.rule.style,
    };
    let width = match get(Property::ColumnRuleWidth) {
        Source::Own(Declared::Length(width)) => length(width).resolve(0.0).max(0.0),
        Source::Parent => parent.rule.width,
        _ => values::MEDIUM_BORDER,
    };
    ColumnStyle {
        count: match get(Property::ColumnCount) {
            Source::Own(Declared::ColumnCount(count)) => *count,
            Source::Parent => parent.count,
            _ => initial.count,
        },
        width: match get(Property::ColumnWidth) {
            Source::Own(Declared::ColumnWidth(width)) => width
                .as_ref()
                .map(|width| length(width).resolve(0.0).max(0.0)),
            Source::Parent => parent.width,
            _ => initial.width,
        },
        fills: match get(Property::ColumnFill) {
            Source::Own(Declared::ColumnFill { fills }) => *fills,
            Source::Parent => parent.fills,
            _ => initial.fills,
        },
        rule: Border {
            width: match style {
                BorderStyle::None | BorderStyle::Hidden => 0.0,
                _ => width,
            },
            style,
            color: match get(Property::ColumnRuleColor) {
                Source::Own(Declared::Color(own)) => absolute(own, color),
                Source::Parent => parent.rule.color,
                _ => color,
            },
        },
        before: breaks(Property::BreakBefore, parent.before),
        after: breaks(Property::BreakAfter, parent.after),
        inside: breaks(Property::BreakInside, parent.inside),
        orphans: lines(Property::Orphans, parent.orphans, initial.orphans),
        widows: lines(Property::Widows, parent.widows, initial.widows),
    }
}
