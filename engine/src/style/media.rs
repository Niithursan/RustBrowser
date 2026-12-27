//! Media queries (Media Queries 4): what a style sheet asks of the screen and the page
//! area. Whatever never changes while a page is open is decided when a query is read; what
//! is left goes by the page area ([`MediaList::holds`]).

use super::Ignored;
use super::values::{self, Length};
use crate::Viewport;
use crate::css::condition::{Condition, is_word};
use crate::css::math::{self, Read, Unit, Units};
use crate::css::parser::{Sibling, Value, siblings, to_text};
use crate::css::tokenizer::Token;
use std::cmp::Ordering;

/// The longest question kept for the ignored list.
const NOTE_TEXT: usize = 60;

/// What a length to be worked out takes besides the question that has it, and a list of
/// questions besides those.
const LENGTH_MEMORY: usize = 150;

/// A list of media queries, of which one has to hold.
#[derive(Clone, Debug, PartialEq)]
pub enum MediaList {
    Always,
    /// Whatever size the page area has.
    Never,
    /// If one of these does.
    GoesByArea(Vec<Condition<Test>>),
}

/// A question about the screen or the page area.
#[derive(Clone, Debug, PartialEq)]
pub enum Test {
    /// The answer is always the same; `None` if the engine does not know the question.
    Fixed(Option<bool>),
    /// Whether the page area's width or height is so in relation to a length.
    Length(Side, Relation, Length),
    /// The same for its width divided by its height, as a fraction.
    Ratio(Relation, f64, f64),
    /// For how many screen pixels make one CSS pixel.
    Resolution(Relation, f64),
    /// Whether it is at least as tall as it is wide.
    Portrait(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Width,
    Height,
}

/// How what is asked about compares with what the page wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    Less,
    AtMost,
    Equal,
    AtLeast,
    More,
}

impl Relation {
    fn holds(self, ordering: Option<Ordering>) -> bool {
        ordering.is_some_and(|ordering| match self {
            Relation::Less => ordering.is_lt(),
            Relation::AtMost => ordering.is_le(),
            Relation::Equal => ordering.is_eq(),
            Relation::AtLeast => ordering.is_ge(),
            Relation::More => ordering.is_gt(),
        })
    }

    /// The same with its sides swapped.
    fn turned(self) -> Relation {
        match self {
            Relation::Less => Relation::More,
            Relation::AtMost => Relation::AtLeast,
            Relation::Equal => Relation::Equal,
            Relation::AtLeast => Relation::AtMost,
            Relation::More => Relation::Less,
        }
    }

    fn is_less(self) -> bool {
        matches!(self, Relation::Less | Relation::AtMost)
    }
}

/// What a feature that is compared is made of.
#[derive(Clone, Copy)]
enum Compared {
    Side(Side),
    Ratio,
    Resolution,
    /// The same, as a number.
    PixelRatio,
    /// A whole number that never changes.
    Whole(f64),
}

/// The feature with this name that is compared with a value. The page area counts as the
/// whole screen, which is nothing a page needs to know.
fn compared(name: &str) -> Option<Compared> {
    Some(match name {
        "width" | "device-width" => Compared::Side(Side::Width),
        "height" | "device-height" => Compared::Side(Side::Height),
        "aspect-ratio" | "device-aspect-ratio" => Compared::Ratio,
        "resolution" => Compared::Resolution,
        "-webkit-device-pixel-ratio" => Compared::PixelRatio,
        "color" => Compared::Whole(8.0),
        "color-index" | "monochrome" => Compared::Whole(0.0),
        _ => return None,
    })
}

