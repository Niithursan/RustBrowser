//! The properties of CSS Grid Layout 1 as written, and how they are read.
//!
//! A page can make a list of tracks or of areas long and give it to every element, so
//! styles share the list of the declaration ([`Arc`]) and tell lists apart by which one
//! it is. Lengths in it stay as written, with what they are of beside it ([`Tracks`]).
//!
//! `subgrid` and masonry are not supported, so their values are dropped like any other
//! that does not exist.

use super::values::{Declared, Length, Property, factor, integer, length_from_zero};
pub use crate::css::math::Units;
use crate::css::parser::{BlockKind, Sibling, Value, siblings};
use crate::css::tokenizer::Token;
use std::collections::HashMap;
use std::sync::Arc;

/// The most rows and the most columns of a grid. What would go past them goes in the
/// last one.
pub const MOST_TRACKS: u32 = 10_000;
/// About the most memory that a track or the name of a line takes.
const TRACK_MEMORY: usize = 100;

/// What a track is at least or at most as large as.
#[derive(Clone, Debug, PartialEq)]
pub enum Breadth {
    Length(Length),
    /// A part of the room that is left. Only for the most.
    Fr(f32),
    MinContent,
    MaxContent,
    Auto,
    /// `fit-content()`: as large as its contents, up to this. Only for the most.
    FitContent(Length),
}

/// The size of a row or column.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackSize {
    pub min: Breadth,
    pub max: Breadth,
}

impl TrackSize {
    pub const AUTO: TrackSize = TrackSize {
        min: Breadth::Auto,
        max: Breadth::Auto,
    };

    /// One size that is both.
    fn one(breadth: Breadth) -> TrackSize {
        let min = match &breadth {
            Breadth::Fr(_) | Breadth::FitContent(_) => Breadth::Auto,
            other => other.clone(),
        };
        TrackSize { min, max: breadth }
    }

    /// Whether how many such tracks fit is known without what is in them.
    fn is_fixed(&self) -> bool {
        matches!(self.min, Breadth::Length(_)) || matches!(self.max, Breadth::Length(_))
    }
}

/// About how much memory the lengths take that are worked out in the layout.
fn math_memory<'s>(sizes: impl Iterator<Item = &'s TrackSize>) -> usize {
    let breadths = sizes.flat_map(|size| [&size.min, &size.max]);
    let lengths = breadths.map(|breadth| match breadth {
        Breadth::Length(Length::Math(math)) | Breadth::FitContent(Length::Math(math)) => {
            math.memory()
        }
        _ => 0,
    });
    lengths.sum()
}

/// About how much memory tracks take that are repeated over and over.
pub fn auto_memory(sizes: &[TrackSize]) -> usize {
    sizes.len() * TRACK_MEMORY + math_memory(sizes.iter())
}

/// How often tracks are repeated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Times {
    Number(u32),
    /// As often as they fit.
    Fill,
    /// The same, but those that nothing is in take no room.
    Fit,
}

/// Tracks that `repeat()` gives, or that are written one by one and are there once.
#[derive(Clone, Debug, PartialEq)]
pub struct Repeated {
    pub times: Times,
    /// Not empty.
    pub sizes: Vec<TrackSize>,
    /// The names of the lines before each of them, and of the one after the last.
    pub names: Vec<Vec<Arc<str>>>,
}

/// `grid-template-columns` or `grid-template-rows`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackList {
    pub parts: Vec<Repeated>,
    /// The names of the lines before each part and after the last one that are not part
    /// of what is repeated.
    pub between: Vec<Vec<Arc<str>>>,
}

impl TrackList {
    fn sizes(&self) -> impl Iterator<Item = &TrackSize> {
        self.parts.iter().flat_map(|part| &part.sizes)
    }

    /// About how much memory it takes.
    pub fn memory(&self) -> usize {
        self.written() * TRACK_MEMORY + math_memory(self.sizes())
    }

    /// How many tracks and names of lines are written in it.
    fn written(&self) -> usize {
        let names = |names: &[Vec<Arc<str>>]| names.iter().map(Vec::len).sum::<usize>();
        let parts = self
            .parts
            .iter()
            .map(|part| part.sizes.len() + names(&part.names));
        parts.sum::<usize>() + names(&self.between)
    }
}

/// `grid-template-areas`.
#[derive(Clone, Debug, PartialEq)]
pub struct Areas {
    pub columns: u32,
    pub rows: u32,
    /// Each with its first and last line across and down.
    pub named: Vec<(Arc<str>, [[u32; 2]; 2])>,
}

impl Areas {
    /// About how much memory it takes.
    pub fn memory(&self) -> usize {
        self.named.len() * TRACK_MEMORY
    }
}

/// Where an item starts or ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum GridLine {
    #[default]
    Auto,
    /// Counted from the start, or from the end when it is negative. Never 0.
    Number(i32),
    /// The side of this area, or else the first line of this name.
    Named(Arc<str>),
    /// This one of the lines of this name.
    NumberOf(i32, Arc<str>),
    Span(u32),
    /// Up to this one of the lines of this name.
    SpanTo(u32, Arc<str>),
}

