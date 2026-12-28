//! Variables: custom properties and `var()` (CSS Custom Properties for Cascading
//! Variables, level 1).
//!
//! What a variable is set to is kept as text. Every element that sets some has a [`Map`]
//! of what they are once every `var()` in them is replaced, and one that sets none, or
//! none to anything new, shares the map of the element around it. A declaration of any
//! other property with a `var()` waits as a [`Pending`] one until it has won on an
//! element; only then is it known what it says.
//!
//! A page could make a value twice as long with every variable, so what is written in
//! place of `var()` is limited, for one value and for the whole page, and so are the steps
//! that takes. Nothing here recurses.

use super::Ignored;
use super::values::{self, Declared, Property};
use crate::address::Base;
use crate::css::parser::{self, Declaration, Value, siblings};
use crate::css::text::{Text, closing, is_broken};
use crate::css::tokenizer::Token;
use crate::image::Images;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

/// The most bytes that one value may have once every `var()` in it is replaced.
const MOST_OF_ONE: usize = 64 * 1024;
/// The same for all values of a page together. A value that several elements share counts
/// once for as long as it is kept (see [`MOST_KEPT`]).
const MOST_OF_ALL: usize = 32 * 1024 * 1024;
/// How many steps they may take together. Parts that turn out empty add no bytes.
const MOST_STEPS: usize = MOST_OF_ALL;
/// How many steps it counts to go through one variable that an element sets, besides
/// those of what it refers to.
const STEPS_OF_ONE: usize = 4;
/// What was worked out is kept for the next element until it is so many, or so many
/// bytes.
const MOST_KEPT: usize = 4096;
const MOST_KEPT_BYTES: usize = 4 * 1024 * 1024;
/// About how many bytes a variable takes in a [`Map`] besides its text.
const ENTRY: usize = 100;
/// The most variables that the elements around one may have together, each counted on
/// every element that sets it to something new.
const MOST_OPEN: usize = 1024 * 1024;
/// The most memory that lists read from values with a `var()` may take together: a value
/// can take many times its text. A declaration past that is not valid.
const MOST_READ: usize = 64 * 1024 * 1024;
/// The longest value that is compared with the one around it to see whether it is new.
const MOST_COMPARED: usize = 1024;
/// What the ignored list says when the variables of an element are left out.
const PAST_LIMIT: &str = "variables past the limit";
/// The longest text kept for the ignored list.
const NOTE_TEXT: usize = 80;

/// A value with a `var()` somewhere in it, or any value of a variable.
#[derive(Debug, PartialEq, Eq, Hash)]
struct Template(Vec<Part>);

#[derive(Debug, PartialEq, Eq, Hash)]
enum Part {
    Text(Arc<str>),
    Reference {
        /// `None` for what can be no variable.
        name: Option<Box<str>>,
        /// How many of the parts that follow stand in for it if it is missing.
        fallback: Option<usize>,
    },
}

