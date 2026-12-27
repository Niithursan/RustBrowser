//! Compares how long the own engine takes on each saved page with the goals of issue #195:
//! a fixed time, or what the system engine took on that page where that is longer.
//!
//! As with [`crate::judge`], CI runs this and its logs are public, so a [`Report`] has names
//! from the public list, numbers and fixed texts.

use crate::failed::{Failed, twice_if_it_may_pass};
use crate::folder::{Folder, Got, SavedPage};
use crate::judge::measured_page;
use crate::list::Entry;
use crate::recording::{Times, tenths};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write;

/// Whether the times of this build say anything.
pub const IS_OPTIMISED: bool = !cfg!(debug_assertions);

/// How long a page took in the own engine, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Figures {
    /// The middle of several openings, from handing over the page.
    pub first_show: f64,
    pub complete: f64,
    /// What 95 of 100 steps stayed within. A page that fits into its window has no scroll
    /// steps.
    pub scroll: Option<f64>,
    pub resize: f64,
    pub zoom: f64,
    /// The longest that a turn of the wheel waited while the page loaded. Nothing if the page
    /// was complete as soon as it showed, each time.
    pub longest_wait: Option<f64>,
}

/// One thing that is timed, and its goal.
struct Moment {
    name: &'static str,
    took: fn(&Figures) -> Option<f64>,
    /// In milliseconds.
    goal: f64,
    /// What counts instead if it is longer.
    system_engine: Option<fn(&Times) -> f64>,
}

/// The table of issue #195.
const MOMENTS: [Moment; 6] = [
    Moment {
        name: "First show",
        took: |own| Some(own.first_show),
        goal: 100.0,
        system_engine: Some(|times| times.first_show),
    },
    Moment {
        name: "Page complete",
        took: |own| Some(own.complete),
        goal: 100.0,
        system_engine: Some(|times| times.complete),
    },
    Moment {
        name: "Scroll step",
        took: |own| own.scroll,
        goal: 7.0,
        system_engine: None,
    },
    Moment {
        name: "Resize step",
        took: |own| Some(own.resize),
        goal: 16.7,
        system_engine: Some(|times| times.resize.most),
    },
    Moment {
        name: "Zoom step",
        took: |own| Some(own.zoom),
        goal: 16.7,
        system_engine: Some(|times| times.zoom.most),
    },
    Moment {
        name: "Longest wait while loading",
        took: |own| own.longest_wait,
        goal: 100.0,
        system_engine: None,
    },
];

impl Moment {
    fn goal(&self, system_engine: &Times) -> f64 {
        let longer = self.system_engine.map(|took| took(system_engine));
        longer.map_or(self.goal, |took| took.max(self.goal))
    }

    /// Judged as it is printed, so that no figure misses a goal it seems to meet.
    fn is_met(&self, own: &Figures, system_engine: &Times) -> bool {
        let took = (self.took)(own);
        took.is_none_or(|took| tenths(took) <= tenths(self.goal(system_engine)))
    }
}

/// A time as the table has it.
fn shown(took: Option<f64>) -> String {
    took.map_or("none".to_owned(), |took| format!("{:.1}", tenths(took)))
}

pub struct Checked {
    pub page: String,
    /// The own engine's times and the system engine's, or a fixed text that says why there
    /// are none.
    pub result: Result<(Figures, Times), &'static str>,
}

impl Checked {
    /// The goals it misses. None for a page without figures, which `result` tells apart.
    fn missed(&self) -> Vec<&'static str> {
        let Ok((own, system_engine)) = &self.result else {
            return Vec::new();
        };
        let missed = MOMENTS
            .iter()
            .filter(|moment| !moment.is_met(own, system_engine));
        missed.map(|moment| moment.name).collect()
    }
}

/// The figures of each page by its name, as they are kept in a file.
pub type Kept = BTreeMap<String, Figures>;

