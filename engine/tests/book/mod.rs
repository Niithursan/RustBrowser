//! A book with as many and as large pictures as the illustrated Pride and Prejudice of
//! Project Gutenberg, whose 164 pictures have 25 MB and take 439 MiB when all are decoded.
//! Its text and its one plate, which stands for all of them, are our own.

use own_engine::PageFile;
use std::path::Path;

pub const PLATES: usize = 164;
pub const ADDRESS: &str = "rust-browser:test/book";

/// The page: about 700 kB of text and a plate 430 pixels wide after every few paragraphs.
pub fn page() -> String {
    let sentence = "The path went down between the hedges to the river, and nobody who walked \
        there on a summer evening was in a hurry to be home again. ";
    let paragraph = format!("<p>{}</p>", sentence.repeat(5));
    let mut page = String::from(
        "<!DOCTYPE html><title>Book</title><style>body { margin: 0 10% } \
         img { display: block; margin: 1em auto }</style>",
    );
    for number in 0..PLATES {
        page += &paragraph.repeat(6);
        page += &format!("<img src=plate-{number}.jpg width=430 alt='Plate {number}'>");
    }
    page
}

/// A file of its own for each plate.
pub fn plates() -> Vec<PageFile> {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine");
    let plate = std::fs::read(engine.join("tests/book/plate.jpg")).unwrap();
    let plate = |number: usize| PageFile {
        address: format!("rust-browser:test/plate-{number}.jpg"),
        bytes: plate.clone(),
    };
    (0..PLATES).map(plate).collect()
}
