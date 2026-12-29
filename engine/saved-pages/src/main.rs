//! Saves the pages of the reading list and records the system engine's result for them.
//! `engine/tests/saved-pages/README.md` explains it.

use own_engine_saved_pages::folder::Folder;
use own_engine_saved_pages::list::{self, Entry};
use own_engine_saved_pages::live::{Found, NotCompared, Report, Row};
use own_engine_saved_pages::recording::Recording;
use own_engine_saved_pages::{answers, judge, tasks};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "\
saved-pages COMMAND [NAME...]

  check     Compare the checksums of the pages with the list (every system)
  judge     Open the pages in the own engine and compare them with what was recorded
            (every system). Prints names and numbers only
      --details      also say what counts, with text of the pages: only on your computer
      --update-list  let the pages that pass count from now on
  tasks     Do the reading tasks on the pages in the own engine and compare with what the
            system engine answered (every system). Prints names and numbers only
      --details      also say what went wrong, with text of the pages: only on your computer
      --update-list  let the tasks that pass count from now on
  memory    Open the pages in page processes and compare the most memory they take with
            their budgets (Windows, after `cargo build --release -p rust-browser-page`).
            Prints names and numbers only
      --both-zooms   at 150% zoom too, not only at 100%
      --update-list  let the pages that meet their budget count from now on
  speed     Time the pages in page processes and compare with the goals (Windows, after
            the same build; use the computer for nothing else). Prints names and numbers only
      --report-only  do not fail for a goal that is missed
      --save=FILE    keep the times in this file
      --before=FILE  show the times kept there beside these
  live      Open the pages on their sites, once and slowly, and say which still look as
            they did when they were saved. Changes nothing. Only a person runs it, about
            once a month. Prints names, addresses and numbers only
      --kept         compare what the last visit saw once more, without a visit (every
                     system)
  save      Fetch pages slowly, and record what the system engine shows
  by-hand   The same for pages that a person has to open, in a window
  record    Record the system engine's layout again, of the pages as they are
  compare   Record it again and compare with what was recorded, changing nothing
  answers   Record what the system engine answers to the reading tasks
  measure   Measure the system engine's memory and times; use the computer for nothing else

Without names, `save` and `by-hand` take the pages that are not there yet, and the others
all pages. The pages lie in target/saved-pages, a clone of the private repository, or in
the folder that SAVED_PAGES names. The lists are in engine/tests/saved-pages, or in the
folder that SAVED_PAGES_LISTS names.";

/// Which pages count, and which have to meet their memory budget.
const COUNTING: &str = "counting.txt";
/// Which reading tasks have to go well.
const TASKS: &str = "tasks.txt";
/// The checksums of what the system engine answered to the reading tasks.
const ANSWERS: &str = "answers.txt";
#[cfg(windows)]
const MEMORY: &str = "memory.txt";
#[cfg(not(windows))]
const ONLY_ON_WINDOWS: &str = "page processes are only there on Windows";

/// A list in this public repository.
fn list_at(name: &str) -> PathBuf {
    let folder = std::env::var_os("SAVED_PAGES_LISTS").map(PathBuf::from);
    folder.map_or_else(
        || list::path().with_file_name(name),
        |folder| folder.join(name),
    )
}

fn read_list(name: &str) -> Result<String, String> {
    let path = list_at(name);
    std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
}

struct Work {
    root: PathBuf,
    entries: Vec<Entry>,
}

