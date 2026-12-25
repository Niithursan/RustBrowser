//! Pages and style sheets packed with gzip: read in pieces of any size, within their
//! limits, and as far as they are right.

use own_engine::{Delivery, Event, FileKind, Fonts, Notice, Page, Sent, SheetProblem};
use std::time::Duration;

const MIB: usize = 1 << 20;
const ADDRESS: &str = "https://a.example/";

/// `<title>packed</title><p>Hello hello hello hello`, with a file name, as packed by
/// Python.
const PACKED: &[u8] = b"\x1f\x8b\x08\x08\x00\x00\x00\x00\x02\xffpage.html\x00\xb3)\xc9,\xc9I\
    \xb5+HL\xceNM\xb1\xd1\x87\xf0l\n\xec<Rsr\xf2\x152\xd0I\x00Nx\x8d\x83/\x00\x00\x00";

fn sent(gzip: bool) -> Sent {
    Sent {
        encoding: Some("utf-8".into()),
        gzip,
    }
}

/// Packs with the shortest header there is.
fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut packed = b"\x1f\x8b\x08\0\0\0\0\0\0\xff".to_vec();
    packed.extend(miniz_oxide::deflate::compress_to_vec(bytes, 1));
    packed.extend(crc32fast::hash(bytes).to_le_bytes());
    packed.extend((bytes.len() as u32).to_le_bytes());
    packed
}

/// What a page asks for and reports until nothing more comes of it.
fn events(sent: Sent, pieces: &mut dyn Iterator<Item = &[u8]>) -> Vec<Event> {
    let mut page = Page::open(ADDRESS, sent, Fonts::default());
    for piece in pieces {
        page.add(piece);
        while page.work(Duration::ZERO) {}
    }
    page.end();
    while page.work(Duration::from_secs(60)) {}
    std::iter::from_fn(|| page.next_event()).collect()
}

fn of_pieces(sent: &Sent, bytes: &[u8], size: usize) -> Vec<Event> {
    events(sent.clone(), &mut bytes.chunks(size))
}

/// The page's title and the file names of the style sheets it links to.
fn seen(events: &[Event]) -> (String, Vec<String>) {
    let title = events.iter().find_map(|event| match event {
        Event::Title(title) => Some(title.clone()),
        _ => None,
    });
    let links = events.iter().filter_map(|event| match event {
        Event::Wanted(wanted) => Some(wanted.address.replace(ADDRESS, "")),
        _ => None,
    });
    (title.unwrap_or_default(), links.collect())
}

#[test]
fn a_packed_page_is_unpacked_in_pieces_of_any_size() {
    let whole = of_pieces(&sent(true), PACKED, usize::MAX);
    assert_eq!(seen(&whole).0, "packed");
    for size in 1..30 {
        assert_eq!(of_pieces(&sent(true), PACKED, size), whole, "{size}");
    }
    // Every part a header can have: extra data, a name, a comment and a sum of it.
    let header = b"\x1f\x8b\x08\x1f\0\0\0\0\0\xff\x03\x00abcname\0comment\0\x12\x34";
    let page = [header, &pack(b"<title>parts</title>")[10..]].concat();
    for size in [1, 5, usize::MAX] {
        let events = of_pieces(&sent(true), &page, size);
        assert_eq!(seen(&events).0, "parts", "{size}");
    }
    // Pieces can be empty.
    let halves = PACKED.split_at(9);
    let pieces = [b"", halves.0, b"", b"", halves.1, b""];
    assert_eq!(events(sent(true), &mut pieces.into_iter()), whole);
    // What follows is no part of the page, as in other browsers.
    let more = [PACKED, PACKED, b"<link rel=stylesheet href=a.css>"].concat();
    assert_eq!(of_pieces(&sent(true), &more, 7), whole);
    // Nor is a page packed that is not said to be.
    assert_eq!(seen(&of_pieces(&sent(false), PACKED, 7)).0, "");
}

/// A page with many links, to see how much of it was read.
fn links(count: usize) -> Vec<u8> {
    let link = |n: usize| format!("<link rel=stylesheet href={}>", n * 7919 % 10_007);
    (0..count).map(link).collect::<String>().into_bytes()
}

