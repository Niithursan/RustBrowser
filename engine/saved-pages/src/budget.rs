//! Checks the memory budgets of the saved pages: the most memory that a page process and the
//! browser's copy of its picture take, while the page opens and is scrolled from start to
//! end, may be no more than what the system engine's first tab adds for the page (decision
//! record 0011).
//!
//! As with [`crate::judge`], CI runs this and its logs are public, so a [`Report`] has names
//! from the public list, numbers and fixed texts.

use crate::folder::{Folder, Got};
use crate::judge::{Standing, Trouble, saved_files};
use crate::list::Entry;
use crate::recording::{MEASURES, Measures, View, middle};
use std::fmt::Write;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// Each has a page process at work and rests most of the time, so that its pictures are ready.
const MOST_AT_ONCE: usize = 4;
const MIB: f64 = (1 << 20) as f64;

/// The views that memory is measured in.
pub const VIEWS: [View; 2] = [View::WIDE, View::ZOOMED];
/// The illustrated Pride and Prejudice keeps the budget it was given in issue #188, from a
/// smaller window, at both zooms.
const GIVEN: (&str, f64) = ("gutenberg-pride", 114.0);

/// Why there is no figure for a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// No page process could be started.
    NotStarted,
    /// The page process crashed, or was ended for what it sent.
    Ended,
    /// It took more than its hard limit.
    OverLimit,
    /// Windows was running out of memory, which says nothing about the page.
    LowMemory,
    /// Not all of the page was taken in and drawn.
    Incomplete,
    TooSlow,
}

impl Failed {
    fn text(self) -> &'static str {
        match self {
            Failed::NotStarted => "could not be opened: no page process started",
            Failed::Ended => "ends its page process",
            Failed::OverLimit => "takes more than the hard limit of a page process",
            Failed::LowMemory => "was ended because this computer ran low on memory: try again",
            Failed::Incomplete => "is not taken in and drawn whole",
            Failed::TooSlow => "is not opened or scrolled in time",
        }
    }
}

/// What the list says of a page at one zoom goes by this name, `NAME@ZOOM`.
fn name_at(page: &str, view: View) -> String {
    format!("{page}@{}", view.zoom)
}

/// Every line that the list of budgets has to have.
pub fn names(entries: &[Entry]) -> Vec<String> {
    let views = |entry: &Entry| VIEWS.map(|view| name_at(&entry.name, view));
    entries.iter().flat_map(views).collect()
}

/// The most memory a page may take, in MiB.
fn budget(page: &str, measures: &Measures, view: View) -> Option<f64> {
    if page == GIVEN.0 {
        return Some(GIVEN.1);
    }
    let at_zoom = measures.memory.iter().find(|m| m.zoom == view.zoom);
    at_zoom.map(|memory| memory.added)
}

/// Memory in MiB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub most: f64,
    pub budget: f64,
}

pub struct Checked {
    pub page: String,
    pub view: View,
    pub standing: Standing,
    /// Or a fixed text that says why there is no figure.
    pub result: Result<Found, &'static str>,
}

impl Checked {
    fn is_within(&self) -> bool {
        self.result.is_ok_and(|found| found.most <= found.budget)
    }

    /// It met its budget before and no longer does.
    fn is_worse(&self) -> bool {
        self.standing == Standing::Counts && !self.is_within()
    }

    /// It meets its budget for the first time, and has to from now on.
    fn is_new(&self) -> bool {
        self.standing == Standing::Waits && self.is_within()
    }
}

/// The memory that counts. Runs differ a little, so one alone decides nothing: whatever would
/// change how the page stands is measured twice more, and the middle one counts.
fn settled(
    standing: &Standing,
    budget: f64,
    mut measure: impl FnMut() -> Result<f64, Failed>,
) -> Result<f64, Failed> {
    let first = measure()?;
    let is_within = first <= budget;
    let changes = match standing {
        Standing::Counts => !is_within,
        Standing::Waits => is_within,
        Standing::Left(_) => false,
    };
    if !changes {
        return Ok(first);
    }
    Ok(middle([first, measure()?, measure()?]))
}

pub struct Report(pub Vec<Checked>);

