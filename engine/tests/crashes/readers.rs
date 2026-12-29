//! One page for each reader that takes a page's bytes: HTML, CSS, PNG, JPEG, GIF, `data:`
//! addresses, text in any encoding and gzip, and the reader of web addresses. Used
//! by the crash tests (engine/tests/crashes.rs) and the fuzzing (engine/fuzz/),
//! so that a file fuzzing found does the same thing as a crash test.

use miniz_oxide::inflate::TINFLStatus;
use miniz_oxide::inflate::core::{DecompressorOxide, decompress};
use own_engine::{
    Delivery, Event, Fonts, Input, Key, Modifiers, Page, PageFile, Picture, Resources, Sent,
    Viewport,
};
use std::sync::OnceLock;
use std::time::Duration;
use web_address::WebAddress;

/// What is done with a file.
type Show = fn(&[u8]);

/// The folders of crash tests, which are also the names of the fuzz targets.
pub const READERS: [(&str, Show); 9] = [
    ("html", html),
    ("css", css),
    ("png", png),
    ("jpeg", jpeg),
    ("gif", gif),
    ("data", data),
    ("address", address),
    ("encoding", encoding),
    ("gzip", gzip),
];

/// Whether a picture decoder panicked, which is other people's code and does so on
/// some broken files. The engine catches that and shows a missing picture, so it
/// is no crash; any other panic is one, also if it was caught.
pub fn in_picture_decoder(panic: &std::panic::PanicHookInfo<'_>) -> bool {
    const CRATES: [&str; 8] = [
        "png",
        "fdeflate",
        "miniz_oxide",
        "flate2",
        "zune-jpeg",
        "zune-core",
        "gif",
        "weezl",
    ];
    let file = panic.location().map_or("", |at| at.file());
    // Such as `.../index.crates.io-1949cf8c6b5b557f/png-0.18.1/src/decoder/mod.rs`.
    file.split(['/', '\\']).any(|folder| {
        let versioned = folder.rsplit_once('-');
        versioned.is_some_and(|(name, version)| {
            CRATES.contains(&name) && version.starts_with(|c: char| c.is_ascii_digit())
        })
    })
}

/// Reads a page that is nothing but these bytes: all at once, and with a break after half
/// of them, in which it shows what it has.
pub fn html(bytes: &[u8]) {
    show(bytes, None, None);
    let mut page = Page::open("test:/page.html#a", Sent::default(), fonts());
    let size = Viewport {
        width: 200,
        height: 120,
        scale: 1.0,
        scrollbar: 15,
    };
    assert!(page.set_viewport(size));
    let mut picture = Picture::new(size.width, size.height).expect("a size the engine draws");
    let (first, rest) = bytes.split_at(bytes.len() / 2);
    for (part, is_last) in [(first, false), (rest, true)] {
        page.add(part);
        if is_last {
            page.end();
        }
        loop {
            while page.work(Duration::from_secs(1)) {}
            let mut goes_on = false;
            while let Some(event) = page.next_event() {
                // What the first half asks for only comes with the second.
                if let Event::Wanted(wanted) = event
                    && is_last
                {
                    goes_on |= page.deliver(wanted.file, Delivery::Missing);
                }
            }
            let _ = page.draw(&mut picture);
            let _ = page.input(Input::Wheel { x: 0.0, y: 30.0 });
            // Fuzzing makes what there is show at once.
            match page.resumes_in() {
                Some(wait) if wait <= Duration::from_millis(300) => std::thread::sleep(wait),
                _ if !goes_on => break,
                _ => {}
            }
        }
    }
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

/// Reads these bytes as a picture. The file's checksums are made right first:
/// fuzzing hardly ever hits them, and a wrong one ends the reading.
pub fn png(bytes: &[u8]) {
    picture(&with_checksums(bytes));
}

/// Reads these bytes as a picture.
pub fn jpeg(bytes: &[u8]) {
    picture(bytes);
}

/// The same for a GIF file.
pub fn gif(bytes: &[u8]) {
    picture(bytes);
}

/// The most pixels of a JPEG or GIF file that is tried: more take long and find nothing else.
const MOST_PIXELS: u32 = 1 << 20;

/// Whether anything in these bytes could make them a large picture. That goes by how they
/// start, as in the engine, and not by the fuzz target: each has files of every kind among
/// its seeds.
fn could_be_large(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xff, 0xd8]) {
        could_be_large_jpeg(bytes)
    } else {
        bytes.starts_with(b"GIF8") && could_be_large_gif(bytes)
    }
}

/// The most pixels of a JPEG file that is tried times its scans, as each scan goes through all
/// of them. The engine takes 0.24 seconds for nine times as many, but it decodes a picture
/// several times here, and far slower with the address sanitizer.
const MOST_SCANNED: usize = 8 << 20;

