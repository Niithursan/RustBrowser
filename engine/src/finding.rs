//! Finding words in the text a page shows, for the find bar.
//!
//! What counts as the same follows Edge, measured (`tests/edge-find/README.md`): capitals
//! and accents do not matter, and neither do characters that show nothing. A match is
//! in one paragraph: it goes on in the next line or in another element, but not past a line
//! break, a picture, or anything else that stands in the text. What style sheets generate is
//! not found, what stands in form fields is.
//!
//! Only the first [`MOST_FOUND`] matches are kept; going on from the last of them
//! searches again from there. The page's text is never copied: it is folded letter by
//! letter while it is compared.

mod folds;

use crate::bars::{ACROSS, DOWN};
use crate::controls::Control;
use crate::css::selector::PseudoElement;
use crate::dom::{Document, NodeId};
use crate::flow::{Content, FlowTree, Paragraph, Source, Token, is_white_space};
use crate::layout::LayoutTree;
use crate::paint::Part as Painted;
use crate::planes::Plane;
use crate::selection::{self, Order, Selection};
use crate::style::{Color, Styles};
use crate::{Drawing, Event, Page, lookup};
use folds::{INSTEAD, NOTHING};
use icu_normalizer::DecomposingNormalizerBorrowed;
use std::ops::{ControlFlow, Range};

/// The most matches that are counted and marked.
pub const MOST_FOUND: usize = 1000;
/// How many characters are looked for at most; any after them do not count.
pub const MOST_LOOKED_FOR: usize = 1000;
/// The longest text that [`Page::marked_line`] gives, in bytes.
pub const LONGEST_LINE: usize = 200;

/// The colours of Chromium's find bar.
const OTHERS: Color = Color {
    r: 255,
    g: 255,
    b: 0,
    a: 255,
};
const CURRENT: Color = Color {
    r: 255,
    g: 150,
    b: 50,
    a: 255,
};

/// How often words were found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Which of them is the current match, counted from 0. `None` if there is none, or it
    /// comes after those that are counted.
    pub current: Option<usize>,
    /// At most [`MOST_FOUND`].
    pub count: usize,
    /// There are more than that.
    pub more: bool,
}

/// Where a match starts: the paragraph, by its place in [`Finding::paragraphs`], and
/// the byte in its text.
type At = (usize, usize);

/// Part of a match in one node: these bytes of its text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    source: Source,
    bytes: Range<usize>,
}

#[derive(Clone, Debug)]
struct Match {
    at: At,
    /// At least one.
    parts: Vec<Part>,
}

/// What a person looks for in the page.
#[derive(Debug)]
pub struct Finding {
    words: Words,
    folder: Folder,
    /// The page's paragraphs in the order of the page: a box, and the place in it.
    paragraphs: Vec<(u32, u32)>,
    /// The first matches, in order.
    matches: Vec<Match>,
    more: bool,
    current: Option<Match>,
    /// Nothing was found so far, and the person has not scrolled since: the first
    /// match that arrives is gone to.
    waits: bool,
    highlights: Highlights,
}

impl Finding {
    fn found(&self) -> Found {
        Found {
            current: self.number(),
            count: self.matches.len(),
            more: self.more,
        }
    }

    /// Which of the matches kept the current one is.
    fn number(&self) -> Option<usize> {
        let at = self.current.as_ref()?.at;
        self.matches
            .binary_search_by_key(&at, |found| found.at)
            .ok()
    }

    pub fn highlights(&self) -> &Highlights {
        &self.highlights
    }

    fn mark(&mut self) {
        self.highlights = Highlights::of(&self.matches, self.current.as_ref());
    }

    fn search(&mut self, page: &Text<'_>) {
        self.matches.clear();
        self.more = false;
        page.search(self, 0..usize::MAX, |finding, found| {
            if finding.matches.len() == MOST_FOUND {
                finding.more = true;
                return ControlFlow::Break(());
            }
            finding.matches.push(found);
            ControlFlow::Continue(())
        });
    }