#[test]
fn a_damaged_or_cut_page_shows_what_was_readable() {
    let packed = pack(&links(150));
    let whole = seen(&of_pieces(&sent(true), &packed, usize::MAX)).1;
    assert_eq!(whole.len(), 150);
    let mut read = Vec::new();
    for cut in (0..packed.len()).step_by(41) {
        let events = of_pieces(&sent(true), &packed[..cut], usize::MAX);
        assert_eq!(of_pieces(&sent(true), &packed[..cut], 3), events, "{cut}");
        let links = seen(&events).1;
        assert!(whole.starts_with(&links), "cut at {cut}");
        assert!(links.len() >= read.len(), "cut at {cut}");
        read = links;
    }
    assert!(read.len() > 100, "{}", read.len());
    let mut damaged_early = 0;
    for at in (0..packed.len()).step_by(37) {
        let mut damaged = packed.clone();
        damaged[at] ^= 0x55;
        let events = of_pieces(&sent(true), &damaged, usize::MAX);
        assert_eq!(of_pieces(&sent(true), &damaged, 3), events, "{at}");
        damaged_early += usize::from(seen(&events).1.len() < 150);
    }
    assert!(damaged_early > 0);
    // Not packed at all.
    let incomplete = Event::Notice(Notice::Incomplete);
    for bytes in [&b"<title>x</title>"[..], b"\x1f\x8b\x07"] {
        let events = of_pieces(&sent(true), bytes, 1);
        let expected = [incomplete.clone(), Event::Ready, Event::Complete];
        assert_eq!(events, expected);
    }
    // Nothing at all is an empty page.
    let events = of_pieces(&sent(true), b"", 1);
    assert_eq!(events, [Event::Ready, Event::Complete]);
}

#[test]
fn a_page_that_was_damaged_or_cut_on_its_way_says_so() {
    let incomplete = Event::Notice(Notice::Incomplete);
    let says_so = |bytes: &[u8], gzip: bool| {
        let events = of_pieces(&sent(gzip), bytes, 7);
        events.iter().filter(|event| **event == incomplete).count()
    };
    let packed = pack(b"<title>packed</title><p>Hello");
    assert_eq!(says_so(&packed, true), 0);
    assert_eq!(says_so(&[&packed[..], b"more"].concat(), true), 0);
    for cut in [1, 9, 15, packed.len() - 1] {
        assert_eq!(says_so(&packed[..cut], true), 1, "cut at {cut}");
    }
    let mut damaged = packed.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    assert_eq!(says_so(&damaged, true), 1);
    // Only packed contents say how long they are.
    assert_eq!(says_so(b"<title>x", false), 0);
    // One that is too large to read whole is not damaged.
    let large = pack(&page_of(16 * MIB + 1));
    assert_eq!(says_so(&large, true), 0);
}

/// A page of this size that ends with a link.
fn page_of(size: usize) -> Vec<u8> {
    const END: &[u8] = b"--><link rel=stylesheet href=end>";
    let mut page = b"<title>large</title><!--".to_vec();
    page.resize(size - END.len(), b'x');
    page.extend(END);
    page
}

#[test]
fn a_page_over_16_mib_shows_its_beginning() {
    let read = |size: usize, gzip: bool| {
        let page = page_of(size);
        let page = if gzip { pack(&page) } else { page };
        let events = of_pieces(&sent(gzip), &page, usize::MAX);
        let is_cut = events.contains(&Event::Notice(Notice::TooLarge));
        let (title, links) = seen(&events);
        assert_eq!(title, "large");
        (is_cut, links)
    };
    std::thread::scope(|scope| {
        for gzip in [true, false] {
            let whole = scope.spawn(move || read(16 * MIB, gzip));
            let cut = scope.spawn(move || read(16 * MIB + 1, gzip));
            assert_eq!(whole.join().unwrap(), (false, vec!["end".to_owned()]));
            assert_eq!(cut.join().unwrap(), (true, vec![]), "{gzip}");
        }
    });
}