/// The figures from before a change.
pub enum Before {
    /// Nobody asked for them.
    NotAsked,
    /// The program from before the change gave none, or none that can be read.
    Unknown,
    Known(Kept),
}

impl Before {
    pub fn read(text: Option<&str>) -> Before {
        let kept = text.and_then(|text| serde_json::from_str(text).ok());
        kept.map_or(Before::Unknown, Before::Known)
    }

    /// What a cell says of the time before.
    fn cell(&self, page: &str, took: fn(&Figures) -> Option<f64>) -> String {
        match self {
            Before::Known(kept) => match kept.get(page) {
                Some(before) => format!(" (was {})", shown(took(before))),
                None => " (not timed before)".to_owned(),
            },
            Before::NotAsked | Before::Unknown => String::new(),
        }
    }
}

pub struct Report(pub Vec<Checked>);

/// Times these pages, one after the other, as nothing else may run meanwhile. `measure` gives
/// the times of a saved page with these files; `tell` hears each page's name before it.
pub fn check(
    pages: &[Entry],
    folder: impl Fn(&Entry) -> Folder,
    mut tell: impl FnMut(&str),
    mut measure: impl FnMut(&SavedPage, &[Got]) -> Result<Figures, Failed>,
) -> Report {
    let mut look_at = |entry: &Entry| {
        let (page, files, measures) = measured_page(entry, &folder(entry))?;
        let measures = measures.ok_or("was not measured in the system engine")?;
        let own = twice_if_it_may_pass(|| measure(&page, &files));
        Ok((own.map_err(Failed::text)?, measures.times))
    };
    let checked = pages.iter().map(|entry| {
        tell(&entry.name);
        Checked {
            page: entry.name.clone(),
            result: look_at(entry),
        }
    });
    Report(checked.collect())
}

impl Report {
    /// There are figures for every page.
    pub fn is_whole(&self) -> bool {
        !self.0.is_empty() && self.0.iter().all(|page| page.result.is_ok())
    }

    pub fn meets_every_goal(&self) -> bool {
        self.is_whole() && self.0.iter().all(|page| page.missed().is_empty())
    }

    /// The figures, to compare with after a change.
    pub fn kept(&self) -> Kept {
        let figures = |page: &Checked| Some((page.page.clone(), page.result.as_ref().ok()?.0));
        self.0.iter().filter_map(figures).collect()
    }