impl Work {
    fn read() -> Result<Work, String> {
        let root = std::env::var_os("SAVED_PAGES").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/saved-pages"),
            PathBuf::from,
        );
        let list = read_list("pages.txt")?;
        let entries = list::read(&list)?;
        if !root.is_dir() {
            return Err(format!("{} is not there; see the README", root.display()));
        }
        Ok(Work { root, entries })
    }

    fn folder(&self, entry: &Entry) -> Folder {
        Folder::new(&self.root.join("pages"), &entry.name)
    }

    /// The places in the list of the pages named, or of all that `otherwise` picks.
    fn named(
        &self,
        names: &[String],
        otherwise: impl Fn(&Entry) -> bool,
    ) -> Result<Vec<usize>, String> {
        if names.is_empty() {
            let entries = self.entries.iter().enumerate();
            return Ok(entries
                .filter(|(_, e)| otherwise(e))
                .map(|(number, _)| number)
                .collect());
        }
        let find = |name: &String| self.entries.iter().position(|entry| entry.name == *name);
        let found = names
            .iter()
            .map(|name| find(name).ok_or(format!("{name} is not in the list")));
        found.collect()
    }

    fn check(&self, names: &[String]) -> Result<(), String> {
        let mut wrong = 0;
        for number in self.named(names, |_| true)? {
            let entry = &self.entries[number];
            let state = match &entry.saved {
                None => Err("not saved yet".to_owned()),
                Some((day, listed)) => match self.folder(entry).checksum() {
                    Ok(sum) if sum == *listed => Ok(format!("saved on {day}")),
                    Ok(_) => Err("is not the page in the list".to_owned()),
                    Err(e) => Err(e),
                },
            };
            wrong += usize::from(state.is_err());
            println!("{:24} {}", entry.name, state.unwrap_or_else(|why| why));
        }
        if wrong > 0 {
            return Err(format!("{wrong} pages are missing or wrong"));
        }
        Ok(())
    }

    /// Compares the own engine with the recordings.
    fn judge(&self, arguments: &[String]) -> Result<(), String> {
        let ([with_details, updates], names) = options(arguments, ["--details", "--update-list"])?;
        if with_details && is_public() {
            return Err("--details shows text of the pages, and CI's logs are public".to_owned());
        }
        if !with_details {
            judge::keep_crashes_quiet();
        }
        let counting = read_list(COUNTING)?;
        let all: Vec<String> = self
            .entries
            .iter()
            .map(|entry| entry.name.clone())
            .collect();
        let standings =
            judge::standings(&counting, &all).map_err(|why| format!("{COUNTING}: {why}"))?;
        let numbers = self.named(&names, |_| true)?;
        let pages = numbers.into_iter();
        let pages = pages.map(|page| (self.entries[page].clone(), standings[page].clone()));
        let report = judge::judge(pages.collect(), |entry| self.folder(entry), with_details);
        for line in report.0.iter().flat_map(|page| &page.details) {
            say(line);
        }
        publish(&report.text())?;
        let is_new = !report.newly_passing().is_empty();
        if updates {
            let counting = judge::with_counting(&counting, &report.newly_passing());
            std::fs::write(list_at(COUNTING), counting).map_err(|e| format!("{COUNTING}: {e}"))?;
        }
        if !report.is_good() {
            return Err("a page got worse or could not be compared; see above".to_owned());
        }
        if !updates && is_new {
            return Err(format!("{COUNTING} does not have every page that passes"));
        }
        Ok(())
    }

    /// Does the reading tasks in the own engine.
    fn tasks(&self, arguments: &[String]) -> Result<(), String> {
        let ([with_details, updates], names) = options(arguments, ["--details", "--update-list"])?;
        if with_details && is_public() {
            return Err("--details shows text of the pages, and CI's logs are public".to_owned());
        }
        if !with_details {
            judge::keep_crashes_quiet();
        }
        let list = read_list(TASKS)?;
        let sums = answers::read_list(&read_list(ANSWERS)?);
        let address = |name: &str| {
            let to = self.entries.iter().find(|entry| entry.name == name);
            to.map(|entry| entry.address.clone())
                .ok_or_else(|| format!("a task goes on to {name}, which is not in the list"))
        };
        let mut jobs = Vec::new();
        for page in self.named(&names, |_| true)? {
            let entry = &self.entries[page];
            let ways = tasks::WAYS.iter().filter(|(from, _)| *from == entry.name);
            jobs.push(tasks::Job {
                entry: entry.clone(),
                folder: self.folder(entry),
                answers: answers::path(&self.root, &entry.name),
                listed: sums.get(&entry.name).cloned(),
                ways: ways.map(|(_, to)| address(to)).collect::<Result<_, _>>()?,
            });
        }
        let report =
            tasks::check(jobs, &list, with_details).map_err(|why| format!("{TASKS}: {why}"))?;
        for line in report.0.iter().flat_map(|page| &page.details) {
            say(line);
        }
        publish(&report.text())?;
        if updates {
            std::fs::write(list_at(TASKS), report.updated(&list))
                .map_err(|e| format!("{TASKS}: {e}"))?;
        }
        if !report.is_good() {
            return Err("a task went worse or could not be tried; see above".to_owned());
        }
        if !updates && report.updated(&list) != list {
            return Err(format!(
                "{TASKS} does not have every task, or not every one that passes"
            ));
        }
        Ok(())
    }

    /// Where what the system engine showed for this page in the last visit is kept: the
    /// saved copy and the live page. It has text of the page, so it is beside the private
    /// repository and not in this one.
    fn kept_from_visit(&self, entry: &Entry) -> [Folder; 2] {
        let page = self.root.with_file_name("live-pages").join(&entry.name);
        ["saved", "live"].map(|copy| Folder::at(&page.join(copy)))
    }

    /// Compares the live pages with their saved copies, or what the last visit saw of them.
    fn live(&self, arguments: &[String]) -> Result<(), String> {
        let ([only_kept], names) = options(arguments, ["--kept"])?;
        let pages = self.named(&names, |entry| entry.saved.is_some())?;
        let report = if only_kept {
            self.last_visit(&pages)
        } else if is_public() {
            return Err("only a person visits the sites, and not CI".to_owned());
        } else {
            self.visit(&pages)?
        };
        // Not into the summary of a job: no job runs this.
        say(&report.text());
        if !report.is_whole() {
            return Err("not every page could be compared; see above".to_owned());
        }
        Ok(())
    }

    fn row(&self, page: usize, found: Found) -> Row {
        let entry = &self.entries[page];
        Row {
            name: entry.name.clone(),
            address: entry.address.clone(),
            found,
        }
    }

    fn last_visit(&self, pages: &[usize]) -> Report {
        let found = |entry: &Entry| {
            if entry.by_hand() {
                return Found::ByHand;
            }
            let read = self.kept_from_visit(entry).map(|copy| {
                let views = entry.views().into_iter();
                let recordings = views.map(|view| copy.read(&view.file()));
                recordings.collect::<Result<Vec<Recording>, String>>()
            });
            match read {
                [Ok(saved), Ok(live)] => Found::between(&saved, &live),
                _ => Found::NotCompared(NotCompared::NotKept),
            }
        };
        let rows = pages.iter();
        Report(
            rows.map(|&page| self.row(page, found(&self.entries[page])))
                .collect(),
        )
    }

    #[cfg(not(all(windows, feature = "system-engine")))]
    fn visit(&self, _: &[usize]) -> Result<Report, String> {
        Err(system_engine::NOT_THERE.to_owned())
    }

    /// Compares the memory that the pages take in page processes with their budgets.
    #[cfg(windows)]
    fn memory(&self, arguments: &[String]) -> Result<(), String> {
        use own_engine_saved_pages::budget;
        use own_engine_saved_pages::page_process::PageProcesses;

        let ([both_zooms, updates], names) = options(arguments, ["--both-zooms", "--update-list"])?;
        judge::keep_crashes_quiet();
        let list = read_list(MEMORY)?;
        let mut pages = budget::listed(&list, &self.entries, both_zooms)
            .map_err(|why| format!("{MEMORY}: {why}"))?;
        let chosen = self.named(&names, |_| true)?;
        let chosen: Vec<&str> = chosen
            .into_iter()
            .map(|page| self.entries[page].name.as_str())
            .collect();
        pages.retain(|page| chosen.contains(&page.page()));
        let program = page_program()?;
        let report = budget::check(
            &pages,
            |entry| self.folder(entry),
            || {
                let processes = PageProcesses::new(&program)?;
                Ok(move |page: &_, files: &[_], view| processes.most_memory(page, files, view))
            },
        )?;
        publish(&report.text())?;
        if updates {
            let list = judge::with_counting(&list, &report.newly_within());
            std::fs::write(list_at(MEMORY), list).map_err(|e| format!("{MEMORY}: {e}"))?;
        }
        if !report.is_good() {
            return Err("a page is over its budget or could not be measured; see above".to_owned());
        }
        if !updates && report.is_list_behind() {
            return Err(format!(
                "{MEMORY} does not have every page that meets its budget"
            ));
        }
        Ok(())
    }

    /// Compares how long the pages take in page processes with the goals.
    #[cfg(windows)]
    fn speed(&self, arguments: &[String]) -> Result<(), String> {
        use own_engine_saved_pages::page_process::PageProcesses;
        use own_engine_saved_pages::speed::{self, Before};

        let (save, arguments) = file_option(arguments, "--save=");
        let (before, arguments) = file_option(&arguments, "--before=");
        let ([report_only], names) = options(&arguments, ["--report-only"])?;
        judge::keep_crashes_quiet();
        let pages = self.named(&names, |_| true)?;
        let pages: Vec<Entry> = pages
            .into_iter()
            .map(|page| self.entries[page].clone())
            .collect();
        let processes = PageProcesses::new(&page_program()?)?;
        let report = speed::check(
            &pages,
            |entry| self.folder(entry),
            |name| eprintln!("{name}"),
            |page, files| processes.times(page, files),
        );
        let before = before.map_or(Before::NotAsked, |file| {
            Before::read(std::fs::read_to_string(file).ok().as_deref())
        });
        publish(&report.text(&before))?;
        if let Some(file) = save {
            let kept = serde_json::to_string_pretty(&report.kept()).map_err(|e| e.to_string())?;
            std::fs::write(&file, kept).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        if !report.is_whole() {
            return Err("a page could not be timed; see above".to_owned());
        }
        if !report_only && !report.meets_every_goal() {
            return Err("a page misses a goal; see above".to_owned());
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn memory(&self, _: &[String]) -> Result<(), String> {
        Err(ONLY_ON_WINDOWS.to_owned())
    }

    #[cfg(not(windows))]
    fn speed(&self, _: &[String]) -> Result<(), String> {
        Err(ONLY_ON_WINDOWS.to_owned())
    }
}

/// The page program, which has to lie beside this one.
#[cfg(windows)]
fn page_program() -> Result<PathBuf, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let program = program.with_file_name("rust-browser-page.exe");
    if !program.is_file() {
        return Err("the page program is not beside this one: build rust-browser-page".into());
    }
    Ok(program)
}

/// The file that this option names, and the other arguments.
#[cfg(windows)]
fn file_option(arguments: &[String], option: &str) -> (Option<PathBuf>, Vec<String>) {
    let (given, others): (Vec<String>, Vec<String>) = arguments
        .iter()
        .cloned()
        .partition(|argument| argument.starts_with(option));
    let file = given
        .last()
        .map(|given| PathBuf::from(&given[option.len()..]));
    (file, others)
}

/// Which of these options are among the arguments, and the names that are the rest.
fn options<const N: usize>(
    arguments: &[String],
    known: [&str; N],
) -> Result<([bool; N], Vec<String>), String> {
    let (options, names): (Vec<String>, Vec<String>) = arguments
        .iter()
        .cloned()
        .partition(|argument| argument.starts_with("--"));
    if let Some(unknown) = options.iter().find(|o| !known.contains(&o.as_str())) {
        return Err(format!("unknown option {unknown}"));
    }
    let given = known.map(|option| options.iter().any(|other| other == option));
    Ok((given, names))
}

/// Prints a report, and adds it to the summary of CI's job.
fn publish(report: &str) -> Result<(), String> {
    say(report);
    let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") else {
        return Ok(());
    };
    let file = std::fs::File::options()
        .append(true)
        .create(true)
        .open(summary);
    file.and_then(|mut file| writeln!(file, "{report}"))
        .map_err(|e| format!("the job summary: {e}"))
}