    /// The first match that does not start before a place, or else the first of all.
    fn first_from(&mut self, page: &Text<'_>, at: At) -> Option<Match> {
        let kept = self.matches.partition_point(|found| found.at < at);
        if let Some(found) = self.matches.get(kept) {
            return Some(found.clone());
        }
        let mut next = None;
        if self.more {
            page.search(self, at.0..usize::MAX, |_, found| {
                if found.at < at {
                    return ControlFlow::Continue(());
                }
                next = Some(found);
                ControlFlow::Break(())
            });
        }
        next.or_else(|| self.matches.first().cloned())
    }

    /// The last match that starts before a place, or else the last of all.
    fn last_before(&mut self, page: &Text<'_>, at: At) -> Option<Match> {
        let kept = self.matches.partition_point(|found| found.at < at);
        let past_kept = self.more && kept == self.matches.len();
        if kept > 0 && !past_kept {
            return self.matches.get(kept - 1).cloned();
        }
        if !self.more {
            return self.matches.last().cloned();
        }
        let end = if past_kept { at } else { (usize::MAX, 0) };
        // Every paragraph holds its matches alone, so they can be gone through backwards.
        let last = end.0.min(self.paragraphs.len().saturating_sub(1));
        (0..=last).rev().find_map(|number| {
            let mut found = None;
            page.search(self, number..number + 1, |_, next| {
                if next.at >= end {
                    return ControlFlow::Break(());
                }
                found = Some(next);
                ControlFlow::Continue(())
            });
            found
        })
    }
}

/// The words looked for, folded, and what is needed to find them in one pass (Knuth,
/// Morris and Pratt).
#[derive(Debug, Default)]
struct Words {
    units: Vec<char>,
    /// For each number of units that fit so far, less one: how many still fit when the
    /// next does not.
    shorter: Vec<usize>,
}

impl Words {
    fn new(words: &str, folder: &mut Folder) -> Words {
        let mut units = Vec::new();
        for letter in words.chars().take(MOST_LOOKED_FOR) {
            // What ends a paragraph is in no match.
            if matches!(letter, '\n' | BREAK) {
                units.clear();
                break;
            }
            units.extend_from_slice(folder.fold(letter));
        }
        let mut shorter = vec![0; units.len()];
        let mut fits = 0;
        for at in 1..units.len() {
            while fits > 0 && units[at] != units[fits] {
                fits = shorter[fits - 1];
            }
            fits += usize::from(units[at] == units[fits]);
            shorter[at] = fits;
        }
        Words { units, shorter }
    }
}

/// What stands for a box in the text of a paragraph.
const BREAK: char = '\u{fffc}';

/// It counts for nothing but on a Cyrillic и.
const BREVE: char = '\u{306}';

/// How many letters a [`Folder`] remembers.
const LETTERS_KEPT: usize = 512;

/// Makes letters that count as the same the same.
struct Folder {
    normalizer: DecomposingNormalizerBorrowed<'static>,
    /// Letters folded lately and what became of them, as text repeats few letters. Empty
    /// until the first.
    kept: Vec<(char, Vec<char>)>,
    /// The letter before was this one, whose breve makes another letter.
    after_i: bool,
}

impl Default for Folder {
    fn default() -> Folder {
        Folder {
            normalizer: DecomposingNormalizerBorrowed::new_nfkd(),
            kept: Vec::new(),
            after_i: false,
        }
    }
}

impl std::fmt::Debug for Folder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Folder")
    }
}

impl Folder {
    /// Whether a letter belongs so much to the one before that a match cannot end between
    /// them: the marks that make other Kana, the later parts of a Hangul syllable, and the
    /// breve of a Cyrillic й.
    fn belongs_to_last(&self, letter: char) -> bool {
        matches!(
            letter,
            '\u{3099}' | '\u{309a}' | '\u{ff9e}' | '\u{ff9f}' | '\u{1160}'..='\u{11ff}'
        ) || (letter == BREVE && self.after_i)
    }

