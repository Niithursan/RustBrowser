//! Does the reading tasks (issue #182) on the saved pages, as a person would: with clicks
//! and keys on the page itself, in the own engine. What comes of it is compared with what
//! the system engine answered ([`crate::answers`]).
//!
//! This covers what a page process does. The browser's part, which is the tab's list of
//! pages, the address field and the clipboard, has tests of its own (`src/own_place.rs` and
//! `src/windows_validation/` of the browser).
//!
//! As with [`crate::judge`], CI runs this and its logs are public, so a [`Report`] has names
//! from the public lists, numbers and fixed texts.

use crate::answers::{
    self, Answers, Landing, Word, first_piece, paragraphs_to_copy, scroll_to, section_links,
    without_part, words_to_find,
};
use crate::folder::Folder;
use crate::judge::{Standing, Trouble, each, saved_files, standings, with_counting};
use crate::list::Entry;
use crate::own::{self, Live, Opened};
use crate::recording::{Layout, Place, Recording, Shown, View};
use own_engine::{Event, Input, Key, MOST_FOUND, Modifiers};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::PathBuf;

/// How far a part of the page may be from where the system engine has it below the window's
/// top, in CSS pixels: less than a line, as other fonts have other heights.
const SAME_PLACE: f64 = 12.0;
/// How many links of a page are clicked, as a click on a page of thousands takes 10 ms.
const MOST_CLICKED: usize = 400;
/// Text this far below the window's top is at its top, in CSS pixels: about two lines.
const AT_TOP: f64 = 48.0;
/// The zoom steps to 150% and back.
const ZOOMS: [u32; 6] = [110, 125, 150, 125, 110, 100];

/// What can be done on a page, in the order of the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Links,
    Sections,
    Back,
    Find,
    CopyParagraphs,
    CopyPage,
    Zoom,
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::Links,
        Kind::Sections,
        Kind::Back,
        Kind::Find,
        Kind::CopyParagraphs,
        Kind::CopyPage,
        Kind::Zoom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Links => "links",
            Kind::Sections => "sections",
            Kind::Back => "back",
            Kind::Find => "find",
            Kind::CopyParagraphs => "copy-paragraphs",
            Kind::CopyPage => "copy-page",
            Kind::Zoom => "zoom",
        }
    }
}

/// The links that lead from one step of a reading task to the next, between saved pages.
pub const WAYS: [(&str, &str); 12] = [
    ("wikipedia-front", "wikipedia-article"),
    ("wikipedia-web-browser", "wikipedia-linked"),
    ("hacker-news-front", "hacker-news-item"),
    ("hacker-news-front", "hacker-news-next"),
    ("lwn-front", "lwn-linked"),
    ("gutenberg-front", "gutenberg-details"),
    ("gutenberg-details", "gutenberg-frankenstein"),
    ("gov-uk-goods", "gov-uk-vat"),
    ("rust-blog-front", "rust-blog-post"),
    ("cnn-front", "cnn-article"),
    ("cnn-article", "cnn-front"),
    ("danluu-front", "danluu-slow-device"),
];

/// How one task went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tally {
    pub kind: Kind,
    /// How often it was tried, by what the system engine showed and answered.
    pub tried: usize,
    pub right: usize,
    /// What the accepted difference in a closed `<details>` explains: links to a part in
    /// there, lines copied from there, or paragraphs in the heading of one, which are not
    /// tried.
    pub excepted: usize,
}

impl Tally {
    fn new(kind: Kind) -> Tally {
        Tally {
            kind,
            tried: 0,
            right: 0,
            excepted: 0,
        }
    }

    fn passes(&self) -> bool {
        self.right == self.tried
    }
}

/// A page with everything that is needed to do its tasks.
pub struct Job {
    pub entry: Entry,
    pub folder: Folder,
    /// The file with the system engine's answers, and its checksum in the list.
    pub answers: PathBuf,
    pub listed: Option<String>,
    /// The addresses of the saved pages that one of its links has to lead to.
    pub ways: Vec<String>,
}