/// A style sheet of this size with a declaration that the page's list of what it
/// ignored names.
fn sheet_of(size: usize, name: &str) -> Vec<u8> {
    let mut sheet = format!("p {{ {name}: 1 }}/*").into_bytes();
    sheet.resize(size - 2, b'x');
    sheet.extend(b"*/");
    sheet
}

/// Loads a page of this size with these style sheets, which arrive in this order or
/// backwards. Returns the names of those that were read, and of the missing ones.
fn with_sheets(
    size: usize,
    sheets: &[(Vec<u8>, bool)],
    backwards: bool,
) -> (Vec<String>, Vec<String>) {
    let mut html: String = (0..sheets.len())
        .map(|n| format!("<link rel=stylesheet href={n}>"))
        .collect();
    html.push_str(&" ".repeat(size - html.len()));
    with_files(html.as_bytes(), sheets, backwards)
}

/// The same for a page that links to them itself.
fn with_files(
    html: &[u8],
    sheets: &[(Vec<u8>, bool)],
    backwards: bool,
) -> (Vec<String>, Vec<String>) {
    let (page, _) = loaded(html, sheets, backwards);
    let missing = page.missing_files().iter();
    let missing = missing.map(|file| file.replace(ADDRESS, ""));
    (page.ignored(), missing.collect())
}

/// Loads such a page. Returns it and what it said besides which files it wants.
fn loaded(html: &[u8], sheets: &[(Vec<u8>, bool)], backwards: bool) -> (Page, Vec<Event>) {
    let mut page = Page::open(ADDRESS, sent(false), Fonts::default());
    page.add(html);
    page.end();
    let mut wanted = Vec::new();
    let mut said = Vec::new();
    loop {
        while page.work(Duration::from_secs(60)) {}
        while let Some(event) = page.next_event() {
            match event {
                Event::Wanted(file) => wanted.push(file),
                Event::Complete => return (page, said),
                event => said.push(event),
            }
        }
        if backwards {
            wanted.reverse();
        }
        for file in wanted.drain(..) {
            assert_eq!(file.kind, FileKind::StyleSheet);
            let n: usize = file.address.replace(ADDRESS, "").parse().unwrap();
            let (bytes, gzip) = &sheets[n];
            let sheet = Delivery::StyleSheet {
                address: file.address,
                sent: sent(*gzip),
                bytes: bytes.clone(),
            };
            assert!(page.deliver(file.file, sheet));
        }
    }
}

#[test]
fn a_page_says_why_a_style_sheet_at_its_top_is_of_no_use() {
    let whole = pack(&sheet_of(1000, "whole"));
    let sheets = [
        (whole.clone(), true),
        (whole[..whole.len() - 1].to_vec(), true),
        (sheet_of(1000, "plain"), true),
        (pack(&sheet_of(4 * MIB, "largest")), true),
        (pack(&sheet_of(4 * MIB + 1, "larger")), true),
        (sheet_of(4 * MIB + 1, "larger-plain"), false),
    ];
    let links = |numbers: std::ops::Range<usize>| -> String {
        let link = |n| format!("<link rel=stylesheet href={n}>");
        numbers.map(link).collect()
    };
    let html = links(0..6);
    let (_, said) = loaded(html.as_bytes(), &sheets, false);
    let problems: Vec<_> = said
        .iter()
        .filter_map(|event| match event {
            Event::StyleSheetMissing { file, problem } => Some((file.unwrap().0, *problem)),
            _ => None,
        })
        .collect();
    let expected = [
        (2, SheetProblem::Damaged),
        (3, SheetProblem::Damaged),
        (5, SheetProblem::TooLarge),
        (6, SheetProblem::TooLarge),
    ];
    assert_eq!(problems, expected);
    // Those further down are nothing to tell anyone of.
    let html = format!("<body><p>Text{}", links(0..6));
    let (_, said) = loaded(html.as_bytes(), &sheets, false);
    assert_eq!(said, [Event::Ready]);
}