    /// What is compared of the next letter: nothing for one that does not count.
    fn fold(&mut self, letter: char) -> &[char] {
        if letter == BREVE && self.after_i {
            return &[BREVE];
        }
        self.after_i = matches!(letter, 'и' | 'И');
        if self.kept.is_empty() {
            self.kept = vec![('\0', Vec::new()); LETTERS_KEPT];
        }
        let slot = letter as usize % LETTERS_KEPT;
        let (kept, units) = &mut self.kept[slot];
        if *kept != letter {
            *kept = letter;
            units.clear();
            fold(&self.normalizer, letter, units);
        }
        units
    }
}

fn fold(normalizer: &DecomposingNormalizerBorrowed<'static>, letter: char, units: &mut Vec<char>) {
    if letter.is_ascii() && !letter.is_ascii_control() {
        units.push(letter.to_ascii_lowercase());
        return;
    }
    if instead(letter, units) {
        return;
    }
    let apart = |letter: char| normalizer.normalize_iter(std::iter::once(letter));
    for part in apart(letter).flat_map(char::to_lowercase).flat_map(apart) {
        if !is_nothing(part) && !instead(part, units) {
            units.push(part);
        }
    }
}

/// Adds what the tables have in place of a letter, if they have anything.
fn instead(letter: char, units: &mut Vec<char>) -> bool {
    let code = u32::from(letter);
    if (0x30a1..=0x30f6).contains(&code) {
        // Katakana count as Hiragana.
        units.extend(char::from_u32(code - 0x60));
        return true;
    }
    let after = INSTEAD.partition_point(|&(first, ..)| first <= code);
    let run = after.checked_sub(1).and_then(|at| INSTEAD.get(at));
    let Some(&(first, _, text)) = run.filter(|&&(_, last, _)| code <= last) else {
        return false;
    };
    if first == code {
        units.extend(text.chars());
    } else {
        let start = text.chars().next().map_or(0, u32::from);
        units.extend(char::from_u32(start + (code - first)));
    }
    true
}

fn is_nothing(letter: char) -> bool {
    let code = u32::from(letter);
    let after = NOTHING.partition_point(|&(first, _)| first <= code);
    let run = after.checked_sub(1).and_then(|at| NOTHING.get(at));
    run.is_some_and(|&(_, last)| code <= last)
}

/// The text of a page, for searching it.
struct Text<'a> {
    document: &'a Document,
    styles: &'a Styles,
    flow: &'a FlowTree,
}

/// One unit of what is compared, and the letter it is from.
#[derive(Clone, Copy, Default)]
struct Unit {
    /// The run of the paragraph.
    run: u32,
    /// The letter in the text of the paragraph, and in that of its node.
    at: u32,
    bytes: [u32; 2],
    /// It is the first or last unit of its letter.
    first: bool,
    last: bool,
}

/// Goes through the units of a paragraph.
struct Search<'a> {
    words: &'a Words,
    /// How many units of the words fit so far.
    fits: usize,
    /// The last units that fit, each at its number modulo their count, and the next number.
    units: Vec<Unit>,
    next: usize,
}

impl Search<'_> {
    fn restart(&mut self) {
        self.fits = 0;
    }

    /// The units of the match that just ended, if one did and it is made of whole letters.
    fn whole(&self) -> Option<impl Iterator<Item = Unit>> {
        let count = self.words.units.len();
        if self.fits != count || count == 0 {
            return None;
        }
        let unit = move |number: usize| self.units[number % count];
        let (first, last) = (self.next.wrapping_sub(count), self.next.wrapping_sub(1));
        let is_whole = unit(first).first && unit(last).last;
        is_whole.then(|| (first..=last).map(unit))
    }

    fn add(&mut self, unit: char, from: Unit) {
        let Words { units, shorter } = self.words;
        while self.fits > 0 && units.get(self.fits) != Some(&unit) {
            self.fits = shorter[self.fits - 1];
        }
        if units.first() == Some(&unit) || self.fits > 0 {
            self.fits += 1;
            let slot = self.next % units.len();
            self.units[slot] = from;
        }
        self.next += 1;
    }
}

