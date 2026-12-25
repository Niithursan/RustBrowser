//! `calc()`, `min()`, `max()` and `clamp()` (CSS Values and Units 4, section 10).
//!
//! Everything that is known is worked out while they are read. What is left of a
//! length is a sum with one part for each unit, and the choices (`min()` and `max()`)
//! that wait for the font, the page area or what a percentage is of. Numbers are always known, as
//! the functions that would make one of a length are not supported.
//!
//! A page decides how deep these are nested, so what goes down into them goes no deeper
//! than [`MOST_DEPTH`].

use super::parser::{BlockKind, Sibling, Value, siblings};
use super::tokenizer::Token;
use std::hash::{Hash, Hasher};

/// How deep functions and brackets may be inside each other: what the standard asks of
/// every browser.
pub const MOST_DEPTH: usize = 32;
/// The most sums that may be left of one value, as every element works them out again.
/// The standard asks for 32.
pub const MOST_SUMS: usize = 256;

/// A unit that is as large as a font or the page area makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unit {
    Em,
    Rem,
    Ex,
    Ch,
    /// A hundredth of the page area's width.
    Width,
    Height,
    /// Of its smaller side.
    Smaller,
    Larger,
}

impl Unit {
    const ALL: [Unit; 8] = [
        Unit::Em,
        Unit::Rem,
        Unit::Ex,
        Unit::Ch,
        Unit::Width,
        Unit::Height,
        Unit::Smaller,
        Unit::Larger,
    ];

    pub fn named(name: &str) -> Option<Unit> {
        let name = name.to_ascii_lowercase();
        // The page area has no bars that come and go, so the small, the large and the
        // dynamic viewport are all the same.
        let of_area = match name.as_bytes() {
            [b's' | b'l' | b'd', b'v', ..] => &name[1..],
            _ => name.as_str(),
        };
        Some(match of_area {
            // Text always runs from left to right here.
            "vw" | "vi" => Unit::Width,
            "vh" | "vb" => Unit::Height,
            "vmin" => Unit::Smaller,
            "vmax" => Unit::Larger,
            _ => match name.as_str() {
                "em" => Unit::Em,
                "rem" => Unit::Rem,
                "ex" => Unit::Ex,
                "ch" => Unit::Ch,
                _ => return None,
            },
        })
    }
}

/// How large the page area is, in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub width: f32,
    pub height: f32,
}

/// What the relative units are, in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Units {
    pub em: f32,
    pub rem: f32,
    pub ex: f32,
    pub ch: f32,
    pub area: Area,
}

impl Units {
    pub fn of(&self, unit: Unit) -> f32 {
        let Area { width, height } = self.area;
        match unit {
            Unit::Em => self.em,
            Unit::Rem => self.rem,
            Unit::Ex => self.ex,
            Unit::Ch => self.ch,
            Unit::Width => width / 100.0,
            Unit::Height => height / 100.0,
            Unit::Smaller => width.min(height) / 100.0,
            Unit::Larger => width.max(height) / 100.0,
        }
    }

    /// The bits of all of them.
    pub fn bits(&self) -> [u32; 6] {
        let Area { width, height } = self.area;
        [self.em, self.rem, self.ex, self.ch, width, height].map(f32::to_bits)
    }
}

/// One length for each unit, added up.
#[derive(Clone, Copy, Debug, Default)]
struct Parts {
    px: f64,
    /// By [`Unit`].
    of: [f64; Unit::ALL.len()],
    /// `None` if no percentage is written, which is not the same as one of 0.
    percent: Option<f64>,
}

impl Parts {
    /// Nothing but pixels.
    fn is_known(&self) -> bool {
        !self.is_relative() && self.percent.is_none()
    }

    /// Has a unit that goes by a font or the page area.
    fn is_relative(&self) -> bool {
        self.of != [0.0; Unit::ALL.len()]
    }

    /// Those units, with how many there are of each.
    fn relative(&self) -> impl Iterator<Item = (f64, Unit)> {
        let all = self.of.into_iter().zip(Unit::ALL);
        all.filter(|(n, _)| *n != 0.0)
    }

