//! What a run means: the must-pass list, the share that passes, and where the
//! failures are.

use crate::discover::{Kind, Test};
use crate::worker::{Answer, Outcome};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// The most names one part of the summary lists.
const LISTED: usize = 100;

/// The share of the counted tests that milestone 1 is to reach, in percent. A
/// full run reports it; nothing enforces it.
const TARGET: usize = 75;

/// The must-pass list's names, or what is wrong with the file: one name per
/// line, sorted, each once.
pub fn read_list(text: &str) -> Result<BTreeSet<String>, String> {
    let lines: Vec<&str> = text.lines().collect();
    match lines.windows(2).find(|pair| pair[0] >= pair[1]) {
        Some(pair) => Err(format!("the must-pass list is not sorted at {:?}", pair[1])),
        None if lines.contains(&"") => Err("the must-pass list has an empty line".to_owned()),
        None => Ok(lines.into_iter().map(str::to_owned).collect()),
    }
}

pub fn write_list(list: &BTreeSet<String>) -> String {
    list.iter().map(|name| format!("{name}\n")).collect()
}

/// The folder a test is counted under.
pub fn area(name: &str) -> &str {
    let depth = if name.starts_with("css/CSS2/") { 3 } else { 2 };
    let ends = name.match_indices('/').map(|(at, _)| at);
    // A test right in a folder belongs to that folder.
    let end = ends.take(depth).last().unwrap_or(0);
    &name[..end]
}

/// How one area did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub passed: usize,
    pub blank: usize,
    pub wrong: usize,
    pub broken: usize,
}

impl Area {
    pub fn failed(&self) -> usize {
        self.blank + self.wrong + self.broken
    }
}

#[derive(Debug, Default)]
pub struct Report {
    /// The picture tests that counted, and those that passed.
    pub counted: usize,
    pub passing: BTreeSet<String>,
    pub areas: BTreeMap<String, Area>,
    pub crash_tests: usize,
    /// Pages that were only drawn.
    pub drawn: usize,
    /// Pages that crashed or hung the engine, with what happened.
    pub broken: Vec<(String, String)>,
    /// Tests on the must-pass list that did not pass, with what happened.
    pub lost: Vec<(String, String)>,
    /// Those that passed and are not on it.
    pub new: Vec<String>,
}