/// The features that are one of some words: the words, and which of them it is here.
const WORDS: [(&str, &[&str], &str); 18] = [
    ("prefers-color-scheme", &["light", "dark"], "light"),
    (
        "prefers-reduced-motion",
        &["no-preference", "reduce"],
        "no-preference",
    ),
    (
        "prefers-reduced-transparency",
        &["no-preference", "reduce"],
        "no-preference",
    ),
    (
        "prefers-reduced-data",
        &["no-preference", "reduce"],
        "no-preference",
    ),
    (
        "prefers-contrast",
        &["no-preference", "more", "less", "custom"],
        "no-preference",
    ),
    ("forced-colors", &["none", "active"], "none"),
    ("inverted-colors", &["none", "inverted"], "none"),
    ("hover", &["none", "hover"], "hover"),
    ("any-hover", &["none", "hover"], "hover"),
    ("pointer", &["none", "coarse", "fine"], "fine"),
    ("any-pointer", &["none", "coarse", "fine"], "fine"),
    ("update", &["none", "slow", "fast"], "fast"),
    ("overflow-block", &["none", "scroll", "paged"], "scroll"),
    ("overflow-inline", &["none", "scroll"], "scroll"),
    // The engine runs none.
    ("scripting", &["none", "initial-only", "enabled"], "none"),
    (
        "display-mode",
        &["fullscreen", "standalone", "minimal-ui", "browser"],
        "browser",
    ),
    ("color-gamut", &["srgb", "p3", "rec2020"], "srgb"),
    ("dynamic-range", &["standard", "high"], "standard"),
];

impl MediaList {
    /// Reads a list, of which an empty one always holds. What the engine does not know goes
    /// on the ignored list.
    pub fn read(values: &[Value], ignored: &mut Ignored) -> MediaList {
        let items: Vec<Sibling<'_>> = siblings(values).collect();
        if items.iter().all(|item| item.0.is_whitespace()) {
            return MediaList::Always;
        }
        let mut open = Vec::new();
        for query in items.split(|item| matches!(item.0, Value::Token(Token::Comma))) {
            let words = query.iter().filter(|item| !item.0.is_whitespace());
            let Some(query) = query_of(&words.copied().collect::<Vec<_>>(), ignored) else {
                continue;
            };
            match decided(&query) {
                Some(Some(true)) => return MediaList::Always,
                Some(_) => {}
                None => open.push(query),
            }
        }
        if open.is_empty() {
            MediaList::Never
        } else {
            MediaList::GoesByArea(open)
        }
    }

    /// About how much memory it takes, with what a length to be worked out has in it.
    pub fn memory(&self) -> usize {
        match self {
            MediaList::Always | MediaList::Never => 0,
            MediaList::GoesByArea(any) => {
                let count = any.iter().map(Condition::count).sum::<usize>();
                count * (size_of::<Condition<Test>>() + LENGTH_MEMORY)
            }
        }
    }

    pub fn holds(&self, viewport: Viewport) -> bool {
        match self {
            MediaList::Always => true,
            MediaList::Never => false,
            MediaList::GoesByArea(any) => {
                let holds = |query: &Condition<Test>| query.answer(&|test| test.answer(viewport));
                any.iter().any(|query| holds(query) == Some(true))
            }
        }
    }
}

/// What a query comes to whatever the page area is, if that is so.
fn decided(query: &Condition<Test>) -> Option<Option<bool>> {
    let fixed = query.answer(&|test| match test {
        Test::Fixed(answer) => *answer,
        _ => None,
    });
    // An answer comes from what is fixed, and without one it is still open.
    match fixed {
        None if has_open(query) => None,
        fixed => Some(fixed),
    }
}

fn has_open(query: &Condition<Test>) -> bool {
    match query {
        Condition::Is(test) => !matches!(test, Test::Fixed(_)),
        Condition::Not(inside) => has_open(inside),
        Condition::All(all) | Condition::Any(all) => all.iter().any(has_open),
    }
}