    fn map(self, with: impl Fn(f64) -> f64) -> Parts {
        Parts {
            px: with(self.px),
            of: self.of.map(&with),
            percent: self.percent.map(with),
        }
    }

    fn add(&mut self, other: &Parts) {
        self.px += other.px;
        for (own, other) in self.of.iter_mut().zip(other.of) {
            *own += other;
        }
        self.percent = match (self.percent, other.percent) {
            (Some(own), Some(other)) => Some(own + other),
            (own, other) => own.or(other),
        };
    }

    /// The bits of all of it, with a negative zero made positive.
    fn bits(&self) -> ([u64; 2], [u64; Unit::ALL.len()], bool) {
        let bits = |n: f64| (n + 0.0).to_bits();
        let percent = self.percent.unwrap_or(0.0);
        let own = [bits(self.px), bits(percent)];
        (own, self.of.map(bits), self.percent.is_some())
    }
}

impl PartialEq for Parts {
    fn eq(&self, other: &Self) -> bool {
        self.bits() == other.bits()
    }
}

impl Eq for Parts {}

impl Hash for Parts {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.bits().hash(state);
    }
}

/// A length that is not known yet, added up as far as it can be.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Sum {
    parts: Parts,
    choices: Vec<Choice>,
}

/// The largest or the smallest of some lengths.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Choice {
    largest: bool,
    of: Vec<Sum>,
}

impl Sum {
    fn px(px: f64) -> Sum {
        Sum {
            parts: Parts {
                px,
                ..Parts::default()
            },
            choices: Vec::new(),
        }
    }

    /// Its size if that is known already.
    fn known(&self) -> Option<f64> {
        (self.parts.is_known() && self.choices.is_empty()).then_some(self.parts.px)
    }

    fn add(mut self, other: Sum) -> Sum {
        self.parts.add(&other.parts);
        self.choices.extend(other.choices);
        self
    }

    fn times(self, factor: f64) -> Sum {
        if factor.is_nan() {
            let mut lost = self;
            lost.parts.px = f64::NAN;
            return lost;
        }
        Sum {
            // A unit that is not there stays away, also when the factor is without end.
            parts: self
                .parts
                .map(|part| if part == 0.0 { 0.0 } else { part * factor }),
            choices: self
                .choices
                .into_iter()
                .map(|choice| Choice {
                    largest: choice.largest != (factor < 0.0),
                    of: choice.of.into_iter().map(|sum| sum.times(factor)).collect(),
                })
                .collect(),
        }
    }

    /// The largest or the smallest of some, which are at least one.
    fn choose(largest: bool, mut of: Vec<Sum>) -> Sum {
        let known: Option<Vec<f64>> = of.iter().map(Sum::known).collect();
        if let Some(known) = known {
            return Sum::px(choose(largest, known));
        }
        if of.len() == 1 {
            return of.remove(0);
        }
        Sum {
            parts: Parts::default(),
            choices: vec![Choice { largest, of }],
        }
    }

    fn count(&self) -> usize {
        let inside = self.choices.iter().flat_map(|choice| &choice.of);
        1 + inside.map(Sum::count).sum::<usize>()
    }

    /// Nothing if it became too much, which is asked before anything more is done with
    /// it.
    fn within_limit(self) -> Option<Sum> {
        (self.count() <= MOST_SUMS).then_some(self)
    }

    fn any(&self, matches: &impl Fn(&Parts) -> bool) -> bool {
        let mut inside = self.choices.iter().flat_map(|choice| &choice.of);
        matches(&self.parts) || inside.any(|sum| sum.any(matches))
    }

    /// The same with every unit of a font or the page area in pixels.
    fn with_units(&self, units: &Units) -> Sum {
        let relative = self.parts.relative();
        let relative: f64 = relative
            .map(|(n, unit)| n * f64::from(units.of(unit)))
            .sum();
        let own = Sum {
            parts: Parts {
                px: self.parts.px + relative,
                percent: self.parts.percent,
                ..Parts::default()
            },
            choices: Vec::new(),
        };
        self.choices.iter().fold(own, |sum, choice| {
            let of = choice.of.iter().map(|sum| sum.with_units(units)).collect();
            sum.add(Sum::choose(choice.largest, of))
        })
    }

