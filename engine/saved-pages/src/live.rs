//! How a live page differs from its saved copy (issue #253): whether only its contents are
//! new, as on any page of news, or its layout changed, so that it may have to be saved anew.
//!
//! Both are what the same system engine shows, so nothing here allows for other fonts. The
//! numbers are of the letters that begin a line or a column: where text inside a line is
//! goes by the words before it.

use crate::compare::{MOST_OUT_OF_PLACE, MOVED, Rect, around, goes_on, has_moved, is_resized};
use crate::recording::{Layout, Picture, PictureKind, Recording, Shown, Text, View};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Text that both have says how the layout is only if it is at least this much of the saved
/// page's, in percent. On pages of news it can be a few words.
const LEAST_IN_COMMON: usize = 10;
/// If more than this of the saved page's letters stood where the live page has nothing of
/// their kind, its layout changed. Pages of one site with the same layout and other contents
/// came to 26% at most, and those with another layout to 82% at least.
const MOST_PLACES_GONE: usize = 40;
/// More than this of the content pictures that both have, in percent, moved sideways or got
/// another size.
const MOST_PICTURES_MOVED: usize = 25;
/// How far apart the left edges of texts may be that stand in the same place.
const NEAR: i64 = 8;

/// What was found, from the least to the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Same,
    NewContents,
    ChangedLayout,
}

/// How two layouts of a page differ, in letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drift {
    /// Every text, link and picture is the same.
    pub same_contents: bool,
    /// All that the saved page shows, and the live one.
    pub saved: usize,
    pub live: usize,
    /// Of the saved page: what the live one has too, and what of that stands elsewhere,
    /// has another width or size, or shows in only one of them.
    pub in_common: usize,
    pub moved: usize,
    /// Pictures of the contents that both have, and which of them stand elsewhere sideways,
    /// have another size or show in only one of them.
    pub pictures: usize,
    pub pictures_moved: usize,
    /// Of the saved page: what stood where the live one has nothing of its kind.
    pub places_gone: usize,
    /// The other way round.
    pub places_new: usize,
}

/// A text that begins a line or a column.
struct Start<'a> {
    words: Vec<&'a str>,
    letters: usize,
    /// Around its words.
    at: Rect,
    place: Place<'a>,
    /// Whether it goes on in another line, and so is about as wide as its column.
    wraps: bool,
}

/// Where a kind of text stands. The order is that of the fields, so that places of one kind
/// are sorted by their left edges.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Place<'a> {
    element: &'a str,
    /// Of its letters, in tenths of a pixel.
    size: i64,
    left: i64,
}

fn starts(layout: &Layout) -> Vec<Start<'_>> {
    let mut starts = Vec::new();
    let mut before: Option<Rect> = None;
    for text in &layout.texts {
        let places = text.words.iter().filter_map(|(_, place)| *place);
        let shown = places.filter(|place| place.shown == Shown::Yes);
        let shown: Vec<Rect> = shown.map(|place| place.at).collect();
        let (Some(&first), Some(&last)) = (shown.first(), shown.last()) else {
            continue;
        };
        let is_start = !before.is_some_and(|before| goes_on(before, first));
        before = Some(last);
        if !is_start {
            continue;
        }
        let words = text.words.iter().map(|(word, _)| word.as_str());
        let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
        let size = text.size.unwrap_or_default() * 10.0;
        starts.push(Start {
            letters: words.iter().map(|word| word.chars().count()).sum(),
            words,
            wraps: shown.iter().any(|word| word[1] >= first[1] + first[3]),
            at: around(shown.into_iter()),
            place: Place {
                element: &text.element,
                size: size.round() as i64,
                left: first[0].round() as i64,
            },
        });
    }
    starts
}