impl Template {
    /// Reads a value. `None` if it can be none of a variable, nor of anything with a
    /// `var()` in it.
    fn read(values: &[Value]) -> Option<Template> {
        let start = values.iter().take_while(|v| v.is_whitespace()).count();
        let values = &values[start..];
        let blank = values.iter().rev().take_while(|v| v.is_whitespace());
        let values = &values[..values.len() - blank.count()];

        enum Close {
            Bracket(&'static str),
            /// The end of what stands in for this part.
            Fallback(usize),
        }
        let mut parts = Vec::new();
        let mut text = Text::default();
        let mut open: Vec<(usize, Close)> = Vec::new();
        let mut at = 0;
        loop {
            while let Some((_, close)) = open.pop_if(|(end, _)| *end <= at || at >= values.len()) {
                match close {
                    Close::Bracket(close) => text.push(close),
                    Close::Fallback(of) => {
                        flush(&mut text, &mut parts);
                        let count = parts.len() - of - 1;
                        if let Some(Part::Reference { fallback, .. }) = parts.get_mut(of) {
                            *fallback = Some(count);
                        }
                    }
                }
            }
            let Some(value) = values.get(at) else {
                break;
            };
            let end = at + value.span();
            if is_var(value) {
                flush(&mut text, &mut parts);
                let inner = values.get(at + 1..end.min(values.len()))?;
                let (name, length) = variable(inner)?;
                let has_fallback = length < inner.len();
                parts.push(Part::Reference {
                    name,
                    fallback: None,
                });
                if has_fallback {
                    open.push((end, Close::Fallback(parts.len() - 1)));
                    // After the comma.
                    at += 1 + length + 1;
                } else {
                    at = end;
                }
                continue;
            }
            let own_level = !matches!(open.last(), Some((_, Close::Bracket(_))));
            if own_level && ends_value(value) {
                return None;
            }
            text.push_value(value)?;
            open.extend(closing(value).map(|close| (end, Close::Bracket(close))));
            at += 1;
        }
        flush(&mut text, &mut parts);
        Some(Template(parts))
    }

    /// The text of one without a `var()`.
    fn plain(&self) -> Option<Arc<str>> {
        match self.0.as_slice() {
            [] => Some("".into()),
            [Part::Text(text)] => Some(Arc::clone(text)),
            _ => None,
        }
    }

    /// As written, shortened, for the ignored list.
    fn note(&self) -> String {
        let mut out = String::new();
        // Where the brackets end.
        let mut open: Vec<usize> = Vec::new();
        for (at, part) in self.0.iter().enumerate() {
            while open.pop_if(|end| *end <= at).is_some() {
                out.push(')');
            }
            if out.len() >= NOTE_TEXT {
                open.clear();
                out.push_str("...");
                break;
            }
            match part {
                Part::Text(text) => out.push_str(&shortened(text)),
                Part::Reference { name, fallback } => {
                    out.push_str("var(");
                    out.push_str(&shortened(name.as_deref().unwrap_or("?")));
                    if fallback.is_some() {
                        out.push(',');
                    }
                    open.push(at + 1 + fallback.unwrap_or(0));
                }
            }
        }
        open.iter().for_each(|_| out.push(')'));
        out
    }
}

fn shortened(text: &str) -> String {
    let mut out: String = text.chars().take(NOTE_TEXT).collect();
    if out.len() < text.len() {
        out.push_str("...");
    }
    out
}

fn flush(text: &mut Text, parts: &mut Vec<Part>) {
    if !text.is_empty() {
        parts.push(Part::Text(std::mem::take(text).as_str().into()));
    }
}

fn is_var(value: &Value) -> bool {
    matches!(value, Value::Function { name, .. } if name.eq_ignore_ascii_case("var"))
}

/// What may be only inside brackets in a value.
fn ends_value(value: &Value) -> bool {
    matches!(value, Value::Token(Token::Semicolon | Token::Delim('!')))
}

/// The variable that a `var()` with this in it names, if it can be one, and how many
/// entries come before the comma. `None` if there is nothing or something broken there.
fn variable(inner: &[Value]) -> Option<(Option<Box<str>>, usize)> {
    let mut length = 0;
    let mut words = Vec::new();
    for (value, contents) in siblings(inner) {
        if matches!(value, Value::Token(Token::Comma)) {
            break;
        }
        if ends_value(value) {
            return None;
        }
        if !value.is_whitespace() && words.len() < 2 {
            words.push(value);
        }
        length += 1 + contents.len();
    }
    let written = inner.get(..length)?;
    if written.iter().any(is_broken) {
        return None;
    }
    let name = match words.as_slice() {
        [] => return None,
        [Value::Token(Token::Ident(name))] if is_name(name) => Some(name.as_str().into()),
        _ => None,
    };
    Some((name, length))
}

/// Whether a property is a variable. `--` alone is kept for CSS itself.
pub fn is_name(property: &str) -> bool {
    property.len() > 2 && property.starts_with("--")
}

/// A number that stands for this, so that a whole value need not be looked at again.
fn number_of(of: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

/// What a declaration sets a variable to.
#[derive(Debug, PartialEq, Eq)]
pub struct Custom {
    hash: u64,
    name: Arc<str>,
    value: CustomValue,
}

#[derive(Debug, PartialEq, Eq, Hash)]
enum CustomValue {
    /// `inherit` and what is the same for a variable.
    Inherit,
    Initial,
    Template(Template),
}

impl Hash for Custom {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.hash.hash(state);
    }
}

/// The variables that one rule sets, in the order they were written.
#[derive(Debug, PartialEq, Eq)]
pub struct CustomList {
    hash: u64,
    list: Vec<Custom>,
}

impl CustomList {
    pub fn len(&self) -> usize {
        self.list.len()
    }
}

impl Hash for CustomList {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.hash.hash(state);
    }
}

