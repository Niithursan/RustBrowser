//! The properties the engine supports so far, read from declarations, and
//! their computed values.
//!
//! A property or value the engine does not support is treated as if the page
//! never wrote it, as the CSS standard does with invalid ones; the reader says
//! which, for the page's list of what it ignored. Properties arrive here only
//! when layout and drawing honour them: `display` (`block`, `inline`, `none`),
//! `color`, `font-family`, `font-size`, the margins and, for `::before` and
//! `::after`, `content` made of strings.

use crate::css::color;
use crate::css::parser::{Declaration, Value, siblings, to_text};
use crate::css::tokenizer::Token;
use crate::font::Family;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Display {
    Block,
    Inline,
    None,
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
}

impl Property {
    pub const COUNT: usize = 9;

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn inherited(self) -> bool {
        matches!(
            self,
            Property::Color | Property::FontFamily | Property::FontSize
        )
    }
}

/// A length as written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Px(f32),
    Em(f32),
    Rem(f32),
    Ex(f32),
    Ch(f32),
    Percent(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LengthOrAuto {
    Length(Length),
    Auto,
}

/// `font-size` as written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FontSize {
    /// `xx-small` to `xxx-large`: a factor of `medium`.
    Keyword(f32),
    /// `smaller`, `larger`, `em` and percentages: a factor of the parent's.
    Relative(f32),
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
    Text(Arc<str>),
}

/// A declared value, keywords that apply to every property included.
#[derive(Clone, Debug, PartialEq)]
pub enum Declared {
    Inherit,
    Initial,
    Unset,
    Display(Display),
    Color(color::Color),
    FontFamily(FontFamily),
    FontSize(FontSize),
    Margin(LengthOrAuto),
    Content(Content),
}

/// Why a declaration was dropped, for the developer list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dropped {
    /// A property the engine does not support (or that does not exist).
    Property(String),
    /// A value the engine does not support (or that is invalid).
    Value(String),
}

/// The longest text of a dropped value kept for the developer list.
const DROPPED_TEXT: usize = 80;