    /// The whole report in Markdown.
    pub fn text(&self, before: &Before) -> String {
        let good = |page: &&Checked| page.result.is_ok() && page.missed().is_empty();
        let mut text = format!(
            "### Speed on the saved pages\n\n{} of {} meet every goal. Each cell has the time \
             and its goal in milliseconds; what misses its goal is bold.",
            self.0.iter().filter(good).count(),
            self.0.len(),
        );
        if !IS_OPTIMISED {
            text += " This build is not optimised, so the times say nothing.";
        }
        match before {
            Before::NotAsked => {}
            Before::Unknown => text += " There are no figures from before the change.",
            Before::Known(_) => text += " In brackets is the time before the change.",
        }
        text += "\n\n| Page |";
        for moment in &MOMENTS {
            let _ = write!(text, " {} |", moment.name);
        }
        text += " Goals |\n| --- |";
        text += &" ---: |".repeat(MOMENTS.len());
        text += " --- |\n";
        for page in &self.0 {
            let Ok((own, system_engine)) = &page.result else {
                continue;
            };
            let _ = write!(text, "| {} |", page.page);
            for moment in &MOMENTS {
                let took = shown((moment.took)(own));
                let took = if moment.is_met(own, system_engine) {
                    took
                } else {
                    format!("**{took}**")
                };
                let before = before.cell(&page.page, moment.took);
                let goal = tenths(moment.goal(system_engine));
                let _ = write!(text, " {took}{before} / {goal} |");
            }
            let result = match page.missed().len() {
                0 => "met".to_owned(),
                missed => format!("{missed} missed"),
            };
            let _ = writeln!(text, " {result} |");
        }
        for page in &self.0 {
            if let Err(why) = page.result {
                let _ = write!(text, "\n**{} {why}.**\n", page.page);
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::Steps;

    fn times(first_show: f64, complete: f64, resize: f64, zoom: f64) -> Times {
        let [resize, zoom] = [resize, zoom].map(|most| Steps {
            count: 100,
            half: 1.0,
            most,
        });
        Times {
            first_show,
            complete,
            resize,
            zoom,
        }
    }

    /// Each just as long as its fixed goal.
    const JUST: Figures = Figures {
        first_show: 100.0,
        complete: 100.0,
        scroll: Some(7.0),
        resize: 16.7,
        zoom: 16.7,
        longest_wait: Some(100.0),
    };

    fn missed(own: Figures, system_engine: Times) -> Vec<&'static str> {
        let page = Checked {
            page: "page".into(),
            result: Ok((own, system_engine)),
        };
        page.missed()
    }

    #[test]
    fn a_goal_is_the_fixed_time_or_the_system_engines_if_longer() {
        let fast = || times(1.0, 1.0, 1.0, 1.0);
        assert_eq!(missed(JUST, fast()), [""; 0]);
        let slower = Figures {
            first_show: 100.1,
            complete: 100.1,
            scroll: Some(7.1),
            resize: 16.8,
            zoom: 16.8,
            longest_wait: Some(100.1),
        };
        let all = MOMENTS.map(|moment| moment.name);
        assert_eq!(missed(slower, fast()), all);
        // The system engine has no part in a scroll step or a wait.
        let slow = times(100.1, 100.1, 16.8, 16.8);
        let own_goals = ["Scroll step", "Longest wait while loading"];
        assert_eq!(missed(slower, slow), own_goals);
        // Each goes by its own time.
        assert_eq!(missed(slower, times(500.0, 1.0, 500.0, 500.0))[0], all[1]);
    }

    #[test]
    fn what_a_page_has_no_occasion_for_misses_nothing() {
        let own = Figures {
            scroll: None,
            longest_wait: None,
            ..JUST
        };
        assert_eq!(missed(own, times(1.0, 1.0, 1.0, 1.0)), [""; 0]);
    }

    #[test]
    fn a_figure_is_judged_as_it_is_printed() {
        let own = Figures {
            scroll: Some(7.04),
            ..JUST
        };
        assert_eq!(missed(own, times(1.0, 1.0, 1.0, 1.0)), [""; 0]);
    }

    #[test]
    fn the_times_before_stand_beside_those_after() {
        let page = |name: &str, own| Checked {
            page: name.into(),
            result: Ok((own, times(1.0, 250.0, 1.0, 1.0))),
        };
        let after = Figures {
            complete: 200.0,
            resize: 20.0,
            longest_wait: None,
            ..JUST
        };
        let report = Report(vec![page("old", after), page("added", JUST)]);
        let before = Report(vec![page("old", JUST)]).kept();
        let kept = serde_json::to_string(&before).unwrap();
        let text = report.text(&Before::read(Some(&kept)));
        let line = "| old | 100.0 (was 100.0) / 100 | 200.0 (was 100.0) / 250 | 7.0 (was 7.0) / 7 \
                    | **20.0** (was 16.7) / 16.7 | 16.7 (was 16.7) / 16.7 \
                    | none (was 100.0) / 100 | 1 missed |";
        assert!(text.contains(line), "{text}");
        assert!(
            text.contains("| added | 100.0 (not timed before) / 100 |"),
            "{text}"
        );
        assert!(text.contains("1 of 2 meet every goal"), "{text}");
        for unreadable in [None, Some("other")] {
            let text = report.text(&Before::read(unreadable));
            assert!(text.contains("no figures from before"), "{text}");
            assert!(text.contains("| old | 100.0 / 100 |"), "{text}");
        }
    }
}