/// Does the tasks on these pages. `with_details` also gives what went wrong, **with text of
/// the page**.
pub fn check(jobs: Vec<Job>, list: &str, with_details: bool) -> Result<Report, String> {
    let names: Vec<String> = jobs.iter().map(|job| job.entry.name.clone()).collect();
    let results = each(jobs, move |job| {
        let mut details = Vec::new();
        let result = look_at(job, &mut |line| {
            if with_details {
                details.push(format!("{}: {line}", job.entry.name));
            }
        });
        (result, details)
    });
    let mut pages = Vec::new();
    for (name, done) in names.into_iter().zip(results) {
        let (result, details) = done.unwrap_or_else(|why| (Err(why), Vec::new()));
        let result = match result {
            Err(why) => Err(why),
            Ok(mut tallies) => {
                let own = of_page(list, &name);
                let is_listed = |kind| own.lines().any(|line| is_about(line, &task(&name, kind)));
                // One in the list that the page gives no occasion for any more went wrong.
                for kind in Kind::ALL.into_iter().filter(|kind| is_listed(*kind)) {
                    if !tallies.iter().any(|tally| tally.kind == kind) {
                        tallies.push(Tally {
                            tried: 1,
                            ..Tally::new(kind)
                        });
                    }
                }
                let tasks: Vec<String> = tallies.iter().map(|t| task(&name, t.kind)).collect();
                let own = with_missing(&own, &name, &tasks);
                let standings = standings(&own, &tasks)?;
                Ok(tallies.into_iter().zip(standings).collect())
            }
        };
        pages.push(Checked {
            name,
            result,
            details,
        });
    }
    Ok(Report(pages))
}

/// A task goes by this name in the list, `PAGE/TASK`.
fn task(page: &str, kind: Kind) -> String {
    format!("{page}/{}", kind.name())
}

/// The lines of the list about one page.
fn of_page(list: &str, page: &str) -> String {
    let lines = list.lines().map(str::trim);
    let own = lines.filter(|line| line.split('/').next() == Some(page));
    own.map(|line| format!("{line}\n")).collect()
}

/// Whether this line of the list is about this task.
fn is_about(line: &str, task: &str) -> bool {
    line.split_whitespace().next() == Some(task)
}

