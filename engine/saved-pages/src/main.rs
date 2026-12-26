//! Saves the pages of the reading list and records the system engine's result for them.
//! `engine/tests/saved-pages/README.md` explains it.

use own_engine_saved_pages::folder::Folder;
use own_engine_saved_pages::list::{self, Entry};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "\
saved-pages COMMAND [NAME...]

  check     Compare the checksums of the pages with the list (every system)
  save      Fetch pages slowly, and record what the system engine shows
  by-hand   The same for pages that a person has to open, in a window
  record    Record the system engine's layout again, of the pages as they are
  compare   Record it again and compare with what was recorded, changing nothing
  measure   Measure the system engine's memory and times; use the computer for nothing else

Without names, `save` and `by-hand` take the pages that are not there yet, and the others
all pages. The pages lie in target/saved-pages, a clone of the private repository, or in
the folder that SAVED_PAGES names.";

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
        let path = list::path();
        let list = std::fs::read_to_string(&path).map_err(|e| format!("{path:?}: {e}"))?;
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
                None => "not saved yet".to_owned(),
                Some((day, listed)) => match self.folder(entry).checksum() {
                    Ok(sum) if sum == *listed => format!("saved on {day}"),
                    Ok(_) => "is not the page in the list".to_owned(),
                    Err(e) => e,
                },
            };
            wrong += usize::from(!state.starts_with("saved on"));
            println!("{:24} {state}", entry.name);
        }
        if wrong > 0 {
            return Err(format!("{wrong} pages are missing or wrong"));
        }
        Ok(())
    }
}

#[cfg(windows)]
mod system_engine {
    use super::Work;
    use own_engine_saved_pages::client::{Client, Internet};
    use own_engine_saved_pages::folder::Folder;
    use own_engine_saved_pages::list::{self, today};
    use own_engine_saved_pages::recording::{MEASURES, Recording, View, differences};
    use own_engine_saved_pages::windows;

    impl Work {
        /// Writes the page's checksum of now into the list.
        fn list_it(&mut self, number: usize) -> Result<(), String> {
            let folder = self.folder(&self.entries[number]);
            let sum = (folder.page()?.saved, folder.checksum()?);
            self.entries[number].saved = Some(sum);
            // Another command may have written other pages meanwhile.
            let path = list::path();
            let list = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let mut entries = list::read(&list)?;
            let changed = &self.entries[number];
            for entry in entries.iter_mut().filter(|e| e.name == changed.name) {
                entry.saved.clone_from(&changed.saved);
            }
            std::fs::write(&path, list::write(&list, &entries)).map_err(|e| e.to_string())
        }

        fn recorded(&self, pages: &[usize]) -> Result<Vec<Vec<Recording>>, String> {
            let entries = pages.iter().map(|&number| &self.entries[number]);
            let wanted: Vec<_> = entries
                .map(|entry| (self.folder(entry), entry.views()))
                .collect();
            windows::record_each(&wanted)
        }

        fn record(&mut self, pages: &[usize]) -> Result<(), String> {
            let recorded = self.recorded(pages)?;
            for (&number, recordings) in pages.iter().zip(recorded) {
                let folder = self.folder(&self.entries[number]);
                for recording in recordings {
                    folder.write(&recording.view.file(), &recording)?;
                }
                println!("{:24} recorded", self.entries[number].name);
                self.list_it(number)?;
            }
            Ok(())
        }

        fn compare(&self, pages: &[usize]) -> Result<(), String> {
            let mut wrong = 0;
            for (&number, recordings) in pages.iter().zip(self.recorded(pages)?) {
                let entry = &self.entries[number];
                let mut found = Vec::new();
                for recording in recordings {
                    let before = self.folder(entry).read(&recording.view.file())?;
                    found.extend(differences(&before, &recording));
                }
                wrong += usize::from(!found.is_empty());
                let state = if found.is_empty() {
                    "the same"
                } else {
                    "differs"
                };
                println!("{:24} {state}", entry.name);
                found
                    .iter()
                    .for_each(|difference| println!("    {difference}"));
            }
            if wrong > 0 {
                return Err(format!("{wrong} pages are not shown as they were recorded"));
            }
            Ok(())
        }