impl<'a> Text<'a> {
    /// All paragraphs, in the order of the page.
    fn paragraphs(&self) -> Vec<(u32, u32)> {
        let boxes = &self.flow.boxes;
        let mut found = Vec::with_capacity(self.flow.paragraphs);
        // The box, and the next of its contents.
        let mut open = vec![(0, 0)];
        while let Some((flow, at)) = open.pop() {
            let Some(content) = boxes.get(flow).and_then(|holder| holder.contents.get(at)) else {
                continue;
            };
            open.push((flow, at + 1));
            match content {
                Content::Block(inner) | Content::Float(inner) | Content::Out(inner) => {
                    open.push((*inner, 0));
                }
                Content::Lines(paragraph) => {
                    found.push((flow as u32, at as u32));
                    let inside = paragraph
                        .tokens
                        .iter()
                        .rev()
                        .filter_map(|token| match token {
                            Token::InlineBlock { flow, .. }
                            | Token::Float(flow)
                            | Token::Out(flow) => Some((*flow, 0)),
                            _ => None,
                        });
                    open.extend(inside);
                }
            }
        }
        if self.flow.is_reordered() {
            let order = Order::of(self.document);
            found.sort_by_key(|&place| {
                let run = self.paragraph(place).and_then(|p| p.runs.first());
                run.and_then(|run| order.number(run.source.node))
            });
        }
        found
    }

    fn paragraph(&self, (flow, at): (u32, u32)) -> Option<&'a Paragraph> {
        match self
            .flow
            .boxes
            .get(flow as usize)?
            .contents
            .get(at as usize)?
        {
            Content::Lines(paragraph) => Some(paragraph),
            _ => None,
        }
    }

    /// Whether what is in a run can be found.
    fn is_searched(&self, source: Source) -> bool {
        let words = match source.pseudo {
            None => true,
            Some(PseudoElement::FileButton) => true,
            // The default style sheet makes the name of a group of options.
            Some(PseudoElement::Before) => {
                self.document.element_name(source.node) == Some("optgroup")
            }
            // Not the option of a list that would open, as in Edge.
            Some(PseudoElement::Label) => {
                let element = self.document.element(source.node);
                let control = element.map(Control::of);
                match control {
                    Some(Some(control)) => control != Control::DropDown,
                    _ => element.is_some_and(|e| e.name == "option"),
                }
            }
            Some(_) => false,
        };
        words && source.style(self.styles).is_some_and(|style| style.visible)
    }

    /// Gives `found` the matches in these paragraphs, until it breaks.
    fn search(
        &self,
        finding: &mut Finding,
        numbers: Range<usize>,
        mut found: impl FnMut(&mut Finding, Match) -> ControlFlow<()>,
    ) {
        if finding.words.units.is_empty() {
            return;
        }
        let words = std::mem::take(&mut finding.words);
        let mut folder = std::mem::take(&mut finding.folder);
        let mut search = Search {
            words: &words,
            fits: 0,
            units: vec![Unit::default(); words.units.len()],
            next: 0,
        };
        for number in numbers.start..numbers.end.min(finding.paragraphs.len()) {
            let paragraph = finding.paragraphs.get(number);
            let Some(paragraph) = paragraph.and_then(|&place| self.paragraph(place)) else {
                continue;
            };
            let next = |found_here| found(finding, found_here);
            if self
                .search_paragraph(number, paragraph, (&mut search, &mut folder), next)
                .is_break()
            {
                break;
            }
        }
        finding.words = words;
        finding.folder = folder;
    }

    fn search_paragraph(
        &self,
        number: usize,
        paragraph: &Paragraph,
        (search, folder): (&mut Search<'_>, &mut Folder),
        mut found: impl FnMut(Match) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        search.restart();
        let mut give = |search: &mut Search<'_>| {
            let Some(units) = search.whole() else {
                return ControlFlow::Continue(());
            };
            let next = matched(number, paragraph, units);
            search.restart();
            next.map_or(ControlFlow::Continue(()), &mut found)
        };
        let mut asides = asides(paragraph).into_iter().peekable();
        for (at, run) in paragraph.runs.iter().enumerate() {
            if !self.is_searched(run.source) {
                continue;
            }
            let style = run.source.style(self.styles);
            let collapses = style.is_some_and(|style| style.white_space.collapses());
            let shown = paragraph.text.get(run.text.clone()).unwrap_or_default();
            let rest = paragraph.text.get(run.text.end..).unwrap_or_default();
            // A space at the end of a paragraph or before a line break does not show.
            let is_cut =
                collapses && shown.ends_with(' ') && (rest.is_empty() || rest.starts_with('\n'));
            let shown = &shown[..shown.len() - usize::from(is_cut)];
            let mut letters = shown.char_indices().peekable();
            while let Some((start, letter)) = letters.next() {
                let start = run.text.start + start;
                // Between runs there can be a line break or a box.
                let breaks = asides.next_if(|&aside| aside <= start).is_some();
                if breaks {
                    while asides.next_if(|&aside| aside <= start).is_some() {}
                    give(search)?;
                    search.restart();
                }
                if !folder.belongs_to_last(letter) {
                    give(search)?;
                }
                if matches!(letter, '\n' | '\r' | BREAK) {
                    search.restart();
                    continue;
                }
                let end = letters
                    .peek()
                    .map_or(run.text.start + shown.len(), |&(next, _)| {
                        run.text.start + next
                    });
                let bytes = [paragraph.source_of(start), paragraph.source_end(run, end)];
                // One letter of the page can show as several.
                let is_in_letter = |at: usize| {
                    run.text.contains(&at) && at != start && paragraph.source_of(at) == bytes[0]
                };
                let goes_on = is_in_letter(end);
                let starts = start == run.text.start || !is_in_letter(start - 1);
                let units = folder.fold(letter);
                let count = units.len();
                for (place, &unit) in units.iter().enumerate() {
                    search.add(
                        unit,
                        Unit {
                            run: at as u32,
                            at: start as u32,
                            bytes: bytes.map(|byte| byte as u32),
                            first: place == 0 && starts,
                            last: place + 1 == count && !goes_on,
                        },
                    );
                }
            }
        }
        give(search)
    }

    /// Where a byte of a node's text is, or the first after it that shows.
    fn place(&self, paragraphs: &[(u32, u32)], source: Source, byte: usize) -> Option<At> {
        let mut nearest = None;
        for (number, &place) in paragraphs.iter().enumerate() {
            let Some(paragraph) = self.paragraph(place) else {
                continue;
            };
            for run in paragraph.runs.iter().filter(|run| run.source == source) {
                if paragraph.source_end(run, run.text.end) <= byte {
                    nearest = Some((number, run.text.end));
                    continue;
                }
                let mut bytes = run.text.clone();
                let at = bytes.find(|&at| paragraph.source_of(at) >= byte);
                return Some((number, at.unwrap_or(run.text.start)));
            }
        }
        nearest
    }
}