#[test]
fn a_style_sheet_is_missing_when_it_is_damaged_cut_or_over_4_mib() {
    let whole = pack(&sheet_of(1000, "whole"));
    let cut = whole[..whole.len() - 1].to_vec();
    let mut wrong_sum = whole.clone();
    *wrong_sum.iter_mut().rev().nth(4).unwrap() ^= 1;
    let mut wrong_length = whole.clone();
    *wrong_length.last_mut().unwrap() ^= 1;
    let sheets = [
        (whole.clone(), true),
        (cut, true),
        (wrong_sum, true),
        (wrong_length, true),
        (sheet_of(1000, "plain"), true),
        (pack(&sheet_of(4 * MIB, "largest")), true),
        (pack(&sheet_of(4 * MIB + 1, "larger")), true),
        (sheet_of(4 * MIB, "largest-plain"), false),
        (sheet_of(4 * MIB + 1, "larger-plain"), false),
    ];
    let (read, missing) = with_sheets(1000, &sheets, false);
    let expected = [
        "property largest",
        "property largest-plain",
        "property whole",
    ];
    assert_eq!(read, expected);
    assert_eq!(missing, ["1", "2", "3", "4", "6", "8"]);
}

/// The page counts, and what counts of the style sheets is their order on the page.
#[test]
fn style_sheets_past_32_mib_with_the_page_are_missing() {
    let sheets = |last: usize| -> Vec<(Vec<u8>, bool)> {
        let sizes = [4 * MIB; 7].into_iter().chain([last, 100]);
        let sheet = |(n, size)| (pack(&sheet_of(size, &format!("p{n}"))), true);
        sizes.enumerate().map(sheet).collect()
    };
    let page = 1 << 19;
    let fits = 4 * MIB - page - 100;
    // Once one does not fit, none after it does, however small.
    let cases = [(fits, 0), (fits + 1, 1), (fits + 101, 2)];
    let cases = cases.map(|(last, missing)| (sheets(last), missing));
    std::thread::scope(|scope| {
        for (sheets, count) in &cases {
            for backwards in [false, true] {
                scope.spawn(move || {
                    let (read, missing) = with_sheets(page, sheets, backwards);
                    assert_eq!(missing, ["7", "8"][2 - count..], "{backwards}");
                    assert_eq!(read.len(), 9 - count);
                });
            }
        }
    });
}

/// Reading one takes as long every time, so every use counts.
#[test]
fn a_style_sheet_used_again_and_again_counts_every_time() {
    let sheet = [(pack(&sheet_of(4 * MIB, "large")), true)];
    let links = |count| "<link rel=stylesheet href=0>".repeat(count);
    let (read, missing) = with_files(links(7).as_bytes(), &sheet, false);
    assert_eq!((read.len(), missing.len()), (1, 0));
    let started = std::time::Instant::now();
    let (_, missing) = with_files(links(3000).as_bytes(), &sheet, false);
    assert_eq!(missing, ["0"]);
    assert!(started.elapsed() < Duration::from_secs(30));
}

/// A small file can unpack into a very large one: a thousand to one.
#[test]
fn style_sheets_that_grow_a_thousandfold_count_as_what_they_become() {
    let bomb = (pack(&sheet_of(4 * MIB, "bomb")), true);
    assert!(bomb.0.len() < 40_000);
    let sheets = vec![bomb; 256];
    let (_, missing) = with_sheets(10_000, &sheets, true);
    assert_eq!(missing.len(), 256 - 7);
}

#[test]
fn a_page_says_once_that_files_were_left_out_for_its_total() {
    let html: String = (0..8)
        .map(|n| format!("<link rel=stylesheet href={n}>"))
        .collect();
    // With the page itself, all of them are as much as they may be together, or a byte more.
    let said = |more: usize| {
        let mut sheets = vec![(pack(&sheet_of(4 * MIB, "large")), true); 7];
        let last = 4 * MIB - html.len() + more;
        sheets.push((pack(&sheet_of(last, "last")), true));
        loaded(html.as_bytes(), &sheets, false).1
    };
    assert_eq!(said(0), [Event::Ready]);
    let left_out = Event::Notice(Notice::FilesLeftOut);
    assert_eq!(said(1), [left_out, Event::Ready]);
}
