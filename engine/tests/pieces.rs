//! Pages that arrive in pieces: whatever the pieces and however short each piece of
//! loading work is, a page ends exactly as when it was handed over whole.

mod shipped;

use own_engine::{
    Delivery, Drawn, Event, FileId, FileKind, Fonts, Hit, Input, Notice, Page, PageFile, Picture,
    Resources, Sent, Viewport, Wanted,
};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

const SCREEN: Viewport = Viewport {
    width: 500,
    height: 400,
    scale: 1.25,
};

/// The smallest piece of work there is.
const LEAST: Duration = Duration::ZERO;
const MUCH: Duration = Duration::from_secs(3600);

fn fonts() -> Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name| std::fs::read(folder.join(name)).unwrap();
    FONTS
        .get_or_init(|| Fonts::new(Fonts::NAMES.map(read)))
        .clone()
}

/// Numbers that look random and are the same on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, most: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % most as u64) as usize
    }
}

/// How a page is handed over.
#[derive(Clone, Copy, Debug)]
struct Way {
    /// The most bytes in a piece; each has one to that many.
    most: usize,
    /// How long each piece of work may take.
    work: Duration,
    /// Its files arrive last to first, and only once nothing else is to do.
    files_late: bool,
}

/// All that can be seen of a page.
#[derive(Debug, PartialEq)]
struct Seen {
    events: Vec<Event>,
    ignored: Vec<String>,
    missing: Vec<String>,
    hits: Vec<Option<Hit>>,
    drawn: Vec<Option<Drawn>>,
    pixels: Vec<Vec<u8>>,
}

fn see(page: &mut Page, before: Vec<Event>) -> Seen {
    let mut seen = Seen {
        events: before,
        ignored: page.ignored(),
        missing: page.missing_files().to_vec(),
        hits: Vec::new(),
        drawn: Vec::new(),
        pixels: Vec::new(),
    };
    for down in [0.0, 170.0, 1e9] {
        page.input(Input::Wheel { y: down });
        let mut picture = Picture::new(SCREEN.width, SCREEN.height).unwrap();
        seen.drawn.push(page.draw(&mut picture));
        seen.pixels.push(picture.pixels().to_vec());
        for (x, y) in [(20.0, 20.0), (150.0, 90.0), (300.0, 260.0)] {
            seen.hits.push(page.lookup(x, y));
        }
    }
    seen.events.extend(std::iter::from_fn(|| page.next_event()));
    seen
}

fn answer(wanted: &Wanted, files: &Resources) -> Delivery {
    let of_kind = match wanted.kind {
        FileKind::StyleSheet => &files.style_sheets,
        FileKind::Picture => &files.images,
    };
    let Some(file) = of_kind.iter().find(|file| file.address == wanted.address) else {
        return Delivery::Missing;
    };
    match wanted.kind {
        FileKind::StyleSheet => Delivery::StyleSheet {
            address: file.address.clone(),
            sent: Sent::default(),
            bytes: file.bytes.clone(),
        },
        FileKind::Picture => Delivery::Picture(file.bytes.clone()),
    }
}

/// Opens a page in pieces and says what is seen of it at its end.
fn in_pieces(html: &[u8], address: &str, files: &Resources, way: Way) -> Seen {
    let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ html.len() as u64);
    let mut page = Page::open(address, Sent::default(), files.fonts.clone());
    assert!(page.set_viewport(SCREEN));
    let mut rest = html;
    let mut ended = false;
    let (mut events, mut wanted) = (Vec::new(), Vec::new());
    let (mut asked, mut ready, mut complete) = (0, false, false);
    while !complete {
        let more = page.work(way.work);
        while let Some(event) = page.next_event() {
            match event {
                Event::Wanted(file) => {
                    asked += 1;
                    assert!(!complete, "a file is wanted before the page is complete");
                    assert_eq!(file.file, FileId(asked), "files are numbered in order");
                    wanted.push(file);
                }
                Event::Ready => {
                    assert!(ended && !ready, "ready once, and not before the end");
                    ready = true;
                }
                Event::Complete => {
                    assert!(ready && ended && wanted.is_empty());
                    complete = true;
                }
                event => events.push(event),
            }
        }
        if !ready {
            // There is nothing to show yet, and nothing goes wrong for trying.
            let mut picture = Picture::new(SCREEN.width, SCREEN.height).unwrap();
            assert_eq!(page.draw(&mut picture), None);
            assert_eq!(page.lookup(1.0, 1.0), None);
        }
        let idle = !more && rest.is_empty() && ended;
        if !wanted.is_empty() && (idle || !way.files_late) {
            let file = wanted.pop().unwrap();
            assert!(page.deliver(file.file, answer(&file, files)));
            assert!(!page.deliver(file.file, Delivery::Missing), "answered once");
        } else if !rest.is_empty() {
            let (piece, after) = rest.split_at((1 + random.below(way.most)).min(rest.len()));
            page.add(piece);
            rest = after;
        } else if !ended {
            page.end();
            ended = true;
        } else {
            assert!(more || complete, "the page waits for nothing");
        }
    }
    assert!(!page.work(MUCH));
    see(&mut page, events)
}