/// Reads one declaration into the properties it sets: a shorthand sets
/// several.
pub fn read(declaration: &Declaration) -> Result<Vec<(Property, Declared)>, Dropped> {
    let name = declaration.name.to_ascii_lowercase();
    let values: Vec<(&Value, &[Value])> = siblings(&declaration.value)
        .filter(|(v, _)| !v.is_whitespace())
        .collect();
    let dropped = || {
        Dropped::Value(format!(
            "{name}: {}",
            to_text(&declaration.value, DROPPED_TEXT)
        ))
    };
    let property = match name.as_str() {
        "display" => Property::Display,
        "color" => Property::Color,
        "font-family" => Property::FontFamily,
        "font-size" => Property::FontSize,
        "margin-top" => Property::MarginTop,
        "margin-right" => Property::MarginRight,
        "margin-bottom" => Property::MarginBottom,
        "margin-left" => Property::MarginLeft,
        "content" => Property::Content,
        "margin" => {
            return margin_shorthand(&values).ok_or_else(dropped);
        }
        _ if name.starts_with("--") => {
            return Err(Dropped::Property("custom properties".to_owned()));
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
        | Property::MarginLeft => match values.as_slice() {
            [one] => length_or_auto(one.0).map(Declared::Margin),
            _ => None,
        },
        Property::Content => content(&values),
    };
    value.map(|v| vec![(property, v)]).ok_or_else(dropped)
}

fn ident(value: &Value) -> Option<&str> {
    match value {
        Value::Token(Token::Ident(name)) => Some(name),
        _ => None,
    }
}

fn global_keyword(values: &[(&Value, &[Value])]) -> Option<Declared> {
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

fn display(values: &[(&Value, &[Value])]) -> Option<Declared> {
    let [only] = values else {
        return None;
    };
    Some(Declared::Display(
        match ident(only.0)?.to_ascii_lowercase().as_str() {
            "block" => Display::Block,
            "inline" => Display::Inline,
            "none" => Display::None,
            _ => return None,
        },
    ))
}

/// A length, a percentage, or a unitless zero.
pub fn length(value: &Value) -> Option<Length> {
    match value {
        Value::Token(Token::Number(n)) if n.value == 0.0 => Some(Length::Px(0.0)),
        Value::Token(Token::Percentage(n)) => Some(Length::Percent(finite(n.value)?)),
        Value::Token(Token::Dimension { number, unit }) => {
            let n = finite(number.value)?;
            Some(match unit.to_ascii_lowercase().as_str() {
                "px" => Length::Px(n),
                "em" => Length::Em(n),
                "rem" => Length::Rem(n),
                "ex" => Length::Ex(n),
                "ch" => Length::Ch(n),
                "in" => Length::Px(finite(f64::from(n) * 96.0)?),
                "cm" => Length::Px(finite(f64::from(n) * 96.0 / 2.54)?),
                "mm" => Length::Px(finite(f64::from(n) * 96.0 / 25.4)?),
                "q" => Length::Px(finite(f64::from(n) * 96.0 / 101.6)?),
                "pt" => Length::Px(finite(f64::from(n) * 96.0 / 72.0)?),
                "pc" => Length::Px(finite(f64::from(n) * 16.0)?),
                _ => return None,
            })
        }
        _ => None,
    }
}

/// Values beyond this many pixels are refused, so that sums of them stay
/// finite and exact enough.
const LARGEST: f64 = 1.0e7;

fn finite(value: impl Into<f64>) -> Option<f32> {
    let value = value.into();
    (value.is_finite() && value.abs() <= LARGEST).then_some(value as f32)
}

fn length_or_auto(value: &Value) -> Option<LengthOrAuto> {
    if ident(value).is_some_and(|word| word.eq_ignore_ascii_case("auto")) {
        return Some(LengthOrAuto::Auto);
    }
    length(value).map(LengthOrAuto::Length)
}

fn margin_shorthand(values: &[(&Value, &[Value])]) -> Option<Vec<(Property, Declared)>> {
    const SIDES: [Property; 4] = [
        Property::MarginTop,
        Property::MarginRight,
        Property::MarginBottom,
        Property::MarginLeft,
    ];
    if let Some(keyword) = global_keyword(values) {
        return Some(SIDES.iter().map(|&p| (p, keyword.clone())).collect());
    }
    let read: Vec<LengthOrAuto> = values
        .iter()
        .map(|v| length_or_auto(v.0))
        .collect::<Option<_>>()?;
    let [top, right, bottom, left] = match read.as_slice() {
        [all] => [*all; 4],
        [vertical, horizontal] => [*vertical, *horizontal, *vertical, *horizontal],
        [top, horizontal, bottom] => [*top, *horizontal, *bottom, *horizontal],
        [top, right, bottom, left] => [*top, *right, *bottom, *left],
        _ => return None,
    };
    Some(
        SIDES
            .into_iter()
            .zip([top, right, bottom, left])
            .map(|(p, v)| (p, Declared::Margin(v)))
            .collect(),
    )
}

fn font_size(values: &[(&Value, &[Value])]) -> Option<Declared> {
    let [only] = values else {
        return None;
    };
    if let Some(word) = ident(only.0) {
        let factor = match word.to_ascii_lowercase().as_str() {
            "xx-small" => 3.0 / 5.0,
            "x-small" => 3.0 / 4.0,
            "small" => 8.0 / 9.0,
            "medium" => 1.0,
            "large" => 6.0 / 5.0,
            "x-large" => 3.0 / 2.0,
            "xx-large" => 2.0,
            "xxx-large" => 3.0,
            "smaller" => return Some(Declared::FontSize(FontSize::Relative(1.0 / 1.2))),
            "larger" => return Some(Declared::FontSize(FontSize::Relative(1.2))),
            _ => return None,
        };
        return Some(Declared::FontSize(FontSize::Keyword(factor)));
    }
    let size = match length(only.0)? {
        Length::Em(n) => FontSize::Relative(n),
        Length::Percent(n) => FontSize::Relative(n / 100.0),
        other => FontSize::Length(other),
    };
    let negative = match size {
        FontSize::Relative(n) | FontSize::Keyword(n) => n < 0.0,
        FontSize::Length(
            Length::Px(n)
            | Length::Em(n)
            | Length::Rem(n)
            | Length::Ex(n)
            | Length::Ch(n)
            | Length::Percent(n),
        ) => n < 0.0,
    };
    (!negative).then_some(Declared::FontSize(size))
}

/// The family a name stands for, if the engine has one like it. The shipped
/// Liberation fonts have the widths of Times New Roman, Arial and Courier New.
fn family_named(name: &str) -> Option<Family> {
    match name.to_ascii_lowercase().as_str() {
        "liberation serif" | "times new roman" | "times" => Some(Family::Serif),
        "liberation sans" | "arial" | "helvetica" | "helvetica neue" => Some(Family::Sans),
        "liberation mono" | "courier new" | "courier" => Some(Family::Mono),
        _ => None,
    }
}

fn font_family(values: &[(&Value, &[Value])]) -> Option<Declared> {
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

/// `content`: `normal`, `none`, or strings. Counters, quotes, `attr()` and
/// pictures come with the Lists test page.
fn content(values: &[(&Value, &[Value])]) -> Option<Declared> {
    if let [only] = values {
        match ident(only.0).map(str::to_ascii_lowercase).as_deref() {
            Some("normal") => return Some(Declared::Content(Content::Normal)),
            Some("none") => return Some(Declared::Content(Content::None)),
            Some(_) => return None,
            None => {}
        }
    }
    let mut text = String::new();
    for (value, _) in values {
        match value {
            Value::Token(Token::String { value, .. }) => text.push_str(value),
            _ => return None,
        }
    }
    (!values.is_empty()).then(|| Declared::Content(Content::Text(text.into())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::parser::one_declaration;

    fn parse(text: &str) -> Result<Vec<(Property, Declared)>, Dropped> {
        read(&one_declaration(text).unwrap())
    }

    fn one(text: &str) -> Declared {
        let mut read = parse(text).unwrap();
        assert_eq!(read.len(), 1, "{text}");
        read.remove(0).1
    }

    #[test]
    fn supported_values_are_read() {
        assert_eq!(one("display: BLOCK"), Declared::Display(Display::Block));
        assert_eq!(one("color: inherit"), Declared::Inherit);
        assert_eq!(
            one("margin-top: 2em"),
            Declared::Margin(LengthOrAuto::Length(Length::Em(2.0)))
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
            Declared::Content(Content::Text("ab".into()))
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
    fn unsupported_properties_and_values_say_what_they_were() {
        assert_eq!(parse("float: left"), Err(Dropped::Property("float".into())));
        assert_eq!(
            parse("--x: 1"),
            Err(Dropped::Property("custom properties".into()))
        );
        assert_eq!(
            parse("display: flex"),
            Err(Dropped::Value("display: flex".into()))
        );
        assert_eq!(
            parse("margin-top: 10"),
            Err(Dropped::Value("margin-top: 10".into()))
        );
        assert_eq!(
            parse("content: counter(x)"),
            Err(Dropped::Value("content: counter(x)".into()))
        );
        assert!(parse("font-size: -1px").is_err());
        assert!(parse("margin-top: 1e30px").is_err());
        assert!(parse("color: notacolor").is_err());
    }
}