/// One query from its words, `None` for one that is not valid, which never holds.
fn query_of(words: &[Sibling<'_>], ignored: &mut Ignored) -> Option<Condition<Test>> {
    let word = |at: usize| match words.get(at)?.0 {
        Value::Token(Token::Ident(word)) => Some(word.to_ascii_lowercase()),
        _ => None,
    };
    let first = word(0);
    let prefix = first.as_deref().filter(|w| matches!(*w, "not" | "only"));
    let kind_at = usize::from(prefix.is_some());
    let Some(kind) = word(kind_at) else {
        return Condition::read(words, &mut |item| test(item, ignored));
    };
    if matches!(kind.as_str(), "not" | "only" | "and" | "or" | "layer") {
        return None;
    }
    // Every other kind is one that this is not, whether anybody knows it or not.
    let is_kind = Condition::Is(Test::Fixed(Some(matches!(kind.as_str(), "all" | "screen"))));
    let rest = words.get(kind_at + 1..).unwrap_or_default();
    let query = match rest.split_first() {
        None => is_kind,
        Some((and, rest)) if is_word(*and, "and") => {
            // It needs brackets here.
            if rest.iter().any(|word| is_word(*word, "or")) {
                return None;
            }
            let rest = Condition::read(rest, &mut |item| test(item, ignored))?;
            Condition::All(vec![is_kind, rest])
        }
        Some(_) => return None,
    };
    Some(if prefix == Some("not") {
        Condition::Not(Box::new(query))
    } else {
        query
    })
}

/// Reads one question in brackets.
fn test(item: Sibling<'_>, ignored: &mut Ignored) -> Condition<Test> {
    let read = match item.0 {
        Value::Block { .. } => feature(item.1),
        _ => None,
    };
    read.unwrap_or_else(|| {
        let text = match item.0 {
            Value::Function { name, .. } => format!("{}()", name.to_ascii_lowercase()),
            _ => format!("({})", to_text(item.1, NOTE_TEXT)),
        };
        ignored.note(format!("@media {text}"));
        Condition::Is(Test::Fixed(None))
    })
}

/// `None` for a feature or value that the engine does not know.
fn feature(contents: &[Value]) -> Option<Condition<Test>> {
    let items: Vec<Sibling<'_>> = siblings(contents).collect();
    let (parts, relations) = sides(&items)?;
    if let ([least, name, most], [first, second]) = (parts.as_slice(), relations.as_slice()) {
        if first.is_less() != second.is_less() || relations.contains(&Relation::Equal) {
            return None;
        }
        let feature = compared(&name_in(name)?)?;
        let both = [
            compare(feature, first.turned(), least)?,
            compare(feature, *second, most)?,
        ];
        return Some(Condition::All(both.map(Condition::Is).into()));
    }
    let test = match (parts.as_slice(), relations.as_slice()) {
        ([only], []) => {
            let name = name_in(only.get(..1)?)?;
            match only.get(1..)? {
                [] => with_nothing(&name),
                [(Value::Token(Token::Colon), _), value @ ..] => with_value(&name, value),
                _ => None,
            }
        }
        ([one, other], [relation]) => match name_in(one) {
            Some(name) if compared(&name).is_some() => compare(compared(&name)?, *relation, other),
            _ => compare(compared(&name_in(other)?)?, relation.turned(), one),
        },
        _ => None,
    };
    test.map(Condition::Is)
}

/// The parts of a question with `<`, `>` and `=` between them, without white space.
type Parts<'v> = (Vec<Vec<Sibling<'v>>>, Vec<Relation>);

fn sides<'v>(items: &[Sibling<'v>]) -> Option<Parts<'v>> {
    let mut parts = vec![Vec::new()];
    let mut relations = Vec::new();
    let mut at = 0;
    let delim = |at: usize| match items.get(at)?.0 {
        Value::Token(Token::Delim(c)) => Some(*c),
        _ => None,
    };
    while let Some(item) = items.get(at) {
        let or_equal = delim(at + 1) == Some('=');
        let relation = match delim(at) {
            Some('<') if or_equal => Some(Relation::AtMost),
            Some('<') => Some(Relation::Less),
            Some('>') if or_equal => Some(Relation::AtLeast),
            Some('>') => Some(Relation::More),
            Some('=') => Some(Relation::Equal),
            _ => None,
        };
        at += 1;
        match relation {
            Some(relation) => {
                at += usize::from(matches!(relation, Relation::AtMost | Relation::AtLeast));
                relations.push(relation);
                parts.push(Vec::new());
            }
            None if item.0.is_whitespace() => {}
            None => parts.last_mut()?.push(*item),
        }
    }
    Some((parts, relations))
}