/// Whether strangers can read what this prints.
fn is_public() -> bool {
    std::env::var_os("CI").is_some_and(|value| !value.is_empty())
}

/// Prints a line. Whoever reads them may stop early, as `head` does.
fn say(line: &str) {
    let _ = writeln!(std::io::stdout(), "{line}");
}

#[cfg(all(windows, feature = "system-engine"))]
mod system_engine {
    use super::Work;
    use own_engine_saved_pages::answers;
    use own_engine_saved_pages::client::{Client, Internet};
    use own_engine_saved_pages::folder::{Folder, Wanted};
    use own_engine_saved_pages::list::{self, today};
    use own_engine_saved_pages::live::{Found, Report};
    use own_engine_saved_pages::recording::{MEASURES, View, differences};
    use own_engine_saved_pages::windows;

    impl Work {
        fn wanted(&self, pages: &[usize]) -> Vec<Wanted> {
            let entries = pages.iter().map(|&number| &self.entries[number]);
            let wanted = entries.map(|entry| Wanted {
                folder: self.folder(entry),
                address: entry.address.clone(),
                views: entry.views(),
            });
            wanted.collect()
        }

        /// Records these pages, and puts those that could be recorded into the list.
        fn record(&self, pages: &[usize]) -> Result<(), String> {
            let wanted = self.wanted(pages);
            let mut failed = 0;
            for (page, recordings) in wanted.iter().zip(windows::record_each(&wanted)) {
                let name = page.folder.name();
                match recordings {
                    Ok(recordings) => {
                        for recording in recordings {
                            page.folder.write(&recording.view.file(), &recording)?;
                        }
                        println!("{name:24} recorded");
                        list_it(&page.folder)?;
                    }
                    Err(why) => {
                        failed += 1;
                        println!("{name:24} not recorded: {why}");
                    }
                }
            }
            all_well(failed)
        }