        fn save(&mut self, pages: &[usize]) -> Result<(), String> {
            let day = today();
            let mut client = Client::new(Internet::default());
            for entry in &self.entries {
                let folder = self.folder(entry);
                let of_today = folder
                    .page()
                    .is_ok_and(|page| page.saved == day && !page.by_hand);
                if of_today {
                    // Pages themselves change by the minute.
                    client.know(folder.files()?.into_iter().skip(1));
                }
            }
            let entries = pages.iter().map(|&number| &self.entries[number]);
            let wanted: Vec<(Folder, String, Vec<View>)> = entries
                .map(|entry| (self.folder(entry), entry.address.clone(), entry.views()))
                .collect();
            if let Some(&number) = pages.iter().find(|&&number| self.entries[number].by_hand()) {
                return Err(format!("{} is for by-hand", self.entries[number].name));
            }
            let saved = windows::save(client, &wanted, &day)?;
            let saved: Vec<usize> = saved.into_iter().map(|number| pages[number]).collect();
            self.record(&saved)?;
            match pages.len() - saved.len() {
                0 => Ok(()),
                missing => Err(format!("{missing} pages could not be saved; see above")),
            }
        }

        fn by_hand(&mut self, pages: &[usize]) -> Result<(), String> {
            let entries = pages.iter().map(|&number| &self.entries[number]);
            let wanted: Vec<_> = entries
                .map(|entry| (self.folder(entry), entry.address.clone()))
                .collect();
            let mut done = Vec::new();
            let saved = windows::by_hand(&wanted, &today(), "by-hand", |number| {
                done.push(pages[number]);
                Ok(())
            });
            self.record(&done)?;
            saved
        }

        fn measure(&mut self, pages: &[usize]) -> Result<(), String> {
            let folders: Vec<_> = pages
                .iter()
                .map(|&number| self.folder(&self.entries[number]))
                .collect();
            windows::measure(&folders, &today(), |page, measures| {
                folders[page].write(MEASURES, &measures)?;
                let name = &self.entries[pages[page]].name;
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
                self.list_it(pages[page])
            })
        }
    }

    pub fn run(command: &str, names: &[String]) -> Result<bool, String> {
        // Parts of the commands below, each in a process of its own.
        let say = |json: serde_json::Result<String>| {
            println!("{}", json.map_err(|e| e.to_string())?);
            Ok(true)
        };
        match (command, names) {
            ("record-run", [path, slot, views @ ..]) => {
                let views: Result<Vec<View>, _> = views
                    .iter()
                    .map(|view| serde_json::from_str(view))
                    .collect();
                let views = views.map_err(|e| e.to_string())?;
                let recordings = windows::record(&Folder::at(path.as_ref()), &views, slot)?;
                return say(serde_json::to_string(&recordings));
            }
            ("memory-run", [path, slot, zoom]) => {
                let zoom = zoom.parse().map_err(|_| "no zoom")?;
                let run = windows::memory_run(&Folder::at(path.as_ref()), zoom, slot)?;
                return say(serde_json::to_string(&run));
            }
            ("times", [path, slot]) => {
                let times = windows::times(&Folder::at(path.as_ref()), slot)?;
                return say(serde_json::to_string(&times));
            }
            _ => {}
        }
        let mut work = Work::read()?;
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
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[cfg(not(windows))]
mod system_engine {
    pub fn run(command: &str, _: &[String]) -> Result<bool, String> {
        match command {
            "save" | "by-hand" | "record" | "compare" | "measure" => {
                Err("the system engine is WebView2, which is only there on Windows".to_owned())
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