impl CustomList {
    /// `None` if there are none.
    pub fn of(list: Vec<Custom>) -> Option<Arc<CustomList>> {
        let hash = number_of(&list);
        (!list.is_empty()).then(|| Arc::new(CustomList { hash, list }))
    }
}

/// The last declaration of each variable.
fn last_of_each(sets: &[Arc<CustomList>]) -> Vec<&Custom> {
    let mut places: HashMap<&str, usize> = HashMap::new();
    let mut last: Vec<&Custom> = Vec::new();
    for custom in sets.iter().flat_map(|set| &set.list) {
        let place = *places.entry(&custom.name).or_insert(last.len());
        match last.get_mut(place) {
            Some(before) => *before = custom,
            None => last.push(custom),
        }
    }
    last
}

impl Custom {
    /// Reads the declaration of a variable.
    pub fn read(declaration: &Declaration) -> Option<Custom> {
        let template = Template::read(&declaration.value)?;
        let value = match template.plain().and_then(|text| keyword(&text)) {
            Some(keyword) => keyword,
            None => CustomValue::Template(template),
        };
        let name: Arc<str> = declaration.name.as_str().into();
        Some(Custom {
            hash: number_of(&(&name, &value)),
            name,
            value,
        })
    }
}

/// The words that every property takes. Nothing but the page sets variables, and it has no
/// layers here, so going back to what was said before leads to the element around.
fn keyword(text: &str) -> Option<CustomValue> {
    let is = |word| text.trim_matches(' ').eq_ignore_ascii_case(word);
    if ["inherit", "unset", "revert", "revert-layer"]
        .into_iter()
        .any(is)
    {
        Some(CustomValue::Inherit)
    } else {
        is("initial").then_some(CustomValue::Initial)
    }
}

/// A declaration that says something only once its variables are known.
#[derive(Debug, PartialEq, Eq)]
pub struct Pending {
    hash: u64,
    /// The property as written, which may be a shorthand.
    name: String,
    template: Template,
    /// What addresses in it are resolved against.
    base: Base,
}

impl Hash for Pending {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.hash.hash(state);
    }
}

impl Pending {
    /// Reads a declaration of any property with a `var()` in it: the same waits for each
    /// property that it can set. `None` if there is no `var()`.
    pub fn read(
        declaration: &Declaration,
        base: &Base,
    ) -> Option<Result<Vec<(Property, Declared)>, values::Dropped>> {
        if !declaration.value.iter().any(is_var) {
            return None;
        }
        // Which properties does it set? Those that `inherit` would.
        let inherit = Declaration {
            name: declaration.name.clone(),
            value: vec![Value::Token(Token::Ident("inherit".to_owned()))],
            important: false,
        };
        let sets = values::read(&inherit, &mut |_| crate::image::ImageId::NONE);
        Some(sets.and_then(|sets| {
            let dropped = || values::Dropped::of_value(&declaration.name, declaration);
            let template = Template::read(&declaration.value).ok_or_else(dropped)?;
            let pending = Arc::new(Pending {
                hash: number_of(&(&declaration.name, &template)),
                name: declaration.name.clone(),
                template,
                base: base.clone(),
            });
            let waits = |(property, _)| (property, Declared::Pending(Arc::clone(&pending)));
            Ok(sets.into_iter().map(waits).collect())
        }))
    }
}

/// What the variables are on an element.
#[derive(Debug, Default)]
pub struct Map {
    /// Tells it apart from every other.
    number: u64,
    around: Option<Arc<Map>>,
    /// Those that are something else than around it. `None` for one that is missing.
    own: HashMap<Arc<str>, Option<Arc<str>>>,
}

impl Map {
    /// Tells it apart from every other.
    pub fn number(&self) -> u64 {
        self.number
    }
}

/// What a pending declaration turned out to set, which is nothing if it is not valid.
type Outcome = Arc<Vec<(Property, Declared)>>;