        fn compare(&self, pages: &[usize]) -> Result<(), String> {
            let wanted = self.wanted(pages);
            let mut wrong = 0;
            for (page, recordings) in wanted.iter().zip(windows::record_each(&wanted)) {
                let mut found = Vec::new();
                for recording in recordings? {
                    let before = page.folder.read(&recording.view.file())?;
                    found.extend(differences(&before, &recording));
                }
                wrong += usize::from(!found.is_empty());
                let same = if found.is_empty() {
                    "the same"
                } else {
                    "differs"
                };
                println!("{:24} {same}", page.folder.name());
                for difference in found {
                    println!("    {difference}");
                }
            }
            all_well(wrong)
        }

        fn save(&self, pages: &[usize]) -> Result<(), String> {
            if let Some(&number) = pages.iter().find(|&&number| self.entries[number].by_hand()) {
                return Err(format!("{} is for by-hand", self.entries[number].name));
            }
            let day = today();
            let mut client = Client::new(Internet::default());
            for entry in &self.entries {
                let folder = self.folder(entry);
                let page = folder.page();
                if page.is_ok_and(|page| page.saved == day && !page.by_hand) {
                    client.know(folder.files()?);
                }
            }
            let saved = windows::save(client, &self.wanted(pages), &day)?;
            self.kept(pages, &saved)
        }