/// Where things stand in a paragraph that no match goes past, in its text: those that have
/// no letter there.
fn asides(paragraph: &Paragraph) -> Vec<usize> {
    let is_aside = |token: &Token| matches!(token, Token::Float(_) | Token::Out(_));
    let mut places = Vec::new();
    if paragraph.inline_blocks().is_none() {
        let mut waiting = false;
        for token in &paragraph.tokens {
            waiting |= is_aside(token);
            let at = match token {
                Token::Text(text) => paragraph.letters.get(text.letters().start).map(|l| l.at),
                Token::Tab { at, .. } => Some(*at as u32),
                _ => None,
            };
            if let Some(at) = at.filter(|_| waiting) {
                places.push(at as usize);
                waiting = false;
            }
        }
    }
    // A line break and an inline block have one, but it is in no run.
    let marks = paragraph.text.match_indices(['\n', BREAK]);
    places.extend(marks.map(|(at, _)| at));
    places.sort_unstable();
    places
}

/// A match of these units.
fn matched(
    number: usize,
    paragraph: &Paragraph,
    units: impl Iterator<Item = Unit>,
) -> Option<Match> {
    let mut parts: Vec<Part> = Vec::new();
    let (mut first, mut last_run) = (None, None);
    for unit in units {
        first.get_or_insert((number, unit.at as usize));
        let [start, end] = unit.bytes.map(|byte| byte as usize);
        match parts.last_mut() {
            Some(part) if last_run == Some(unit.run) => part.bytes.end = part.bytes.end.max(end),
            _ => parts.push(Part {
                source: paragraph.runs.get(unit.run as usize)?.source,
                bytes: start..end,
            }),
        }
        last_run = Some(unit.run);
    }
    Some(Match { at: first?, parts })
}