/// `grid-auto-flow`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridFlow {
    /// Items without a place fill one column after the other.
    pub column: bool,
    /// They go back to holes that are large enough.
    pub dense: bool,
}

/// A length in CSS pixels, never less than none. `None` for a percentage of something
/// that is not known.
pub fn resolve(length: &Length, units: &Units, percent_of: Option<f64>) -> Option<f64> {
    let times = |n: &f32, unit: f32| Some(f64::from(*n) * f64::from(unit));
    let size = match length {
        Length::Px(px) => Some(f64::from(*px)),
        Length::Em(n) => times(n, units.em),
        Length::Rem(n) => times(n, units.rem),
        Length::Ex(n) => times(n, units.ex),
        Length::Ch(n) => times(n, units.ch),
        Length::Percent(part) => percent_of.map(|of| of * f64::from(*part) / 100.0),
        Length::Math(math) => match math.with_units(units).into() {
            Length::Math(math) => percent_of.map(|of| math.size(of)),
            // Nothing in it goes by a font now.
            simple => return resolve(&simple, units, percent_of),
        },
    };
    size.map(|size| size.clamp(0.0, super::LARGEST_SIZE.into()))
}

/// Sizes of tracks with what their units are of.
#[derive(Debug)]
pub struct Tracks<T: ?Sized> {
    pub list: Arc<T>,
    pub units: Units,
}

impl<T: ?Sized> Clone for Tracks<T> {
    fn clone(&self) -> Self {
        Tracks {
            list: Arc::clone(&self.list),
            units: self.units,
        }
    }
}

impl<T: ?Sized> Tracks<T> {
    fn key(&self) -> (usize, [u32; 4]) {
        let Units { em, rem, ex, ch } = self.units;
        let place = Arc::as_ptr(&self.list).cast::<()>().addr();
        (place, [em, rem, ex, ch].map(f32::to_bits))
    }
}

/// Whether sizes have a relative unit.
fn relative<'s>(mut sizes: impl Iterator<Item = &'s TrackSize>) -> bool {
    sizes.any(|size| {
        [&size.min, &size.max].iter().any(|breadth| match breadth {
            Breadth::Length(length) | Breadth::FitContent(length) => length.is_relative(),
            _ => false,
        })
    })
}

/// What a style says about grids. As a container, what rows and columns there are; as
/// an item, which of them it is in. Alignment and gaps are with flexbox, which shares
/// them.
#[derive(Clone, Debug, Default)]
pub struct GridStyle {
    /// Across and down, as everything here that comes in twos. `None` is `none`.
    pub template: [Option<Tracks<TrackList>>; 2],
    pub areas: Option<Arc<Areas>>,
    /// Of the rows and columns that are not in the template, one after the other and
    /// over again. `None` is `auto`.
    pub auto: [Option<Tracks<[TrackSize]>>; 2],
    pub flow: GridFlow,
    /// Where an item starts and ends.
    pub lines: [[GridLine; 2]; 2],
}

/// A number for everything in a [`GridStyle`], with lists told apart by where they are.
#[derive(PartialEq, Eq, Hash)]
pub struct Key {
    lists: [Option<(usize, [u32; 4])>; 4],
    areas: usize,
    flow: (bool, bool),
    lines: [(u8, i32, usize); 4],
}

impl GridStyle {
    pub fn key(&self) -> Key {
        let [columns, rows] = &self.template;
        let [auto_columns, auto_rows] = &self.auto;
        let place = |name: &Arc<str>| Arc::as_ptr(name).cast::<()>().addr();
        let line = |line: &GridLine| match line {
            GridLine::Auto => (0, 0, 0),
            GridLine::Number(n) => (1, *n, 0),
            GridLine::Named(name) => (2, 0, place(name)),
            GridLine::NumberOf(n, name) => (3, *n, place(name)),
            GridLine::Span(n) => (4, n.cast_signed(), 0),
            GridLine::SpanTo(n, name) => (5, n.cast_signed(), place(name)),
        };
        let [[left, right], [top, bottom]] = &self.lines;
        Key {
            lists: [
                columns.as_ref().map(Tracks::key),
                rows.as_ref().map(Tracks::key),
                auto_columns.as_ref().map(Tracks::key),
                auto_rows.as_ref().map(Tracks::key),
            ],
            areas: self
                .areas
                .as_ref()
                .map_or(0, |areas| Arc::as_ptr(areas).addr()),
            flow: (self.flow.column, self.flow.dense),
            lines: [line(left), line(right), line(top), line(bottom)],
        }
    }

    /// Says where an item goes.
    pub fn is_placed(&self) -> bool {
        self.lines
            .as_flattened()
            .iter()
            .any(|line| *line != GridLine::Auto)
    }

