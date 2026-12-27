//! Test pages drawn by the engine must match their stored pictures exactly.
//!
//! A mismatch writes the expected, actual and difference pictures to
//! `target/picture-failures/`. After an intended change, rewrite the stored
//! pictures (and `ignored.txt`, the list of what each page had ignored) with
//! `UPDATE_PICTURES=1 cargo test -p own-engine --test pictures`
//! and list the changed pictures in the pull request: the owner's review approves
//! them.

mod shipped;

use own_engine::{Drawn, Fonts, Input, Page, Picture, Resources, Viewport};
use std::path::{Path, PathBuf};

const WIDTH: u32 = 1200;
const HEIGHT: u32 = 820;

fn engine_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fonts() -> Fonts {
    let read = |name: &str| std::fs::read(engine_dir().join("fonts").join(name)).unwrap();
    Fonts::new(Fonts::NAMES.map(read))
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

fn load(page_name: &str) -> Page {
    let bytes = std::fs::read(page_dir(page_name).join(format!("{page_name}.html"))).unwrap();
    let resources = Resources {
        fonts: fonts(),
        style_sheets: shipped::files("css"),
        images: shipped::pictures(),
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
        scrollbar: 15 * scale,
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
    let picture = draw_sized(page_name, scale, height);
    check_picture(&format!("{page_name}@{scale}x"), &picture);
}

/// Checks a picture against the stored one called `name`, or rewrites that one.
fn check_picture(name: &str, picture: &Picture) {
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
const BOXES_HEIGHT: u32 = 2490;

#[test]
fn boxes_page_at_scale_1() {
    check_sized("boxes", 1, BOXES_HEIGHT);
}

#[test]
fn boxes_page_at_scale_2() {
    check_sized("boxes", 2, BOXES_HEIGHT);
}

/// So is the Article page.
const ARTICLE_HEIGHT: u32 = 1400;

#[test]
fn article_page_at_scale_1() {
    check_sized("article", 1, ARTICLE_HEIGHT);
}

#[test]
fn article_page_at_scale_2() {
    check_sized("article", 2, ARTICLE_HEIGHT);
}

/// And the Magazine page, whose header is at the top of the page area.
const MAGAZINE_HEIGHT: u32 = 1180;

#[test]
fn magazine_page_at_scale_1() {
    check_sized("magazine", 1, MAGAZINE_HEIGHT);
}

#[test]
fn magazine_page_at_scale_2() {
    check_sized("magazine", 2, MAGAZINE_HEIGHT);
}

/// And the Lists page.
const LISTS_HEIGHT: u32 = 1020;

#[test]
fn lists_page_at_scale_1() {
    check_sized("lists", 1, LISTS_HEIGHT);
}

#[test]
fn lists_page_at_scale_2() {
    check_sized("lists", 2, LISTS_HEIGHT);
}

/// And the Pictures page, whose fixed backgrounds go by the page area.
const PICTURES_HEIGHT: u32 = 1316;

#[test]
fn pictures_page_at_scale_1() {
    check_sized("pictures", 1, PICTURES_HEIGHT);
}

#[test]
fn pictures_page_at_scale_2() {
    check_sized("pictures", 2, PICTURES_HEIGHT);
}

/// And the Columns page.
const COLUMNS_HEIGHT: u32 = 940;

#[test]
fn columns_page_at_scale_1() {
    check_sized("columns", 1, COLUMNS_HEIGHT);
}

#[test]
fn columns_page_at_scale_2() {
    check_sized("columns", 2, COLUMNS_HEIGHT);
}

/// And the Sections page.
const SECTIONS_HEIGHT: u32 = 1900;

#[test]
fn sections_page_at_scale_1() {
    check_sized("sections", 1, SECTIONS_HEIGHT);
}

#[test]
fn sections_page_at_scale_2() {
    check_sized("sections", 2, SECTIONS_HEIGHT);
}

/// And the Broken page, which shows how far each kind of damage reaches.
const BROKEN_HEIGHT: u32 = 1210;

#[test]
fn broken_page_at_scale_1() {
    check_sized("broken", 1, BROKEN_HEIGHT);
}

#[test]
fn broken_page_at_scale_2() {
    check_sized("broken", 2, BROKEN_HEIGHT);
}

/// And the Flexbox page.
const FLEXBOX_HEIGHT: u32 = 1160;

#[test]
fn flexbox_page_at_scale_1() {
    check_sized("flexbox", 1, FLEXBOX_HEIGHT);
}

#[test]
fn flexbox_page_at_scale_2() {
    check_sized("flexbox", 2, FLEXBOX_HEIGHT);
}

/// And the Grid page.
const GRID_HEIGHT: u32 = 1840;

#[test]
fn grid_page_at_scale_1() {
    check_sized("grid", 1, GRID_HEIGHT);
}

#[test]
fn grid_page_at_scale_2() {
    check_sized("grid", 2, GRID_HEIGHT);
}

/// And the Scrolling boxes page.
const SCROLLING_HEIGHT: u32 = 1020;

#[test]
fn scrolling_page_at_scale_1() {
    check_sized("scrolling", 1, SCROLLING_HEIGHT);
}

#[test]
fn scrolling_page_at_scale_2() {
    check_sized("scrolling", 2, SCROLLING_HEIGHT);
}

/// And the Tables page.
const TABLES_HEIGHT: u32 = 1160;

#[test]
fn tables_page_at_scale_1() {
    check_sized("tables", 1, TABLES_HEIGHT);
}

#[test]
fn tables_page_at_scale_2() {
    check_sized("tables", 2, TABLES_HEIGHT);
}

/// And the Discussion page.
const DISCUSSION_HEIGHT: u32 = 1160;

#[test]
fn discussion_page_at_scale_1() {
    check_sized("discussion", 1, DISCUSSION_HEIGHT);
}

#[test]
fn discussion_page_at_scale_2() {
    check_sized("discussion", 2, DISCUSSION_HEIGHT);
}

/// And the Forms page.
const FORMS_HEIGHT: u32 = 1140;

#[test]
fn forms_page_at_scale_1() {
    check_sized("forms", 1, FORMS_HEIGHT);
}

#[test]
fn forms_page_at_scale_2() {
    check_sized("forms", 2, FORMS_HEIGHT);
}

#[test]
fn long_page_at_scale_1() {
    check("long", 1);
}

#[test]
fn long_page_at_scale_2() {
    check("long", 2);
}

/// Where the Long page's screen of small text begins, in CSS pixels.
const SMALL_TEXT: f32 = 1507.0;

/// The Long page scrolled down to its screen of small text.
fn check_long_scrolled(scale: u32) {
    let mut page = load("long");
    let viewport = Viewport {
        width: WIDTH * scale,
        height: HEIGHT * scale,
        scale: scale as f32,
        scrollbar: 15 * scale,
    };
    assert!(page.set_viewport(viewport));
    page.input(Input::Wheel {
        x: 0.0,
        y: SMALL_TEXT,
    });
    let mut picture = Picture::new(viewport.width, viewport.height).unwrap();
    assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
    check_picture(&format!("long-scrolled@{scale}x"), &picture);
}

#[test]
fn long_page_scrolled_to_its_small_text_at_scale_1() {
    check_long_scrolled(1);
}

#[test]
fn long_page_scrolled_to_its_small_text_at_scale_2() {
    check_long_scrolled(2);
}

#[test]
fn the_magazine_pages_header_stays_in_place_when_it_scrolls() {
    let mut page = load("magazine");
    let viewport = Viewport {
        width: WIDTH,
        height: HEIGHT,
        scale: 1.0,
        scrollbar: 15,
    };
    assert!(page.set_viewport(viewport));
    let draw = |page: &mut Page| {
        let mut picture = Picture::new(WIDTH, HEIGHT).unwrap();
        assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
        picture
    };
    let top = draw(&mut page);
    page.input(Input::Wheel { x: 0.0, y: 300.0 });
    let scrolled = draw(&mut page);
    // The header is 48 pixels tall; what is below it is 300 further down. The scrollbar's
    // thumb moves.
    let beside_bar = ((WIDTH - 15) * 4) as usize;
    let rows = |picture: &Picture, from: usize, to: usize| {
        let rows = picture.pixels().chunks((WIDTH * 4) as usize);
        let rows = rows.take(to).skip(from);
        rows.flat_map(|row| row[..beside_bar].to_vec())
            .collect::<Vec<u8>>()
    };
    assert!(rows(&scrolled, 0, 48) == rows(&top, 0, 48));
    assert!(rows(&scrolled, 48, 520) == rows(&top, 348, 820));
}

#[test]
fn the_pages_about_layout_and_text_use_only_what_the_engine_supports() {
    for name in ["article", "magazine", "lists", "long", "pictures"] {
        assert_eq!(load(name).ignored(), [""; 0], "{name}");
    }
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
    let pinned = [
        "058ea80864aef09a23f45cbec2bb5400bc3dfbdea01c3f10538a21fcb497fb74", // Serif-Regular
        "0e3dea9f8d613e006ccfa62201f33e265d19167bd0907725c3e145368b04fc2e", // Serif-Italic
        "d754ba427cfe0bca54ae052384baa8f842da5bd6550ad4da024ac441e7a7d5ce", // Serif-Bold
        "f17db8af71e24d2066b587546021d4f0b296be389512b658dec3c09affeb11a7", // Serif-BoldItalic
        "76d04c18ea243f426b7de1f3ad208e927008f961dc5945e5aad352d0dfde8ee8", // Sans-Regular
        "e5bae5c4cde31f22142753855f4f8fb86da6ff39955ed3c0a11248b0d16948b0", // Sans-Italic
        "788abee4c806d660e8aee46689dd8540cd4bb98da03dcc9d171ce3efd99a9173", // Sans-Bold
        "698da70fc191cc5f33ad4d6d3fe830fe4624b898ea2e3169955928b7c491f1ee", // Sans-BoldItalic
        "f2b83c763e8afd21709333370bed4774337fae82267937e2b5aea7e2fbd922c1", // Mono-Regular
        "605c01c711b44480a7508d349dfbf3264e81fa43d69e61cfa7d10b86e764c4d1", // Mono-Italic
        "bd62a0672d0b9b6710b01df434c80ad54fa5f0835207eb7b17b7a761463067bb", // Mono-Bold
        "79451f3c09fe25116098853b7a2ca6e2436220ccc11af022979adbcf195be130", // Mono-BoldItalic
    ];
    for (name, sha256) in Fonts::NAMES.into_iter().zip(pinned) {
        let bytes = std::fs::read(engine_dir().join("fonts").join(name)).unwrap();
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(digest, sha256, "{name}");
    }
}

/// The developer list: what every shipped page had ignored, so that a change to
/// the engine or to a page shows in review. Rewritten together with the pictures.
#[test]
fn the_developer_list_names_what_each_page_had_ignored() {
    let mut list = String::new();
    for file in shipped::files("html") {
        let name = shipped::name(&file);
        let page = load(name);
        let ignored = page.ignored();
        list += &format!("{name}: {}\n", ignored.len());
        for what in ignored {
            // Without a space at the end, for a value of nothing.
            list += &format!("    {}\n", what.trim_end());
        }
    }
    let stored = engine_dir().join("tests/ignored.txt");
    if std::env::var_os("UPDATE_PICTURES").is_some() {
        std::fs::write(&stored, &list).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&stored).unwrap_or_default();
    assert_eq!(
        list.lines().collect::<Vec<_>>(),
        expected.lines().collect::<Vec<_>>(),
        "what the pages had ignored changed; see {}",
        stored.display()
    );
}
