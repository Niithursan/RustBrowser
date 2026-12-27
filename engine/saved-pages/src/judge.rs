//! Checks every saved page: the own engine opens it, and [`crate::compare`] says how it
//! differs from the system engine's recording.
//!
//! CI runs this, and its logs are public while the pages belong to their sites (decision
//! record 0013). So a [`Report`] has names from the public list and numbers. Whatever goes
//! wrong is one of the fixed texts here: an error's own text may quote the page.

use crate::compare::{Numbers, compare};
use crate::folder::{Folder, Got, SavedPage};
use crate::list::Entry;
use crate::own;
use crate::recording::{MEASURES, Measures, Recording, View};
use std::fmt::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

/// How long the checking may go on without any page being done.
const LIMIT: Duration = Duration::from_secs(120);
/// Pages take up to a few hundred MiB each.
const MOST_AT_ONCE: usize = 4;
/// Pages can nest deeply, and the main thread has more room than others get by themselves.
const STACK: usize = 8 * 1024 * 1024;

/// Whether a page that fails holds up a change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It has passed, so it has to go on passing.
    Counts,
    /// It has never passed yet.
    Waits,
    /// It had passed and no longer has to, for this reason.
    Left(String),
}

/// Reads a list of what counts: a line for each of these names, in their order.
pub fn standings(text: &str, names: &[String]) -> Result<Vec<Standing>, String> {
    let lines = text.lines().map(str::trim);
    let lines = lines.filter(|line| !line.is_empty() && !line.starts_with('#'));
    let mut found: Vec<Option<Standing>> = vec![None; names.len()];
    for line in lines {
        let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
        let (word, reason) = rest.trim().split_once(' ').unwrap_or((rest.trim(), ""));
        let place = names.iter().position(|other| other == name);
        let place = place.ok_or_else(|| format!("{name} is not a page of the list"))?;
        let standing = match (word, reason.trim()) {
            ("counts", "") => Standing::Counts,
            ("waits", "") => Standing::Waits,
            ("left", "") => return Err(format!("{name} left without a reason")),
            ("left", reason) => Standing::Left(reason.to_owned()),
            _ => return Err(format!("{name}: counts, waits, or left with a reason")),
        };
        if found[place].replace(standing).is_some() {
            return Err(format!("{name} is there twice"));
        }
    }
    let all = found.into_iter().zip(names);
    all.map(|(standing, name)| standing.ok_or(format!("{name} is not there")))
        .collect()
}

/// The same text, in which these names count.
pub fn with_counting(text: &str, names: &[impl AsRef<str>]) -> String {
    let line = |line: &str| match line.split_whitespace().next() {
        Some(name) if names.iter().any(|other| other.as_ref() == name) => {
            format!("{name} counts\n")
        }
        _ => format!("{line}\n"),
    };
    text.lines().map(line).collect()
}

/// Why a page could not be compared at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    NotSaved,
    Missing,
    WrongChecksum,
    Unreadable,
    NothingShown,
    Crashed,
    TooSlow,
    NotAnswered,
    OtherAnswers,
    OldAnswers,
    OtherText,
}

impl Trouble {
    pub fn text(self) -> &'static str {
        match self {
            Trouble::NotSaved => "is not saved yet",
            Trouble::Missing => "is not in the folder of the pages",
            Trouble::WrongChecksum => "is not the page in the list: its checksum is another one",
            Trouble::Unreadable => "has files that cannot be read",
            Trouble::NothingShown => "shows nothing in the own engine",
            Trouble::Crashed => "crashes the own engine",
            Trouble::TooSlow => "is not done after two minutes",
            Trouble::NotAnswered => "has no answers of the system engine that can be read",
            Trouble::OtherAnswers => {
                "has other answers than the list: their checksum is another one"
            }
            Trouble::OldAnswers => {
                "has answers for another copy of the page, or to other questions"
            }
            Trouble::OtherText => {
                "has other texts in the own engine than in the recording, or not all"
            }
        }
    }
}

/// How a page did in one view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub view: View,
    pub numbers: Numbers,
    /// The own engine took in and drew all of it.
    pub is_whole: bool,
}

impl Seen {
    fn passes(&self) -> bool {
        self.is_whole && self.numbers.passes()
    }
}

pub struct Judged {
    pub name: String,
    pub standing: Standing,
    pub result: Result<Vec<Seen>, Trouble>,
    /// What counted, **with text of the page**. Empty unless it was asked for.
    pub details: Vec<String>,
}