    /// Whether how tall it is, if that is known, changes its rows.
    pub fn goes_by_height(&self) -> bool {
        let part = |breadth: &Breadth| {
            matches!(breadth, Breadth::Length(length) | Breadth::FitContent(length)
                if length.has_percentage())
        };
        let [_, rows] = &self.template;
        let [_, auto_rows] = &self.auto;
        let rows = rows.iter().flat_map(|tracks| tracks.list.sizes());
        let auto_rows = auto_rows.iter().flat_map(|tracks| tracks.list.iter());
        rows.chain(auto_rows)
            .any(|size| part(&size.min) || part(&size.max))
    }

    /// About the most memory that the tracks and names in its lists take, here or again in
    /// the layout of a grid.
    pub fn memory(&self) -> usize {
        let template = self
            .template
            .iter()
            .flatten()
            .map(|tracks| tracks.list.written());
        let auto = self.auto.iter().flatten().map(|tracks| tracks.list.len());
        let areas = self.areas.as_ref().map_or(0, |areas| areas.memory());
        (template.chain(auto).sum::<usize>())
            .saturating_mul(TRACK_MEMORY)
            .saturating_add(areas)
    }
}

/// The grid properties of an element: `own` gives what its declarations say, or the
/// parent's or nothing. `units` are of the element's own font.
pub(super) fn computed<'d>(
    get: &impl Fn(Property) -> super::Source<'d>,
    parent: Option<&GridStyle>,
    units: &impl Fn() -> Units,
) -> Option<Arc<GridStyle>> {
    use super::Source;
    let of = |relative: bool| if relative { units() } else { Units::default() };
    let parent = || parent.cloned().unwrap_or_default();
    let mut style = GridStyle::default();
    let mut set = false;
    for (axis, property) in TEMPLATES.into_iter().enumerate() {
        style.template[axis] = match get(property) {
            Source::Own(Declared::GridTemplate(list)) => list.as_ref().map(|list| Tracks {
                list: Arc::clone(list),
                units: of(relative(list.sizes())),
            }),
            Source::Parent => parent().template[axis].take(),
            _ => None,
        };
        set |= style.template[axis].is_some();
    }
    for (axis, property) in AUTOS.into_iter().enumerate() {
        style.auto[axis] = match get(property) {
            Source::Own(Declared::GridAuto(list)) => Some(Tracks {
                list: Arc::clone(list),
                units: of(relative(list.iter())),
            }),
            Source::Parent => parent().auto[axis].take(),
            _ => None,
        };
        set |= style.auto[axis].is_some();
    }
    style.areas = match get(Property::GridTemplateAreas) {
        Source::Own(Declared::GridAreas(areas)) => areas.clone(),
        Source::Parent => parent().areas,
        _ => None,
    };
    style.flow = match get(Property::GridAutoFlow) {
        Source::Own(Declared::GridFlow(flow)) => *flow,
        Source::Parent => parent().flow,
        _ => GridFlow::default(),
    };
    for (axis, sides) in [COLUMN, ROW].into_iter().enumerate() {
        for (side, property) in sides.into_iter().enumerate() {
            style.lines[axis][side] = match get(property) {
                Source::Own(Declared::GridLine(line)) => line.clone(),
                Source::Parent => std::mem::take(&mut parent().lines[axis][side]),
                _ => GridLine::Auto,
            };
        }
    }
    set |= style.areas.is_some() || style.flow != GridFlow::default() || style.is_placed();
    set.then(|| Arc::new(style))
}

const TEMPLATES: [Property; 2] = [Property::GridTemplateColumns, Property::GridTemplateRows];
const AUTOS: [Property; 2] = [Property::GridAutoColumns, Property::GridAutoRows];
const COLUMN: [Property; 2] = [Property::GridColumnStart, Property::GridColumnEnd];
const ROW: [Property; 2] = [Property::GridRowStart, Property::GridRowEnd];
const TEMPLATE: [Property; 3] = [TEMPLATES[1], TEMPLATES[0], Property::GridTemplateAreas];

/// The properties that a shorthand sets.
pub(super) fn longhands(shorthand: &str) -> Option<Vec<Property>> {
    Some(match shorthand {
        "grid-column" => COLUMN.to_vec(),
        "grid-row" => ROW.to_vec(),
        "grid-area" => vec![ROW[0], COLUMN[0], ROW[1], COLUMN[1]],
        "grid-template" => TEMPLATE.to_vec(),
        "grid" => {
            let auto = [AUTOS[1], AUTOS[0], Property::GridAutoFlow];
            TEMPLATE.into_iter().chain(auto).collect()
        }
        _ => return None,
    })
}

/// Reads a property that is not a shorthand.
pub(super) fn read(property: Property, value: &[Value]) -> Option<Declared> {
    let mut words = Words::new(value);
    let read = match property {
        Property::GridTemplateColumns | Property::GridTemplateRows => {
            Declared::GridTemplate(template(&mut words)?)
        }
        Property::GridAutoColumns | Property::GridAutoRows => {
            Declared::GridAuto(auto_sizes(&mut words)?.into())
        }
        Property::GridTemplateAreas => Declared::GridAreas(if words.keyword("none") {
            None
        } else {
            let mut rows = Vec::new();
            while let Some(row) = words.string() {
                rows.push(row);
            }
            Some(Arc::new(areas(&rows)?))
        }),
        Property::GridAutoFlow => Declared::GridFlow(flow(&mut words)?),
        _ => Declared::GridLine(line(&mut words)?),
    };
    words.done().then_some(read)
}