    /// Its size in pixels once no such unit is left in it, a percentage being `of`
    /// that length.
    fn size(&self, of: f64) -> f64 {
        let part = |percent: f64| {
            if percent == 0.0 {
                0.0
            } else {
                of * percent / 100.0
            }
        };
        let choices = self
            .choices
            .iter()
            .map(|choice| choose(choice.largest, choice.of.iter().map(|sum| sum.size(of))));
        self.parts.px + self.parts.percent.map_or(0.0, part) + choices.sum::<f64>()
    }
}

/// The largest or the smallest of some numbers, and none if one of them is none.
fn choose(largest: bool, numbers: impl IntoIterator<Item = f64>) -> f64 {
    let choose = |a: f64, b: f64| match largest {
        _ if a.is_nan() || b.is_nan() => f64::NAN,
        true => a.max(b),
        false => a.min(b),
    };
    numbers.into_iter().reduce(choose).unwrap_or(f64::NAN)
}

/// A length that waits for the font, the page area or what its percentages are of.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Math {
    sum: Sum,
    /// Less than nothing is nothing, where no negative length can be.
    not_negative: bool,
}

/// What a length worked out so far is.
#[derive(Clone, Debug, PartialEq)]
pub enum Length {
    Px(f64),
    Relative(f64, Unit),
    Percent(f64),
    /// More than one of them.
    Math(Math),
}

impl Math {
    /// Has a percentage somewhere.
    pub fn has_percentage(&self) -> bool {
        self.sum.any(&|parts| parts.percent.is_some())
    }

    /// Has a unit somewhere that goes by a font or the page area.
    pub fn is_relative(&self) -> bool {
        self.sum.any(&Parts::is_relative)
    }

    /// About how much memory it takes.
    pub fn memory(&self) -> usize {
        self.sum.count() * (size_of::<Sum>() + size_of::<Choice>())
    }

    /// The same where no negative length can be.
    pub fn not_negative(self) -> Math {
        Math {
            not_negative: true,
            ..self
        }
    }

    /// What is left of it with these units: pixels, or something that has a percentage.
    pub fn with_units(&self, units: &Units) -> Length {
        let math = Math {
            sum: self.sum.with_units(units),
            not_negative: self.not_negative,
        };
        math.simplified()
    }

    /// Its size in pixels, a percentage being `of` that length. No relative unit may be
    /// left in it. What is no number is 0.
    pub fn size(&self, of: f64) -> f64 {
        self.within(self.sum.size(of))
    }

    fn within(&self, size: f64) -> f64 {
        let least = if self.not_negative {
            0.0
        } else {
            f64::NEG_INFINITY
        };
        // The least of nothing and something is something.
        if size.is_nan() { 0.0 } else { size.max(least) }
    }

    /// As one unit, if there is only one in it.
    fn simplified(self) -> Length {
        if let Some(px) = self.sum.known() {
            return Length::Px(self.within(px));
        }
        let parts = self.sum.parts;
        let used = parts.relative().count() + usize::from(parts.percent.is_some());
        if parts.px != 0.0 || used != 1 || !self.sum.choices.is_empty() {
            return Length::Math(self);
        }
        let unit = parts.relative().next();
        let n = unit.map_or(parts.percent.unwrap_or(0.0), |(n, _)| n);
        let within = self.within(n);
        match unit {
            // Without end is also without end in pixels.
            _ if !n.is_finite() => Length::Px(within),
            Some((_, unit)) => Length::Relative(within, unit),
            None => Length::Percent(within),
        }
    }
}

/// A function that was read.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    /// Infinite, or no number at all, if the page wrote that.
    Number(f64),
    /// Nothing but percentages is in it, which some properties take where they take no
    /// length.
    Percentage(f64),
    Length(Length),
}

/// How many CSS pixels an absolute unit has.
pub fn absolute(unit: &str) -> Option<f64> {
    Some(match unit.to_ascii_lowercase().as_str() {
        "px" => 1.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "q" => 96.0 / 101.6,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        _ => return None,
    })
}

