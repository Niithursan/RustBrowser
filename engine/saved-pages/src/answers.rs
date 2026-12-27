//! What the system engine answers to the reading tasks on a saved page (issue #182): where
//! links to a part of the page lead, how often words are found and which text is copied.
//! [`crate::tasks`] asks the own engine the same.
//!
//! The answers lie beside the saved pages, in `answers/` of the private repository, and not
//! in a page's folder: the page and its checksum stay as they are.

use crate::folder::{hex, problem};
use crate::recording::{Layout, Place, Shown, Text};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// All of it was recorded at 1920x1080 and 100% zoom.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answers {
    /// The version of WebView2.
    pub engine: String,
    /// The checksum of the page's folder that it was asked about.
    pub page: String,
    /// How many `<details>` were closed. The own engine shows what is in them, so whatever
    /// goes by the text was asked again with all of them opened.
    pub closed_details: usize,
    pub sections: Vec<Section>,
    pub found: Vec<Found>,
    pub whole: Copied,
    pub paragraphs: Vec<Paragraph>,
}

/// From how far down links to a part of the page are followed, so that one that leads
/// nowhere differs from one to the top.
pub const START: f64 = 600.0;

/// A word of the page: the number of its text in the recorded layout, and its own in that.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word {
    pub text: usize,
    pub word: usize,
}

/// Where a link to a part of the page leads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub address: String,
    pub to: Landing,
    /// The part is in a closed `<details>`, so this was asked with all of them opened.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Landing {
    /// This word is the first that shows from the part on.
    Word {
        at: Word,
        /// How far below the top of the window it is then, in CSS pixels.
        below: f64,
        /// The page ends before the part could be at the top.
        at_end: bool,
    },
    Top,
    /// The page has no such part, so it stays where it was.
    Nowhere,
}

/// How often words are found.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub words: String,
    /// In the page as the system engine shows it.
    pub count: usize,
    /// Also in every closed `<details>`, and in text that cannot be marked: the system
    /// engine's find bar counts that, but the script that asked can pass over it.
    pub of_all: usize,
}

/// Text as it is on the clipboard, but with `\n` at the end of a line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Copied {
    pub text: String,
    /// With every `<details>` opened, if one was closed.
    pub opened: Option<String>,
}

/// What a triple-click on this word marks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paragraph {
    pub at: Word,
    /// `None` where a click opens or closes a `<details>`, which the own engine does not do.
    pub text: Option<String>,
}

/// The file with the answers for a page. `root` is the private repository.
pub fn path(root: &Path, page: &str) -> PathBuf {
    root.join("answers").join(format!("{page}.json"))
}

impl Answers {
    /// Reads the answers, and gives their checksum.
    pub fn read(path: &Path) -> Result<(Answers, String), String> {
        let bytes = fs::read(path).map_err(|e| problem(path, e))?;
        let answers = serde_json::from_slice(&bytes).map_err(|e| problem(path, e))?;
        Ok((answers, hex(&Sha256::digest(&bytes))))
    }

    /// Writes them, and gives their checksum.
    pub fn write(&self, path: &Path) -> Result<String, String> {
        let folder = path.parent().unwrap_or(path);
        fs::create_dir_all(folder).map_err(|e| problem(folder, e))?;
        let mut json = serde_json::to_string_pretty(self).map_err(|e| problem(path, e))?;
        json.push('\n');
        fs::write(path, &json).map_err(|e| problem(path, e))?;
        Ok(hex(&Sha256::digest(&json)))
    }
}

/// Reads the public list of answers: a page and the checksum of its answers on each line.
pub fn read_list(text: &str) -> BTreeMap<String, String> {
    let lines = text.lines().map(str::trim);
    let lines = lines.filter(|line| !line.is_empty() && !line.starts_with('#'));
    let pairs = lines.filter_map(|line| line.split_once(' '));
    pairs
        .map(|(page, sum)| (page.to_owned(), sum.trim().to_owned()))
        .collect()
}