/// Reads a shorthand.
pub(super) fn shorthand(name: &str, value: &[Value]) -> Option<Vec<(Property, Declared)>> {
    let mut words = Words::new(value);
    let read = match name {
        "grid-template" => template_shorthand(&mut words)?,
        "grid" => grid_shorthand(value)?,
        _ => {
            let properties = longhands(name)?;
            let mut lines: Vec<GridLine> = vec![line(&mut words)?];
            while lines.len() < properties.len() && words.slash() {
                lines.push(line(&mut words)?);
            }
            // What is left out is the same as its opposite if that is a name: an area.
            while lines.len() < properties.len() {
                let opposite = lines.len().saturating_sub(2);
                let opposite = if properties.len() == 2 { 0 } else { opposite };
                lines.push(match &lines[opposite] {
                    GridLine::Named(name) => GridLine::Named(Arc::clone(name)),
                    _ => GridLine::Auto,
                });
            }
            let lines = lines.into_iter().map(Declared::GridLine);
            let read = properties.into_iter().zip(lines).collect();
            return words.done().then_some(read);
        }
    };
    (name == "grid" || words.done()).then_some(read)
}

/// The values of a declaration one after the other, white space left out.
struct Words<'v> {
    values: Vec<(&'v Value, &'v [Value])>,
    at: usize,
}

impl<'v> Words<'v> {
    fn new(values: &'v [Value]) -> Words<'v> {
        let values = siblings(values).filter(|(value, _)| !value.is_whitespace());
        Words {
            values: values.collect(),
            at: 0,
        }
    }

    fn done(&self) -> bool {
        self.at == self.values.len()
    }

    fn peek(&self) -> Option<(&'v Value, &'v [Value])> {
        self.values.get(self.at).copied()
    }

    /// Goes on if the next value gives something.
    fn take<T>(&mut self, read: impl FnOnce(&'v Value, &'v [Value]) -> Option<T>) -> Option<T> {
        let (value, inner) = self.peek()?;
        let read = read(value, inner)?;
        self.at += 1;
        Some(read)
    }

    fn ident(&mut self, matches: impl FnOnce(&str) -> bool) -> Option<&'v str> {
        self.take(|value, _| match value {
            Value::Token(Token::Ident(word)) if matches(word) => Some(word.as_str()),
            _ => None,
        })
    }

    fn keyword(&mut self, keyword: &str) -> bool {
        self.ident(|word| word.eq_ignore_ascii_case(keyword))
            .is_some()
    }

    fn slash(&mut self) -> bool {
        self.take(|value, _| matches!(value, Value::Token(Token::Delim('/'))).then_some(()))
            .is_some()
    }

    fn string(&mut self) -> Option<&'v str> {
        self.take(|value, _| match value {
            Value::Token(Token::String { value, .. }) => Some(value.as_str()),
            _ => None,
        })
    }

    fn integer(&mut self) -> Option<i32> {
        self.take(|value, inner| integer((value, inner)))
    }

    /// `[a b]`: names of a line.
    fn names(&mut self) -> Option<Vec<Arc<str>>> {
        self.take(|value, inner| {
            let Value::Block {
                kind: BlockKind::Square,
                ..
            } = value
            else {
                return None;
            };
            let mut words = Words::new(inner);
            let mut names = Vec::new();
            while let Some(name) = words.ident(is_name) {
                names.push(name.into());
            }
            words.done().then_some(names)
        })
    }
}

/// Whether a word can be the name of a line or an area.
fn is_name(word: &str) -> bool {
    let taken = [
        "span",
        "auto",
        "inherit",
        "initial",
        "unset",
        "revert",
        "revert-layer",
        "default",
    ];
    !taken.iter().any(|taken| word.eq_ignore_ascii_case(taken))
}

fn breadth(item: Sibling<'_>) -> Option<Breadth> {
    match item.0 {
        Value::Token(Token::Ident(word)) => match word.to_ascii_lowercase().as_str() {
            "auto" => Some(Breadth::Auto),
            "min-content" => Some(Breadth::MinContent),
            "max-content" => Some(Breadth::MaxContent),
            _ => None,
        },
        Value::Token(Token::Dimension { number, unit }) if unit.eq_ignore_ascii_case("fr") => {
            let number = Value::Token(Token::Number(number.clone()));
            factor((&number, &[])).map(Breadth::Fr)
        }
        _ => length_from_zero(item).map(Breadth::Length),
    }
}