        /// Opens these pages on their sites, but for those that a person has to open.
        pub fn visit(&self, pages: &[usize]) -> Result<Report, String> {
            let is_by_hand = |page: &usize| self.entries[*page].by_hand();
            let (by_hand, asked): (Vec<usize>, Vec<usize>) =
                pages.iter().partition(|page| is_by_hand(page));
            let mut rows = Vec::new();
            let client = Client::new(Internet::default());
            windows::visit(client, &self.wanted(&asked), |number, visited| {
                let page = asked[number];
                // The report still counts, and nobody should have to visit again for it.
                if let Err(why) = self.keep_visit(page, &visited) {
                    eprintln!("    what was seen could not be kept: {why}");
                }
                rows.push(self.row(page, visited.found));
            })?;
            rows.extend(by_hand.iter().map(|&page| self.row(page, Found::ByHand)));
            Ok(Report(rows))
        }

        /// In place of what the visit before saw.
        fn keep_visit(&self, page: usize, visited: &windows::Visited) -> Result<(), String> {
            let copies = self.kept_from_visit(&self.entries[page]);
            for (copy, recordings) in copies.iter().zip([&visited.saved, &visited.live]) {
                if copy.path().exists() {
                    std::fs::remove_dir_all(copy.path())
                        .map_err(|e| format!("{}: {e}", copy.path().display()))?;
                }
                for recording in recordings {
                    copy.write(&recording.view.file(), recording)?;
                }
            }
            Ok(())
        }

