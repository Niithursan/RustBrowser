//! Checks the memory budgets of the saved pages: the most memory that a page process and the
//! browser's copy of its picture take, while the page opens and is scrolled from start to
//! end, may be no more than what the system engine's first tab adds for the page (decision
//! record 0011).
//!
//! As with [`crate::judge`], CI runs this and its logs are public, so a [`Report`] has names
//! from the public list, numbers and fixed texts.

use crate::folder::{Folder, Got, SavedPage};
use crate::judge::{Standing, Trouble, saved_files, standings};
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

/// The views that memory is measured in: the first always, the others only on request.
const VIEWS: [View; 2] = [View::WIDE, View::ZOOMED];
/// The illustrated Pride and Prejudice keeps the budget it was given in issue #188, from a
/// smaller window, at both zooms.
const PRIDE: &str = "gutenberg-pride";
const PRIDE_BUDGET: f64 = 114.0;
/// A figure this far from its budget, in MiB, is on the same side of it in every run: more
/// than twice what runs differ by (README.md of the lists).
const CLEAR: f64 = 10.0;

/// Why there is no figure for a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// No page process could be started and given its page area.
    NotStarted,
    /// The page process crashed, or was ended for what it sent.
    Ended,
    /// It took more than its hard limit.
    OverLimit,
    /// Windows was running out of memory, which says nothing about the page.
    LowMemory,
    /// Not all of the page was taken in and drawn.
    Incomplete,
    /// It asked for a file that nobody saved, without which it would take less memory.
    NotSaved,
    TooSlow,
}

impl Failed {
    fn text(self) -> &'static str {
        match self {
            Failed::NotStarted => "could not be opened in a page process",
            Failed::Ended => "ends its page process",
            Failed::OverLimit => "takes more than the hard limit of a page process",
            Failed::LowMemory => "was ended because this computer ran low on memory",
            Failed::Incomplete => "is not taken in and drawn whole",
            Failed::NotSaved => "asks for a file that was not saved with it",
            Failed::TooSlow => "is not opened or scrolled in time",
        }
    }

    /// It may be this computer's fault and not the page's, so it is worth another try.
    fn may_pass(self) -> bool {
        matches!(
            self,
            Failed::NotStarted | Failed::LowMemory | Failed::TooSlow
        )
    }
}

/// What the list says of a page at one zoom goes by this name, `NAME@ZOOM`.
fn name_at(page: &str, view: View) -> String {
    format!("{page}@{}", view.zoom)
}

/// A page at one zoom, with what the list says of it.
pub struct Listed {
    page: Entry,
    view: View,
    standing: Standing,
}

/// Reads the list of budgets for these pages, at 100% zoom or at both.
pub fn listed(list: &str, entries: &[Entry], both_zooms: bool) -> Result<Vec<Listed>, String> {
    let standings = standings(list, &names(entries))?;
    let each = entries
        .iter()
        .flat_map(|page| VIEWS.map(|view| (page, view)));
    let listed = each.zip(standings).map(|((page, view), standing)| Listed {
        page: page.clone(),
        view,
        standing,
    });
    Ok(listed
        .filter(|listed| both_zooms || listed.view == VIEWS[0])
        .collect())
}

impl Listed {
    pub fn page(&self) -> &str {
        &self.page.name
    }
}

/// Every line that the list of budgets has to have.
fn names(entries: &[Entry]) -> Vec<String> {
    let views = |entry: &Entry| VIEWS.map(|view| name_at(&entry.name, view));
    entries.iter().flat_map(views).collect()
}

/// The most memory a page may take, in MiB.
fn budget(page: &str, measures: &Measures, view: View) -> Option<f64> {
    if page == PRIDE {
        return Some(PRIDE_BUDGET);
    }
    let at_zoom = measures.memory.iter().find(|m| m.zoom == view.zoom);
    at_zoom.map(|memory| memory.added)
}

/// Memory in MiB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Figures {
    pub most: f64,
    pub budget: f64,
}

pub struct Checked {
    pub page: String,
    pub view: View,
    pub standing: Standing,
    /// Or a fixed text that says why there is no figure.
    pub result: Result<Figures, &'static str>,
}

