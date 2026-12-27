//! JPEG, GIF and PNG files show as they do in Edge, pixel by pixel: the files and what
//! Edge made of them are in `engine/tests/edge-pictures/`.

use own_engine::{Fonts, Page, PageFile, Picture, Resources, Viewport};
use std::path::{Path, PathBuf};

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(name)
}

/// What Edge's canvas gave for a file.
struct Edge {
    file: String,
    width: usize,
    height: usize,
    /// Red, green, blue and opacity.
    pixels: Vec<[u8; 4]>,
}

fn edge() -> Vec<Edge> {
    let text = std::fs::read(folder("tests/edge-pictures/edge.json")).unwrap();
    let all: serde_json::Value = serde_json::from_slice(&text).unwrap();
    let read = |(file, edge): (&String, &serde_json::Value)| {
        let hex = edge["pixels"].as_str().unwrap();
        let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
        let bytes: Vec<u8> = (0..hex.len()).step_by(2).map(byte).collect();
        Edge {
            file: file.clone(),
            width: edge["width"].as_u64().unwrap() as usize,
            height: edge["height"].as_u64().unwrap() as usize,
            pixels: bytes.as_chunks().0.to_vec(),
        }
    };
    all.as_object().unwrap().iter().map(read).collect()
}

const WHITE: [u8; 3] = [255; 3];
/// What is behind the picture and nothing else.
const BEHIND: [u8; 3] = [1, 2, 3];
const AREA: usize = 64;

/// A page area with the picture `file` at its corner.
fn show(file: &str, bytes: Vec<u8>) -> Vec<[u8; 3]> {
    let fonts = Fonts::NAMES.map(|name| std::fs::read(folder("fonts").join(name)).unwrap());
    let resources = Resources {
        fonts: Fonts::new(fonts),
        style_sheets: vec![],
        images: vec![PageFile {
            address: format!("rust-browser:test/{file}"),
            bytes,
        }],
    };
    let html = format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }} img {{ display: block; \
         background: rgb(1, 2, 3) }}</style><img src={file}>"
    );
    let mut page = Page::load(html.as_bytes(), "rust-browser:test/page", resources);
    page.set_viewport(Viewport {
        width: AREA as u32,
        height: AREA as u32,
        scale: 1.0,
        scrollbar: 0,
    });
    let mut picture = Picture::new(AREA as u32, AREA as u32).unwrap();
    page.draw(&mut picture);
    let pixels = picture.pixels().as_chunks::<4>().0;
    pixels.iter().map(|&[r, g, b, _]| [r, g, b]).collect()
}

/// Files that show differently, and why.
const DIFFERENT: [(&str, &str); 6] = [
    (
        "cut-eoi.jpg",
        "Edge leaves out the last rows, which are all there",
    ),
    (
        "cut-half.jpg",
        "what is not there is grey, and nothing in Edge",
    ),
    (
        "cut-head.jpg",
        "what is not there is grey, and nothing in Edge",
    ),
    ("g-cut.gif", "the last rows that are there are left out"),
    ("g-noframe.gif", "missing, and an empty picture in Edge"),
    ("g-nopal.gif", "missing, and black in Edge"),
];

#[test]
fn picture_files_show_as_in_edge() {
    let mut wrong = Vec::new();
    for edge in edge() {
        let bytes = std::fs::read(folder("tests/edge-pictures").join(&edge.file)).unwrap();
        let shown = show(&edge.file, bytes);
        let mut most = 0;
        let mut differing = 0;
        for (at, shown) in shown.iter().enumerate() {
            let (x, y) = (at % AREA, at / AREA);
            let expected = if x < edge.width && y < edge.height {
                match edge.pixels[y * edge.width + x] {
                    [r, g, b, 255] => [r, g, b],
                    [.., 0] => BEHIND,
                    half => panic!("{}: {half:?}", edge.file),
                }
            } else {
                WHITE
            };
            let apart = expected.iter().zip(shown).map(|(a, b)| a.abs_diff(*b));
            most = most.max(apart.max().unwrap());
            differing += usize::from(expected != *shown);
        }
        let known = DIFFERENT.iter().any(|(file, _)| *file == edge.file);
        if known {
            assert!(differing > 0, "{} shows as in Edge now", edge.file);
        } else if differing > 0 {
            wrong.push(format!(
                "{}: {differing} pixels, by up to {most}",
                edge.file
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