impl Judged {
    pub fn passes(&self) -> bool {
        let passes = |views: &Vec<Seen>| !views.is_empty() && views.iter().all(Seen::passes);
        self.result.as_ref().is_ok_and(passes)
    }

    /// It passed before and no longer does.
    fn is_worse(&self) -> bool {
        self.standing == Standing::Counts && !self.passes()
    }

    /// It passes for the first time, and from now on it has to count.
    fn is_new(&self) -> bool {
        self.standing == Standing::Waits && self.passes()
    }
}

pub struct Report(pub Vec<Judged>);

/// From now on a crash only says where in the code it was: its message may quote the page,
/// as that of a text cut inside a letter does.
pub fn keep_crashes_quiet() {
    std::panic::set_hook(Box::new(|crash| {
        if let Some(place) = crash.location() {
            eprintln!("crashed at {}:{}", place.file(), place.line());
        }
    }));
}

/// Checks these pages, several at once. `folder` gives where each lies.
pub fn judge(
    pages: Vec<(Entry, Standing)>,
    folder: impl Fn(&Entry) -> Folder,
    with_details: bool,
) -> Report {
    let work = pages
        .iter()
        .map(|(entry, _)| (entry.clone(), folder(entry)));
    let results = each(work.collect(), move |(entry, folder)| {
        look_at(entry, folder, with_details)
    });
    let judged = pages.into_iter().zip(results);
    Report(
        judged
            .map(|((entry, standing), done)| {
                let (result, details) = done.unwrap_or_else(|why| (Err(why), Vec::new()));
                Judged {
                    name: entry.name,
                    standing,
                    result,
                    details,
                }
            })
            .collect(),
    )
}

/// Does something with each of these, several at once, and gives the results in their order,
/// or that it crashed or took too long.
pub(crate) fn each<One: Send + Sync + 'static, Given: Send + 'static>(
    jobs: Vec<One>,
    work: impl Fn(&One) -> Given + Send + Sync + 'static,
) -> Vec<Result<Given, Trouble>> {
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let count = jobs.len();
    let mut results: Vec<Result<Given, Trouble>> = Vec::new();
    results.resize_with(count, || Err(Trouble::TooSlow));
    let shared = Arc::new((jobs, work, AtomicUsize::new(0)));
    let (sender, receiver) = channel();
    for _ in 0..cores.min(MOST_AT_ONCE).min(count) {
        let (shared, sender) = (shared.clone(), sender.clone());
        // A thread that hangs is left behind when the program ends. One that cannot start
        // leaves its pages to the others.
        let _ = thread::Builder::new().stack_size(STACK).spawn(move || {
            loop {
                let number = shared.2.fetch_add(1, Ordering::Relaxed);
                if number >= shared.0.len() {
                    break;
                }
                let one = shared.clone();
                let done = thread::Builder::new()
                    .stack_size(STACK)
                    .spawn(move || (one.1)(&one.0[number]))
                    .ok()
                    .and_then(|page| page.join().ok())
                    .ok_or(Trouble::Crashed);
                if sender.send((number, done)).is_err() {
                    break;
                }
            }
        });
    }
    drop(sender);
    // Ends when all are done, or when none was for too long.
    while let Ok((number, done)) = receiver.recv_timeout(LIMIT) {
        results[number] = done;
    }
    results
}

type Given = (Result<Vec<Seen>, Trouble>, Vec<String>);

fn look_at(entry: &Entry, folder: &Folder, with_details: bool) -> Given {
    let mut details = Vec::new();
    let result = compare_views(entry, folder, &mut |line| {
        if with_details {
            details.push(line);
        }
    });
    (result, details)
}

/// The files of a page that is as the list says.
pub fn saved_files(entry: &Entry, folder: &Folder) -> Result<Vec<Got>, Trouble> {
    let (_, listed) = entry.saved.as_ref().ok_or(Trouble::NotSaved)?;
    if !folder.path().is_dir() {
        return Err(Trouble::Missing);
    }
    let unreadable = |_| Trouble::Unreadable;
    if folder.checksum().map_err(unreadable)? != *listed {
        return Err(Trouble::WrongChecksum);
    }
    folder.files().map_err(unreadable)
}

