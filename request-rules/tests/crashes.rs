//! Crash tests: pictures that once broke how their first bytes are judged, or were made
//! to. Fuzzing (engine/fuzz/README.md) starts from them too.

#[path = "crashes/reader.rs"]
mod reader;

use std::path::Path;

#[test]
fn no_picture_that_once_broke_the_check_does_it_again() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/crashes/picture");
    let files = std::fs::read_dir(folder).unwrap();
    let mut files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
    files.sort();
    assert!(!files.is_empty());
    for file in files {
        // Shown only if it fails.
        println!("{}", file.display());
        reader::picture(&std::fs::read(&file).unwrap());
    }
}