impl Checked {
    fn is_within(&self) -> bool {
        self.result
            .is_ok_and(|figures| figures.most <= figures.budget)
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

/// The memory that counts. Runs differ a little, so one alone decides only what the list
/// already says, and only if it is clear of the budget. Otherwise the middle one of three
/// counts.
fn measured(
    standing: &Standing,
    budget: f64,
    mut measure: impl FnMut() -> Result<f64, Failed>,
) -> Result<f64, Failed> {
    let mut measure = || match measure() {
        Err(why) if why.may_pass() => measure(),
        result => result,
    };
    let first = measure()?;
    let is_as_listed = match standing {
        Standing::Counts => first <= budget - CLEAR,
        Standing::Waits => first > budget + CLEAR,
        Standing::Left(_) => true,
    };
    if is_as_listed {
        return Ok(first);
    }
    Ok(middle([first, measure()?, measure()?]))
}

pub struct Report(pub Vec<Checked>);

/// Checks these pages in these views, several at once. Each thread `starts` what measures: it
/// gives the most memory, in bytes, of a saved page with these files.
pub fn check<Measure: FnMut(&SavedPage, &[Got], View) -> Result<u64, Failed>>(
    pages: &[Listed],
    folder: impl Fn(&Entry) -> Folder + Sync,
    starts: impl Fn() -> Result<Measure, String> + Sync,
) -> Result<Report, String> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let work = || -> Result<(), String> {
        let mut measure = starts()?;
        loop {
            let number = next.fetch_add(1, Ordering::Relaxed);
            let Some(listed) = pages.get(number) else {
                return Ok(());
            };
            let checked = Checked {
                page: listed.page.name.clone(),
                view: listed.view,
                standing: listed.standing.clone(),
                result: look_at(listed, &folder(&listed.page), &mut measure),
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
    listed: &Listed,
    folder: &Folder,
    measure: &mut impl FnMut(&SavedPage, &[Got], View) -> Result<u64, Failed>,
) -> Result<Figures, &'static str> {
    let files = saved_files(&listed.page, folder).map_err(Trouble::text)?;
    let unreadable = |_| Trouble::Unreadable.text();
    let page = folder.page().map_err(unreadable)?;
    let mut budget = None;
    if folder.path().join(MEASURES).exists() {
        let measures: Measures = folder.read(MEASURES).map_err(unreadable)?;
        budget = self::budget(listed.page(), &measures, listed.view);
    }
    let budget = budget.ok_or("has no budget: the system engine was not measured")?;
    let in_mib = || measure(&page, &files, listed.view).map(|bytes| bytes as f64 / MIB);
    let most = measured(&listed.standing, budget, in_mib).map_err(Failed::text)?;
    Ok(Figures { most, budget })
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

    /// The list lacks a page that a pull request could have seen meet its budget. Those only
    /// measure the first view, so what is new in another must not hold up a release.
    pub fn is_list_behind(&self) -> bool {
        let mut new = self.0.iter().filter(|page| page.is_new());
        new.any(|page| page.view == VIEWS[0])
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
            let Ok(Figures { most, budget }) = page.result else {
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
                "\nThese meet their budget now and have to count (`memory --both-zooms --update-list`): {}.\n",
                new.join(", ")
            );
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use Failed::{Ended, LowMemory, TooSlow};

    /// What counts of these readings, for a budget of 100, and how many of them were taken.
    fn of(standing: &Standing, readings: &[Result<f64, Failed>]) -> (Result<f64, Failed>, usize) {
        let mut taken = 0;
        let measure = || {
            taken += 1;
            readings[taken - 1]
        };
        (measured(standing, 100.0, measure), taken)
    }

    #[test]
    fn one_reading_alone_changes_nothing() {
        let left = Standing::Left("a reason".into());
        assert_eq!(of(&Standing::Counts, &[Ok(90.0)]), (Ok(90.0), 1));
        assert_eq!(of(&Standing::Waits, &[Ok(110.1)]), (Ok(110.1), 1));
        assert_eq!(of(&left, &[Ok(100.1)]), (Ok(100.1), 1));
        // Near the budget or beyond it, two of three decide, whatever the list says.
        for standing in [Standing::Counts, Standing::Waits] {
            let within = [Ok(105.0), Ok(98.0), Ok(99.0)];
            assert_eq!(of(&standing, &within), (Ok(99.0), 3));
            let over = [Ok(99.0), Ok(104.0), Ok(103.0)];
            assert_eq!(of(&standing, &over), (Ok(103.0), 3));
        }
        let far_over = [Ok(150.0), Ok(149.0), Ok(20.0)];
        assert_eq!(of(&Standing::Counts, &far_over), (Ok(149.0), 3));
    }

    #[test]
    fn what_may_be_the_computers_fault_is_tried_once_more() {
        let counts = Standing::Counts;
        assert_eq!(of(&counts, &[Err(LowMemory), Ok(50.0)]), (Ok(50.0), 2));
        let twice = [Err(TooSlow), Err(TooSlow)];
        assert_eq!(of(&counts, &twice), (Err(TooSlow), 2));
        assert_eq!(of(&counts, &[Err(Ended)]), (Err(Ended), 1));
    }
}