/// The list with a line for each of these tasks of a page: those it does not have wait.
fn with_missing(list: &str, page: &str, tasks: &[String]) -> String {
    let mut lines: Vec<String> = list.lines().map(str::to_owned).collect();
    let is_there = |task: &&String| lines.iter().any(|line| is_about(line, task));
    let missing: Vec<String> = tasks
        .iter()
        .filter(|task| !is_there(task))
        .map(|task| format!("{task} waits"))
        .collect();
    let own = |line: &String| line.trim().split('/').next() == Some(page);
    let after = lines
        .iter()
        .rposition(own)
        .map_or(lines.len(), |last| last + 1);
    lines.splice(after..after, missing);
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// Every line of the list is about a task on one of these pages, and every page has some.
pub fn check_list(list: &str, pages: &[String]) -> Result<(), String> {
    let mut names = Vec::new();
    for line in list.lines().filter(|line| !line.starts_with('#')) {
        names.extend(line.split_whitespace().next().map(str::to_owned));
    }
    standings(list, &names)?;
    let known = |name: &String| {
        let (page, kind) = name.split_once('/').unwrap_or_default();
        pages.iter().any(|p| p == page) && Kind::ALL.iter().any(|k| k.name() == kind)
    };
    if let Some(other) = names.iter().find(|name| !known(name)) {
        return Err(format!("{other} is no task on a saved page"));
    }
    let is_left_out = |page: &&String| of_page(list, page).is_empty();
    match pages.iter().find(is_left_out) {
        Some(page) => Err(format!("{page} is not there")),
        None => Ok(()),
    }
}

fn look_at(job: &Job, tell: &mut dyn FnMut(String)) -> Result<Vec<Tally>, Trouble> {
    let files = saved_files(&job.entry, &job.folder)?;
    let (_, saved) = job.entry.saved.as_ref().ok_or(Trouble::NotSaved)?;
    let (answers, sum) = Answers::read(&job.answers).map_err(|_| Trouble::NotAnswered)?;
    if job.listed.as_ref() != Some(&sum) {
        return Err(Trouble::OtherAnswers);
    }
    if answers.page != *saved {
        return Err(Trouble::OldAnswers);
    }
    let unreadable = |_| Trouble::Unreadable;
    let recording: Recording = job.folder.read(&View::WIDE.file()).map_err(unreadable)?;
    let fonts = own::fonts().map_err(unreadable)?;
    let open = |scroll| {
        let live = Live::open(&files, View::WIDE, fonts.clone(), scroll);
        live.ok_or(Trouble::NothingShown)
    };
    let mut live = open([0.0; 2])?;
    let own = live.look().ok_or(Trouble::NothingShown)?;
    let recorded = &recording.layout;
    let is_same =
        |(a, b): (&crate::recording::Text, &crate::recording::Text)| words(a).eq(words(b));
    let has_same = recorded.texts.len() == own.layout.texts.len()
        && recorded.texts.iter().zip(&own.layout.texts).all(is_same);
    // Its texts are known by their numbers.
    if !has_same || !own.is_whole {
        return Err(Trouble::OtherText);
    }
    let address = own::address(&files[0]);
    if !are_asked(&answers, recorded, address) {
        return Err(Trouble::OldAnswers);
    }
    let mut reader = Reader {
        live: &mut live,
        own: &own,
        recorded,
        address,
        tell,
    };
    let mut tallies = vec![
        reader.links(&job.ways),
        reader.sections(&answers),
        reader.find(&answers),
        reader.copy_paragraphs(&answers),
        reader.copy_page(&answers),
        reader.zoom(),
    ];
    let back = reader.back(&open)?;
    tallies.push(back);
    tallies.retain(|tally| tally.tried > 0);
    tallies.sort_by_key(|tally| tally.kind);
    Ok(tallies)
}

/// What was chosen when the answers were recorded is chosen in the same way now.
fn are_asked(answers: &Answers, recorded: &Layout, address: &str) -> bool {
    let sections = answers.sections.iter().map(|section| &section.address);
    let found = answers.found.iter().map(|found| &found.words);
    let paragraphs = answers.paragraphs.iter().map(|paragraph| &paragraph.at);
    sections.eq(&section_links(recorded, address))
        && found.eq(&words_to_find(recorded))
        && paragraphs.eq(&paragraphs_to_copy(recorded))
}

/// The words of a text, however they are broken over lines.
fn words(text: &crate::recording::Text) -> impl Iterator<Item = &str> {
    let words = text.words.iter().map(|(word, _)| word.as_str());
    words.filter(|word| !word.is_empty())
}

struct Reader<'a, 'b> {
    live: &'a mut Live<'b>,
    own: &'a Opened,
    recorded: &'a Layout,
    address: &'a str,
    /// Told of everything that goes wrong, with text of the page.
    tell: &'a mut dyn FnMut(String),
}

impl Reader<'_, '_> {
    /// Where the own engine has a word of the recording, as far as it shows.
    fn place(&self, at: Word) -> Option<Place> {
        let before = &self.recorded.texts.get(at.text)?.words[..=at.word];
        let number = before.iter().filter(|(word, _)| !word.is_empty()).count();
        let own = self.own.layout.texts.get(at.text)?.words.iter();
        let (_, place) = own.filter(|(word, _)| !word.is_empty()).nth(number - 1)?;
        place.filter(|place| place.shown == Shown::Yes)
    }

    /// Scrolls to a place, and gives the middle of it in the window.
    fn bring(&mut self, place: &Place) -> (f32, f32) {
        let top = scroll_to(place, self.recorded.area[1]);
        self.go(None, Some(top as f32));
        let [x, y, width, height] = place.at.map(|n| n as f32);
        (x + width / 2.0, y + height / 2.0 - self.live.scroll[1])
    }

    /// Goes to a part of the page, or back to where it was, as the browser asks for it.
    fn go(&mut self, part: Option<&str>, to: Option<f32>) {
        self.live.go(part.unwrap_or(self.address), to);
    }

    /// Clicks, and gives where the link there leads.
    fn click(&mut self, (x, y): (f32, f32), times: u8) -> Option<String> {
        let mut link = None;
        for clicks in 1..=times {
            let press = Input::PointerPressed {
                x,
                y,
                clicks,
                shift: false,
            };
            self.live.input(press);
            for event in self.live.input(Input::PointerReleased {
                x,
                y,
                control: false,
            }) {
                if let Event::LinkFollowed { address, .. } = event {
                    link = Some(address);
                }
            }
        }
        link
    }

    /// Clicks the first word that shows of a text.
    fn click_text(&mut self, text: usize) -> Option<String> {
        let word = first_piece(&self.own.layout.texts[text])?;
        let place = self.own.layout.texts[text].words[word].1?;
        let at = self.bring(&place);
        self.click(at, 1)
    }

    /// The same, scrolling only if it is not in the window yet, as a page can have thousands
    /// of links.
    fn click_near(&mut self, text: usize) -> Option<String> {
        let word = first_piece(&self.own.layout.texts[text])?;
        let place = self.own.layout.texts[text].words[word].1?;
        let [x, y, width, height] = place.at.map(|n| n as f32);
        let top = y - self.live.scroll[1];
        if top < 0.0 || top + height > self.recorded.area[1] as f32 - 20.0 {
            return self.click_text(text);
        }
        self.click((x + width / 2.0, top + height / 2.0), 1)
    }

    /// Every link that the system engine shows leads where it does there, and one of them to
    /// each page that a task goes on to. All addresses are compared, and [`MOST_CLICKED`]
    /// links, spread evenly, and those of the tasks are clicked.
    fn links(&mut self, ways: &[String]) -> Tally {
        let mut tally = Tally::new(Kind::Links);
        let texts = self.recorded.texts.iter().enumerate();
        let links = texts.filter(|(_, text)| first_piece(text).is_some());
        let links: Vec<(usize, &String)> = links
            .filter_map(|(number, text)| Some((number, text.link.as_ref()?)))
            .collect();
        let step = links.len().div_ceil(MOST_CLICKED).max(1);
        let mut led = BTreeSet::new();
        for (at, &(number, link)) in links.iter().enumerate() {
            tally.tried += 1;
            let to = without_part(link);
            let is_way = ways.iter().any(|way| way == to) && !led.contains(to);
            let clicked;
            let leads = if at % step == 0 || is_way {
                clicked = self.click_near(number);
                &clicked
            } else {
                &self.own.layout.texts[number].link
            };
            if leads.as_ref() == Some(link) {
                tally.right += 1;
                if is_way {
                    led.insert(to.to_owned());
                }
            } else {
                (self.tell)(format!(
                    "links: text {number} led to {leads:?} and not {link}"
                ));
            }
        }
        // Nor is anything a link that is none there.
        for (number, (recorded, own)) in self
            .recorded
            .texts
            .iter()
            .zip(&self.own.layout.texts)
            .enumerate()
        {
            if recorded.link.is_none() && own.link.is_some() {
                tally.tried += 1;
                (self.tell)(format!("links: text {number} is a link only here"));
            }
        }
        for way in ways {
            tally.tried += 1;
            if led.contains(way) {
                tally.right += 1;
            } else {
                (self.tell)(format!("links: none leads to {way}"));
            }
        }
        tally
    }

    /// Links to a part of the page land where they do in the system engine.
    fn sections(&mut self, answers: &Answers) -> Tally {
        let mut tally = Tally::new(Kind::Sections);
        for section in &answers.sections {
            tally.tried += 1;
            self.go(None, Some(answers::START as f32));
            let start = self.live.scroll[1];
            self.go(Some(&section.address), None);
            let scroll = self.live.scroll[1];
            let landed = match section.to {
                Landing::Top => (scroll == 0.0).then_some(0.0),
                Landing::Nowhere => (scroll == start).then_some(0.0),
                Landing::Word { at, .. } => {
                    self.place(at).map(|place| place.at[1] - f64::from(scroll))
                }
            };
            let height = self.recorded.area[1];
            let is_right = landed.is_some_and(|below| match section.to {
                // The lines above differ in height, so it can be anywhere in the last window.
                Landing::Word { at_end: true, .. } => {
                    let furthest = self.own.layout.page[1] - height;
                    (0.0..height).contains(&below) && (f64::from(scroll) - furthest).abs() <= 1.0
                }
                Landing::Word {
                    below: recorded, ..
                } => (below - recorded).abs() <= SAME_PLACE,
                Landing::Top | Landing::Nowhere => true,
            });
            tally.right += usize::from(is_right);
            tally.excepted += usize::from(section.in_closed);
            if !is_right {
                let to = &section.to;
                (self.tell)(format!(
                    "sections: {} is {landed:?} below the top at {scroll}, not {to:?}",
                    section.address
                ));
            }
        }
        tally
    }

    /// After a link was followed, the page comes back exactly where it was left: when the
    /// link led to a part of it, and when the page is opened anew.
    fn back<'f>(
        &mut self,
        open: &dyn Fn([f32; 2]) -> Result<Live<'f>, Trouble>,
    ) -> Result<Tally, Trouble> {
        let mut tally = Tally::new(Kind::Back);
        let links = self.recorded.texts.iter().enumerate();
        let links = links.filter(|(_, text)| text.link.is_some() && first_piece(text).is_some());
        // One that the page is scrolled for, as a page left at its top comes back there anyway.
        let mut below = links.filter(|(number, _)| {
            let text = &self.own.layout.texts[*number];
            let place = first_piece(text).and_then(|word| text.words[word].1);
            place.is_some_and(|place| {
                let to = scroll_to(&place, self.recorded.area[1]);
                0.0 < to && to < self.recorded.page[1] - self.recorded.area[1]
            })
        });
        let Some((number, _)) = below.next() else {
            return Ok(tally);
        };
        let section = section_links(self.recorded, self.address)
            .into_iter()
            .next();
        let link = self.click_text(number);
        let left = self.live.scroll;
        let word = first_piece(&self.own.layout.texts[number]);
        let place = word.and_then(|word| self.own.layout.texts[number].words[word].1);
        let Some((link, place)) = link.zip(place).filter(|_| left[1] > 0.0) else {
            tally.tried += 1;
            (self.tell)(format!("back: text {number} is no link at {left:?}"));
            return Ok(tally);
        };
        let [x, y, width, height] = place.at.map(|n| n as f32);
        let at = (x + width / 2.0, y + height / 2.0 - left[1]);
        if let Some(section) = section {
            tally.tried += 1;
            self.go(Some(&section), None);
            let went = self.live.scroll != left;
            self.go(None, Some(left[1]));
            if went && self.live.scroll == left && self.click(at, 1).as_ref() == Some(&link) {
                tally.right += 1;
            } else {
                (self.tell)(format!(
                    "back: {:?} and not {left:?}, went {went}",
                    self.live.scroll
                ));
            }
        }
        tally.tried += 1;
        let mut again = open(left)?;
        let mut there = Reader {
            live: &mut again,
            own: self.own,
            recorded: self.recorded,
            address: self.address,
            tell: &mut |_| {},
        };
        if there.live.scroll == left && there.click(at, 1) == Some(link) {
            tally.right += 1;
        } else {
            let scroll = again.scroll;
            (self.tell)(format!("back: opened again at {scroll:?} and not {left:?}"));
        }
        Ok(tally)
    }

    /// Words are found as often as in the system engine.
    fn find(&mut self, answers: &Answers) -> Tally {
        let mut tally = Tally::new(Kind::Find);
        for asked in &answers.found {
            tally.tried += 1;
            self.live.page.find_text(&asked.words);
            let found = self.live.page.found().unwrap_or_default();
            let expected = (asked.count.min(MOST_FOUND), asked.count > MOST_FOUND);
            if (found.count, found.more) == expected {
                tally.right += 1;
            } else {
                (self.tell)(format!("find: {found:?} of {asked:?}"));
            }
        }
        self.live.page.close_find();
        tally
    }

    /// A triple-click marks the same text, and that is copied.
    fn copy_paragraphs(&mut self, answers: &Answers) -> Tally {
        let mut tally = Tally::new(Kind::CopyParagraphs);
        for paragraph in &answers.paragraphs {
            let Some(expected) = paragraph.text.as_deref().map(as_copied) else {
                tally.excepted += 1;
                continue;
            };
            tally.tried += 1;
            let place = self.place(paragraph.at);
            let copied = place.map(|place| {
                let at = self.bring(&place);
                self.click(at, 3);
                self.live.page.selected_text().unwrap_or_default()
            });
            if copied.as_ref() == Some(&expected) {
                tally.right += 1;
            } else {
                (self.tell)(format!(
                    "copy-paragraphs: {:?} {copied:?} and not {expected:?}",
                    paragraph.at
                ));
            }
        }
        tally
    }

    /// Ctrl+A marks the same text, and that is copied.
    fn copy_page(&mut self, answers: &Answers) -> Tally {
        let whole = &answers.whole;
        let expected = as_copied(whole.opened.as_ref().unwrap_or(&whole.text));
        let modifiers = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        self.live.input(Input::Key {
            key: Key::Character('a'),
            modifiers,
        });
        let copied = self.live.page.selected_text().unwrap_or_default();
        let is_right = copied == expected && !copied.is_empty();
        if !is_right {
            for line in different_lines(&copied, &expected) {
                (self.tell)(format!("copy-page: {line}"));
            }
        }
        let lines = |text: &str| text.lines().count();
        Tally {
            kind: Kind::CopyPage,
            tried: 1,
            right: usize::from(is_right),
            excepted: lines(&expected).saturating_sub(lines(&whole.text)),
        }
    }

    /// Zooming to 150% keeps the text at the top, and zooming back ends where it began.
    fn zoom(&mut self) -> Tally {
        let mut tally = Tally::new(Kind::Zoom);
        if self.recorded.page[1] < self.recorded.area[1] + 200.0 {
            return tally;
        }
        tally.tried = 1;
        self.go(None, Some(0.0));
        let mut first = None;
        // On from where a picture is at the top.
        for key in [Key::PageDown].into_iter().chain([Key::Down; 60]) {
            self.live.input(Input::Key {
                key,
                modifiers: Modifiers::default(),
            });
            first = top_word(&self.own.layout, self.live.scroll[1]);
            if first.is_some() {
                break;
            }
        }
        let start = self.live.scroll;
        let Some(first) = first else {
            (self.tell)("zoom: there is no text at the top".to_owned());
            return tally;
        };
        let mut is_right = start[1] > 0.0;
        for zoom in ZOOMS {
            if self.live.zoom(zoom).is_none() {
                return tally;
            }
            let Some(own) = self.live.look() else {
                return tally;
            };
            let place = own.layout.texts[first.text]
                .words
                .get(first.word)
                .and_then(|w| w.1);
            let below = place.map(|place| place.at[1] - f64::from(self.live.scroll[1]));
            let was = self.own.layout.texts[first.text].words[first.word].1;
            let was = was.map(|place| place.at[1] - f64::from(start[1]));
            // At another zoom the window is lower than a line of large text.
            let is_there = below
                .zip(was)
                .is_some_and(|(is, was)| (is - was).abs() < SAME_PLACE);
            if !is_there {
                (self.tell)(format!(
                    "zoom: at {zoom}% {first:?} is {below:?} and not {was:?}"
                ));
            }
            is_right &= is_there;
        }
        if self.live.scroll != start {
            (self.tell)(format!(
                "zoom: back at {:?} and not {start:?}",
                self.live.scroll
            ));
            is_right = false;
        }
        tally.right = usize::from(is_right);
        tally
    }
}