/// The matches kept, for drawing them.
#[derive(Debug, Default)]
pub struct Highlights {
    /// By node and then by where they are in its text. None are in each other.
    parts: Vec<(Key, Range<usize>, bool)>,
}

type Key = (usize, u8);

fn key(node: NodeId, pseudo: Option<PseudoElement>) -> Key {
    let of_node = match pseudo {
        None => 0,
        Some(PseudoElement::Label) => 1,
        Some(PseudoElement::FileButton) => 2,
        Some(PseudoElement::Before) => 3,
        // Nothing is found there.
        Some(_) => 4,
    };
    (node.index(), of_node)
}

impl Highlights {
    fn of(matches: &[Match], current: Option<&Match>) -> Highlights {
        let at = current.map(|current| current.at);
        let others = matches.iter().filter(|found| Some(found.at) != at);
        let others = others.map(|found| (found, false));
        let all = others.chain(current.map(|found| (found, true)));
        let mut parts: Vec<_> = all
            .flat_map(|(found, is_current)| {
                let part = move |part: &Part| {
                    let key = key(part.source.node, part.source.pseudo);
                    (key, part.bytes.clone(), is_current)
                };
                found.parts.iter().map(part)
            })
            .collect();
        parts.sort_by_key(|(key, bytes, _)| (*key, bytes.start));
        Highlights { parts }
    }

    /// What is found from a byte of a node's text on, and in which colour it is marked.
    pub fn from(
        &self,
        node: NodeId,
        pseudo: Option<PseudoElement>,
        byte: usize,
    ) -> impl Iterator<Item = (&Range<usize>, Color)> {
        let key = key(node, pseudo);
        let before = |part: &(Key, Range<usize>, bool)| (part.0, part.1.end) <= (key, byte);
        let first = self.parts.partition_point(before);
        let parts = self.parts.get(first..).unwrap_or_default().iter();
        let here = parts.take_while(move |(of, ..)| *of == key);
        here.map(|(_, bytes, is_current)| (bytes, if *is_current { CURRENT } else { OTHERS }))
    }
}

/// Where something is on the page.
struct Spot {
    start: [f32; 2],
    size: [f32; 2],
    plane: Plane,
}

impl Spot {
    /// Of the start of a match, on the line where it starts.
    fn of(tree: &LayoutTree, found: &Match) -> Option<Spot> {
        let part = found.parts.first()?;
        tree.painted().into_iter().find_map(|item| {
            let Painted::Text(piece, height) = item.part else {
                return None;
            };
            if (piece.node, piece.pseudo) != (part.source.node, part.source.pseudo) {
                return None;
            }
            let edges: Vec<_> = piece.letters.edges().collect();
            let [left, right] = selection::extent(&edges, piece.width, &part.bytes)?;
            Some(Spot {
                start: [item.left + left, item.top],
                size: [right - left, height],
                plane: item.plane,
            })
        })
    }
}

/// Where the page and boxes on it have to be scrolled to so that something shows.
struct Way {
    page: [f32; 2],
    /// By their numbers.
    boxes: Vec<(usize, [f32; 2])>,
}

/// How far to scroll so that something shows in a room: not at all if it does already, or
/// else so that it is in the middle.
fn to_middle(scroll: f32, room: f32, start: f32, size: f32) -> f32 {
    let shows = start >= scroll && start + size <= scroll + room;
    if shows {
        scroll
    } else {
        // The start of something larger than the room.
        start - ((room - size) / 2.0).max(0.0)
    }
}

