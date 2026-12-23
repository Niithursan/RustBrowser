//! Counters, quote marks and the text made from them (CSS 2 sections 12.2 to
//! 12.5): what `content` generates and how list items are numbered.
//!
//! The flow tree's walk tells it about every element, `::before` and `::after`
//! that has a box, in the order of the page. A counter lives from where it is
//! made to the end of the element around that, so later siblings see it, as CSS
//! 2 says. (Chromium hides it from them when an outer counter has the same name.)
//!
//! List items are numbered by the counter `list-item`, which a page can use too.
//! HTML's lists start it again and list items increase it, unless the page's own
//! `counter-reset` or `counter-increment` names it.

use crate::dom::{Document, Element, Namespace, NodeId};
use crate::style::{ComputedStyle, ContentPart, CounterList, Display, ListStyle, Quotes, Styles};
use std::collections::HashMap;
use std::sync::Arc;

/// The counter that numbers list items.
const LIST_ITEM: &str = "list-item";

/// How many bytes of text `content` may make on one page. A short style sheet
/// could otherwise make any amount of it.
const MOST_TEXT: usize = 1024 * 1024;

/// One counter of some name.
struct Counter {
    value: i32,
    /// How many elements were open where it was made.
    depth: usize,
}

/// An open element.
struct Scope {
    /// The counters made in it, which end with it.
    made: Vec<Arc<str>>,
    /// How much a list item in it counts: -1 in a reversed list.
    step: i32,
}

/// The state of the page's counters and quotes at one place of the walk.
pub struct Counters {
    /// By name, innermost last.
    counters: HashMap<Arc<str>, Vec<Counter>>,
    open: Vec<Scope>,
    /// How many quotes are open.
    quotes: usize,
    /// How much of [`MOST_TEXT`] is left.
    room: usize,
    list_item: Arc<str>,
    /// What [`owned_items`] counted.
    owned: HashMap<NodeId, i32>,
}

/// An element whose list items are its own.
fn is_list(element: &Element) -> bool {
    element.namespace == Namespace::Html
        && matches!(element.name.as_str(), "ol" | "ul" | "menu" | "dir")
}

fn is_reversed(element: &Element) -> bool {
    element.is(Namespace::Html, "ol") && element.attribute("reversed").is_some()
}

/// A whole number as HTML reads it from an attribute: what follows it does
/// not matter.
pub fn integer(text: &str) -> Option<i32> {
    let text = text.trim_start_matches(['\t', '\n', '\x0C', '\r', ' ']);
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let size = digits.get(..end).filter(|digits| !digits.is_empty())?;
    // One too large to keep is no number.
    let size: i64 = size.parse().ok()?;
    i32::try_from(if text.starts_with('-') { -size } else { size }).ok()
}

/// How many list items each list has, if the page has a reversed list that
/// does not say where it starts. Only such a list needs its number.
fn owned_items(document: &Document, styles: &Styles) -> HashMap<NodeId, i32> {
    let mut owned = HashMap::new();
    let nodes = document.in_order();
    let counted = |id: NodeId| {
        let counts = |e: &Element| is_reversed(e) && e.attribute("start").is_none();
        document.element(id).is_some_and(counts)
    };
    if !nodes.iter().any(|&(id, _)| counted(id)) {
        return owned;
    }
    // The lists around a node, and the depth below which nothing has a box.
    let mut lists: Vec<(usize, NodeId)> = Vec::new();
    let mut hidden: Option<usize> = None;
    for (id, depth) in nodes {
        while lists.last().is_some_and(|&(at, _)| at >= depth) {
            lists.pop();
        }
        if hidden.is_some_and(|at| depth > at) {
            continue;
        }
        hidden = None;
        let (Some(element), Some(style)) = (document.element(id), styles.of(id)) else {
            continue;
        };
        if style.display == Display::None {
            hidden = Some(depth);
            continue;
        }
        if style.display == Display::ListItem
            && let Some(&(_, list)) = lists.last()
        {
            *owned.entry(list).or_default() += 1;
        }
        if is_list(element) {
            lists.push((depth, id));
        }
    }
    owned
}