/// The first word that shows at the top of a window scrolled to here, the highest of all.
fn top_word(layout: &Layout, scroll: f32) -> Option<Word> {
    let mut first: Option<(f64, Word)> = None;
    for (text, words) in layout.texts.iter().enumerate() {
        for (word, (_, place)) in words.words.iter().enumerate() {
            let Some(place) = place.filter(|place| place.shown == Shown::Yes) else {
                continue;
            };
            let top = place.at[1];
            // One that the edge cuts can go, for the next to stay.
            if (0.0..AT_TOP).contains(&(top - f64::from(scroll)))
                && first.is_none_or(|(highest, _)| top < highest)
            {
                first = Some((top, Word { text, word }));
            }
        }
    }
    first.map(|(_, word)| word)
}

/// The two agreed differences (issue #198): no soft hyphens, and ordinary spaces in place of
/// non-breaking ones.
fn as_copied(text: &str) -> String {
    text.replace('\u{ad}', "").replace('\u{a0}', " ")
}

/// The first lines in which two texts differ.
fn different_lines(own: &str, expected: &str) -> Vec<String> {
    let lines = own.lines().zip(expected.lines()).enumerate();
    let different = lines.filter(|(_, (a, b))| a != b).take(5);
    let mut said: Vec<String> = different
        .map(|(number, (a, b))| format!("line {number}: {a:?} and not {b:?}"))
        .collect();
    said.push(format!(
        "{} lines and not {}",
        own.lines().count(),
        expected.lines().count()
    ));
    said
}