/// The same list with another checksum for a page.
pub fn with_checksum(text: &str, page: &str, sum: &str) -> String {
    let mut all = read_list(text);
    all.insert(page.to_owned(), sum.to_owned());
    let remarks = text.lines().take_while(|line| line.starts_with('#'));
    let remarks: String = remarks.map(|line| format!("{line}\n")).collect();
    let lines: String = all.iter().map(|(p, sum)| format!("{p} {sum}\n")).collect();
    remarks + &lines
}

/// The number of the first word of a text that shows whole, on one line.
pub fn first_shown(text: &Text) -> Option<usize> {
    let shows = |number: usize| {
        let (word, place) = &text.words[number];
        let goes_on = text
            .words
            .get(number + 1)
            .is_some_and(|(w, _)| w.is_empty());
        !word.is_empty() && !goes_on && place.is_some_and(|place| place.shown == Shown::Yes)
    };
    (0..text.words.len()).find(|&number| shows(number))
}

/// The number of the first word of a text of which something shows, also if it goes on in
/// the next line: where a link can be clicked.
pub fn first_piece(text: &Text) -> Option<usize> {
    let shows = |(word, place): &(String, Option<Place>)| {
        !word.is_empty() && place.is_some_and(|place| place.shown == Shown::Yes)
    };
    text.words.iter().position(shows)
}

/// Links to a part of the page itself, each once, in the page's order.
pub fn section_links(layout: &Layout, address: &str) -> Vec<String> {
    let page = without_part(address);
    let shown = layout
        .texts
        .iter()
        .filter(|text| first_piece(text).is_some());
    let mut found: Vec<String> = Vec::new();
    for link in shown.filter_map(|text| text.link.as_ref()) {
        if link.contains('#') && without_part(link) == page && !found.contains(link) {
            found.push(link.clone());
        }
    }
    found
}

pub fn without_part(address: &str) -> &str {
    address.split_once('#').map_or(address, |(page, _)| page)
}

/// The words to look for, chosen by a rule so that nobody has to pick from the page: the
/// word that shows most often, one that shows as often as half of the others, one with an
/// accent, and two that follow each other.
pub fn words_to_find(layout: &Layout) -> Vec<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut pair = None;
    for text in &layout.texts {
        let mut before: Option<&str> = None;
        for (word, place) in &text.words {
            let shows = place.is_some_and(|place| place.shown == Shown::Yes);
            let is_plain = word.chars().count() >= 4 && word.chars().all(char::is_alphabetic);
            if !shows || !is_plain {
                before = None;
                continue;
            }
            *counts.entry(word.to_lowercase()).or_default() += 1;
            if let (Some(before), None) = (before, &pair) {
                pair = Some(format!("{before} {word}"));
            }
            before = Some(word);
        }
    }
    let mut by_count: Vec<(&String, usize)> = counts.iter().map(|(w, n)| (w, *n)).collect();
    by_count.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    let accent = by_count.iter().find(|(word, _)| !word.is_ascii());
    let picks = [by_count.first(), by_count.get(by_count.len() / 2), accent];
    let picks = picks.into_iter().flatten().map(|(word, _)| (*word).clone());
    let mut words: Vec<String> = Vec::new();
    for word in picks.chain(pair) {
        if !words.contains(&word) {
            words.push(word);
        }
    }
    words
}

/// How many paragraphs are copied from a page.
const PARAGRAPHS: usize = 6;

/// The words to click three times: in texts of at least 8 words that are no links, spread
/// evenly over the page.
pub fn paragraphs_to_copy(layout: &Layout) -> Vec<Word> {
    let texts = layout.texts.iter().enumerate();
    let long = texts.filter(|(_, text)| text.link.is_none() && text.words.len() >= 8);
    let words =
        long.filter_map(|(number, text)| first_shown(text).map(|word| Word { text: number, word }));
    let words: Vec<Word> = words.collect();
    let step = words.len().div_ceil(PARAGRAPHS).max(1);
    words.into_iter().step_by(step).collect()
}

/// A line of the page a third down the window, or the top for what shows there anyway.
pub fn scroll_to(place: &Place, height: f64) -> f64 {
    if place.at[1] + place.at[3] < height - 20.0 {
        0.0
    } else {
        (place.at[1] - height / 3.0).round()
    }
}