fn track_size(value: &Value, inner: &[Value]) -> Option<TrackSize> {
    let Value::Function { name, .. } = value else {
        return breadth((value, inner)).map(TrackSize::one);
    };
    let arguments = Words::new(inner).values;
    match (name.to_ascii_lowercase().as_str(), arguments.as_slice()) {
        ("minmax", [min, (Value::Token(Token::Comma), _), max]) => {
            let (min, max) = (breadth(*min)?, breadth(*max)?);
            (!matches!(min, Breadth::Fr(_))).then_some(TrackSize { min, max })
        }
        ("fit-content", [most]) => {
            let most = length_from_zero(*most)?;
            Some(TrackSize::one(Breadth::FitContent(most)))
        }
        _ => breadth((value, inner)).map(TrackSize::one),
    }
}

/// Sizes with the names of the lines between them, as far as there are any. Nothing if
/// there is no size.
fn named_sizes(words: &mut Words<'_>) -> Option<Repeated> {
    let mut names = vec![words.names().unwrap_or_default()];
    let mut sizes = Vec::new();
    while let Some(size) = words.take(track_size) {
        sizes.push(size);
        names.push(words.names().unwrap_or_default());
    }
    (!sizes.is_empty()).then_some(Repeated {
        times: Times::Number(1),
        sizes,
        names,
    })
}

fn repeat(value: &Value, inner: &[Value]) -> Option<Repeated> {
    if !matches!(value, Value::Function { name, .. } if name.eq_ignore_ascii_case("repeat")) {
        return None;
    }
    let mut words = Words::new(inner);
    let times = if words.keyword("auto-fill") {
        Times::Fill
    } else if words.keyword("auto-fit") {
        Times::Fit
    } else {
        let number = words.integer().filter(|number| *number >= 1)?;
        Times::Number(number.cast_unsigned())
    };
    words.take(|value, _| matches!(value, Value::Token(Token::Comma)).then_some(()))?;
    let sizes = named_sizes(&mut words)?;
    words.done().then_some(Repeated { times, ..sizes })
}

/// A list of tracks. `repeats` is whether `repeat()` may be in it.
fn track_list(words: &mut Words<'_>, repeats: bool) -> Option<TrackList> {
    let mut parts: Vec<Repeated> = Vec::new();
    let mut between: Vec<Vec<Arc<str>>> = Vec::new();
    // Of the line that comes next, if what comes then is not a size.
    let mut names = words.names().unwrap_or_default();
    let mut in_sizes = false;
    loop {
        if let Some(size) = words.take(track_size) {
            let after = words.names().unwrap_or_default();
            // Sizes one by one go together.
            match parts.last_mut().filter(|_| in_sizes) {
                Some(part) => {
                    part.sizes.push(size);
                    part.names.push(after);
                }
                None => {
                    between.push(std::mem::take(&mut names));
                    parts.push(Repeated {
                        times: Times::Number(1),
                        sizes: vec![size],
                        names: vec![Vec::new(), after],
                    });
                }
            }
            in_sizes = true;
        } else if let Some(part) = words.take(repeat).filter(|_| repeats) {
            between.push(std::mem::take(&mut names));
            names = words.names().unwrap_or_default();
            parts.push(part);
            in_sizes = false;
        } else {
            break;
        }
    }
    between.push(names);
    let list = TrackList { parts, between };
    let fitted = list
        .parts
        .iter()
        .filter(|part| !matches!(part.times, Times::Number(_)));
    let fits = match fitted.count() {
        0 => true,
        1 => list.sizes().all(TrackSize::is_fixed),
        _ => false,
    };
    (fits && !list.parts.is_empty()).then_some(list)
}

/// `none` or a list of tracks.
fn template(words: &mut Words<'_>) -> Option<Option<Arc<TrackList>>> {
    if words.keyword("none") {
        return Some(None);
    }
    Some(Some(Arc::new(track_list(words, true)?)))
}

fn auto_sizes(words: &mut Words<'_>) -> Option<Vec<TrackSize>> {
    let mut sizes = Vec::new();
    while let Some(size) = words.take(track_size) {
        sizes.push(size);
    }
    (!sizes.is_empty()).then_some(sizes)
}

fn flow(words: &mut Words<'_>) -> Option<GridFlow> {
    let first_dense = words.keyword("dense");
    let column = words.keyword("column");
    let row = !column && words.keyword("row");
    let dense = first_dense || words.keyword("dense");
    (column || row || dense).then_some(GridFlow { column, dense })
}

/// Areas by the rows they are written in, each of which has to be a rectangle.
fn areas(rows: &[&str]) -> Option<Areas> {
    let mut columns = None;
    let mut named: Vec<(Arc<str>, [[u32; 2]; 2])> = Vec::new();
    let mut known: HashMap<&str, usize> = HashMap::new();
    for (row, text) in (0u32..).zip(rows) {
        let cells = cells(text)?;
        let count = u32::try_from(cells.len()).ok()?;
        if count == 0 || columns.is_some_and(|columns| columns != count) {
            return None;
        }
        columns = Some(count);
        let mut start = 0;
        for run in cells.chunk_by(|a, b| a == b) {
            let across = [start, start + u32::try_from(run.len()).ok()?];
            start = across[1];
            let Some(name) = run[0] else {
                continue;
            };
            match known.get(name).and_then(|&at| named.get_mut(at)) {
                None => {
                    known.insert(name, named.len());
                    named.push((name.into(), [across, [row, row + 1]]));
                }
                Some((_, [columns, down])) if *columns == across && down[1] == row => {
                    down[1] = row + 1;
                }
                Some(_) => return None,
            }
        }
    }
    Some(Areas {
        columns: columns?,
        rows: u32::try_from(rows.len()).ok()?,
        named,
    })
}

