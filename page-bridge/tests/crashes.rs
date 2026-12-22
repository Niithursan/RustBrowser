//! Crash tests: messages of a network process or a page process that once broke the
//! browser's side of it, or were made to. Fuzzing (engine/fuzz/README.md) starts from them
//! too.

#[path = "crashes/messages.rs"]
mod messages;
#[path = "crashes/network_reader.rs"]
mod network_reader;
#[path = "crashes/page_reader.rs"]
mod page_reader;

use std::path::Path;

fn read_all(folder: &str, read: fn(&[u8])) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/crashes")
        .join(folder);
    let files = std::fs::read_dir(folder).unwrap();
    let mut files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
    files.sort();
    assert!(!files.is_empty());
    for file in files {
        // Shown only if it fails.
        println!("{}", file.display());
        read(&std::fs::read(&file).unwrap());
    }
}

#[test]
fn no_network_process_that_once_broke_the_browsers_side_does_it_again() {
    read_all("network", network_reader::network);
}

#[test]
fn no_page_process_that_once_broke_the_browsers_side_does_it_again() {
    read_all("page", page_reader::page);
}