impl Drawing {
    /// How far the page has to be scrolled to see a match, and boxes on it.
    fn reveal(&self, found: &Match, page: [f32; 2]) -> Option<Way> {
        let Spot {
            mut start,
            size,
            mut plane,
        } = Spot::of(&self.tree, found)?;
        let mut boxes = Vec::new();
        while let Some(number) = plane.scroll_box() {
            let around = self.tree.scroll_boxes.get(number)?;
            let scroll = *self.box_scrolls.get(number)?;
            let room = around.bars.room();
            let room = [room.width, room.height];
            let corner = [around.outer.left, around.outer.top];
            let to =
                around.clamp([ACROSS, DOWN].map(|way| {
                    to_middle(scroll[way], room[way], start[way] - corner[way], size[way])
                }));
            boxes.push((number, to));
            start = [ACROSS, DOWN].map(|way| start[way] - to[way]);
            plane = around.plane;
        }
        if plane == Plane::FIXED {
            return Some(Way { page, boxes });
        }
        let room = self.bars.room();
        let room = [room.width, room.height];
        let to = [ACROSS, DOWN].map(|way| to_middle(page[way], room[way], start[way], size[way]));
        Some(Way { page: to, boxes })
    }
}

impl Page {
    /// Looks for words in all there is of the page, and marks where they are: the current
    /// match is the first from the one before on, if that is in view or has the words too, or
    /// else the first from the top of the page area on. Comes into view if it is not. See [`Page::found`].
    pub fn find_text(&mut self, words: &str) -> Vec<Event> {
        self.lay_out();
        let before = self.finding.take();
        let current = before.and_then(|before| before.current);
        let mut folder = Folder::default();
        let mut finding = Finding {
            words: Words::new(words, &mut folder),
            folder,
            paragraphs: Vec::new(),
            matches: Vec::new(),
            more: false,
            current: None,
            waits: false,
            highlights: Highlights::default(),
        };
        let text = self.text();
        finding.paragraphs = text.paragraphs();
        finding.search(&text);
        let before = current.and_then(|current| {
            let next = finding.first_from(&text, current.at)?;
            (next.at == current.at || self.is_in_view(&current)).then_some(next)
        });
        finding.current = before.or_else(|| {
            let top = self.top_of_screen(&finding.paragraphs);
            finding.first_from(&text, top)
        });
        finding.waits = finding.current.is_none();
        finding.mark();
        self.finding = Some(Box::new(finding));
        self.show_match()
    }

    /// Goes to the next match, or the one before, past the end to the other end.
    pub fn find_next(&mut self, forward: bool) -> Vec<Event> {
        self.lay_out();
        let Some(mut finding) = self.finding.take() else {
            return Vec::new();
        };
        let text = self.text();
        let at = finding.current.as_ref().map(|current| current.at);
        let next = at.and_then(|(paragraph, byte)| {
            if forward {
                finding.first_from(&text, (paragraph, byte + 1))
            } else {
                finding.last_before(&text, (paragraph, byte))
            }
        });
        let is_there = next.is_some();
        finding.current = next;
        finding.mark();
        self.finding = Some(finding);
        if !is_there {
            return Vec::new();
        }
        self.show_match()
    }

    /// Stops looking. The current match becomes what is marked, if that is text of the page.
    pub fn close_find(&mut self) -> Vec<Event> {
        let Some(finding) = self.finding.take() else {
            return Vec::new();
        };
        let ends = finding.current.as_ref().and_then(|current| {
            let (first, last) = (current.parts.first()?, current.parts.last()?);
            let is_own = first.source.pseudo.is_none() && last.source.pseudo.is_none();
            is_own.then(|| {
                let start = (first.source.node, first.bytes.start);
                Selection::between(start, (last.source.node, last.bytes.end))
            })
        });
        let was_marked = finding.current.is_some();
        if let Some(ends) = ends {
            self.select(ends);
        }
        let changed = was_marked && self.shows();
        changed.then_some(Event::Changed).into_iter().collect()
    }

    /// How often the words looked for are in what there is of the page. `None` if nothing is
    /// looked for. [`Event::Found`] comes when it changes by itself.
    pub fn found(&self) -> Option<Found> {
        self.finding.as_ref().map(|finding| finding.found())
    }

