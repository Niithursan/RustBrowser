//! How a live page differs from its saved copy (issue #253): whether only its contents are
//! new, as on any page of news, or its layout changed, so that it may have to be saved anew.
//!
//! Both are what the same system engine shows, so nothing here allows for other fonts. The
//! numbers are of the letters that begin a line or a column: where text inside a line is
//! goes by the words before it.

use crate::compare::{MOST_OUT_OF_PLACE, MOVED, Rect, around, goes_on, has_moved};
use crate::recording::{Layout, PictureKind, Recording, Shown, View};
use std::collections::{BTreeMap, HashMap};

/// Text that both have says how the layout is only if it is at least this much of the saved
/// page's, in percent. On pages of news it can be a few words.
const LEAST_IN_COMMON: usize = 10;
/// If more than this of the saved page's letters stood where the live page has nothing of
/// their kind, its layout changed. Pages of one site with the same layout and other contents
/// came to 23% at most, and those with another layout to 62% at least.
const MOST_PLACES_GONE: usize = 40;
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
    /// Of the saved page: what the live one has too, and what of that stands elsewhere, or
    /// has another width or size.
    pub in_common: usize,
    pub moved: usize,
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
    /// The element it is in, the size of its letters in tenths of a pixel, and its left edge.
    place: (&'a str, i64, i64),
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
            at: around(shown.into_iter()),
            place: (&text.element, size.round() as i64, first[0].round() as i64),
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

/// The letters of the first that stand where the others have nothing of their kind.
fn nowhere_in(starts: &[Start], others: &[Start]) -> usize {
    let mut places: BTreeMap<(&str, i64, i64), ()> = BTreeMap::new();
    places.extend(others.iter().map(|other| (other.place, ())));
    let is_new = |start: &&Start| {
        let (element, size, left) = start.place;
        let near = (element, size, left - NEAR)..=(element, size, left + NEAR);
        places.range(near).next().is_none()
    };
    letters(starts.iter().filter(is_new))
}

fn has_same_contents(saved: &Layout, live: &Layout) -> bool {
    let texts = |layout: &Layout| -> Vec<(Vec<String>, Option<String>)> {
        let texts = layout.texts.iter().map(|text| {
            let words = text.words.iter().map(|(word, _)| word.clone());
            (
                words.filter(|word| !word.is_empty()).collect(),
                text.link.clone(),
            )
        });
        texts.collect()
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
                || before.place.1 != now.place.1
                || (same_contents && is_lower)
        };
        Drift {
            same_contents,
            saved: letters(&before),
            live: letters(&now),
            in_common: letters(both.iter().map(|(before, _)| *before)),
            moved: letters(both.iter().filter(is_elsewhere).map(|(before, _)| *before)),
            places_gone: nowhere_in(&before, &now),
            places_new: nowhere_in(&now, &before),
        }
    }

    pub fn verdict(&self) -> Verdict {
        let says_enough = self.in_common * 100 >= self.saved * LEAST_IN_COMMON;
        let has_moved = self.moved * 100 > self.in_common * MOST_OUT_OF_PLACE;
        let is_another = self.places_gone * 100 > self.saved * MOST_PLACES_GONE;
        if (says_enough && has_moved) || is_another {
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
    /// Its server gave neither the page nor said that it is gone.
    Status(u16),
    /// Its `robots.txt` does not allow programs to ask for it.
    NotAllowed,
    /// The page, or a file of it, did not arrive.
    NotArrived,
    /// The system engine did not show the live page or its saved copy.
    NotRecorded,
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
            let is_worse = |(_, other): &(View, Drift)| drift.verdict() > other.verdict();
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
             | Places gone | Places new |\n| --- | --- | ---: | ---: | ---: | ---: |\n"
                .to_owned();
        for row in &self.0 {
            let numbers = match &row.found {
                Found::Drifted(_, drift) => [
                    (drift.in_common, drift.saved),
                    (drift.moved, drift.in_common),
                    (drift.places_gone, drift.saved),
                    (drift.places_new, drift.live),
                ]
                .map(|(part, all)| format!("{}%", (part * 100).div_ceil(all.max(1))))
                .join(" | "),
                _ => " | | | ".to_owned(),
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
