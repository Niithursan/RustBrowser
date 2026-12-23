//! Runs the html5lib encoding tests (engine/tests/html5lib/README.md): each is the start
//! of a page and the encoding it is in, windows-1252 when it declares none.

use crate::encoding::{PageText, Read, named};
use encoding_rs::{Encoding, WINDOWS_1252};
use std::path::Path;

/// These take a `<meta>` inside a script or a style sheet for a real one, as the
/// standard's quick look at the bytes does. In other browsers and by the picture tests of
/// web-platform-tests (`html/syntax/charset/in-script.html`) it is none.
const OTHER: [(&str, usize); 3] = [("tests1.dat", 54), ("tests1.dat", 55), ("tests1.dat", 56)];

fn declared(page: &[u8]) -> &'static Encoding {
    let mut text = PageText::new(None);
    text.add(page);
    text.end();
    while text.read(&mut String::new()) != Read::End {}
    text.encoding().unwrap_or(WINDOWS_1252)
}

#[test]
fn html5lib_encoding_tests_pass() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/html5lib/encoding");
    let (mut ran, mut wrong) = (0, Vec::new());
    for name in ["tests1.dat", "tests2.dat", "test-yahoo-jp.dat"] {
        let file = std::fs::read(folder.join(name)).unwrap();
        // Each byte as one character, so that it can be cut like text.
        let file: String = file.iter().map(|&byte| char::from(byte)).collect();
        for (at, case) in file.split("#data\n").skip(1).enumerate() {
            let (page, expected) = case.split_once("\n#encoding\n").unwrap();
            let expected = named(expected.lines().next().unwrap()).unwrap();
            let page: Vec<u8> = page.chars().map(|c| c as u8).collect();
            let read = declared(&page);
            if read != expected && !OTHER.contains(&(name, at)) {
                let page = String::from_utf8_lossy(&page).into_owned();
                wrong.push(format!("{name} {at}: {} for {page}", read.name()));
            }
            ran += 1;
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert_eq!(ran, 82);
}