        fn by_hand(&self, pages: &[usize]) -> Result<(), String> {
            let saved = windows::by_hand(&self.wanted(pages), &today())?;
            self.kept(pages, &saved)
        }

        /// Records those of the pages that were saved.
        fn kept(&self, pages: &[usize], saved: &[usize]) -> Result<(), String> {
            let there: Vec<usize> = saved.iter().map(|&number| pages[number]).collect();
            self.record(&there)?;
            all_well(pages.len() - saved.len())
        }

        /// Asks the system engine what the reading tasks give on these pages.
        fn answers(&self, pages: &[usize]) -> Result<(), String> {
            let folders: Vec<Folder> = self.wanted(pages).into_iter().map(|p| p.folder).collect();
            let mut failed = 0;
            for (folder, answers) in folders.iter().zip(windows::answer_each(&folders)) {
                let name = folder.name();
                match answers {
                    Ok(answers) => {
                        let sum = answers.write(&answers::path(&self.root, &name))?;
                        let list = super::read_list(super::ANSWERS)?;
                        let list = answers::with_checksum(&list, &name, &sum);
                        std::fs::write(super::list_at(super::ANSWERS), list)
                            .map_err(|e| format!("{}: {e}", super::ANSWERS))?;
                        println!("{name:24} answered");
                    }
                    Err(why) => {
                        failed += 1;
                        println!("{name:24} not answered: {why}");
                    }
                }
            }
            all_well(failed)
        }

        fn measure(&self, pages: &[usize]) -> Result<(), String> {
            let wanted = self.wanted(pages);
            let folders: Vec<Folder> = wanted.into_iter().map(|page| page.folder).collect();
            let mut failed = 0;
            windows::measure(&folders, &today(), |page, measures| {
                let folder = &folders[page];
                let name = folder.name();
                let measures = match measures {
                    Ok(measures) => measures,
                    Err(why) => {
                        failed += 1;
                        println!("{name:24} not measured: {why}");
                        return Ok(());
                    }
                };
                folder.write(MEASURES, &measures)?;
                let added = |zoom: usize| measures.memory[zoom].added;
                let times = &measures.times;
                println!(
                    "{name:24} {:6.1} and {:6.1} MiB, {:6.1} to {:6.1} ms, a resize {:5.1} ms, \
                     a zoom {:5.1} ms",
                    added(0),
                    added(1),
                    times.first_show,
                    times.complete,
                    times.resize.most,
                    times.zoom.most
                );
                list_it(folder)
            })?;
            all_well(failed)
        }
    }