/// How the tasks of a page went, each with what the list says of it.
pub struct Checked {
    pub name: String,
    pub result: Result<Vec<(Tally, Standing)>, Trouble>,
    /// What went wrong, **with text of the page**. Empty unless it was asked for.
    pub details: Vec<String>,
}

pub struct Report(pub Vec<Checked>);

impl Report {
    /// Every task of the pages, with what the list says of it.
    fn tasks(&self) -> impl Iterator<Item = (&str, Tally, &Standing)> {
        self.0.iter().flat_map(|page| {
            let tasks = page.result.iter().flatten();
            tasks.map(|(tally, standing)| (page.name.as_str(), *tally, standing))
        })
    }

    fn named(&self, is_one: impl Fn(Tally, &Standing) -> bool) -> Vec<String> {
        let tasks = self
            .tasks()
            .filter(|(_, tally, standing)| is_one(*tally, standing));
        tasks
            .map(|(page, tally, _)| task(page, tally.kind))
            .collect()
    }

    /// Tasks that went well before and no longer do.
    fn worse(&self) -> Vec<String> {
        self.named(|tally, standing| *standing == Standing::Counts && !tally.passes())
    }

    /// Those that pass for the first time, and have to count now.
    pub fn newly_passing(&self) -> Vec<String> {
        self.named(|tally, standing| *standing == Standing::Waits && tally.passes())
    }

