//! Test pages drawn by the engine must match their stored pictures exactly.
//!
//! A mismatch writes the expected, actual and difference pictures to
//! `target/picture-failures/`. After an intended change, rewrite the stored
//! pictures with `UPDATE_PICTURES=1 cargo test -p own-engine --test pictures`
//! and list the changed pictures in the pull request: the owner's review approves
//! them.

use own_engine::{Drawn, Fonts, Page, Picture, Resources, StyleSheetFile, Viewport};
use std::path::{Path, PathBuf};

const WIDTH: u32 = 1200;
const HEIGHT: u32 = 820;

fn engine_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fonts() -> Fonts {
    let read = |name: &str| std::fs::read(engine_dir().join("fonts").join(name)).unwrap();
    Fonts {
        serif: read("LiberationSerif-Regular.ttf"),
        sans: read("LiberationSans-Regular.ttf"),
        mono: read("LiberationMono-Regular.ttf"),
    }
}

/// Where a page is: the test pages that ship with the browser are in `pages`;
/// the tracer's first page, which does not ship, stays with the tests.
fn page_dir(page_name: &str) -> PathBuf {
    if page_name == "first" {
        engine_dir().join("tests/pages")
    } else {
        engine_dir().join("pages")
    }
}

/// Every style sheet beside the shipped test pages, by the address a test page uses.
fn style_sheets() -> Vec<StyleSheetFile> {
    let mut sheets: Vec<StyleSheetFile> = std::fs::read_dir(engine_dir().join("pages"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "css"))
        .map(|path| StyleSheetFile {
            address: format!(
                "rust-browser:test/{}",
                path.file_name().unwrap().to_str().unwrap()
            ),
            bytes: std::fs::read(&path).unwrap(),
        })
        .collect();
    sheets.sort_by(|a, b| a.address.cmp(&b.address));
    sheets
}

fn load(page_name: &str) -> Page {
    let bytes = std::fs::read(page_dir(page_name).join(format!("{page_name}.html"))).unwrap();
    let resources = Resources {
        fonts: fonts(),
        style_sheets: style_sheets(),
    };
    Page::load(&bytes, &format!("rust-browser:test/{page_name}"), resources)
}

fn draw(page_name: &str, scale: u32) -> Picture {
    draw_sized(page_name, scale, HEIGHT)
}

fn draw_sized(page_name: &str, scale: u32, height: u32) -> Picture {
    let mut page = load(page_name);
    let viewport = Viewport {
        width: WIDTH * scale,
        height: height * scale,
        scale: scale as f32,
    };
    assert!(page.set_viewport(viewport));
    let mut picture = Picture::new(viewport.width, viewport.height).unwrap();
    assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
    picture
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(rgba).unwrap();
}

fn read_png(path: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buffer.truncate(info.buffer_size());
    Some((info.width, info.height, buffer))
}

/// Checks a test page against its stored picture, or rewrites the picture.
fn check(page_name: &str, scale: u32) {
    check_sized(page_name, scale, HEIGHT);
}

/// The same for a picture `height` CSS pixels tall, for a page longer than
/// one screen.
fn check_sized(page_name: &str, scale: u32, height: u32) {
    let name = format!("{page_name}@{scale}x");
    let picture = draw_sized(page_name, scale, height);
    let (width, height) = (picture.width(), picture.height());
    let stored = engine_dir()
        .join("tests/pictures")
        .join(format!("{name}.png"));
    if std::env::var_os("UPDATE_PICTURES").is_some() {
        write_png(&stored, width, height, picture.pixels());
        return;
    }
    let expected = read_png(&stored);
    if expected
        .as_ref()
        .is_some_and(|(w, h, pixels)| (*w, *h) == (width, height) && pixels == picture.pixels())
    {
        return;
    }
    let failures = engine_dir().join("../target/picture-failures");
    write_png(
        &failures.join(format!("{name}-actual.png")),
        width,
        height,
        picture.pixels(),
    );
    let mut differing = 0usize;
    if let Some((w, h, pixels)) = &expected {
        write_png(
            &failures.join(format!("{name}-expected.png")),
            *w,
            *h,
            pixels,
        );
        if (*w, *h) == (width, height) {
            let mut difference = Vec::with_capacity(pixels.len());
            for (a, b) in pixels.chunks(4).zip(picture.pixels().chunks(4)) {
                let same = a == b;
                differing += usize::from(!same);
                difference.extend_from_slice(if same {
                    &[255, 255, 255, 255]
                } else {
                    &[255, 0, 0, 255]
                });
            }
            write_png(
                &failures.join(format!("{name}-difference.png")),
                width,
                height,
                &difference,
            );
        }
    }
    panic!(
        "{name} does not match {} ({differing} pixels differ{}); pictures are in {}",
        stored.display(),
        if expected.is_none() {
            ", or no stored picture"
        } else {
            ""
        },
        failures.display()
    );
}