    /// What is marked, if that is a short text in one line.
    pub fn marked_line(&mut self) -> Option<String> {
        let marked = self.selected_text().ok()?;
        let line = marked.trim_matches(is_white_space);
        let is_short = !line.is_empty() && line.len() <= LONGEST_LINE;
        let is_line = || !line.chars().any(char::is_control);
        (is_short && is_line()).then(|| line.to_owned())
    }

    /// Looks again in what there is of the page now, which replaced what it showed.
    pub(crate) fn find_again(&mut self) {
        let Some(mut finding) = self.finding.take() else {
            return;
        };
        let before = finding.found();
        let text = self.text();
        finding.paragraphs = text.paragraphs();
        finding.search(&text);
        let current = finding.current.take();
        let start = current.as_ref().and_then(|current| {
            let part = current.parts.first()?;
            text.place(&finding.paragraphs, part.source, part.bytes.start)
        });
        let from = start.unwrap_or_else(|| self.top_of_screen(&finding.paragraphs));
        finding.current = finding.first_from(&text, from);
        let goes = finding.waits && finding.current.is_some();
        finding.waits &= !goes;
        finding.mark();
        let changed = finding.found() != before;
        self.finding = Some(finding);
        if goes {
            let events = self.go_to_match();
            let scrolled = |event: &Event| matches!(event, Event::Scrolled { .. });
            self.events.extend(events.into_iter().filter(scrolled));
        }
        if changed && !self.events.contains(&Event::Found) {
            self.events.push_back(Event::Found);
        }
    }

    fn text(&self) -> Text<'_> {
        Text {
            document: &self.document,
            styles: &self.styles,
            flow: &self.flow,
        }
    }

    /// The person scrolled: a match that arrives later does not move the page.
    pub(crate) fn stay_where_scrolled(&mut self) {
        if let Some(finding) = &mut self.finding {
            finding.waits = false;
        }
    }

    /// The first text in the page area.
    fn top_of_screen(&self, paragraphs: &[(u32, u32)]) -> At {
        let drawing = self.drawing.as_ref().filter(|_| self.scroll[DOWN] > 0.0);
        let held = drawing.and_then(|d| lookup::text_at_top(&d.tree, self.scroll[DOWN]));
        let at = held.and_then(|held| {
            let (node, byte) = held.place();
            let source = Source { node, pseudo: None };
            self.text().place(paragraphs, source, byte)
        });
        at.unwrap_or_default()
    }

    /// Whether a match can be seen without scrolling.
    fn is_in_view(&self, found: &Match) -> bool {
        let shown = self.drawing.as_ref().filter(|_| self.shows());
        shown.is_some_and(|drawing| {
            let way = drawing.reveal(found, self.scroll);
            way.is_some_and(|Way { page, boxes }| {
                let stays =
                    |(number, to): &(usize, _)| drawing.box_scrolls.get(*number) == Some(to);
                page == self.scroll && boxes.iter().all(stays)
            })
        })
    }

    /// Scrolls the current match into view and has the page drawn with its new marks.
    fn show_match(&mut self) -> Vec<Event> {
        let mut events = self.go_to_match();
        if self.shows() && !events.contains(&Event::Changed) {
            events.push(Event::Changed);
        }
        events
    }

    /// Scrolls the current match into view.
    fn go_to_match(&mut self) -> Vec<Event> {
        let current = self.finding.as_ref().and_then(|f| f.current.as_ref());
        let shown = self.drawing.as_ref().filter(|_| self.shows());
        let there = shown.zip(current);
        let Some(Way { page, boxes }) =
            there.and_then(|(d, current)| d.reveal(current, self.scroll))
        else {
            return Vec::new();
        };
        let mut moved = false;
        for (number, to) in boxes {
            moved |= self.scroll_box(number, to);
        }
        let scrolled = self.scroll_by_hand(page);
        let changed = moved.then_some(Event::Changed);
        scrolled.into_iter().chain(changed).collect()
    }
}
