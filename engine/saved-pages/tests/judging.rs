//! The program as CI runs it, on pages of our own. Its output is public, so nothing from a
//! page may be in it.

use own_engine_saved_pages::folder::{Folder, Got, LeftOut, SavedPage};
use own_engine_saved_pages::own;
use own_engine_saved_pages::recording::{Recording, View};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// In every kind of thing that a page has.
const SECRET: &str = "Zebrafish";
const ADDRESS: &str = "https://ours.example/";

fn html(style: &str) -> String {
    format!(
        "<!DOCTYPE html><title>{SECRET}</title><p title={SECRET}>{SECRET} is a word</p>\
         <p style='{style}'><a href=/{SECRET}>{SECRET} link</a></p>\
         <img src={SECRET}.png alt={SECRET} width=40 height=30>"
    )
}

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Place {
        let path = std::env::temp_dir().join(format!("judging-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("pages")).unwrap();
        Place(path)
    }

    fn folder(&self, name: &str) -> Folder {
        Folder::new(&self.0.join("pages"), name)
    }

    /// Saves a page that should look like the first and looks like the second, and gives
    /// its line in the list.
    fn save(&self, name: &str, good: &str, own: &str) -> String {
        let files = |html: &str| {
            let got = |address: String, kind: &str, bytes: &[u8]| Got {
                address,
                moved_to: None,
                status: 200,
                headers: vec![("content-type".into(), kind.into())],
                bytes: bytes.to_vec(),
            };
            let picture = include_bytes!("../../pages/pictures-scene.png");
            [
                got(ADDRESS.into(), "text/html; charset=utf-8", html.as_bytes()),
                got(format!("{ADDRESS}{SECRET}.png"), "image/png", picture),
            ]
        };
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
        folder.save(page, &files(own)).unwrap();
        let recorded = own::open(&files(good), View::WIDE, own::fonts().unwrap()).unwrap();
        let recording = Recording {
            engine: "1".into(),
            view: View::WIDE,
            layout: recorded.layout,
        };
        folder.write(&View::WIDE.file(), &recording).unwrap();
        self.line(name)
    }

    fn line(&self, name: &str) -> String {
        let sum = self.folder(name).checksum().unwrap();
        format!("{name} wide 2026-12-26 {sum} {ADDRESS}\n")
    }

    fn lists(&self, pages: &str, counting: &str) {
        fs::write(self.0.join("pages.txt"), pages).unwrap();
        fs::write(self.0.join("counting.txt"), counting).unwrap();
    }

    /// Whether the program was content, and all that it said.
    fn judge(&self, arguments: &[&str], ci: &str) -> (bool, String) {
        let summary = self.0.join("summary.md");
        let _ = fs::remove_file(&summary);
        let output = Command::new(env!("CARGO_BIN_EXE_saved-pages"))
            .arg("judge")
            .args(arguments)
            .env("SAVED_PAGES", &self.0)
            .env("SAVED_PAGES_LISTS", &self.0)
            .env("GITHUB_STEP_SUMMARY", &summary)
            .env("CI", ci)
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

const BROKEN: &str = "position: absolute; left: -900px";

#[test]
fn a_page_that_counts_may_not_get_worse() {
    let place = Place::new("worse");
    let good = place.save("good", &html(""), &html(""));
    let bad = place.save("bad", &html(""), &html(BROKEN));
    let pages = good + &bad;

    place.lists(&pages, "good counts\nbad waits\n");
    let (is_content, said) = place.judge(&[], "true");
    assert!(is_content, "{said}");
    assert!(said.contains("1 of 2 pages pass, 1 count"), "{said}");
    assert!(said.contains("| bad | 1920x1080 100% | fails |"), "{said}");

    place.lists(&pages, "good counts\nbad counts\n");
    let (is_content, said) = place.judge(&[], "true");
    assert!(!is_content, "{said}");
    assert!(
        said.contains("bad passed before and no longer does"),
        "{said}"
    );

    place.lists(&pages, "good counts\nbad left the site changed its mind\n");
    assert!(place.judge(&[], "true").0);
}

#[test]
fn nothing_of_a_page_is_in_what_the_program_says() {
    let place = Place::new("secret");
    let gone = html(BROKEN).replace(&format!("src={SECRET}"), "src=gone");
    let pages = place.save("bad", &html(""), &gone);
    place.lists(&pages, "bad counts\n");
    let (is_content, said) = place.judge(&[], "true");
    assert!(!is_content && said.contains("| bad |"), "{said}");
    assert!(!said.contains(SECRET), "{said}");

    // The person at this computer may see it, but no CI run shows it.
    let (_, said) = place.judge(&["--details"], "");
    assert!(said.contains(SECRET), "{said}");
    let (is_content, said) = place.judge(&["--details"], "true");
    assert!(!is_content && !said.contains(SECRET), "{said}");
}

#[test]
fn a_file_that_cannot_be_read_is_not_quoted() {
    let place = Place::new("quoted");
    place.save("odd", &html(""), &html(""));
    let recording = place.folder("odd").path().join(View::WIDE.file());
    let text = fs::read_to_string(&recording).unwrap();
    // The reader's own message would have the word it did not expect.
    let odd = text.replacen("\"quirks\": false", &format!("\"quirks\": \"{SECRET}\""), 1);
    assert_ne!(odd, text);
    fs::write(&recording, odd).unwrap();
    place.lists(&place.line("odd"), "odd waits\n");
    let (is_content, said) = place.judge(&[], "true");
    assert!(
        !is_content && said.contains("odd has files that cannot be read"),
        "{said}"
    );
    assert!(!said.contains(SECRET), "{said}");
}

#[test]
fn missing_pages_and_wrong_checksums_fail_whether_they_count_or_not() {
    let place = Place::new("missing");
    let pages = place.save("page", &html(""), &html(""));
    place.lists(&pages, "page waits\n");
    let file = place.folder("page").path().join("files/000.html");
    fs::write(&file, html(BROKEN)).unwrap();
    let (is_content, said) = place.judge(&[], "true");
    assert!(
        !is_content && said.contains("page is not the page in the list"),
        "{said}"
    );

    fs::remove_dir_all(place.folder("page").path()).unwrap();
    let (is_content, said) = place.judge(&[], "true");
    assert!(
        !is_content && said.contains("page is not in the folder"),
        "{said}"
    );

    fs::remove_dir_all(place.0.join("pages")).unwrap();
    assert!(!place.judge(&[], "true").0, "no pages at all");
}

#[test]
fn a_page_joins_when_it_passes_and_leaves_only_with_a_reason() {
    let place = Place::new("joins");
    let pages = place.save("page", &html(""), &html(""));
    place.lists(&pages, "# Remark\npage waits\n");
    let (is_content, said) = place.judge(&[], "true");
    assert!(!is_content && said.contains("have to count"), "{said}");
    place.lists(&pages, "page left the site changed its mind\n");
    assert!(place.judge(&[], "true").0);
    place.lists(&pages, "# Remark\npage waits\n");
    let (is_content, said) = place.judge(&["--update-list"], "");
    assert!(
        is_content && said.contains("These pages pass now"),
        "{said}"
    );
    let counting = fs::read_to_string(place.0.join("counting.txt")).unwrap();
    assert_eq!(counting, "# Remark\npage counts\n");

    for (counting, why) in [
        ("page left\n", "page left without a reason"),
        ("", "page is not there"),
        ("page counts\npage waits\n", "page is there twice"),
        (
            "page counts\nother counts\n",
            "other is not a page of the list",
        ),
        (
            "page sometimes\n",
            "page: counts, waits, or left with a reason",
        ),
    ] {
        place.lists(&pages, counting);
        let (is_content, said) = place.judge(&[], "true");
        assert!(!is_content && said.contains(why), "{said}");
    }
}

/// The lists in this repository belong together.
#[test]
fn every_saved_page_is_in_both_lists() {
    let lists = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/saved-pages");
    let read = |name: &str| fs::read_to_string(lists.join(name)).unwrap();
    let entries = own_engine_saved_pages::list::read(&read("pages.txt")).unwrap();
    own_engine_saved_pages::judge::standings(&read("counting.txt"), &entries).unwrap();
}