#[test]
fn first_page_at_scale_1() {
    check("first", 1);
}

#[test]
fn first_page_at_scale_2() {
    check("first", 2);
}

#[test]
fn start_page_at_scale_1() {
    check("start", 1);
}

#[test]
fn start_page_at_scale_2() {
    check("start", 2);
}

#[test]
fn rules_page_at_scale_1() {
    check("rules", 1);
}

#[test]
fn rules_page_at_scale_2() {
    check("rules", 2);
}

/// The Boxes page is longer than a screen: its pictures show all of it.
const BOXES_HEIGHT: u32 = 2200;

#[test]
fn boxes_page_at_scale_1() {
    check_sized("boxes", 1, BOXES_HEIGHT);
}

#[test]
fn boxes_page_at_scale_2() {
    check_sized("boxes", 2, BOXES_HEIGHT);
}

/// Pixels that are clearly red or clearly green, in the whole Rules page.
fn red_and_green(picture: &Picture) -> (usize, usize) {
    let pixels = picture.pixels().chunks(4);
    let red = pixels
        .clone()
        .filter(|p| p[0] > 128 && p[1] < 100 && p[2] < 100)
        .count();
    let green = pixels
        .filter(|p| p[1] > 60 && p[0] < 60 && p[2] < 60)
        .count();
    (red, green)
}

#[test]
fn every_rule_on_the_rules_page_is_green() {
    // Tall enough for the whole page.
    let (red, green) = red_and_green(&draw_sized("rules", 1, 1400));
    assert_eq!(red, 0, "red pixels on the Rules page");
    assert!(green > 8_000, "only {green} green pixels");
}

#[test]
fn the_rules_page_lists_what_it_ignored() {
    assert_eq!(
        load("rules").ignored(),
        [
            "@import after other rules",
            "selector ::nonsense",
            "value color: greem"
        ]
    );
}

#[test]
fn the_first_page_is_not_blank() {
    let picture = draw("first", 1);
    let dark = picture.pixels().chunks(4).filter(|p| p[0] < 128).count();
    assert!(dark > 1000, "only {dark} dark pixels");
}

#[test]
fn shipped_fonts_are_the_pinned_release() {
    use sha2::{Digest, Sha256};
    // Liberation 2.1.5 (SIL Open Font License 1.1, see fonts/LICENSE).
    for (name, sha256) in [
        (
            "LiberationSerif-Regular.ttf",
            "058ea80864aef09a23f45cbec2bb5400bc3dfbdea01c3f10538a21fcb497fb74",
        ),
        (
            "LiberationSans-Regular.ttf",
            "76d04c18ea243f426b7de1f3ad208e927008f961dc5945e5aad352d0dfde8ee8",
        ),
        (
            "LiberationMono-Regular.ttf",
            "f2b83c763e8afd21709333370bed4774337fae82267937e2b5aea7e2fbd922c1",
        ),
    ] {
        let bytes = std::fs::read(engine_dir().join("fonts").join(name)).unwrap();
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(digest, sha256, "{name}");
    }
}
