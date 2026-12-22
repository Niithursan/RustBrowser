//! Crash tests: messages of the network process that once broke the browser's side of
//! it, or were made to. Fuzzing (engine/fuzz/README.md) starts from them too.

#[path = "crashes/reader.rs"]
mod reader;

use std::path::Path;

#[test]
fn nothing_that_once_broke_the_browsers_side_does_it_again() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/crashes/network");
    let files = std::fs::read_dir(folder).unwrap();
    let mut files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
    files.sort();
    assert!(!files.is_empty());
    for file in files {
        // Shown only if it fails.
        println!("{}", file.display());
        reader::network(&std::fs::read(&file).unwrap());
    }
}