/// The cells of a row of areas: their names, or nothing for dots.
fn cells(row: &str) -> Option<Vec<Option<&str>>> {
    let is_letter = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii();
    let mut cells = Vec::new();
    let mut rest = row.trim_start_matches([' ', '\t', '\n', '\r', '\u{c}']);
    while let Some(first) = rest.chars().next() {
        let dots = first == '.';
        let end = rest.find(|c: char| if dots { c != '.' } else { !is_letter(c) });
        let end = end.unwrap_or(rest.len());
        if end == 0 {
            return None;
        }
        cells.push((!dots).then_some(&rest[..end]));
        rest = rest[end..].trim_start_matches([' ', '\t', '\n', '\r', '\u{c}']);
    }
    Some(cells)
}

/// `grid-row-start` and the like: `auto`, a number and a name in either order, and with
/// `span` before or after them.
fn line(words: &mut Words<'_>) -> Option<GridLine> {
    if words.keyword("auto") {
        return Some(GridLine::Auto);
    }
    let mut span = words.keyword("span");
    let mut number = words.integer();
    let name = words.ident(is_name).map(Arc::from);
    if number.is_none() {
        number = words.integer();
    }
    span = span || ((number.is_some() || name.is_some()) && words.keyword("span"));
    let most = MOST_TRACKS.cast_signed();
    Some(match (span, number, name) {
        (_, Some(0), _) => return None,
        (true, Some(number), _) if number < 0 => return None,
        (true, Some(number), None) => GridLine::Span(number.min(most).cast_unsigned()),
        (true, number, Some(name)) => {
            GridLine::SpanTo(number.unwrap_or(1).min(most).cast_unsigned(), name)
        }
        (false, Some(number), Some(name)) => GridLine::NumberOf(number.clamp(-most, most), name),
        (false, Some(number), None) => GridLine::Number(number.clamp(-most - 1, most + 1)),
        (false, None, Some(name)) => GridLine::Named(name),
        (_, None, None) => return None,
    })
}

/// `grid-template`: `none`, rows and columns, or rows with the areas in them.
fn template_shorthand(words: &mut Words<'_>) -> Option<Vec<(Property, Declared)>> {
    let set = |rows, columns, areas| {
        let lists = [
            Declared::GridTemplate(rows),
            Declared::GridTemplate(columns),
            Declared::GridAreas(areas),
        ];
        Some(TEMPLATE.into_iter().zip(lists).collect())
    };
    let start = words.at;
    if words.keyword("none") && words.done() {
        return set(None, None, None);
    }
    words.at = start;
    if let Some(rows) = template(words)
        && words.slash()
    {
        return set(rows, template(words)?, None);
    }
    words.at = start;
    let mut texts = Vec::new();
    let mut names = Vec::new();
    let mut sizes = Vec::new();
    let mut before = words.names().unwrap_or_default();
    let mut is_open = false;
    while let Some(text) = words.string() {
        texts.push(text);
        sizes.push(words.take(track_size).unwrap_or(TrackSize::AUTO));
        names.push(std::mem::take(&mut before));
        before = words.names().unwrap_or_default();
        // One list of names ends this row, and only another row can start with one more.
        let next = words.names();
        is_open = next.is_some();
        before.extend(next.unwrap_or_default());
    }
    if is_open {
        return None;
    }
    names.push(before);
    let areas = Arc::new(areas(&texts)?);
    let first = names.first_mut().map(std::mem::take).unwrap_or_default();
    let rows = TrackList {
        parts: vec![Repeated {
            times: Times::Number(1),
            sizes,
            names,
        }],
        between: vec![first, Vec::new()],
    };
    let columns = if words.slash() {
        Some(Arc::new(track_list(words, false)?))
    } else {
        None
    };
    set(Some(Arc::new(rows)), columns, Some(areas))
}

