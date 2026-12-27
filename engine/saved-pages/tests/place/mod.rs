//! A folder with saved pages of our own and the lists of them, for running the program.

use own_engine_saved_pages::folder::{Folder, Got, LeftOut, SavedPage};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// In every kind of thing that a page has.
pub const SECRET: &str = "Zebrafish";
pub const ADDRESS: &str = "https://ours.example/";

pub fn got(address: &str, kind: &str, bytes: &[u8]) -> Got {
    Got {
        address: address.into(),
        moved_to: None,
        status: 200,
        headers: vec![("content-type".into(), kind.into())],
        bytes: bytes.to_vec(),
    }
}

pub struct Place(PathBuf);

impl Place {
    pub fn new(name: &str) -> Place {
        let path = std::env::temp_dir().join(format!("saved-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("pages")).unwrap();
        Place(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn folder(&self, name: &str) -> Folder {
        Folder::new(&self.0.join("pages"), name)
    }

    /// Saves a page with something that was recorded of it, and gives its line in the list.
    pub fn save(&self, name: &str, files: &[Got], file: &str, recorded: &impl Serialize) -> String {
        let folder = self.folder(name);
        let page = SavedPage {
            address: ADDRESS.into(),
            saved: "2026-12-26".into(),
            by_hand: false,
            files: Vec::new(),
            left_out: vec![LeftOut {
                address: format!("{ADDRESS}{SECRET}"),
                reason: SECRET.into(),
            }],
        };
        folder.save(page, files).unwrap();
        folder.write(file, recorded).unwrap();
        self.line(name)
    }

    pub fn line(&self, name: &str) -> String {
        let sum = self.folder(name).checksum().unwrap();
        format!("{name} wide 2026-12-26 {sum} {ADDRESS}\n")
    }

    /// The list of pages, and one of those that count: `counting.txt` and `memory.txt` are
    /// for one command each.
    pub fn lists(&self, pages: &str, counting: &str) {
        fs::write(self.0.join("pages.txt"), pages).unwrap();
        fs::write(self.0.join("counting.txt"), counting).unwrap();
        fs::write(self.0.join("memory.txt"), counting).unwrap();
    }

    /// Whether the program was content, and all that it said.
    pub fn run(&self, command: &str, more: &[&str], variables: &[(&str, &str)]) -> (bool, String) {
        let summary = self.0.join("summary.md");
        let _ = fs::remove_file(&summary);
        let output = Command::new(env!("CARGO_BIN_EXE_saved-pages"))
            .arg(command)
            .args(more)
            .env("SAVED_PAGES", &self.0)
            .env("SAVED_PAGES_LISTS", &self.0)
            .env("GITHUB_STEP_SUMMARY", &summary)
            .envs(variables.iter().copied())
            .output()
            .unwrap();
        let mut all = String::from_utf8(output.stdout).unwrap();
        all += &String::from_utf8(output.stderr).unwrap();
        all += &fs::read_to_string(&summary).unwrap_or_default();
        (output.status.success(), all)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