fn could_be_large_jpeg(bytes: &[u8]) -> bool {
    let scans = bytes
        .windows(2)
        .filter(|part| *part == [0xff, 0xda])
        .count();
    bytes.windows(9).any(|part| match *part {
        // Tables, whose numbers are no sides.
        [0xff, 0xc4 | 0xc8 | 0xcc, ..] => false,
        // The start of a frame: the length, the depth, the height and the width.
        [0xff, 0xc0..=0xcf, _, _, _, a, b, c, d] => {
            let side = |high, low| u32::from(u16::from_be_bytes([high, low]));
            let pixels = side(a, b) * side(c, d);
            pixels > MOST_PIXELS || pixels as usize * scans > MOST_SCANNED
        }
        _ => false,
    })
}

fn could_be_large_gif(bytes: &[u8]) -> bool {
    let side = |bytes: &[u8]| u32::from(u16::from_le_bytes([bytes[0], bytes[1]]));
    let screen = bytes.get(6..10).unwrap_or(&[0; 4]);
    bytes.windows(9).any(|part| {
        // The start of a picture: its left and top edge, its width and its height.
        part[0] == b',' && {
            let width = side(&part[1..]) + side(&part[5..]);
            let height = side(&part[3..]) + side(&part[7..]);
            width
                .max(side(screen))
                .saturating_mul(height.max(side(&screen[2..])))
                > MOST_PIXELS
        }
    })
}

/// Reads these bytes as what comes after `data:` in the address of a picture, a
/// background, a style sheet and a link.
pub fn data(bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    let quoted = text.replace('&', "&amp;").replace('"', "&quot;");
    let page = format!(
        "<!DOCTYPE html><link rel=stylesheet href=\"data:{quoted}\">\
         <img src=\"data:{quoted}\"><img src=\"data:{quoted}\" width=30 height=20 alt=words>\
         <p style=\"background: url('data:{quoted}')\">\
         <a href=\"data:{quoted}\">a link</a>"
    );
    show(page.as_bytes(), None, None);
}

