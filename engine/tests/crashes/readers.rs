//! One page for each reader that takes a page's bytes: HTML, CSS and PNG, and
//! the reader of web addresses. Used
//! by the crash tests (engine/tests/crashes.rs) and the fuzzing (engine/fuzz/),
//! so that a file fuzzing found does the same thing as a crash test.

use own_engine::{Fonts, Input, Key, Modifiers, Page, PageFile, Picture, Resources, Viewport};
use std::sync::OnceLock;
use web_address::WebAddress;

/// What is done with a file.
type Show = fn(&[u8]);

/// The folders of crash tests, which are also the names of the fuzz targets.
pub const READERS: [(&str, Show); 4] = [
    ("html", html),
    ("css", css),
    ("png", png),
    ("address", address),
];

/// Whether the PNG decoder panicked, which is other people's code and does so on
/// some broken files. The engine catches that and shows a missing picture, so it
/// is no crash; any other panic is one, also if it was caught.
pub fn in_png_decoder(panic: &std::panic::PanicHookInfo<'_>) -> bool {
    const CRATES: [&str; 4] = ["png", "fdeflate", "miniz_oxide", "flate2"];
    let file = panic.location().map_or("", |at| at.file());
    // Such as `.../index.crates.io-1949cf8c6b5b557f/png-0.18.1/src/decoder/mod.rs`.
    file.split(['/', '\\']).any(|folder| {
        let versioned = folder.split_once('-');
        versioned.is_some_and(|(name, version)| {
            CRATES.contains(&name) && version.starts_with(|c: char| c.is_ascii_digit())
        })
    })
}

/// Reads a page that is nothing but these bytes.
pub fn html(bytes: &[u8]) {
    show(bytes, None, None);
}

/// Reads these bytes as the style sheet of a page with most kinds of elements,
/// and as a `style` attribute.
pub fn css(bytes: &[u8]) {
    const PAGE: &str = "<!DOCTYPE html><html lang=en><link rel=stylesheet href=a.css>\
        <body class=a id=b><h1 class='a b'>Title <em>one</em></h1>\
        <div class=a><p class=b>Some text to <b>break</b> into <i class=c>a few lines</i>\
        <br>and <a href=x title='a b'>a link</a> <img src=x.png width=9 height=7 alt=x></p>\
        <div class=b><div class=c id=d>In<span class=a>side</span></div>after</div></div>\
        <ol class=c start=3><li class=a>One<li>Two<ul><li class=b>Three</ul></ol>\
        <pre class=d>a\tb\n  c</pre><q>quoted <q>twice</q></q><hr><p style=\"";
    let mut page = PAGE.as_bytes().to_vec();
    for &byte in bytes {
        match byte {
            b'"' => page.extend(b"&quot;"),
            b'&' => page.extend(b"&amp;"),
            _ => page.push(byte),
        }
    }
    page.extend(b"\">styled <b>text</b></p>");
    show(&page, Some(("test:/a.css", bytes)), None);
}

/// Reads these bytes as a picture that is shown in its own size, smaller,
/// larger and as a background. The file's checksums are made right first:
/// fuzzing hardly ever hits them, and a wrong one ends the reading.
pub fn png(bytes: &[u8]) {
    const PAGE: &str = "<!DOCTYPE html><style>body { background: url(a.png) 30% 3px }</style>\
        <img src=a.png><img src=a.png width=13 height=5><img src=a.png width=150 height=90>";
    show(
        PAGE.as_bytes(),
        None,
        Some(("test:/a.png", &with_checksums(bytes))),
    );
}

/// Reads the first line as an address and the second as one written on the page
/// there. What is read has to be within the limit and mean the same when it is
/// read again: another process reads it again and must not find another site.
/// That leaves out `file:` addresses, which never open and where the library has
/// known faults (docs/library-records.md).
pub fn address(bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    let (page, written) = text.split_once('\n').unwrap_or((&text, ""));
    let Ok(page) = WebAddress::parse(page) else {
        return;
    };
    if page.scheme() == "file" {
        return;
    }
    let read = page.resolve(written).ok();
    let read = read.filter(|read| read.scheme() != "file");
    for address in read.into_iter().chain([page]) {
        assert!(address.as_str().len() <= own_engine::MAX_ADDRESS);
        let again = WebAddress::parse(address.as_str());
        assert_eq!(again.as_ref(), Ok(&address));
        assert_eq!(again.map(|again| again.site()), Ok(address.site()));
        assert_eq!(address.clone().without_fragment().site(), address.site());
    }
}

/// The PNG file with the right checksum for each whole chunk: a length, four
/// letters and the data, which are checked, and the checksum.
fn with_checksums(file: &[u8]) -> Vec<u8> {
    const SIGNATURE: usize = 8;
    let mut file = file.to_vec();
    let mut rest = file.get_mut(SIGNATURE..).unwrap_or_default();
    while let Some((&mut length, after)) = rest.split_first_chunk_mut::<4>() {
        let checked = (u32::from_be_bytes(length) as usize).saturating_add(4);
        let Some((chunk, after)) = after.split_at_mut_checked(checked) else {
            break;
        };
        let Some((checksum, after)) = after.split_first_chunk_mut::<4>() else {
            break;
        };
        *checksum = crc32(chunk).to_be_bytes();
        rest = after;
    }
    file
}

/// The checksum of the PNG standard, annex D.
fn crc32(bytes: &[u8]) -> u32 {
    let rest = bytes.iter().fold(u32::MAX, |rest, &byte| {
        (0..8).fold(rest ^ u32::from(byte), |rest, _| {
            (rest >> 1) ^ (0xEDB8_8320 * (rest & 1))
        })
    });
    !rest
}

/// Loads and draws a page, scrolls to its end, draws that and looks up what is
/// in its middle. Anything may be wrong with the page; nothing may go wrong
/// with the engine.
fn show(page: &[u8], style_sheet: Option<(&str, &[u8])>, image: Option<(&str, &[u8])>) {
    const WIDTH: u32 = 200;
    const HEIGHT: u32 = 120;
    let file = |(address, bytes): (&str, &[u8])| PageFile {
        address: address.into(),
        bytes: bytes.into(),
    };
    let resources = Resources {
        fonts: fonts(),
        style_sheets: style_sheet.map(file).into_iter().collect(),
        images: image.map(file).into_iter().collect(),
    };
    let mut page = Page::load(page, "test:/page.html", resources);
    let usable = page.set_viewport(Viewport {
        width: WIDTH,
        height: HEIGHT,
        scale: 1.25,
    });
    assert!(usable);
    let mut picture = Picture::new(WIDTH, HEIGHT).expect("a size the engine draws");
    let _ = page.draw(&mut picture);
    let _ = page.input(Input::Key {
        key: Key::End,
        modifiers: Modifiers::default(),
    });
    let _ = page.draw(&mut picture);
    let _ = page.lookup(WIDTH as f32 / 2.5, HEIGHT as f32 / 2.5);
    while page.next_event().is_some() {}
}

/// The shipped fonts, read once.
fn fonts() -> Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    let read = || {
        // This file is also part of the fuzz package, whose folder is another.
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let folders = [here.join("fonts"), here.join("../fonts")];
        let folder = folders.iter().find(|f| f.is_dir()).expect("the fonts");
        Fonts::new(Fonts::NAMES.map(|name| std::fs::read(folder.join(name)).expect("a font")))
    };
    FONTS.get_or_init(read).clone()
}