impl Counters {
    pub fn new(document: &Document, styles: &Styles) -> Counters {
        Counters {
            counters: HashMap::new(),
            open: Vec::new(),
            quotes: 0,
            room: MOST_TEXT,
            list_item: LIST_ITEM.into(),
            owned: owned_items(document, styles),
        }
    }

    /// The innermost counter of this name, made here if there is none.
    fn counter(&mut self, name: &Arc<str>) -> &mut i32 {
        let exists = self.counters.get(name).is_some_and(|c| !c.is_empty());
        if !exists {
            self.make(name, 0);
        }
        let of_name = self.counters.entry(name.clone()).or_default();
        let innermost = of_name.len().saturating_sub(1);
        &mut of_name[innermost].value
    }

    /// Makes a counter, which takes the place of one an earlier sibling made.
    fn make(&mut self, name: &Arc<str>, value: i32) {
        let depth = self.open.len();
        let of_name = self.counters.entry(name.clone()).or_default();
        match of_name.last_mut() {
            Some(counter) if counter.depth == depth => counter.value = value,
            _ => {
                of_name.push(Counter { value, depth });
                if let Some(scope) = self.open.last_mut() {
                    scope.made.push(name.clone());
                }
            }
        }
    }

    /// Counts an element, or its `::before` or `::after`, which comes next.
    /// `element` is `None` for those.
    pub fn count(&mut self, element: Option<(NodeId, &Element)>, style: &ComputedStyle) {
        let names = |list: &CounterList| {
            let names = |list: &Arc<[(Arc<str>, i32)]>| list.iter().any(|(n, _)| &**n == LIST_ITEM);
            list.as_ref().is_some_and(names)
        };
        let list = element.filter(|(_, element)| is_list(element));
        for (name, value) in style.counter_reset.iter().flat_map(|list| list.iter()) {
            self.make(name, *value);
        }
        if let Some((id, element)) = list
            && !names(&style.counter_reset)
        {
            let start = || integer(element.attribute("start")?);
            let start = start().filter(|_| element.name == "ol");
            // One before the first, which then counts itself.
            let before = if is_reversed(element) {
                let owned = || self.owned.get(&id).copied().unwrap_or(0);
                start.unwrap_or_else(owned).saturating_add(1)
            } else {
                start.unwrap_or(1).saturating_sub(1)
            };
            self.make(&self.list_item.clone(), before);
        }
        for (name, by) in style.counter_increment.iter().flat_map(|list| list.iter()) {
            let value = self.counter(name);
            *value = value.saturating_add(*by);
        }
        if style.display == Display::ListItem {
            let list_item = self.list_item.clone();
            if !names(&style.counter_increment) {
                let step = self.open.last().map_or(1, |scope| scope.step);
                let value = self.counter(&list_item);
                *value = value.saturating_add(step);
            }
            let given = element.filter(|(_, element)| element.is(Namespace::Html, "li"));
            if let Some(value) = given.and_then(|(_, li)| integer(li.attribute("value")?)) {
                *self.counter(&list_item) = value;
            }
        }
    }

    /// What comes next is inside the element counted last.
    pub fn enter(&mut self, element: Option<&Element>) {
        let around = self.open.last().map_or(1, |scope| scope.step);
        let step = match element {
            Some(element) if is_reversed(element) => -1,
            Some(element) if is_list(element) => 1,
            _ => around,
        };
        self.open.push(Scope {
            made: Vec::new(),
            step,
        });
    }

    pub fn leave(&mut self) {
        let Some(scope) = self.open.pop() else {
            return;
        };
        for name in scope.made {
            if let Some(of_name) = self.counters.get_mut(&name) {
                of_name.pop();
            }
        }
    }

    /// The number the marker of the list item counted last shows, with what
    /// follows it.
    pub fn marker(&mut self, style: ListStyle) -> String {
        let list_item = self.list_item.clone();
        let number = written(*self.counter(&list_item), style);
        number + if style.bullet().is_some() { " " } else { ". " }
    }