/// `grid`: a template, or a template one way and what comes by itself the other way.
fn grid_shorthand(value: &[Value]) -> Option<Vec<(Property, Declared)>> {
    let auto = Declared::GridAuto(Arc::new([TrackSize::AUTO]));
    let mut words = Words::new(value);
    if let Some(mut read) = template_shorthand(&mut words).filter(|_| words.done()) {
        read.extend([
            (AUTOS[1], auto.clone()),
            (AUTOS[0], auto),
            (
                Property::GridAutoFlow,
                Declared::GridFlow(GridFlow::default()),
            ),
        ]);
        return Some(read);
    }
    // Each half is a template or `auto-flow` with sizes.
    let mut words = Words::new(value);
    let mut half = |column: bool| {
        let first_dense = words.keyword("dense");
        if words.keyword("auto-flow") {
            let dense = first_dense || words.keyword("dense");
            let sizes = auto_sizes(&mut words).unwrap_or_else(|| vec![TrackSize::AUTO]);
            Some((None, Some((GridFlow { column, dense }, sizes))))
        } else {
            Some((template(&mut words).filter(|_| !first_dense)?, None))
        }
        .filter(|_| column || words.slash())
    };
    let (rows, auto_rows) = half(false)?;
    let (columns, auto_columns) = half(true)?;
    if !words.done() || auto_rows.is_some() == auto_columns.is_some() {
        return None;
    }
    let flow = auto_rows.as_ref().or(auto_columns.as_ref())?.0;
    let sizes = |own: Option<(GridFlow, Vec<TrackSize>)>| {
        own.map_or(auto.clone(), |(_, sizes)| Declared::GridAuto(sizes.into()))
    };
    Some(vec![
        (TEMPLATES[1], Declared::GridTemplate(rows)),
        (TEMPLATES[0], Declared::GridTemplate(columns)),
        (Property::GridTemplateAreas, Declared::GridAreas(None)),
        (AUTOS[1], sizes(auto_rows)),
        (AUTOS[0], sizes(auto_columns)),
        (Property::GridAutoFlow, Declared::GridFlow(flow)),
    ])
}

#[cfg(test)]
mod tests {
    use super::super::values::{self, Dropped};
    use super::*;
    use crate::css::parser::one_declaration;
    use crate::image::ImageId;

    fn parse(text: &str) -> Result<Vec<(Property, Declared)>, Dropped> {
        values::read(&one_declaration(text).unwrap(), &mut |_| {
            ImageId::numbered(0)
        })
    }

    /// Checks that a shorthand says the same as these longhands.
    fn assert_same(short: &str, long: &[&str]) {
        let sorted = |mut read: Vec<(Property, Declared)>| {
            read.sort_by_key(|(property, _)| *property as usize);
            read
        };
        let short_read = parse(short).unwrap_or_else(|dropped| panic!("{short}: {dropped:?}"));
        let long_read = long.iter().flat_map(|text| parse(text).unwrap()).collect();
        assert_eq!(sorted(short_read), sorted(long_read), "{short}");
    }

    #[test]
    fn a_list_of_tracks_has_sizes_names_and_repeats() {
        let read = parse(
            "grid-template-columns: [a b] 10px [c] minmax(min-content, 2fr) \
             repeat(3, [d] 5% [e]) [f] fit-content(2em)",
        );
        let Ok([(Property::GridTemplateColumns, Declared::GridTemplate(Some(list)))]) =
            read.as_deref()
        else {
            panic!("{read:?}");
        };
        let names = |part: &Repeated| -> Vec<String> {
            part.names.iter().map(|names| names.join(" ")).collect()
        };
        let [first, repeated, last] = list.parts.as_slice() else {
            panic!("{list:?}");
        };
        let ten = Breadth::Length(Length::Px(10.0));
        assert_eq!(
            first.sizes,
            [
                TrackSize {
                    min: ten.clone(),
                    max: ten.clone()
                },
                TrackSize {
                    min: Breadth::MinContent,
                    max: Breadth::Fr(2.0)
                }
            ]
        );
        assert_eq!(names(first), ["", "c", ""]);
        assert_eq!(repeated.times, Times::Number(3));
        assert_eq!(names(repeated), ["d", "e"]);
        // Those beside `repeat()` are there once.
        let between: Vec<String> = list.between.iter().map(|names| names.join(" ")).collect();
        assert_eq!(between, ["a b", "", "f", ""]);
        assert_eq!(
            last.sizes,
            [TrackSize {
                min: Breadth::Auto,
                max: Breadth::FitContent(Length::Em(2.0))
            }]
        );
    }

    #[test]
    fn areas_are_rectangles_by_name() {
        let read = parse("grid-template-areas: 'a a .' 'a a b' '... c b'").unwrap();
        let (_, Declared::GridAreas(Some(areas))) = &read[0] else {
            panic!("{read:?}");
        };
        assert_eq!((areas.columns, areas.rows), (3, 3));
        let named = areas.named.iter().map(|(name, lines)| (&**name, *lines));
        assert_eq!(
            named.collect::<Vec<_>>(),
            [
                ("a", [[0, 2], [0, 2]]),
                ("b", [[2, 3], [1, 3]]),
                ("c", [[1, 2], [2, 3]]),
            ]
        );
    }