/// Those whose words no other has.
fn unique<'s, 'a>(starts: &'s [Start<'a>]) -> HashMap<&'s [&'a str], &'s Start<'a>> {
    let mut found: HashMap<&[&str], Vec<&Start>> = HashMap::new();
    for start in starts {
        found.entry(&start.words).or_default().push(start);
    }
    let found = found.into_iter();
    found
        .filter_map(|(words, starts)| match starts[..] {
            [one] => Some((words, one)),
            _ => None,
        })
        .collect()
}

fn letters<'s, 'a: 's>(starts: impl IntoIterator<Item = &'s Start<'a>>) -> usize {
    starts.into_iter().map(|start| start.letters).sum()
}

/// The width of the column at each place, as far as text there fills it.
fn columns<'a>(starts: &[Start<'a>]) -> BTreeMap<Place<'a>, f64> {
    let mut columns = BTreeMap::new();
    for start in starts {
        let width = columns.entry(start.place).or_insert(0.0);
        if start.wraps {
            *width = start.at[2].max(*width);
        }
    }
    columns
}

/// The letters of the first that stand where the others have nothing of their kind, or have
/// a column of another width.
fn nowhere_in(starts: &[Start], others: &[Start]) -> usize {
    let (ours, theirs) = (columns(starts), columns(others));
    let widest = |columns: &BTreeMap<Place, f64>, place: Place| {
        let at = |left| Place { left, ..place };
        let near = columns.range(at(place.left - NEAR)..=at(place.left + NEAR));
        near.map(|(_, width)| *width).reduce(f64::max)
    };
    let is_new = |start: &&Start| {
        let Some(theirs) = widest(&theirs, start.place) else {
            return true;
        };
        let ours = widest(&ours, start.place).unwrap_or_default();
        let both_filled = ours > 0.0 && theirs > 0.0;
        both_filled && has_moved([0.0, 0.0, ours, 0.0], [0.0, 0.0, theirs, 0.0], 0.0)
    };
    letters(starts.iter().filter(is_new))
}

/// The letters of the starts whose text is in the other layout too, but does not show there.
fn hidden_in(starts: &[Start], other: &Layout) -> usize {
    let is_shown = |text: &&Text| {
        let mut places = text.words.iter().filter_map(|(_, place)| *place);
        places.any(|place| place.shown == Shown::Yes)
    };
    let (shown, hidden): (Vec<&Text>, Vec<&Text>) = other.texts.iter().partition(is_shown);
    let written =
        |texts: Vec<&'_ Text>| -> HashSet<Vec<String>> { texts.into_iter().map(written).collect() };
    let (shown, hidden) = (written(shown), written(hidden));
    let is_hidden = |start: &&Start| {
        let words: Vec<String> = start.words.iter().map(|word| (*word).to_owned()).collect();
        hidden.contains(&words) && !shown.contains(&words)
    };
    letters(starts.iter().filter(is_hidden))
}

fn written(text: &Text) -> Vec<String> {
    let words = text.words.iter().map(|(word, _)| word.clone());
    words.filter(|word| !word.is_empty()).collect()
}

/// Every content picture that a page has once, by its address, with its place if it shows.
fn pictures(layout: &Layout) -> HashMap<&str, Option<Rect>> {
    let mut found: HashMap<&str, Vec<&Picture>> = HashMap::new();
    let images = layout.pictures.iter();
    for picture in images.filter(|picture| picture.kind == PictureKind::Image) {
        found.entry(&picture.address).or_default().push(picture);
    }
    let found = found.into_iter();
    found
        .filter_map(|(address, pictures)| match pictures[..] {
            [one] => {
                let is_shown = one.place.shown == Shown::Yes;
                Some((address, is_shown.then_some(one.place.at)))
            }
            _ => None,
        })
        .collect()
}

