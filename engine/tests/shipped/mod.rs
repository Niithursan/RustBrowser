//! The test pages that ship with the browser (`engine/pages/`) and the files
//! beside them, for the tests that go through all of them.

use own_engine::PageFile;
use std::path::Path;

/// Where the browser serves the shipped files.
const ADDRESS: &str = "rust-browser:test/";

/// The shipped files with this extension, by the addresses the pages use, in
/// the order of their names.
pub fn files(extension: &str) -> Vec<PageFile> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("pages");
    let mut files: Vec<PageFile> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == extension))
        .map(|path| PageFile {
            address: format!("{ADDRESS}{}", path.file_name().unwrap().to_str().unwrap()),
            bytes: std::fs::read(&path).unwrap(),
        })
        .collect();
    files.sort_by(|a, b| a.address.cmp(&b.address));
    files
}

/// Every shipped picture, whatever its kind.
#[allow(dead_code, reason = "each test program compiles this file for itself")]
pub fn pictures() -> Vec<PageFile> {
    ["png", "jpg", "gif"].into_iter().flat_map(files).collect()
}

/// A shipped page's name, such as `start`: its address without the folder and
/// the `.html`.
#[allow(dead_code, reason = "each test program compiles this file for itself")]
pub fn name(page: &PageFile) -> &str {
    let file = page.address.strip_prefix(ADDRESS).unwrap();
    file.strip_suffix(".html").unwrap()
}