    #[test]
    fn grid_shorthands_set_what_they_stand_for() {
        assert_same(
            "grid-row: 2 / span 3",
            &["grid-row-start: 2", "grid-row-end: span 3"],
        );
        assert_same(
            "grid-column: a",
            &["grid-column-start: a", "grid-column-end: a"],
        );
        assert_same(
            "grid-column: 2",
            &["grid-column-start: 2", "grid-column-end: auto"],
        );
        assert_same(
            "grid-area: a / 2 / b",
            &[
                "grid-row-start: a",
                "grid-column-start: 2",
                "grid-row-end: b",
                "grid-column-end: auto",
            ],
        );
        assert_same("grid-area: a", &["grid-row: a / a", "grid-column: a / a"]);
        assert_same(
            "grid-template: 10px auto / 1fr 2fr",
            &[
                "grid-template-rows: 10px auto",
                "grid-template-columns: 1fr 2fr",
                "grid-template-areas: none",
            ],
        );
        assert_same(
            "grid-template: [x] 'a b' 20px [y] [z] 'c c' / 1fr [w] 2fr",
            &[
                "grid-template-rows: [x] 20px [y z] auto",
                "grid-template-columns: 1fr [w] 2fr",
                "grid-template-areas: 'a b' 'c c'",
            ],
        );
        let no_template = "grid-template: none";
        assert_same(
            "grid: none",
            &[
                no_template,
                "grid-auto-rows: auto",
                "grid-auto-columns: auto",
                "grid-auto-flow: row",
            ],
        );
        assert_same(
            "grid: auto-flow dense 10px / 1fr 1fr",
            &[
                "grid-template: none / 1fr 1fr",
                "grid-auto-rows: 10px",
                "grid-auto-columns: auto",
                "grid-auto-flow: row dense",
            ],
        );
        assert_same(
            "grid: 5px / auto-flow",
            &[
                "grid-template: 5px / none",
                "grid-auto-rows: auto",
                "grid-auto-columns: auto",
                "grid-auto-flow: column",
            ],
        );
        assert_same(
            "place-items: end center",
            &["align-items: end", "justify-items: center"],
        );
        assert_same(
            "place-self: center",
            &["align-self: center", "justify-self: center"],
        );
        assert_same(
            "place-items: end left",
            &["align-items: end", "justify-items: left"],
        );
    }

    #[test]
    fn grid_values_that_exist_are_kept_and_others_dropped() {
        for kept in [
            "display: grid",
            "display: inline-grid",
            "display: block grid",
            "display: inline grid",
            "grid-template-columns: repeat(auto-fill, minmax(100px, 1fr))",
            "grid-template-columns: repeat(auto-fit, [a] 10%) 20px",
            "grid-template-rows: none",
            "grid-auto-rows: minmax(10px, auto) 1fr",
            "grid-auto-flow: dense",
            "grid-auto-flow: dense column",
            "grid-row-start: 2 a",
            "grid-row-start: a -2",
            "grid-row-end: span a 2",
            "grid-row-end: 2 span",
            "justify-items: legacy",
            "justify-items: legacy center",
            "justify-self: auto",
            "justify-self: first baseline",
        ] {
            assert_eq!(parse(kept).map(|read| read.len()), Ok(1), "{kept}");
        }
        for dropped in [
            "display: inline-grid block",
            // Not supported, and named on the list of what was ignored.
            "display: grid-lanes",
            "grid-template-columns: subgrid",
            "grid-template-columns: subgrid [a]",
            "grid-template-rows: masonry",
            "grid-template-columns: 10px subgrid",
            "grid-template-columns: ",
            "grid-template-columns: [a]",
            "grid-template-columns: [a] [b] 10px",
            "grid-template-columns: [span] 10px",
            "grid-template-columns: -1px",
            "grid-template-columns: -1fr",
            "grid-template-columns: minmax(1fr, 10px)",
            "grid-template-columns: repeat(0, 10px)",
            "grid-template-columns: repeat(2, repeat(2, 10px))",
            "grid-template-columns: repeat(auto-fill, auto)",
            "grid-template-columns: repeat(auto-fill, 10px) auto",
            "grid-template-columns: repeat(auto-fill, 10px) repeat(auto-fit, 10px)",
            "grid-auto-columns: none",
            "grid-auto-columns: repeat(2, 10px)",
            "grid-template-areas: 'a b' 'a'",
            "grid-template-areas: 'a b a'",
            "grid-template-areas: 'a a' '. a'",
            "grid-template-areas: 'a' '.' 'a'",
            "grid-template-areas: ''",
            "grid-template-areas: 'a/b'",
            "grid-auto-flow: row column",
            "grid-row-start: 0",
            "grid-row-start: span 0",
            "grid-row-start: span -1",
            "grid-row-start: span",
            "grid-row-start: 1.5",
            "grid-row-start: 1 2",
            "grid-row: 1 / 2 / 3",
            "grid-area: 1 / 2 / 3 / 4 / 5",
            "grid-template: 'a' / repeat(2, 10px)",
            "grid-template: 'a' [x] [y]",
            "grid-template: 'a' [x] [y] / 10px",
            "grid: auto-flow / auto-flow",
            "justify-items: auto",
        ] {
            assert!(
                matches!(parse(dropped), Err(Dropped::Value(_))),
                "{dropped}"
            );
        }
        // A number too large is cut, not dropped.
        for (text, line) in [
            ("grid-row-start: 99999", GridLine::Number(10_001)),
            ("grid-row-start: span 99999", GridLine::Span(10_000)),
        ] {
            assert_eq!(parse(text).unwrap()[0].1, Declared::GridLine(line));
        }
    }
}