/// How many content pictures both have, and how many of them are elsewhere or changed.
fn moved_pictures(saved: &Layout, live: &Layout) -> (usize, usize) {
    let (before, now) = (pictures(saved), pictures(live));
    let (mut both, mut moved) = (0, 0);
    for (address, before) in &before {
        let Some(now) = now.get(address) else {
            continue;
        };
        both += 1;
        moved += usize::from(match (before, now) {
            (None, None) => false,
            (Some(before), Some(now)) => {
                let resized = |side: usize| is_resized(before[side], now[side]);
                has_moved(*before, *now, 0.0) || resized(2) || resized(3)
            }
            _ => true,
        });
    }
    (both, moved)
}

fn has_same_contents(saved: &Layout, live: &Layout) -> bool {
    let texts = |layout: &Layout| -> Vec<(Vec<String>, Option<String>)> {
        let texts = layout.texts.iter();
        texts
            .map(|text| (written(text), text.link.clone()))
            .collect()
    };
    let pictures = |layout: &Layout| -> Vec<(String, Option<String>)> {
        let pictures = layout.pictures.iter();
        let shown = pictures.filter(|picture| picture.kind == PictureKind::Image);
        shown
            .map(|picture| (picture.address.clone(), picture.alt.clone()))
            .collect()
    };
    saved.title == live.title && texts(saved) == texts(live) && pictures(saved) == pictures(live)
}

impl Drift {
    pub fn between(saved: &Layout, live: &Layout) -> Drift {
        let same_contents = has_same_contents(saved, live);
        let (before, now) = (starts(saved), starts(live));
        let (ours, theirs) = (unique(&before), unique(&now));
        let both = ours
            .iter()
            .filter_map(|(words, start)| Some((*start, *theirs.get(words)?)));
        let both: Vec<(&Start, &Start)> = both.collect();
        let is_elsewhere = |(before, now): &&(&Start, &Start)| {
            // New contents above a text move it down, and those say nothing.
            let is_lower = (now.at[1] - before.at[1]).abs() > MOVED;
            has_moved(before.at, now.at, 0.0)
                || before.place.size != now.place.size
                || (same_contents && is_lower)
        };
        let hidden = hidden_in(&before, live);
        let shown_now = hidden_in(&now, saved);
        let (pictures, pictures_moved) = moved_pictures(saved, live);
        Drift {
            same_contents,
            pictures,
            pictures_moved,
            saved: letters(&before),
            live: letters(&now),
            in_common: letters(both.iter().map(|(before, _)| *before)) + hidden + shown_now,
            moved: letters(both.iter().filter(is_elsewhere).map(|(before, _)| *before))
                + hidden
                + shown_now,
            places_gone: nowhere_in(&before, &now),
            places_new: nowhere_in(&now, &before),
        }
    }

    /// How much of the text moved or lost its place, in thousandths.
    fn extent(&self) -> usize {
        let share = |part: usize, all: usize| part * 1000 / all.max(1);
        share(self.moved, self.in_common)
            .max(share(self.places_gone, self.saved))
            .max(share(self.pictures_moved, self.pictures))
    }

    pub fn verdict(&self) -> Verdict {
        let says_enough = self.in_common * 100 >= self.saved * LEAST_IN_COMMON;
        let has_moved = self.moved * 100 > self.in_common * MOST_OUT_OF_PLACE;
        let is_another = self.places_gone * 100 > self.saved * MOST_PLACES_GONE;
        let have_pictures_moved = self.pictures_moved * 100 > self.pictures * MOST_PICTURES_MOVED;
        if (says_enough && has_moved) || is_another || have_pictures_moved {
            Verdict::ChangedLayout
        } else if self.same_contents {
            Verdict::Same
        } else {
            Verdict::NewContents
        }
    }
}

/// Why nobody knows how a live page is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotCompared {
    /// Its server neither gave the page nor said that it is gone, such as with 403.
    Status(u16),
    /// Its `robots.txt` does not allow programs to ask for it.
    NotAllowed,
    /// The page, or a file of it, did not arrive.
    NotArrived,
    /// The system engine did not show the live page or its saved copy.
    NotRecorded,
    /// The last visit had nothing to keep of it: it was gone, not compared, or not visited.
    NotKept,
}