    /// The list with every task that was done, in which those that pass count.
    pub fn updated(&self, list: &str) -> String {
        let mut list = list.to_owned();
        for page in &self.0 {
            let tasks = page.result.iter().flatten();
            let tasks: Vec<String> = tasks.map(|(t, _)| task(&page.name, t.kind)).collect();
            list = with_missing(&list, &page.name, &tasks);
        }
        with_counting(&list, &self.newly_passing())
    }

    /// Every task that counts still passes, and all could be tried.
    pub fn is_good(&self) -> bool {
        let is_tried = self.0.iter().all(|page| page.result.is_ok());
        !self.0.is_empty() && is_tried && self.worse().is_empty()
    }

    /// The whole report in Markdown.
    pub fn text(&self) -> String {
        let passing = self.tasks().filter(|(_, tally, _)| tally.passes()).count();
        let counting = self
            .tasks()
            .filter(|(_, _, s)| **s == Standing::Counts)
            .count();
        let mut text = format!(
            "### Reading tasks on the saved pages\n\n{passing} of {} tasks pass, {counting} \
             count.\n\n| Page |",
            self.tasks().count()
        );
        for kind in Kind::ALL {
            let _ = write!(text, " {} |", kind.name());
        }
        text += " In closed details: sections | Lines copied | Their headings |\n| --- |";
        text += &" ---: |".repeat(Kind::ALL.len() + 3);
        text.push('\n');
        for page in &self.0 {
            let Ok(tasks) = &page.result else { continue };
            let by_kind: BTreeMap<Kind, Tally> = tasks.iter().map(|(t, _)| (t.kind, *t)).collect();
            let _ = write!(text, "| {} |", page.name);
            for kind in Kind::ALL {
                let _ = match by_kind.get(&kind) {
                    Some(tally) => write!(text, " {} of {} |", tally.right, tally.tried),
                    None => write!(text, " |"),
                };
            }
            let excepted = |kind| by_kind.get(&kind).map_or(0, |tally| tally.excepted);
            let [parts, copied, headings] =
                [Kind::Sections, Kind::CopyPage, Kind::CopyParagraphs].map(excepted);
            let _ = writeln!(text, " {parts} | {copied} | {headings} |");
        }
        for page in &self.0 {
            if let Err(trouble) = &page.result {
                let _ = write!(text, "\n**{} {}.**\n", page.name, trouble.text());
            }
        }
        for name in self.worse() {
            let _ = write!(text, "\n**{name} passed before and no longer does.**\n");
        }
        if !self.newly_passing().is_empty() {
            let _ = write!(
                text,
                "\nThese tasks pass now and have to count (`tasks --update-list`): {}.\n",
                self.newly_passing().join(", ")
            );
        }
        text
    }
}