/// The variables of a page while its styles are computed.
#[derive(Debug)]
pub struct Variables {
    /// The maps of the elements around the next one that have one of their own, with how
    /// deep those are.
    open: Vec<(usize, Arc<Map>)>,
    /// How many variables are in those.
    open_count: usize,
    none: Arc<Map>,
    last_number: u64,
    /// How many bytes and steps are left.
    bytes: usize,
    steps: usize,
    /// How much memory is left for what is read, see [`MOST_READ`].
    read: usize,
    /// The map for each list of declarations inside the map with this number.
    maps: HashMap<(u64, Vec<Arc<CustomList>>), Arc<Map>>,
    outcomes: HashMap<(u64, Arc<Pending>), Outcome>,
    kept_bytes: usize,
}

impl Default for Variables {
    fn default() -> Self {
        Variables {
            open: Vec::new(),
            open_count: 0,
            none: Arc::default(),
            last_number: 0,
            bytes: MOST_OF_ALL,
            steps: MOST_STEPS,
            read: MOST_READ,
            maps: HashMap::new(),
            outcomes: HashMap::new(),
            kept_bytes: 0,
        }
    }
}

/// Whether two variables are the same. Long ones count as different, as comparing them
/// for every element would take too long.
fn is_same(one: Option<&Arc<str>>, other: Option<&Arc<str>>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => {
            Arc::ptr_eq(one, other) || (one.len() <= MOST_COMPARED && one == other)
        }
        (None, None) => true,
        _ => false,
    }
}

/// Why a value could not be put together.
enum Failure {
    Missing,
    /// Past the limits.
    TooLong,
}

impl Variables {
    /// Leaves the elements that the next one, so deep, is not inside of.
    pub fn leave_to(&mut self, depth: usize) {
        while let Some((_, map)) = self.open.pop_if(|(open, _)| *open >= depth) {
            self.open_count -= map.own.len();
        }
    }

    /// Goes into an element so deep.
    pub fn enter(&mut self, depth: usize, map: &Arc<Map>) {
        if map.number != self.around().number {
            self.open_count += map.own.len();
            self.open.push((depth, Arc::clone(map)));
        }
    }

    /// Those of the innermost element.
    pub fn around(&self) -> Arc<Map> {
        Arc::clone(self.open.last().map_or(&self.none, |(_, map)| map))
    }

    /// The variables of an element inside one with the map `around`, for which these
    /// were declared, from lowest priority to highest.
    pub fn declare(
        &mut self,
        around: &Arc<Map>,
        sets: Vec<Arc<CustomList>>,
        ignored: &mut Ignored,
    ) -> Arc<Map> {
        if sets.is_empty() {
            return Arc::clone(around);
        }
        let key = (around.number, sets);
        if let Some(map) = self.maps.get(&key) {
            return Arc::clone(map);
        }
        let count: usize = key.1.iter().map(|set| set.list.len()).sum();
        let left = self.steps.checked_sub(STEPS_OF_ONE * count);
        self.steps = left.unwrap_or(0);
        let won = last_of_each(if left.is_some() { &key.1 } else { &[] });
        if left.is_none() || self.open_count + won.len() > MOST_OPEN {
            ignored.note(PAST_LIMIT.to_owned());
            return Arc::clone(around);
        }
        let before = self.bytes;
        let mut own = self.resolve(around, &won, ignored);
        own.retain(|name, value| {
            let around = self.look_up(around, Some(name)).flatten();
            !is_same(around.as_ref(), value.as_ref())
        });
        self.keep(before - self.bytes + won.len() * ENTRY);
        let map = if own.is_empty() {
            Arc::clone(around)
        } else {
            self.last_number += 1;
            Arc::new(Map {
                number: self.last_number,
                around: Some(Arc::clone(around)),
                own,
            })
        };
        self.maps.insert(key, Arc::clone(&map));
        map
    }

    /// Makes room for one more that takes so many bytes.
    fn keep(&mut self, bytes: usize) {
        self.kept_bytes += bytes;
        let count = self.maps.len() + self.outcomes.len();
        if count >= MOST_KEPT || self.kept_bytes > MOST_KEPT_BYTES {
            self.maps.clear();
            self.outcomes.clear();
            self.kept_bytes = bytes;
        }
    }