fn whole(html: &[u8], address: &str, files: &Resources) -> Seen {
    let mut page = Page::load(html, address, files.clone());
    assert!(page.set_viewport(SCREEN));
    see(&mut page, Vec::new())
}

fn assert_same(name: &str, html: &[u8], address: &str, files: &Resources, ways: &[Way]) {
    let expected = whole(html, address, files);
    for &way in ways {
        let seen = in_pieces(html, address, files, way);
        for (a, b) in seen.pixels.iter().zip(&expected.pixels) {
            assert!(a == b, "{name}, {way:?}: another picture");
        }
        // All but the pixels, which would fill the screen when they differ.
        let rest = |seen: &Seen| {
            let Seen {
                events,
                ignored,
                missing,
                hits,
                drawn,
                pixels: _,
            } = seen;
            format!("{events:?}\n{ignored:?}\n{missing:?}\n{hits:?}\n{drawn:?}")
        };
        assert_eq!(rest(&seen), rest(&expected), "{name}, {way:?}");
    }
}

const BYTE_BY_BYTE: Way = Way {
    most: 1,
    work: LEAST,
    files_late: true,
};
const SMALL: Way = Way {
    most: 700,
    work: LEAST,
    files_late: false,
};
const LARGE: Way = Way {
    most: 64 * 1024,
    work: MUCH,
    files_late: true,
};

#[test]
fn every_test_page_ends_the_same_in_pieces() {
    let files = Resources {
        fonts: fonts(),
        style_sheets: shipped::files("css"),
        images: shipped::pictures(),
    };
    for page in shipped::files("html") {
        let name = shipped::name(&page);
        let address = format!("rust-browser:test/{name}");
        let ways = [BYTE_BY_BYTE, SMALL, LARGE];
        // The Long page a byte at a time says no more than the others and takes
        // most of the time.
        let ways = if name == "long" {
            &ways[1..]
        } else {
            &ways[..]
        };
        assert_same(name, &page.bytes, &address, &files, ways);
    }
}