    /// The text of `content` on the `::before` or `::after` of `element` that
    /// was counted last. It ends early once the page has [`MOST_TEXT`].
    pub fn text(
        &mut self,
        parts: &[ContentPart],
        quotes: &Quotes,
        element: Option<&Element>,
    ) -> String {
        let mut text = Generated {
            text: String::new(),
            room: self.room,
        };
        for part in parts {
            if text.room == 0 {
                break;
            }
            match part {
                ContentPart::Text(part) => text.add(part),
                ContentPart::Attribute(name) => {
                    text.add(element.and_then(|e| e.attribute(name)).unwrap_or_default());
                }
                ContentPart::Counter(name, style) => {
                    text.add(&written(*self.counter(name), *style));
                }
                ContentPart::Counters(name, between, style) => {
                    self.counter(name);
                    let of_name = self.counters.get(name).map_or(&[][..], Vec::as_slice);
                    for (at, counter) in of_name.iter().enumerate() {
                        if at > 0 {
                            text.add(between);
                        }
                        text.add(&written(counter.value, *style));
                    }
                }
                ContentPart::OpenQuote => {
                    text.add(quote(quotes, self.quotes).0);
                    self.quotes += 1;
                }
                // One that closes nothing shows nothing.
                ContentPart::CloseQuote => {
                    if let Some(around) = self.quotes.checked_sub(1) {
                        text.add(quote(quotes, around).1);
                        self.quotes = around;
                    }
                }
                ContentPart::NoOpenQuote => self.quotes += 1,
                ContentPart::NoCloseQuote => self.quotes = self.quotes.saturating_sub(1),
            }
        }
        self.room = text.room;
        text.text
    }
}

/// Text being made, and how much the page may still make.
struct Generated {
    text: String,
    room: usize,
}

impl Generated {
    /// Adds a part, or ends the text before it if there is no room for it. An
    /// empty one takes room too, as it takes time.
    fn add(&mut self, part: &str) {
        self.room = self.room.saturating_sub(part.len().max(1));
        if self.room > 0 {
            self.text.push_str(part);
        }
    }
}

/// The marks of a quote inside `depth` others.
fn quote(quotes: &Quotes, depth: usize) -> (&str, &str) {
    match quotes {
        Quotes::Auto if depth == 0 => ("\u{201C}", "\u{201D}"),
        Quotes::Auto => ("\u{2018}", "\u{2019}"),
        Quotes::Pairs(pairs) => pairs
            .get(depth)
            .or(pairs.last())
            .map_or(("", ""), |(open, close)| (open, close)),
    }
}

const LATIN: &str = "abcdefghijklmnopqrstuvwxyz";
/// Without the sigma that only ends words.
const GREEK: &str = "αβγδεζηθικλμνξοπρστυφχψω";
/// 1 to 9, 10 to 90, 100 to 900 and 1000 to 9000.
const ARMENIAN: &str = "ԱԲԳԴԵԶԷԸԹԺԻԼԽԾԿՀՁՂՃՄՅՆՇՈՉՊՋՌՍՎՏՐՑՒՓՔ";
/// The same, and 10000.
const GEORGIAN: &str = "აბგდევზჱთიკლმნჲოპჟრსტჳფქღყშჩცძწჭხჴჯჰჵ";
const ROMAN: [(i32, &str); 13] = [
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];

/// `number` as `style` writes it, or in decimal if it cannot.
fn written(number: i32, style: ListStyle) -> String {
    let special = match style {
        ListStyle::None => Some(String::new()),
        ListStyle::Disc => Some("•".to_owned()),
        ListStyle::Circle => Some("◦".to_owned()),
        ListStyle::Square => Some("▪".to_owned()),
        ListStyle::Decimal => None,
        ListStyle::DecimalLeadingZero => Some(format!("{number:02}")),
        ListStyle::LowerRoman => roman(number),
        ListStyle::UpperRoman => roman(number).map(|n| n.to_ascii_uppercase()),
        ListStyle::LowerGreek => alphabetic(number, GREEK),
        ListStyle::LowerLatin => alphabetic(number, LATIN),
        ListStyle::UpperLatin => alphabetic(number, LATIN).map(|n| n.to_ascii_uppercase()),
        ListStyle::Armenian => by_places(number, ARMENIAN, 9_999),
        ListStyle::Georgian => by_places(number, GEORGIAN, 19_999),
    };
    special.unwrap_or_else(|| number.to_string())
}