    /// What a variable is there. `None` once no steps are left.
    fn look_up(&mut self, map: &Map, name: Option<&str>) -> Option<Option<Arc<str>>> {
        let Some(name) = name else {
            self.steps = self.steps.checked_sub(1)?;
            return Some(None);
        };
        let mut map = Some(map);
        while let Some(here) = map {
            self.steps = self.steps.checked_sub(1)?;
            if let Some(value) = here.own.get(name) {
                return Some(value.clone());
            }
            map = here.around.as_deref();
        }
        Some(None)
    }

    fn append(&mut self, out: &mut Text, piece: &str) -> Result<(), Failure> {
        let more = out.grows_by(piece);
        if out.len() + more > MOST_OF_ONE {
            return Err(Failure::TooLong);
        }
        let left = self.bytes.checked_sub(more);
        self.bytes = left.ok_or(Failure::TooLong)?;
        out.push(piece);
        Ok(())
    }

    /// The text of a pending declaration on an element with these variables.
    fn expand(&mut self, template: &Template, map: &Map) -> Result<Text, Failure> {
        let mut out = Text::default();
        let mut at = 0;
        while let Some(part) = template.0.get(at) {
            at += 1;
            self.steps = self.steps.checked_sub(1).ok_or(Failure::TooLong)?;
            match part {
                Part::Text(text) => self.append(&mut out, text)?,
                Part::Reference { name, fallback } => {
                    match self.look_up(map, name.as_deref()).ok_or(Failure::TooLong)? {
                        Some(value) => {
                            self.append(&mut out, &value)?;
                            at += fallback.unwrap_or(0);
                        }
                        None if fallback.is_some() => {}
                        None => return Err(Failure::Missing),
                    }
                }
            }
        }
        Ok(out)
    }

    /// What a pending declaration sets on an element with these variables.
    pub fn outcome(
        &mut self,
        pending: &Arc<Pending>,
        map: &Map,
        images: &mut Images,
        ignored: &mut Ignored,
    ) -> Outcome {
        let key = (map.number, Arc::clone(pending));
        if let Some(outcome) = self.outcomes.get(&key) {
            return Arc::clone(outcome);
        }
        let before = self.bytes;
        let written = || {
            let note = pending.template.note();
            values::Dropped::Value(format!("{}: {note}", pending.name))
        };
        let read = self.expand(&pending.template, map).map_err(|_| written());
        let read = read.and_then(|text| {
            let declaration = Declaration {
                name: pending.name.clone(),
                value: parser::component_values(text.as_str()),
                important: false,
            };
            let mut image = |href: &str| images.written(&pending.base, href);
            let read = values::read(&declaration, &mut image)?;
            let takes = read.iter().map(|(_, value)| value.memory()).sum();
            let left = self.read.checked_sub(takes);
            self.read = left.ok_or_else(written)?;
            Ok(read)
        });
        let read = read.unwrap_or_else(|dropped| {
            ignored.note_dropped(dropped);
            Vec::new()
        });
        self.keep(before - self.bytes + ENTRY);
        let outcome = Arc::new(read);
        self.outcomes.insert(key, Arc::clone(&outcome));
        outcome
    }