/// Whether this is one of the four functions, valid or not.
pub fn is_math(value: &Value) -> bool {
    matches!(value, Value::Function { name, .. } if Function::named(name).is_some())
}

/// Reads one of the four functions with what is in it. `None` for anything else, and
/// for one that is not valid or goes past the limits here.
pub fn read(value: &Value, inner: &[Value]) -> Option<Read> {
    let Value::Function { name, .. } = value else {
        return None;
    };
    Some(match function(Function::named(name)?, inner, 1)? {
        Typed::Number(number) => Read::Number(number),
        Typed::Length { sum, has_length } => {
            let math = Math {
                sum,
                not_negative: false,
            };
            match math.simplified() {
                Length::Percent(percent) if !has_length => Read::Percentage(percent),
                length => Read::Length(length),
            }
        }
    })
}

#[derive(Clone, Copy)]
enum Function {
    Calc,
    Min,
    Max,
    Clamp,
}

impl Function {
    fn named(name: &str) -> Option<Function> {
        let known = [
            ("calc", Function::Calc),
            ("min", Function::Min),
            ("max", Function::Max),
            ("clamp", Function::Clamp),
        ];
        let found = known.iter().find(|(own, _)| name.eq_ignore_ascii_case(own));
        found.map(|(_, function)| *function)
    }
}

/// What is being worked out, by its type.
enum Typed {
    Number(f64),
    Length {
        sum: Sum,
        /// Something besides percentages is written in it.
        has_length: bool,
    },
}

fn is_delim(item: Sibling<'_>, delim: char) -> bool {
    matches!(item.0, Value::Token(Token::Delim(c)) if *c == delim)
}