/// What a visit found out about a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// The view that changed most, and how.
    Drifted(View, Drift),
    /// Its server says so, with this status.
    Gone(u16),
    /// It is at another address, which belongs in the list if it is still the same page.
    MovedTo(String),
    /// Its site wants no programs.
    ByHand,
    NotCompared(NotCompared),
}

impl Found {
    /// Compares the recordings of each view.
    pub fn between(saved: &[Recording], live: &[Recording]) -> Found {
        let mut worst: Option<(View, Drift)> = None;
        for before in saved {
            let Some(now) = live.iter().find(|now| now.view == before.view) else {
                return Found::NotCompared(NotCompared::NotRecorded);
            };
            let drift = Drift::between(&before.layout, &now.layout);
            let rank = |drift: &Drift| (drift.verdict(), drift.extent());
            let is_worse = |(_, other): &(View, Drift)| rank(&drift) > rank(other);
            if worst.as_ref().is_none_or(is_worse) {
                worst = Some((before.view, drift));
            }
        }
        worst.map_or(
            Found::NotCompared(NotCompared::NotRecorded),
            |(view, drift)| Found::Drifted(view, drift),
        )
    }

    fn text(&self, address: &str) -> String {
        match self {
            Found::Drifted(view, drift) => match drift.verdict() {
                Verdict::Same => "the same".to_owned(),
                Verdict::NewContents => "new contents only".to_owned(),
                Verdict::ChangedLayout => format!(
                    "CHANGED LAYOUT, {} pixels wide at {}%",
                    view.width, view.zoom
                ),
            },
            Found::Gone(status) => format!("GONE: its server answers {status}"),
            Found::MovedTo(to) => format!("GONE: it has moved to {to}"),
            Found::ByHand => format!("open it by hand: {address}"),
            Found::NotCompared(why) => {
                let why = match why {
                    NotCompared::Status(status) => format!("its server answers {status}"),
                    NotCompared::NotAllowed => "its robots.txt does not allow programs".to_owned(),
                    NotCompared::NotArrived => "it, or a file of it, did not arrive".to_owned(),
                    NotCompared::NotRecorded => {
                        "the system engine did not show both copies".to_owned()
                    }
                    NotCompared::NotKept => "the last visit kept nothing of it".to_owned(),
                };
                format!("not compared: {why}")
            }
        }
    }
}

pub struct Row {
    pub name: String,
    pub address: String,
    pub found: Found,
}

/// What a visit found, in names, addresses and numbers: it is written on a public issue.
pub struct Report(pub Vec<Row>);

impl Report {
    pub fn text(&self) -> String {
        let mut text =
            "| Page | Live, compared with the saved copy | Text in common | of that moved \
             | Pictures moved | Places gone | Places new |\n\
             | --- | --- | ---: | ---: | ---: | ---: | ---: |\n"
                .to_owned();
        for row in &self.0 {
            let numbers = match &row.found {
                Found::Drifted(_, drift) => [
                    (drift.in_common, drift.saved),
                    (drift.moved, drift.in_common),
                    (drift.pictures_moved, drift.pictures),
                    (drift.places_gone, drift.saved),
                    (drift.places_new, drift.live),
                ]
                .map(|(part, all)| format!("{}%", (part * 100).div_ceil(all.max(1))))
                .join(" | "),
                _ => " | | | | ".to_owned(),
            };
            let found = row.found.text(&row.address);
            text += &format!("| {} | {found} | {numbers} |\n", row.name);
        }
        text
    }

    /// Whether every page was compared, but for those that a person opens.
    pub fn is_whole(&self) -> bool {
        let mut found = self.0.iter().map(|row| &row.found);
        !found.any(|found| matches!(found, Found::NotCompared(_)))
    }
}