/// a to z, then aa, ab and so on.
fn alphabetic(number: i32, letters: &str) -> Option<String> {
    let letters: Vec<char> = letters.chars().collect();
    let mut rest = usize::try_from(number).ok()?.checked_sub(1);
    let mut out = Vec::new();
    while let Some(at) = rest {
        out.push(*letters.get(at % letters.len())?);
        rest = (at / letters.len()).checked_sub(1);
    }
    (!out.is_empty()).then(|| out.iter().rev().collect())
}

fn roman(number: i32) -> Option<String> {
    if !(1..=3_999).contains(&number) {
        return None;
    }
    let mut rest = number;
    let mut out = String::new();
    for (value, letters) in ROMAN {
        while rest >= value {
            out.push_str(letters);
            rest -= value;
        }
    }
    Some(out)
}

/// One letter for each decimal digit that is not 0, from a different nine for
/// each place.
fn by_places(number: i32, letters: &str, largest: i32) -> Option<String> {
    if !(1..=largest).contains(&number) {
        return None;
    }
    let digits = number.to_string();
    let places = (0..digits.len()).rev();
    let letter = |(digit, place): (char, usize)| {
        let digit = digit.to_digit(10)?.checked_sub(1)?;
        letters.chars().nth(place * 9 + digit as usize)
    };
    Some(digits.chars().zip(places).filter_map(letter).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_in_every_style() {
        use ListStyle::*;
        for (style, number, text) in [
            (None, 3, ""),
            (Disc, 3, "•"),
            (Circle, 3, "◦"),
            (Square, -3, "▪"),
            (Decimal, -3, "-3"),
            (DecimalLeadingZero, 7, "07"),
            (DecimalLeadingZero, 0, "00"),
            (DecimalLeadingZero, 100, "100"),
            (DecimalLeadingZero, -7, "-7"),
            (LowerRoman, 1994, "mcmxciv"),
            (UpperRoman, 3999, "MMMCMXCIX"),
            (UpperRoman, 4000, "4000"),
            (LowerRoman, 0, "0"),
            (LowerLatin, 1, "a"),
            (LowerLatin, 26, "z"),
            (LowerLatin, 27, "aa"),
            (UpperLatin, 703, "AAA"),
            (UpperLatin, 0, "0"),
            (UpperLatin, -1, "-1"),
            (LowerLatin, i32::MAX, "fxshrxw"),
            (LowerGreek, 17, "ρ"),
            (LowerGreek, 18, "σ"),
            (LowerGreek, 25, "αα"),
            (Armenian, 1999, "ՌՋՂԹ"),
            (Armenian, 9000, "Ք"),
            (Armenian, 10_000, "10000"),
            (Georgian, 1999, "ჩშჟთ"),
            (Georgian, 10_408, "ჵჳჱ"),
            (Georgian, 20_000, "20000"),
            (Decimal, i32::MIN, "-2147483648"),
        ] {
            assert_eq!(written(number, style), text, "{number} in {style:?}");
        }
    }

    #[test]
    fn a_page_makes_only_so_much_text() {
        let document = crate::html::read(b"").document;
        let mut counters = Counters::new(&document, &Styles::default());
        let long = ContentPart::Text("x".repeat(MOST_TEXT / 2).into());
        let mut made = |parts: &[ContentPart]| counters.text(parts, &Quotes::Auto, None).len();
        // The second one has no room, so nothing after it is made either.
        let parts = [long.clone(), long, ContentPart::OpenQuote];
        assert_eq!(made(&parts), MOST_TEXT / 2);
        assert_eq!(made(&[ContentPart::Text("x".into())]), 0);
    }

    #[test]
    fn attributes_give_whole_numbers() {
        for (text, number) in [
            ("5", Some(5)),
            (" +7px", Some(7)),
            ("-3.9", Some(-3)),
            ("", None),
            ("x", None),
            ("- 3", None),
            ("99999999999", None),
            ("-2147483648", Some(i32::MIN)),
            ("2147483648", None),
        ] {
            assert_eq!(integer(text), number, "{text:?}");
        }
    }
}