    fn all_well(failed: usize) -> Result<(), String> {
        match failed {
            0 => Ok(()),
            _ => Err(format!("{failed} pages failed; the reasons are above")),
        }
    }

    /// Writes the page's checksum of now into the list, which another command may have
    /// changed meanwhile.
    fn list_it(folder: &Folder) -> Result<(), String> {
        let path = list::path();
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut entries = list::read(&text)?;
        for entry in entries.iter_mut().filter(|e| e.name == folder.name()) {
            entry.saved = Some((folder.page()?.saved, folder.checksum()?));
        }
        std::fs::write(&path, list::write(&text, &entries)).map_err(|e| e.to_string())
    }

    pub fn run(command: &str, names: &[String]) -> Result<bool, String> {
        // Parts of the commands below, each in a process of its own.
        let say = |json: serde_json::Result<String>| {
            println!("{}", json.map_err(|e| e.to_string())?);
            Ok(true)
        };
        match (command, names) {
            ("record-run", [path, views @ ..]) => {
                let views: Result<Vec<View>, _> = views
                    .iter()
                    .map(|view| serde_json::from_str(view))
                    .collect();
                let views = views.map_err(|e| e.to_string())?;
                let recordings = windows::record(&Folder::at(path.as_ref()), &views)?;
                return say(serde_json::to_string(&recordings));
            }
            ("answers-run", [path]) => {
                let answers = windows::answer(&Folder::at(path.as_ref()))?;
                return say(serde_json::to_string(&answers));
            }
            ("memory-run", [path, zoom]) => {
                let zoom = zoom.parse().map_err(|_| "no zoom")?;
                let run = windows::memory_run(&Folder::at(path.as_ref()), zoom)?;
                return say(serde_json::to_string(&run));
            }
            ("times", [path]) => {
                let times = windows::times(&Folder::at(path.as_ref()))?;
                return say(serde_json::to_string(&times));
            }
            _ => {}
        }
        let work = Work::read()?;
        let there = |entry: &list::Entry| entry.saved.is_some();
        match command {
            "save" => {
                let pages = work.named(names, |entry| !there(entry) && !entry.by_hand())?;
                work.save(&pages)?;
            }
            "by-hand" => {
                let pages = work.named(names, |entry| !there(entry) && entry.by_hand())?;
                work.by_hand(&pages)?;
            }
            "record" => work.record(&work.named(names, there)?)?,
            "compare" => work.compare(&work.named(names, there)?)?,
            "measure" => work.measure(&work.named(names, there)?)?,
            "answers" => work.answers(&work.named(names, there)?)?,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[cfg(not(all(windows, feature = "system-engine")))]
mod system_engine {
    pub const NOT_THERE: &str = "the system engine is WebView2, which is only there on \
         Windows, and only in a program with the feature system-engine";

    pub fn run(command: &str, _: &[String]) -> Result<bool, String> {
        match command {
            "save" | "by-hand" | "record" | "compare" | "measure" | "answers" => {
                Err(NOT_THERE.to_owned())
            }
            _ => Ok(false),
        }
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, names)) = arguments.split_first() else {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    };
    let done = match command.as_str() {
        "check" => Work::read()
            .and_then(|work| work.check(names))
            .map(|()| true),
        "judge" => Work::read()
            .and_then(|work| work.judge(names))
            .map(|()| true),
        "tasks" => Work::read()
            .and_then(|work| work.tasks(names))
            .map(|()| true),
        "live" => Work::read()
            .and_then(|work| work.live(names))
            .map(|()| true),
        "memory" => Work::read()
            .and_then(|work| work.memory(names))
            .map(|()| true),
        "speed" => Work::read()
            .and_then(|work| work.speed(names))
            .map(|()| true),
        _ => system_engine::run(command, names),
    };
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            println!("{HELP}");
            ExitCode::FAILURE
        }
        Err(problem) => {
            eprintln!("saved-pages: {problem}");
            ExitCode::FAILURE
        }
    }
}