    /// Replaces every `var()` in what an element sets its variables to. One that refers to
    /// itself, also by way of others, is missing, as are all on the way: these are the
    /// strongly connected components of what refers to what, found with Tarjan's
    /// algorithm.
    fn resolve(
        &mut self,
        around: &Map,
        won: &[&Custom],
        ignored: &mut Ignored,
    ) -> HashMap<Arc<str>, Option<Arc<str>>> {
        let index: HashMap<&str, usize> = won
            .iter()
            .enumerate()
            .map(|(at, custom)| (&*custom.name, at))
            .collect();
        let mut states: Vec<State> = won
            .iter()
            .map(|custom| match &custom.value {
                CustomValue::Initial => State::Done(None),
                CustomValue::Inherit => {
                    State::Done(self.look_up(around, Some(&custom.name)).flatten())
                }
                CustomValue::Template(template) => match template.plain() {
                    Some(text) => State::Done(Some(text)),
                    None => State::New,
                },
            })
            .collect();
        let mut frames: Vec<Frame> = Vec::new();
        // Those begun whose component is not complete yet, in the order they were begun.
        let mut begun: Vec<usize> = Vec::new();
        for first in 0..won.len() {
            if matches!(states[first], State::New) {
                frames.push(Frame::new(first, begun.len()));
                states[first] = State::Begun(begun.len());
                begun.push(first);
            }
            while let Some(frame) = frames.last_mut() {
                let CustomValue::Template(template) = &won[frame.of].value else {
                    break;
                };
                let Some(part) = template.0.get(frame.at) else {
                    // It ends.
                    let Some(frame) = frames.pop() else {
                        break;
                    };
                    if let Some(outer) = frames.last_mut() {
                        outer.lowest = outer.lowest.min(frame.lowest);
                    }
                    if frame.lowest < frame.place {
                        // Something begun before it refers to it, and it to that.
                        continue;
                    }
                    let alone = begun.len() == frame.place + 1 && !frame.refers_to_itself;
                    if let Err(Failure::TooLong) = frame.failure {
                        let custom = &won[frame.of];
                        let note = format!("value {}: {}", custom.name, template.note());
                        ignored.note(note);
                    }
                    for of in begun.drain(frame.place..) {
                        states[of] = State::Done(None);
                    }
                    if alone && frame.failure.is_ok() {
                        let text = frame.out.as_str();
                        // What is put together can be one of the words that every
                        // property takes.
                        states[frame.of] = State::Done(match keyword(text) {
                            Some(CustomValue::Inherit) => {
                                let name = Some(&*won[frame.of].name);
                                self.look_up(around, name).flatten()
                            }
                            Some(_) => None,
                            None => Some(text.into()),
                        });
                    }
                    continue;
                };
                frame.at += 1;
                let Some(steps) = self.steps.checked_sub(1) else {
                    ignored.note(PAST_LIMIT.to_owned());
                    return won
                        .iter()
                        .map(|one| (Arc::clone(&one.name), None))
                        .collect();
                };
                self.steps = steps;
                let (name, fallback) = match part {
                    Part::Text(text) => {
                        frame.append(self, text);
                        continue;
                    }
                    Part::Reference { name, fallback } => (name.as_deref(), *fallback),
                };
                let value = match name.and_then(|name| index.get(name)) {
                    None => match self.look_up(around, name) {
                        Some(value) => value,
                        None => {
                            frame.fail(Failure::TooLong);
                            None
                        }
                    },
                    Some(&of) => match &states[of] {
                        State::Done(value) => value.clone(),
                        State::Begun(place) => {
                            frame.lowest = frame.lowest.min(*place);
                            frame.refers_to_itself |= *place == frame.place;
                            // Nothing stands in for one in a circle.
                            frame.fail(Failure::Missing);
                            frame.at += fallback.unwrap_or(0);
                            continue;
                        }
                        State::New => {
                            // Again once that is done.
                            frame.at -= 1;
                            frames.push(Frame::new(of, begun.len()));
                            states[of] = State::Begun(begun.len());
                            begun.push(of);
                            continue;
                        }
                    },
                };
                match value {
                    Some(value) => {
                        frame.append(self, &value);
                        frame.at += fallback.unwrap_or(0);
                    }
                    None if fallback.is_none() => frame.fail(Failure::Missing),
                    None => {}
                }
            }
        }
        let values = won.iter().zip(states).map(|(custom, state)| {
            let value = match state {
                State::Done(value) => value,
                State::New | State::Begun(_) => None,
            };
            (Arc::clone(&custom.name), value)
        });
        values.collect()
    }
}

/// How far a variable is replaced.
enum State {
    New,
    /// It has this place among those begun.
    Begun(usize),
    Done(Option<Arc<str>>),
}

/// A variable whose value is being put together.
struct Frame {
    of: usize,
    /// The next part of it.
    at: usize,
    out: Text,
    /// It goes on after a failure, to find every circle that it is in.
    failure: Result<(), Failure>,
    place: usize,
    /// The first of those begun that it refers to, also by way of others.
    lowest: usize,
    refers_to_itself: bool,
}

impl Frame {
    fn new(of: usize, place: usize) -> Frame {
        Frame {
            of,
            at: 0,
            out: Text::default(),
            failure: Ok(()),
            place,
            lowest: place,
            refers_to_itself: false,
        }
    }

    fn append(&mut self, variables: &mut Variables, piece: &str) {
        if self.failure.is_ok() {
            self.failure = variables.append(&mut self.out, piece);
        }
    }

    fn fail(&mut self, why: Failure) {
        if self.failure.is_ok() {
            self.failure = Err(why);
        }
        self.out = Text::default();
    }
}