/// Checks these pages in these views, several at once. Each thread `starts` what measures: it
/// gives the most memory, in bytes, of the page of these files.
pub fn check<Measure: FnMut(&[Got], View) -> Result<u64, Failed>>(
    pages: &[(Entry, View, Standing)],
    folder: impl Fn(&Entry) -> Folder + Sync,
    starts: impl Fn() -> Result<Measure, String> + Sync,
) -> Result<Report, String> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let work = || -> Result<(), String> {
        let mut measure = starts()?;
        loop {
            let number = next.fetch_add(1, Ordering::Relaxed);
            let Some((entry, view, standing)) = pages.get(number) else {
                return Ok(());
            };
            let checked = Checked {
                page: entry.name.clone(),
                view: *view,
                standing: standing.clone(),
                result: look_at(entry, &folder(entry), *view, standing, &mut measure),
            };
            let mut done = done.lock().unwrap_or_else(PoisonError::into_inner);
            done.push((number, checked));
        }
    };
    let jobs = thread::available_parallelism().map_or(1, usize::from);
    thread::scope(|scope| {
        let threads = (0..jobs.min(MOST_AT_ONCE).min(pages.len())).map(|_| scope.spawn(work));
        let threads: Vec<_> = threads.collect();
        threads.into_iter().try_for_each(|thread| {
            let ended = thread.join();
            ended.unwrap_or_else(|_| Err("measuring crashed".to_owned()))
        })
    })?;
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_by_key(|(number, _)| *number);
    Ok(Report(
        done.into_iter().map(|(_, checked)| checked).collect(),
    ))
}

fn look_at(
    entry: &Entry,
    folder: &Folder,
    view: View,
    standing: &Standing,
    measure: &mut impl FnMut(&[Got], View) -> Result<u64, Failed>,
) -> Result<Found, &'static str> {
    let files = saved_files(entry, folder).map_err(Trouble::text)?;
    let measures: Option<Measures> = folder.read(MEASURES).ok();
    let budget = measures.and_then(|measures| budget(&entry.name, &measures, view));
    let budget = budget.ok_or("has no budget: the system engine was not measured")?;
    let in_mib = || measure(&files, view).map(|bytes| bytes as f64 / MIB);
    let most = settled(standing, budget, in_mib).map_err(Failed::text)?;
    Ok(Found { most, budget })
}

impl Report {
    /// Every page could be measured, and those that met their budget still do.
    pub fn is_good(&self) -> bool {
        let is_bad = |page: &Checked| page.result.is_err() || page.is_worse();
        !self.0.is_empty() && !self.0.iter().any(is_bad)
    }

    /// Those that meet their budget and have to from now on, by their names in the list.
    pub fn newly_within(&self) -> Vec<String> {
        let new = self.0.iter().filter(|page| page.is_new());
        new.map(|page| name_at(&page.page, page.view)).collect()
    }

    /// The whole report in Markdown.
    pub fn text(&self) -> String {
        let within = self.0.iter().filter(|page| page.is_within()).count();
        let mut text = format!(
            "### Memory of the saved pages\n\n{within} of {} are within their budget.\n\n\
             | Page | Zoom | Most memory in MiB | Budget | Result |\n\
             | --- | --- | ---: | ---: | --- |\n",
            self.0.len(),
        );
        for page in &self.0 {
            let Ok(Found { most, budget }) = page.result else {
                continue;
            };
            let result = if page.is_within() { "within" } else { "over" };
            let _ = writeln!(
                text,
                "| {} | {}% | {most:.1} | {budget:.1} | {result} |",
                page.page, page.view.zoom
            );
        }
        for page in &self.0 {
            let zoom = page.view.zoom;
            if let Err(why) = page.result {
                let _ = write!(text, "\n**At {zoom}%, {} {why}.**\n", page.page);
            } else if page.is_worse() {
                let _ = write!(
                    text,
                    "\n**{} met its budget at {zoom}% before and no longer does.**\n",
                    page.page
                );
            }
        }
        let new = self.newly_within();
        if !new.is_empty() {
            let _ = write!(
                text,
                "\nThese meet their budget now and have to count (`memory --update-list`): {}.\n",
                new.join(", ")
            );
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What counts of these readings, and how many of them were taken.
    fn of(standing: &Standing, readings: &[f64]) -> (f64, usize) {
        let mut taken = 0;
        let measure = || {
            taken += 1;
            Ok(readings[taken - 1])
        };
        (settled(standing, 100.0, measure).unwrap(), taken)
    }

    #[test]
    fn one_reading_alone_changes_nothing() {
        let left = Standing::Left("a reason".into());
        assert_eq!(of(&Standing::Counts, &[100.0]), (100.0, 1));
        assert_eq!(of(&Standing::Waits, &[100.1]), (100.1, 1));
        assert_eq!(of(&left, &[100.1]), (100.1, 1));
        assert_eq!(of(&left, &[99.0]), (99.0, 1));
        // It goes over, or is within, only if two of three say so.
        assert_eq!(of(&Standing::Counts, &[105.0, 98.0, 99.0]), (99.0, 3));
        assert_eq!(of(&Standing::Counts, &[105.0, 98.0, 101.0]), (101.0, 3));
        assert_eq!(of(&Standing::Waits, &[99.0, 104.0, 103.0]), (103.0, 3));
    }
}