/// Shows a file as a picture in its own size, smaller, larger and as a background, unless it
/// could be a large one.
fn picture(file: &[u8]) {
    if could_be_large(file) {
        return;
    }
    const PAGE: &str = "<!DOCTYPE html><style>body { background: url(a.png) 30% 3px }</style>\
        <img src=a.png><img src=a.png width=13 height=5><img src=a.png width=150 height=90>";
    show(PAGE.as_bytes(), None, Some(("test:/a.png", file)));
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

/// Reads the first line as the encoding a server declares, or none, and the rest as the
/// page and as a style sheet it sent like that.
pub fn encoding(bytes: &[u8]) {
    let mut lines = bytes.splitn(2, |&byte| byte == b'\n');
    let declared = String::from_utf8_lossy(lines.next().unwrap_or_default());
    let sent = Sent {
        encoding: (!declared.is_empty()).then(|| declared.into_owned()),
        gzip: false,
    };
    whole_and_in_pieces(&sent, lines.next().unwrap_or_default());
}

/// The most that a packed file may become to be tried. A few hundred bytes can become 500 KB,
/// and as each is shown several times, that takes too long. It is more than the unpacker keeps
/// at once (`WINDOW` in `engine/src/gzip.rs`); `engine/tests/gzip.rs` has the large ones.
const MOST_UNPACKED: usize = 96 << 10;

/// The most that the page in a packed file may ask for to be tried: its bytes times its tags,
/// without the first four, which a plain page has too.
/// Every byte can be a line of its own, on which each element around it starts again. 136 bytes
/// can become 36 KB inside 500 elements, more than the engine lays out (`MOST_LINES`). It stops
/// there after half a second, but with the address sanitizer and shown six times that takes
/// half a minute. The `html` reader has pages like it.
const MOST_STARTED: usize = 128 << 10;

/// Reads these bytes as a page and as a style sheet that are packed with gzip, unless they
/// become too much to try. They are also read with the right sum and length at the end if those are
/// where the simplest file has them: fuzzing hardly ever hits them, and a style sheet with
/// wrong ones is missing.
pub fn gzip(bytes: &[u8]) {
    if takes_too_long(bytes) {
        return;
    }
    let sent = Sent {
        encoding: None,
        gzip: true,
    };
    whole_and_in_pieces(&sent, bytes);
    if let Some(right) = with_right_end(bytes)
        && right != bytes
        // A file that was none before may be one now.
        && !takes_too_long(&right)
    {
        whole_and_in_pieces(&sent, &right);
    }
}

/// Whether all the packed files in these bytes together become more than `MOST_UNPACKED`, or
/// a page that asks for more than `MOST_STARTED`.
fn takes_too_long(bytes: &[u8]) -> bool {
    let (mut rest, mut size, mut tags) = (bytes, 0, 0);
    while let Some(packed) = after_header(rest) {
        let (status, read, contents) = unpack(packed);
        size += contents.len();
        tags += contents.iter().filter(|&&byte| byte == b'<').count();
        if status == TINFLStatus::HasMoreOutput || size > MOST_UNPACKED {
            return true;
        }
        // What comes before the damage in a damaged file is shown.
        if status != TINFLStatus::Done {
            break;
        }
        // The sum and length come after it.
        rest = packed.get(read + 8..).unwrap_or_default();
    }
    tags.saturating_sub(4) * size > MOST_STARTED
}

/// What comes after the header of a gzip file (RFC 1952, section 2.3).
fn after_header(file: &[u8]) -> Option<&[u8]> {
    let (header, mut rest) = file.split_at_checked(10)?;
    if !header.starts_with(b"\x1f\x8b") {
        return None;
    }
    let flags = header[3];
    if flags & 4 != 0 {
        let (length, after) = rest.split_first_chunk::<2>()?;
        rest = after.get(usize::from(u16::from_le_bytes(*length))..)?;
    }
    for text in [8, 16] {
        if flags & text != 0 {
            let end = rest.iter().position(|&byte| byte == 0)?;
            rest = &rest[end + 1..];
        }
    }
    if flags & 2 != 0 {
        rest.get(2..)
    } else {
        Some(rest)
    }
}

/// Unpacks what is between the header and the end of a gzip file: how that went, how much was
/// read and how much came of it.
fn unpack(packed: &[u8]) -> (TINFLStatus, usize, Vec<u8>) {
    // As in the engine, what repeats something from before the start has zeros there. That
    // needs a power of two.
    let mut contents = vec![0; MOST_UNPACKED.next_power_of_two()];
    let (status, read, size) =
        decompress(&mut DecompressorOxide::new(), packed, &mut contents, 0, 0);
    contents.truncate(size);
    (status, read, contents)
}

/// The gzip file with a header of ten bytes and the right end, if what is between them can
/// be unpacked.
fn with_right_end(file: &[u8]) -> Option<Vec<u8>> {
    const HEADER: usize = 10;
    let (status, read, contents) = unpack(file.get(HEADER..)?);
    if status != TINFLStatus::Done {
        return None;
    }
    let mut right = b"\x1f\x8b\x08\0\0\0\0\0\0\xff".to_vec();
    right.extend(file.get(HEADER..HEADER + read)?);
    right.extend(crc32(&contents).to_le_bytes());
    right.extend((contents.len() as u32).to_le_bytes());
    Some(right)
}

/// Shows a page and a style sheet sent like this. The page has to be the same however
/// it arrives.
fn whole_and_in_pieces(sent: &Sent, bytes: &[u8]) {
    let whole = arriving(sent, bytes, bytes.len().max(1), None);
    assert_eq!(arriving(sent, bytes, 1, None), whole, "byte by byte");
    assert_eq!(arriving(sent, bytes, 5, None), whole, "in pieces");
    let page = b"<!DOCTYPE html><link rel=stylesheet href=a.css><p class=a id=b>Text";
    arriving(&Sent::default(), page, page.len(), Some((sent, bytes)));
    // A style sheet that takes its encoding from the page.
    let of_page = Sent {
        encoding: None,
        ..sent.clone()
    };
    let page_sent = Sent {
        gzip: false,
        ..sent.clone()
    };
    arriving(&page_sent, page, page.len(), Some((&of_page, bytes)));
}

/// What a page reports, and what it looks like, when it arrives in pieces of this size.
fn arriving(
    sent: &Sent,
    bytes: &[u8],
    size: usize,
    style_sheet: Option<(&Sent, &[u8])>,
) -> (Vec<String>, Vec<u8>) {
    const SIDE: u32 = 60;
    let mut page = Page::open("test:/page.html", sent.clone(), fonts());
    let usable = page.set_viewport(Viewport {
        width: SIDE,
        height: SIDE,
        scale: 1.0,
        scrollbar: 15,
    });
    assert!(usable);
    for piece in bytes.chunks(size) {
        page.add(piece);
        while page.work(Duration::from_millis(1)) {}
    }
    page.end();
    let mut seen = Vec::new();
    loop {
        while page.work(Duration::from_secs(1)) {}
        let Some(event) = page.next_event() else {
            break;
        };
        // How often it shows more depends on how fast it is.
        if event == Event::Changed {
            continue;
        }
        let Event::Wanted(wanted) = event else {
            seen.push(format!("{event:?}"));
            continue;
        };
        let file = match style_sheet {
            Some((sent, bytes)) if wanted.address == "test:/a.css" => Delivery::StyleSheet {
                address: wanted.address.clone(),
                sent: sent.clone(),
                bytes: bytes.to_vec(),
            },
            _ => Delivery::Missing,
        };
        assert!(page.deliver(wanted.file, file), "asked for once");
        // Files are not always asked for in the same order.
        seen.push(format!("{:?} {}", wanted.kind, wanted.address));
    }
    seen.sort();
    seen.extend(page.ignored());
    seen.extend_from_slice(page.missing_files());
    let mut picture = Picture::new(SIDE, SIDE).expect("a size the engine draws");
    let _ = page.draw(&mut picture);
    (seen, picture.pixels().to_vec())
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
        scrollbar: 19,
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