/// The name that this is, if it is nothing else.
fn name_in(part: &[Sibling<'_>]) -> Option<String> {
    match part {
        [(Value::Token(Token::Ident(name)), _)] => Some(name.to_ascii_lowercase()),
        _ => None,
    }
}

/// `(name)`: whether it is anything but nothing.
fn with_nothing(name: &str) -> Option<Test> {
    let holds = match compared(name) {
        Some(Compared::Whole(n)) => n != 0.0,
        // The page area is never empty.
        Some(_) => true,
        None if name == "orientation" => true,
        None if name == "grid" => false,
        None => {
            let (_, _, own) = WORDS.iter().find(|(own, ..)| *own == name)?;
            !matches!(*own, "none" | "no-preference")
        }
    };
    Some(Test::Fixed(Some(holds)))
}

/// `(name: value)`.
fn with_value(name: &str, value: &[Sibling<'_>]) -> Option<Test> {
    if let Some(feature) = compared(name) {
        return compare(feature, Relation::Equal, value);
    }
    for (prefix, relation) in [("min-", Relation::AtLeast), ("max-", Relation::AtMost)] {
        // `-webkit-min-device-pixel-ratio` has it in the middle.
        let plain = match name.strip_prefix("-webkit-") {
            Some(rest) => rest
                .strip_prefix(prefix)
                .map(|rest| format!("-webkit-{rest}")),
            None => name.strip_prefix(prefix).map(str::to_owned),
        };
        if let Some(plain) = plain {
            return compare(compared(&plain)?, relation, value);
        }
    }
    if name == "grid" {
        return whole(value).map(|n| Test::Fixed(Some(n == 0.0)));
    }
    let word = name_in(value)?;
    if name == "orientation" {
        return match word.as_str() {
            "portrait" => Some(Test::Portrait(true)),
            "landscape" => Some(Test::Portrait(false)),
            _ => None,
        };
    }
    let (_, words, own) = WORDS.iter().find(|(own, ..)| *own == name)?;
    words
        .contains(&word.as_str())
        .then(|| Test::Fixed(Some(*own == word)))
}

fn compare(feature: Compared, relation: Relation, value: &[Sibling<'_>]) -> Option<Test> {
    let one = || match value {
        [one] => Some(*one),
        _ => None,
    };
    Some(match feature {
        Compared::Side(side) => {
            let length = values::length(one()?)?;
            if length.has_percentage() {
                return None;
            }
            Test::Length(side, relation, length)
        }
        Compared::Ratio => {
            let number = |item| number(item).filter(|n| *n >= 0.0);
            let (width, height) = match value {
                [width] => (number(*width)?, 1.0),
                [width, (Value::Token(Token::Delim('/')), _), height] => {
                    (number(*width)?, number(*height)?)
                }
                _ => return None,
            };
            // Nothing in nothing is as much as anything in nothing: more than any.
            let is_nothing = width == 0.0 && height == 0.0;
            Test::Ratio(relation, if is_nothing { 1.0 } else { width }, height)
        }
        Compared::Resolution => Test::Resolution(relation, resolution(one()?)?),
        Compared::PixelRatio => Test::Resolution(relation, number(one()?)?),
        Compared::Whole(own) => {
            let holds = relation.holds(own.partial_cmp(&whole(value)?));
            Test::Fixed(Some(holds))
        }
    })
}

fn number(item: Sibling<'_>) -> Option<f64> {
    match item.0 {
        Value::Token(Token::Number(n)) => Some(n.value),
        _ => match math::read(item.0, item.1)? {
            Read::Number(n) => Some(n),
            _ => None,
        },
    }
}

fn whole(value: &[Sibling<'_>]) -> Option<f64> {
    let [one] = value else {
        return None;
    };
    number(*one).filter(|n| n.fract() == 0.0)
}

/// In screen pixels for each CSS pixel.
fn resolution((value, _): Sibling<'_>) -> Option<f64> {
    let Value::Token(Token::Dimension { number, unit }) = value else {
        return None;
    };
    let factor = match unit.to_ascii_lowercase().as_str() {
        "dppx" | "x" => 1.0,
        "dpi" => 1.0 / 96.0,
        "dpcm" => 2.54 / 96.0,
        _ => return None,
    };
    Some(number.value * factor)
}

impl Test {
    fn answer(&self, viewport: Viewport) -> Option<bool> {
        let area = viewport.css_area();
        match self {
            Test::Fixed(answer) => *answer,
            Test::Length(side, relation, length) => {
                let own = match side {
                    Side::Width => area.width,
                    Side::Height => area.height,
                };
                Some(relation.holds(own.partial_cmp(&in_pixels(length, viewport))))
            }
            Test::Ratio(relation, width, height) => {
                // Without dividing, so that equal ones are equal.
                let own = f64::from(viewport.width) * height;
                let asked = f64::from(viewport.height) * width;
                Some(relation.holds(own.partial_cmp(&asked)))
            }
            Test::Resolution(relation, asked) => {
                // As exact as the scale is.
                let ordering = viewport.scale.partial_cmp(&(*asked as f32));
                Some(relation.holds(ordering))
            }
            Test::Portrait(asked) => Some((viewport.height >= viewport.width) == *asked),
        }
    }
}

/// A length in a query. A style sheet's own fonts do not count there, but those that a page
/// has without any.
fn in_pixels(length: &Length, viewport: Viewport) -> f32 {
    let units = Units {
        em: 16.0,
        rem: 16.0,
        ex: 8.0,
        ch: 8.0,
        area: viewport.css_area(),
    };
    match length {
        Length::Px(px) => *px,
        Length::Relative(n, unit) => n * units.of(*unit),
        // Refused when it was read.
        Length::Percent(_) => 0.0,
        Length::Math(math) => values::cut(match math.with_units(&units) {
            math::Length::Px(px) => px,
            _ => 0.0,
        }),
    }
}

/// Which sides of the page area something goes by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sides {
    pub width: bool,
    pub height: bool,
}

impl Sides {
    /// Those that the units in these values go by.
    pub fn in_values(values: &[Value]) -> Sides {
        let units = values.iter().filter_map(|value| match value {
            // Every unit that goes by the area has a `v` in it, and few others do.
            Value::Token(Token::Dimension { unit, .. }) if unit.contains(['v', 'V']) => {
                Unit::named(unit)
            }
            _ => None,
        });
        units.fold(Sides::default(), |sides, unit| match unit {
            Unit::Width => sides.with(Sides {
                width: true,
                height: false,
            }),
            Unit::Height => sides.with(Sides {
                width: false,
                height: true,
            }),
            Unit::Smaller | Unit::Larger => Sides {
                width: true,
                height: true,
            },
            Unit::Em | Unit::Rem | Unit::Ex | Unit::Ch => sides,
        })
    }

    /// Those of both.
    pub fn with(self, other: Sides) -> Sides {
        Sides {
            width: self.width || other.width,
            height: self.height || other.height,
        }
    }

    /// Whether what goes by them is the same in both page areas.
    pub fn same_in(self, one: Viewport, other: Viewport) -> bool {
        let (one, other) = (one.css_area(), other.css_area());
        (!self.width || one.width == other.width) && (!self.height || one.height == other.height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::condition;
    use crate::css::parser::component_values;

    fn read(text: &str) -> (MediaList, Vec<String>) {
        let mut ignored = Ignored::default();
        let list = MediaList::read(&component_values(text), &mut ignored);
        (list, ignored.list())
    }

    /// Whether a query holds on a screen of 800 by 600 pixels at this scale.
    fn at_scale(text: &str, scale: f32) -> bool {
        read(text).0.holds(Viewport {
            width: 800,
            height: 600,
            scale,
            scrollbar: 0,
        })
    }

    fn all_hold(queries: &[&str]) {
        for query in queries {
            assert!(at_scale(query, 1.0), "{query}");
        }
    }

    fn none_holds(queries: &[&str]) {
        for query in queries {
            assert!(!at_scale(query, 1.0), "{query}");
        }
    }

    #[test]
    fn media_types_hold_for_a_screen() {
        for always in [
            "",
            " ",
            "screen",
            "all",
            "ONLY screen",
            "not print",
            "print, screen",
            "not tv",
            "not nonsense",
            "(color), print",
        ] {
            assert_eq!(read(always), (MediaList::Always, vec![]), "{always}");
        }
        for never in [
            "print",
            "not screen",
            "tv",
            "nonsense",
            "not",
            "only",
            "and",
            "or",
            "not not all",
            "screen print",
            "screen and",
            "screen or (color)",
            "screen and print",
            "3",
            "screen and (color) or (width)",
            "(color) and (width) or (height)",
            "only (color)",
            "print and (min-width: 1px)",
            "(prefers-color-scheme: dark) and (min-width: 1px)",
        ] {
            assert_eq!(read(never).0, MediaList::Never, "{never}");
        }
    }

    #[test]
    fn the_size_of_the_page_area_is_asked_for_in_both_forms() {
        all_hold(&[
            "(width: 800px)",
            "(min-width: 800px)",
            "(max-width: 800px)",
            "(MIN-WIDTH:50em)",
            "(min-width: 0)",
            "(min-width: -5px)",
            "(max-width: 50.01rem)",
            "(min-width: calc(10px + 40em))",
            "(max-width: 100vw) and (height: 100vh)",
            "(width >= 800px)",
            "(width>=800px)",
            "(width = 800px)",
            "(800px <= width)",
            "(799px < width < 801px)",
            "(801px > width >= 800px)",
            "(height < 601px)",
            "(calc(1px * 2) < width)",
            "screen and (min-width: 700px) and (max-width: 900px)",
            "(min-width: 900px), (height)",
            "screen and ((min-width: 900px) or (orientation: landscape))",
            "only screen and (((min-width: 900px) or (height: 600px)))",
            "not screen and ((min-width: 900px) or (height: 601px))",
            "(max-device-width: 800px)",
            "(orientation: landscape)",
            "(aspect-ratio: 4/3)",
            "(min-aspect-ratio: 1)",
            "(1/1 < aspect-ratio < 16 / 9)",
            "(resolution: 1dppx)",
            "(resolution >= 96dpi)",
            "(min-resolution: 1x)",
            "(-webkit-min-device-pixel-ratio: 1)",
            "(-webkit-device-pixel-ratio: 1)",
        ]);
        none_holds(&[
            "(width: 801px)",
            "(min-width: 801px)",
            "(max-width: 799px)",
            "(width > 800px)",
            "(width < 800px)",
            "(800px < width < 900px)",
            "(orientation: portrait)",
            "(max-aspect-ratio: 1/1)",
            "(aspect-ratio > 1.4)",
            "(min-resolution: 1.5dppx)",
            "(-webkit-min-device-pixel-ratio: 1.5)",
            // More than any.
            "(min-aspect-ratio: 0/0)",
            "(aspect-ratio: 0/0)",
            "(min-aspect-ratio: 1/0)",
            "(aspect-ratio < 0/1)",
        ]);
        all_hold(&[
            "(max-aspect-ratio: 0/0)",
            "(max-aspect-ratio: 1/0)",
            "(aspect-ratio > 0/1)",
        ]);
    }

    #[test]
    fn zooming_makes_the_page_area_smaller_and_sharper() {
        assert!(at_scale("(width: 400px) and (resolution: 2dppx)", 2.0));
        assert!(at_scale("(min-resolution: 192dpi)", 2.0));
        assert!(at_scale("(aspect-ratio: 4/3)", 1.1));
        assert!(!at_scale("(min-width: 401px)", 2.0));
        assert!(at_scale("(resolution: 1.1dppx)", 1.1));
    }

    #[test]
    fn what_never_changes_is_decided_when_it_is_read() {
        for always in [
            "(prefers-color-scheme: light)",
            "(prefers-color-scheme)",
            "(prefers-reduced-motion: no-preference)",
            "(hover: hover) and (pointer: fine)",
            "(hover)",
            "(any-pointer)",
            "(color)",
            "(min-color: 8)",
            "(color >= 1)",
            "(monochrome: 0)",
            "(grid: 0)",
            "(scripting: none)",
            "(forced-colors: none)",
            "(color-gamut: srgb)",
            "not (prefers-color-scheme: dark)",
            "not all and (monochrome)",
            "((color) and (not (grid)))",
            "(width)",
        ] {
            assert_eq!(read(always), (MediaList::Always, vec![]), "{always}");
        }
        for never in [
            "(prefers-color-scheme: dark)",
            "(prefers-reduced-motion)",
            "(prefers-reduced-motion: reduce)",
            "(prefers-contrast: more)",
            "(hover: none)",
            "(pointer: coarse)",
            "(monochrome)",
            "(color-index)",
            "(grid)",
            "(scripting)",
            "(max-color: 7)",
        ] {
            assert_eq!(read(never), (MediaList::Never, vec![]), "{never}");
        }
    }

    #[test]
    fn what_nobody_knows_holds_neither_way() {
        for (query, note) in [
            ("(shiny)", "@media (shiny)"),
            ("not (shiny)", "@media (shiny)"),
            ("(shiny: 3px)", "@media (shiny: 3px)"),
            ("(width: 50%)", "@media (width: 50%)"),
            ("(width: 3)", "@media (width: 3)"),
            ("(width: 3px 4px)", "@media (width: 3px 4px)"),
            ("(min-width)", "@media (min-width)"),
            ("(min-width > 3px)", "@media (min-width > 3px)"),
            (
                "(prefers-color-scheme: blue)",
                "@media (prefers-color-scheme: blue)",
            ),
            (
                "not (prefers-color-scheme: blue)",
                "@media (prefers-color-scheme: blue)",
            ),
            ("(1px < width > 0px)", "@media (1px < width > 0px)"),
            ("(1px = width = 1px)", "@media (1px = width = 1px)"),
            ("shiny(3px)", "@media shiny()"),
            ("(color) and (shiny)", "@media (shiny)"),
            ("(not (shiny))", "@media (shiny)"),
        ] {
            assert_eq!(read(query), (MediaList::Never, vec![note.to_owned()]));
        }
        // What is known can still decide.
        all_hold(&["(shiny) or (width > 1px)", "(shiny), (color)"]);
        none_holds(&["not ((shiny) or (width > 1px))"]);
        assert!(at_scale("not ((shiny) and (width < 1px))", 1.0));
    }

    #[test]
    fn conditions_nest_to_a_limit() {
        let nested = |deep: usize| "(".repeat(deep) + "(color)" + &")".repeat(deep);
        assert_eq!(read(&nested(condition::MOST_DEPTH)).0, MediaList::Always);
        assert_eq!(read(&nested(condition::MOST_DEPTH + 1)).0, MediaList::Never);
        assert_eq!(read(&nested(100_000)).0, MediaList::Never);
        let not = |deep: usize| "(not ".repeat(deep) + "(color)" + &")".repeat(deep);
        assert_eq!(read(&not(condition::MOST_DEPTH)).0, MediaList::Always);
    }

    #[test]
    fn units_say_which_sides_they_go_by() {
        let sides = |text: &str| {
            let Sides { width, height } = Sides::in_values(&component_values(text));
            (width, height)
        };
        assert_eq!(sides("1px 2em 3% 4rem"), (false, false));
        assert_eq!(sides("1px calc(2px + 3VW)"), (true, false));
        assert_eq!(sides("var(--x, 3dvh)"), (false, true));
        assert_eq!(sides("1svi 1lvb"), (true, true));
        assert_eq!(sides("1vmin"), (true, true));
        assert_eq!(sides("1dvmax"), (true, true));
    }
}