/// A page made of parts that pieces could cut in a bad place.
fn generated(seed: u64) -> (String, Resources) {
    const PARTS: [&str; 34] = [
        "<p>caf\u{e9} \u{1F600} \u{4e2d}\u{6587}</p>",
        "<p>a&notin;b &amp; c&not d &CounterClockwiseContourIntegral; &#x1F600; &#65",
        "\r\n\r<pre>\r\n one\r\n\rtwo\r</pre>",
        "<!-- a comment -- with > dashes --!><!DOCTYPE html>",
        "<table><tr><td>one<td>two<p>three</table>",
        "<b><i>over</b>lap</i>",
        "<svg><![CDATA[ x ]]><g/></svg>",
        "<![CDATA[ not here ]]>",
        "<link rel=stylesheet href=a.css>",
        "<link rel=stylesheet href=b.css media=print>",
        "<link rel=stylesheet href=gone.css>",
        "<link rel=stylesheet href='deep/c.css'>",
        "<style>@import 'a.css'; @import url(deep/c.css) screen; p { margin: 3px }</style>",
        "<style>@media screen { .x { color: green } @media print { p { color: red } } } p{}</style>",
        "<style>p { background: url(red.png) } div { color: } nonsense",
        "</style>",
        "<img src=red.png><img src=red.png width=30>",
        "<img src=gone.png alt='not here'><img src=damaged.png>",
        "<div style='background: url(other.png); width: 40px; height: 9px'></div>",
        "<div style='float: left; width: 60px'>float</div>",
        "<div style='position: absolute; right: 0; top: 30px'>out <b>of</b> the flow</div>",
        "<div style='display: inline-block; border: 1px solid'>block <i>in</i> line</div>",
        "<ol reversed><li>one<li>two<ul><li>three</ul></ol>",
        "<select><option>one<option selected>two</select><input value=text>",
        "<title>A title</title>",
        "<base href='deep/'>",
        "<template><link rel=stylesheet href=never.css><p>x</template>",
        "<script>if (a < b) document.write('<p>')</script>",
        "<textarea>\r\n<b>text</b></textarea>",
        "<details><summary>More</summary>Inside</details>",
        "<div class=x>words and words and words and words and words</div>",
        "<q>quoted</q> <a href='x?y#z'>a link</a>",
        "<h1>Heading</h1><hr>",
        "text\0with\u{0}odd <characters",
    ];
    let mut random = Random(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
    let mut html = String::new();
    for _ in 0..6 + random.below(20) {
        html += PARTS[random.below(PARTS.len())];
    }
    let file = |address: &str, bytes: &[u8]| PageFile {
        address: format!("https://a.example/{address}"),
        bytes: bytes.to_vec(),
    };
    let sheet = |address, text: &str| file(address, text.as_bytes());
    let red = shipped::files("png");
    let picture = |at: usize| &*red[at % red.len()].bytes;
    let files = Resources {
        fonts: fonts(),
        style_sheets: vec![
            sheet(
                "a.css",
                "\u{feff}@import 'b.css'; .x { color: blue; margin: 1em }",
            ),
            sheet(
                "b.css",
                "@charset 'utf-8'; @import 'a.css'; b { background: url(red.png) }",
            ),
            sheet(
                "deep/c.css",
                "@import '../gone.css'; @import 'd.css'; p { color: teal } <!-- ",
            ),
            sheet(
                "deep/d.css",
                "p::before { content: counter(x) 'd'; } @import 'never.css';",
            ),
        ],
        images: vec![
            file("red.png", picture(0)),
            file("other.png", picture(1)),
            file("deep/red.png", picture(2)),
            file("damaged.png", b"not a picture"),
        ],
    };
    (html, files)
}

#[test]
fn generated_pages_end_the_same_in_pieces() {
    let pages = if cfg!(debug_assertions) { 60 } else { 400 };
    for seed in 1..=pages {
        let (html, files) = generated(seed);
        let ways = [BYTE_BY_BYTE, SMALL, LARGE];
        let address = "https://a.example/page.html";
        assert_same(
            &format!("page {seed}: {html}"),
            html.as_bytes(),
            address,
            &files,
            &ways,
        );
    }
}

#[test]
fn characters_cut_in_two_are_read_as_if_they_were_whole() {
    // A byte order mark, a broken character in the middle and one at the end.
    let page = b"\xEF\xBB\xBF<title>\xF0\x9F\x98\x80 \xE2\x82 \xFF\r\n\xC3\xA9</title>\xE2\x82";
    let files = Resources::default();
    let seen = in_pieces(page, "", &files, BYTE_BY_BYTE);
    let title = "\u{1F600} \u{FFFD} \u{FFFD} \u{e9}";
    assert_eq!(seen.events[0], Event::Title(title.into()));
    assert_same("cut characters", page, "", &files, &[BYTE_BY_BYTE, SMALL]);
}

/// Works until there is nothing to do, and gives what the page reported.
fn idle(page: &mut Page) -> Vec<Event> {
    while page.work(LEAST) {}
    std::iter::from_fn(|| page.next_event()).collect()
}

fn wanted(number: u32, kind: FileKind, address: &str) -> Event {
    Event::Wanted(Wanted {
        file: FileId(number),
        kind,
        address: address.into(),
    })
}

fn style_sheet(address: &str, text: &str) -> Delivery {
    Delivery::StyleSheet {
        address: address.into(),
        sent: Sent::default(),
        bytes: text.into(),
    }
}

#[test]
fn a_page_asks_for_a_style_sheet_before_it_has_all_arrived() {
    let sent = encoded(Some("utf-8"));
    let mut page = Page::open("https://a.example/x/y", sent, Fonts::default());
    page.add(b"<link rel=stylesheet href=a.css><p>text that goes on and on, longer than any look ahead of a reader");
    let sheet = wanted(1, FileKind::StyleSheet, "https://a.example/x/a.css");
    assert_eq!(idle(&mut page), [sheet]);
    page.end();
    assert_eq!(idle(&mut page), [], "it waits for the style sheet");

    // The file came from somewhere else, and that is what its addresses start from.
    let text = "@import 'b.css'; p { background: url(p.png) }";
    assert!(page.deliver(FileId(1), style_sheet("https://b.example/css/a.css", text)));
    let import = wanted(2, FileKind::StyleSheet, "https://b.example/css/b.css");
    assert_eq!(idle(&mut page), [import]);
    assert!(page.deliver(FileId(2), Delivery::Missing));
    let picture = wanted(3, FileKind::Picture, "https://b.example/css/p.png");
    assert_eq!(idle(&mut page), [Event::Ready, picture]);
    assert!(page.deliver(FileId(3), Delivery::Missing));
    assert_eq!(idle(&mut page), [Event::Complete]);
    assert_eq!(
        page.missing_files(),
        ["https://b.example/css/b.css", "https://b.example/css/p.png"]
    );
}

#[test]
fn first_show_waits_only_for_head_stylesheets_when_text_has_arrived() {
    let mut head = Page::open("https://a.example/", Sent::default(), Fonts::default());
    head.set_viewport(SCREEN);
    head.add(b"<head><link rel=stylesheet href=head.css></head><p>text");
    head.end();
    let sheet = wanted(1, FileKind::StyleSheet, "https://a.example/head.css");
    assert_eq!(idle(&mut head), [sheet]);
    assert_eq!(
        head.draw(&mut Picture::new(SCREEN.width, SCREEN.height).unwrap()),
        None
    );
    assert!(head.deliver(FileId(1), Delivery::Missing));
    assert_eq!(idle(&mut head), [Event::Ready, Event::Complete]);

    let mut late = Page::open("https://a.example/", Sent::default(), Fonts::default());
    late.set_viewport(SCREEN);
    late.add(b"<p>text</p><link rel=stylesheet href=late.css>");
    late.end();
    let sheet = wanted(1, FileKind::StyleSheet, "https://a.example/late.css");
    assert_eq!(idle(&mut late), [sheet, Event::Ready]);
    assert!(late.deliver(FileId(1), Delivery::Missing));
    assert_eq!(idle(&mut late), [Event::Complete]);
}

#[test]
fn a_print_only_head_stylesheet_does_not_hold_first_show() {
    let mut page = Page::open("https://a.example/", Sent::default(), Fonts::default());
    page.set_viewport(SCREEN);
    page.add(b"<head><link rel=stylesheet media=print href=print.css></head><p>text");
    page.end();
    assert_eq!(idle(&mut page), [Event::Ready, Event::Complete]);
}

#[test]
fn a_delivered_head_stylesheet_is_applied_before_first_show() {
    let mut page = Page::open("https://a.example/", Sent::default(), Fonts::default());
    page.set_viewport(SCREEN);
    page.add(b"<head><link rel=stylesheet href=head.css></head><p id=text>text");
    page.end();
    assert_eq!(
        idle(&mut page),
        [wanted(
            1,
            FileKind::StyleSheet,
            "https://a.example/head.css"
        )]
    );
    assert!(page.deliver(
        FileId(1),
        style_sheet("https://a.example/head.css", "p { color: red }")
    ));
    assert_eq!(idle(&mut page), [Event::Ready, Event::Complete]);
}

#[test]
fn a_page_without_text_waits_for_a_picture_or_loading_to_end() {
    let mut missing = Page::open("https://a.example/", Sent::default(), Fonts::default());
    missing.set_viewport(SCREEN);
    missing.add(b"<img src=missing.png>");
    missing.end();
    let picture = wanted(1, FileKind::Picture, "https://a.example/missing.png");
    assert_eq!(idle(&mut missing), [picture]);
    assert!(missing.deliver(FileId(1), Delivery::Missing));
    assert_eq!(idle(&mut missing), [Event::Ready, Event::Complete]);

    let mut lazy = Page::open("https://a.example/", Sent::default(), Fonts::default());
    lazy.set_viewport(SCREEN);
    lazy.add(b"<img loading=lazy src=lazy.png>");
    lazy.end();
    assert_eq!(
        idle(&mut lazy),
        [wanted(1, FileKind::Picture, "https://a.example/lazy.png")]
    );
}

#[test]
fn a_file_nobody_asked_for_or_of_the_other_kind_changes_nothing() {
    let mut page = Page::open("https://a.example/", Sent::default(), Fonts::default());
    page.add(b"<img src=a.png>");
    page.end();
    let picture = wanted(1, FileKind::Picture, "https://a.example/a.png");
    assert_eq!(idle(&mut page), [picture]);
    assert!(!page.deliver(FileId(2), Delivery::Missing));
    assert!(!page.deliver(FileId(0), Delivery::Missing));
    assert!(!page.deliver(FileId(1), style_sheet("https://a.example/a.png", "")));
    assert_eq!(idle(&mut page), []);
    assert!(page.deliver(FileId(1), Delivery::Missing));
    assert_eq!(idle(&mut page), [Event::Ready, Event::Complete]);
}

#[test]
fn contents_after_the_end_are_not_read() {
    let mut page = Page::open("https://a.example/", Sent::default(), Fonts::default());
    page.add(b"<title>one</title>");
    page.end();
    page.add(b"<link rel=stylesheet href=a.css>");
    let title = Event::Title("one".into());
    assert_eq!(idle(&mut page), [title, Event::Ready, Event::Complete]);
}

#[test]
fn a_page_that_is_too_large_still_ends() {
    let mut page = Page::open("https://a.example/", Sent::default(), Fonts::default());
    page.add("<p>x".repeat(1_000_001).as_bytes());
    assert_eq!(idle_quickly(&mut page), []);
    page.end();
    assert_eq!(
        idle_quickly(&mut page),
        [
            Event::Notice(Notice::TooLarge),
            Event::Ready,
            Event::Complete
        ]
    );
}

/// Its two reasons are found in different stages, with other work in between.
#[test]
fn a_page_that_is_too_large_twice_over_says_so_once() {
    let mut page = Page::open("https://a.example/", Sent::default(), fonts());
    page.add("<p>x".repeat(1_000_001).as_bytes());
    page.end();
    let mut events = Vec::new();
    while page.work(Duration::from_millis(8)) {
        events.extend(std::iter::from_fn(|| page.next_event()));
    }
    events.extend(std::iter::from_fn(|| page.next_event()));
    let too_large = Event::Notice(Notice::TooLarge);
    assert_eq!(events, [too_large, Event::Ready, Event::Complete]);
}

/// Naming files early must not use up what the page may have, or which of them count
/// would depend on which arrived first.
#[test]
fn a_page_with_too_many_files_ends_the_same_however_they_arrive() {
    let imports = |name: &str| -> String {
        let import = |n| format!("@import '{name}{n}.css';");
        (0..4090).map(import).collect()
    };
    let sheet = |name: &str, text: String| PageFile {
        address: format!("https://a.example/{name}"),
        bytes: text.into_bytes(),
    };
    let mut files = Resources {
        fonts: fonts(),
        style_sheets: vec![
            sheet("a.css", imports("a")),
            sheet("b.css", imports("b")),
            sheet("a500.css", "p { color: red }".into()),
            sheet("b500.css", "p { font-size: 40px }".into()),
            sheet("last.css", "p { margin: 30px }".into()),
        ],
        images: Vec::new(),
    };
    let ways = [SMALL, BYTE_BY_BYTE];
    let page = |links: &str, rest: &str| format!("{links}<p>text</p>{rest}").into_bytes();
    let link = |name: &str| format!("<link rel=stylesheet href={name}>");
    let address = "https://a.example/";
    let html = page(&(link("a.css") + &link("b.css")), "");
    assert_same("imports", &html, address, &files, &ways);
    // One that comes after too many others to be asked for early still counts.
    let with_it = in_pieces(&html, address, &files, SMALL).pixels;
    files.style_sheets.remove(2);
    assert!(in_pieces(&html, address, &files, SMALL).pixels != with_it);

    // More than a page may have of either kind.
    let links: String = (0..1100).map(|n| link(&format!("{n}.css"))).collect();
    let images: String = (0..2100).map(|n| format!("<img src={n}.png>")).collect();
    let html = page(&(links + &link("last.css")), &images);
    assert_same("links and pictures", &html, address, &files, &ways[..1]);
    let missing = whole(&html, address, &files).missing;
    assert_eq!(
        missing.len(),
        1100 + 1 + 2100,
        "the last sheet is one too many"
    );
}

fn idle_quickly(page: &mut Page) -> Vec<Event> {
    while page.work(MUCH) {}
    std::iter::from_fn(|| page.next_event()).collect()
}

/// What a server declares that says only this encoding.
fn encoded(encoding: Option<&str>) -> Sent {
    Sent {
        encoding: encoding.map(str::to_owned),
        gzip: false,
    }
}

#[test]
fn an_encoding_that_is_not_read_is_named() {
    for (encoding, ignored) in [
        (None, &[][..]),
        (Some("UTF-8"), &[]),
        (Some("utf8"), &[]),
        (Some("windows-1252"), &[]),
        (Some("windows"), &["encoding windows".to_owned()]),
    ] {
        let mut page = Page::open("https://a.example/", encoded(encoding), Fonts::default());
        page.end();
        idle(&mut page);
        assert_eq!(page.ignored(), ignored);
    }
}

/// The list of what was ignored has an end, so what comes first counts.
#[test]
fn encodings_of_style_sheets_are_named_in_the_order_of_the_page() {
    let ignored = |last_first: bool| {
        let mut page = Page::open("https://a.example/", Sent::default(), Fonts::default());
        let link = |n| format!("<link rel=stylesheet href={n}.css>");
        page.add((0..250).map(link).collect::<String>().as_bytes());
        page.end();
        let mut wanted = Vec::new();
        loop {
            idle(&mut page).into_iter().for_each(|event| match event {
                Event::Wanted(file) => wanted.push(file),
                other => assert!(matches!(other, Event::Ready | Event::Complete)),
            });
            if wanted.is_empty() {
                return page.ignored();
            }
            let at = if last_first { wanted.len() - 1 } else { 0 };
            let file = wanted.remove(at);
            let encoding = file.address.replace(['/', ':'], "");
            let sheet = Delivery::StyleSheet {
                address: file.address,
                sent: encoded(Some(&encoding)),
                bytes: Vec::new(),
            };
            assert!(page.deliver(file.file, sheet));
        }
    };
    assert_eq!(ignored(false), ignored(true));
}

/// How many of the smallest pieces of work a page takes that has all its contents.
fn pieces(html: &str) -> usize {
    let mut page = Page::open("https://a.example/", Sent::default(), fonts());
    assert!(page.set_viewport(SCREEN));
    page.add(html.as_bytes());
    page.end();
    let mut pieces = 1;
    while page.work(LEAST) {
        pieces += 1;
    }
    let events: Vec<Event> = std::iter::from_fn(|| page.next_event()).collect();
    assert_eq!(events, [Event::Ready, Event::Complete]);
    pieces
}

/// A page process answers between two pieces, so none may grow with the page: twice the
/// page takes about twice the pieces, in every stage. The numbers are what each kind of
/// page takes at least; one falls when a stage does its work in one go.
/// The encoding of such a page is known only at its end, and then all of it is there. It
/// is gone through twice, and neither time in one go.
#[test]
fn a_page_whose_encoding_is_found_late_is_read_in_pieces_too() {
    let comment = format!("<body><!--{}-->", "a".repeat(1 << 20));
    // 16 KiB at a time.
    let each_time = (1 << 20) / (16 * 1024);
    let pieces = pieces(&comment);
    assert!(pieces >= 2 * each_time, "{pieces}");
}

#[test]
fn every_stage_of_loading_is_cut_into_pieces() {
    const MANY: usize = 1000;
    let grows = |make: &dyn Fn(usize) -> String| pieces(&make(2 * MANY)) - pieces(&make(MANY));
    let paragraphs = |n: usize| "<p>x</p>".repeat(n);
    let float = |n| format!("<div style='float: left'>{}</div>", paragraphs(n));
    let out = |n| format!("<div style='position: absolute'>{}</div>", paragraphs(n));
    let boxes = |n: usize| "<i style='position: fixed'></i>".repeat(n);
    let rules = |n| format!("<style>{}</style>", "p{top:0}".repeat(n));
    let block = |n| format!("<style>@media all{{{}}}</style>", "p{top:0}".repeat(n));
    let expected: [(&str, usize, usize); 6] = [
        ("paragraphs", grows(&paragraphs), 16),
        ("paragraphs in a float", grows(&float), 17),
        ("paragraphs out of the flow", grows(&out), 17),
        ("boxes out of the flow", grows(&boxes), 11),
        ("rules", grows(&rules), 6),
        ("rules in a block", grows(&block), 7),
    ];
    for (page, more, each) in expected {
        assert!(more >= each * MANY, "{page}: {more} more pieces");
    }
}