fn function(function: Function, inner: &[Value], depth: usize) -> Option<Typed> {
    let items: Vec<Sibling<'_>> = siblings(inner).collect();
    let arguments = items.split(|(value, _)| matches!(value, Value::Token(Token::Comma)));
    let is_none = |argument: &[Sibling<'_>]| {
        let mut words = argument.iter().filter(|(value, _)| !value.is_whitespace());
        let none = |item: Option<&Sibling<'_>>| matches!(item, Some((Value::Token(Token::Ident(word)), _)) if word.eq_ignore_ascii_case("none"));
        none(words.next()) && words.next().is_none()
    };
    match function {
        Function::Calc => sum(&items, depth),
        Function::Min | Function::Max => {
            let read = arguments.map(|argument| sum(argument, depth));
            choice(
                matches!(function, Function::Max),
                read.collect::<Option<_>>()?,
            )
        }
        Function::Clamp => {
            let arguments: Vec<&[Sibling<'_>]> = arguments.collect();
            let [least, middle, most] = arguments.as_slice() else {
                return None;
            };
            let side = |argument: &[Sibling<'_>]| {
                if is_none(argument) {
                    Some(None)
                } else {
                    sum(argument, depth).map(Some)
                }
            };
            let (least, most) = (side(least)?, side(most)?);
            // The least wins over the most.
            let cut = choice(
                false,
                [Some(sum(middle, depth)?), most]
                    .into_iter()
                    .flatten()
                    .collect(),
            )?;
            choice(true, [least, Some(cut)].into_iter().flatten().collect())
        }
    }
}

/// The largest or the smallest of some of the same type.
fn choice(largest: bool, of: Vec<Typed>) -> Option<Typed> {
    let mut numbers = Vec::new();
    let mut sums = Vec::new();
    let mut any_length = false;
    for typed in of {
        match typed {
            Typed::Number(number) => numbers.push(number),
            Typed::Length { sum, has_length } => {
                sums.push(sum);
                any_length |= has_length;
            }
        }
    }
    match (numbers.is_empty(), sums.is_empty()) {
        (false, true) => Some(Typed::Number(choose(largest, numbers))),
        (true, false) => Some(Typed::Length {
            sum: Sum::choose(largest, sums).within_limit()?,
            has_length: any_length,
        }),
        _ => None,
    }
}

/// Products with ` + ` and ` - ` between them.
fn sum(items: &[Sibling<'_>], depth: usize) -> Option<Typed> {
    let mut at = 0;
    let skip = |at: &mut usize| {
        let start = *at;
        while items
            .get(*at)
            .is_some_and(|(value, _)| value.is_whitespace())
        {
            *at += 1;
        }
        *at > start
    };
    skip(&mut at);
    let mut total = product(items, &mut at, depth)?;
    loop {
        let spaced = skip(&mut at);
        let Some(&sign) = items.get(at) else {
            return Some(total);
        };
        at += 1;
        let minus = is_delim(sign, '-');
        if !(minus || is_delim(sign, '+')) || !spaced || !skip(&mut at) {
            return None;
        }
        let next = product(items, &mut at, depth)?;
        let factor = if minus { -1.0 } else { 1.0 };
        total = match (total, next) {
            (Typed::Number(a), Typed::Number(b)) => Typed::Number(a + factor * b),
            (
                Typed::Length { sum, has_length },
                Typed::Length {
                    sum: other,
                    has_length: also,
                },
            ) => {
                let grows = !other.choices.is_empty();
                let sum = sum.add(other.times(factor));
                Typed::Length {
                    sum: if grows { sum.within_limit()? } else { sum },
                    has_length: has_length || also,
                }
            }
            _ => return None,
        };
    }
}

/// Values with `*` and `/` between them.
fn product(items: &[Sibling<'_>], at: &mut usize, depth: usize) -> Option<Typed> {
    // All factors are put together first: a length may be made of many sums.
    let mut factor = 1.0;
    let mut length = None;
    let mut divides = false;
    loop {
        match operand(*items.get(*at)?, depth)? {
            Typed::Number(n) if divides => factor /= n,
            Typed::Number(n) => factor *= n,
            Typed::Length { sum, has_length } if !divides && length.is_none() => {
                length = Some((sum, has_length));
            }
            Typed::Length { .. } => return None,
        }
        *at += 1;
        let after = |at: usize| {
            let rest = items.get(at..).unwrap_or_default();
            let blanks = rest.iter().take_while(|(value, _)| value.is_whitespace());
            at + blanks.count()
        };
        let sign = after(*at);
        let sign_is = |delim| items.get(sign).is_some_and(|sign| is_delim(*sign, delim));
        divides = sign_is('/');
        if !divides && !sign_is('*') {
            return Some(match length {
                None => Typed::Number(factor),
                Some((sum, has_length)) => Typed::Length {
                    sum: sum.times(factor),
                    has_length,
                },
            });
        }
        *at = after(sign + 1);
    }
}

fn operand((value, inner): Sibling<'_>, depth: usize) -> Option<Typed> {
    let length = |parts: Parts| {
        Some(Typed::Length {
            has_length: parts.percent.is_none(),
            sum: Sum {
                parts,
                choices: Vec::new(),
            },
        })
    };
    let none = Parts::default();
    match value {
        Value::Token(Token::Number(n)) => Some(Typed::Number(n.value)),
        Value::Token(Token::Percentage(n)) => length(Parts {
            percent: Some(n.value),
            ..none
        }),
        Value::Token(Token::Dimension { number, unit }) => {
            let n = number.value;
            if let Some(px) = absolute(unit) {
                return length(Parts { px: n * px, ..none });
            }
            let mut parts = none;
            parts.of[Unit::named(unit)? as usize] = n;
            length(parts)
        }
        Value::Token(Token::Ident(word)) => {
            Some(Typed::Number(match word.to_ascii_lowercase().as_str() {
                "e" => std::f64::consts::E,
                "pi" => std::f64::consts::PI,
                "infinity" => f64::INFINITY,
                "-infinity" => f64::NEG_INFINITY,
                "nan" => f64::NAN,
                _ => return None,
            }))
        }
        _ if depth >= MOST_DEPTH => None,
        Value::Block {
            kind: BlockKind::Paren,
            ..
        } => {
            let items: Vec<Sibling<'_>> = siblings(inner).collect();
            sum(&items, depth + 1)
        }
        Value::Function { name, .. } => function(Function::named(name)?, inner, depth + 1),
        _ => None,
    }
}