/// A page that is as the list says with its files, and what the system engine needed for it
/// if that was measured. Otherwise a fixed text says what is wrong.
pub(crate) fn measured_page(
    entry: &Entry,
    folder: &Folder,
) -> Result<(SavedPage, Vec<Got>, Option<Measures>), &'static str> {
    let files = saved_files(entry, folder).map_err(Trouble::text)?;
    let unreadable = |_| Trouble::Unreadable.text();
    let page = folder.page().map_err(unreadable)?;
    let is_measured = folder.path().join(MEASURES).exists();
    let measures = is_measured.then(|| folder.read(MEASURES));
    Ok((page, files, measures.transpose().map_err(unreadable)?))
}

fn compare_views(
    entry: &Entry,
    folder: &Folder,
    tell: &mut dyn FnMut(String),
) -> Result<Vec<Seen>, Trouble> {
    let files = saved_files(entry, folder)?;
    let unreadable = |_| Trouble::Unreadable;
    let fonts = own::fonts().map_err(unreadable)?;
    let mut seen = Vec::new();
    for view in entry.views() {
        let recording: Recording = folder.read(&view.file()).map_err(unreadable)?;
        tell(format!("{} at {}", entry.name, named(view)));
        let own = own::open(&files, view, fonts.clone()).ok_or(Trouble::NothingShown)?;
        if !own.is_whole {
            tell("not all of the page was taken in".to_owned());
        }
        seen.push(Seen {
            view,
            numbers: compare(&entry.address, &recording.layout, &own, tell),
            is_whole: own.is_whole,
        });
    }
    Ok(seen)
}

fn named(view: View) -> String {
    format!("{}x{} {}%", view.width, view.height, view.zoom)
}

impl Report {
    /// Every page that counts still passes, and every page could be compared.
    pub fn is_good(&self) -> bool {
        let is_bad = |page: &Judged| page.result.is_err() || page.is_worse();
        !self.0.is_empty() && !self.0.iter().any(is_bad)
    }

    /// Those that pass and have to count now.
    pub fn newly_passing(&self) -> Vec<&str> {
        let new = self.0.iter().filter(|page| page.is_new());
        new.map(|page| page.name.as_str()).collect()
    }

    /// The whole report in Markdown.
    pub fn text(&self) -> String {
        let passing = self.0.iter().filter(|page| page.passes()).count();
        let count = |page: &&Judged| page.standing == Standing::Counts;
        let mut text = format!(
            "### Saved pages\n\n{passing} of {} pages pass, {} count.\n\n",
            self.0.len(),
            self.0.iter().filter(count).count()
        );
        text += "| Page | View | Result | Out of place | Hard to see | Missing | Cut off | \
                 Overlapping | Out of order | Pictures missing | Misplaced | Excepted: footer | Empty boxes | Hebrew | Details | Scrolled | Logos |\n\
                 | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n";
        for page in &self.0 {
            let Ok(views) = &page.result else { continue };
            for seen in views {
                row(&mut text, &page.name, seen);
            }
        }
        for page in &self.0 {
            if let Err(trouble) = page.result {
                let _ = write!(text, "\n**{} {}.**\n", page.name, trouble.text());
            } else if page.is_worse() {
                let _ = write!(
                    text,
                    "\n**{} passed before and no longer does.**\n",
                    page.name
                );
            }
        }
        if !self.newly_passing().is_empty() {
            let _ = write!(
                text,
                "\nThese pages pass now and have to count (`judge --update-list`): {}.\n",
                self.newly_passing().join(", ")
            );
        }
        text
    }
}

fn row(text: &mut String, name: &str, seen: &Seen) {
    let numbers = &seen.numbers;
    let share = |part: usize| 100.0 * part as f64 / numbers.letters.max(1) as f64;
    let result = match (seen.is_whole, seen.passes()) {
        (false, _) => "incomplete",
        (true, true) => "passes",
        (true, false) => "fails",
    };
    let excepted = numbers.excepted;
    let _ = writeln!(
        text,
        "| {name} | {} | {result} | {:.1}% | {:.1}% | {} | {} | {} | {} | {} of {} | {} | {} | {} | {} | {} | {} | {} |",
        named(seen.view),
        share(numbers.out_of_place),
        share(numbers.hard_to_see),
        numbers.missing,
        numbers.cut_off,
        numbers.overlapping,
        numbers.out_of_order,
        numbers.pictures_missing,
        numbers.pictures,
        numbers.pictures_misplaced,
        excepted.footer,
        excepted.empty_boxes,
        excepted.hebrew,
        excepted.details,
        excepted.scrolled,
        excepted.unsized_pictures,
    );
}