impl Report {
    /// Judges a run. `list` holds the listed tests that were meant to run.
    pub fn new<'a>(
        results: impl Iterator<Item = (&'a Test, &'a Answer)>,
        list: &BTreeSet<String>,
    ) -> Report {
        let mut report = Report::default();
        let mut outcomes = BTreeMap::new();
        for (test, answer) in results {
            let outcome = &answer.outcome;
            if outcome.is_broken() {
                report.broken.push((test.name.clone(), says(outcome)));
            }
            if test.kind == Kind::Crash {
                report.crash_tests += 1;
                continue;
            }
            if !test.unsupported.is_empty() {
                report.drawn += 1;
                continue;
            }
            report.counted += 1;
            let area = report.areas.entry(area(&test.name).to_owned()).or_default();
            match outcome {
                Outcome::Passed => {
                    area.passed += 1;
                    report.passing.insert(test.name.clone());
                }
                Outcome::Blank => area.blank += 1,
                Outcome::Differs(_) | Outcome::LooksTheSame | Outcome::NoPage | Outcome::Drawn => {
                    area.wrong += 1
                }
                Outcome::Crashed(_) | Outcome::Hung => area.broken += 1,
            }
            outcomes.insert(test.name.as_str(), outcome);
        }
        for name in list.difference(&report.passing) {
            let outcome = outcomes.get(name.as_str());
            let why = outcome.map_or_else(
                || "it is not among the tests that count at this commit".to_owned(),
                |outcome| says(outcome),
            );
            report.lost.push((name.clone(), why));
        }
        report.new = report.passing.difference(list).cloned().collect();
        report
    }

    /// Whether CI may go on: nothing listed was lost, and nothing broke the
    /// engine.
    pub fn is_good(&self) -> bool {
        self.lost.is_empty() && self.broken.is_empty()
    }

    /// The report as Markdown, for a terminal and the job summary. `full` is a
    /// run of every page, which also says how far the milestone is.
    pub fn text(&self, full: bool) -> String {
        let mut out = String::new();
        let passed = self.passing.len();
        let share = 100.0 * passed as f64 / self.counted.max(1) as f64;
        let _ = writeln!(
            out,
            "## Layout tests\n\n\
             - {passed} of {} picture tests pass ({share:.1}%)\n\
             - {} crash tests and {} other pages drawn\n\
             - {} pages crashed or hung the engine\n\
             - {} tests on the must-pass list fail\n\
             - {} tests pass that are not on it yet",
            self.counted,
            self.crash_tests,
            self.drawn,
            self.broken.len(),
            self.lost.len(),
            self.new.len(),
        );
        if full {
            let reached = 100 * passed >= TARGET * self.counted;
            let stands = if reached { "reaches" } else { "is below" };
            let _ = writeln!(
                out,
                "- That share {stands} milestone 1's target of {TARGET}%"
            );
        }
        let with_reasons = |names: &[(String, String)]| {
            let lines = names.iter().map(|(name, why)| format!("{name}: {why}"));
            lines.collect::<Vec<_>>()
        };
        section(&mut out, "Crashed or hung", &with_reasons(&self.broken));
        section(&mut out, "Must pass, but fail", &with_reasons(&self.lost));
        section(
            &mut out,
            "Newly passing (add them with --update-list)",
            &self.new,
        );
        let mut failing: Vec<_> = self.areas.iter().filter(|(_, a)| a.failed() > 0).collect();
        failing.sort_by_key(|(_, area)| std::cmp::Reverse(area.failed()));
        if !failing.is_empty() {
            let _ = writeln!(
                out,
                "\n### Failures by area\n\n\
                 | Area | Failed | Of | Wrong | Blank | Broken |\n\
                 | --- | ---: | ---: | ---: | ---: | ---: |"
            );
            for (name, area) in failing {
                let _ = writeln!(
                    out,
                    "| {name} | {} | {} | {} | {} | {} |",
                    area.failed(),
                    area.failed() + area.passed,
                    area.wrong,
                    area.blank,
                    area.broken
                );
            }
        }
        out
    }
}

fn section(out: &mut String, title: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let _ = writeln!(out, "\n### {title}\n\n```text");
    for line in lines.iter().take(LISTED) {
        // Names and messages come from pages: nothing may end the block.
        let _ = writeln!(out, "{}", line.replace("```", "'''"));
    }
    if lines.len() > LISTED {
        let _ = writeln!(out, "and {} more", lines.len() - LISTED);
    }
    let _ = writeln!(out, "```");
}

/// One outcome in words.
pub fn says(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Passed => "passed".to_owned(),
        Outcome::Drawn => "drawn".to_owned(),
        Outcome::Blank => "blank".to_owned(),
        Outcome::Differs(by) => format!("{} pixels differ, by {}", by.pixels, by.channel),
        Outcome::LooksTheSame => "looks like a page it must differ from".to_owned(),
        Outcome::NoPage => "the page is missing".to_owned(),
        Outcome::Crashed(how) => format!("crashed: {how}"),
        Outcome::Hung => format!("hung: no answer in {} s", crate::LIMIT.as_secs()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_has_to_be_sorted_with_each_name_once() {
        let list = read_list("a\nb\n").unwrap();
        assert_eq!(write_list(&list), "a\nb\n");
        for broken in ["b\na\n", "a\na\n", "\na\n", "a\n\n"] {
            assert!(read_list(broken).is_err(), "{broken:?}");
        }
        assert_eq!(read_list("").unwrap().len(), 0);
    }

    #[test]
    fn areas_are_folders() {
        assert_eq!(area("css/CSS2/floats/a.xht"), "css/CSS2/floats");
        assert_eq!(area("css/CSS2/a.xht"), "css/CSS2");
        assert_eq!(area("css/css-text/white-space/a.html"), "css/css-text");
        assert_eq!(area("acid/a.html"), "acid");
    }

    #[test]
    fn the_shipped_list_and_commit_can_be_read() {
        read_list(include_str!("../../tests/wpt-layout/must-pass.txt")).unwrap();
        let commit = include_str!("../../tests/wpt-layout/commit.txt");
        let commit = commit.strip_suffix('\n').unwrap();
        assert!(commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}
