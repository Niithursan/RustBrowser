//! What a page shows and where it stands while it still loads: when it first shows, what
//! late files do to it, and that the person's place in it stays.

use own_engine::{
    Delivery, Drawn, Event, FileId, Fonts, Input, Notice, Page, Picture, Resources, Sent,
    SheetProblem, Viewport,
};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const SCREEN: Viewport = Viewport {
    width: 300,
    height: 200,
    scale: 1.0,
    scrollbar: 0,
};
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 128, 0];

fn fonts() -> Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name| std::fs::read(folder.join(name)).unwrap();
    FONTS
        .get_or_init(|| Fonts::new(Fonts::NAMES.map(read)))
        .clone()
}

/// A page is only guessed to be in UTF-8 once enough of it is there.
fn utf_8() -> Sent {
    Sent {
        encoding: Some("utf-8".to_owned()),
        gzip: false,
    }
}

/// A page that is loading, with everything it reported so far.
struct Tab {
    page: Page,
    events: Vec<Event>,
}

impl Tab {
    fn open(address: &str) -> Tab {
        let mut page = Page::open(address, utf_8(), fonts());
        assert!(page.set_viewport(SCREEN));
        let events = Vec::new();
        Tab { page, events }
    }

    /// Opens a page of which this has arrived, and has it do what there is to do.
    fn with(html: &str) -> Tab {
        let mut tab = Tab::open("https://a.example/");
        tab.add(html);
        tab
    }

    /// More of the page arrives, up to the middle of the space after it: its last bytes
    /// are only read when others follow.
    fn add(&mut self, html: &str) {
        self.page.add(html.as_bytes());
        self.page.add(&[b' '; 64]);
        self.settle();
    }

    fn end(&mut self) {
        self.page.end();
        self.settle();
    }

    /// Works until nothing more happens before something arrives, with the short breaks
    /// that a page takes, but without waiting out the limit on its first show.
    fn settle(&mut self) {
        self.settle_within(Duration::from_secs(1));
    }

    /// The same with breaks of up to this long.
    fn settle_within(&mut self, longest: Duration) {
        loop {
            let more = self.page.work(Duration::from_millis(8));
            self.events
                .extend(std::iter::from_fn(|| self.page.next_event()));
            if !more {
                match self.page.resumes_in() {
                    Some(wait) if wait <= longest => std::thread::sleep(wait),
                    _ => return,
                }
            }
        }
    }

    fn has(&self, event: &Event) -> bool {
        self.events.contains(event)
    }

    /// The file wanted whose address ends like this.
    fn file(&self, name: &str) -> Option<FileId> {
        self.events.iter().find_map(|event| match event {
            Event::Wanted(wanted) if wanted.address.ends_with(name) => Some(wanted.file),
            _ => None,
        })
    }

    fn deliver(&mut self, name: &str, delivery: Delivery) {
        let file = self
            .file(name)
            .unwrap_or_else(|| panic!("{name} not wanted"));
        assert!(self.page.deliver(file, delivery));
        self.settle();
    }

    fn style_sheet(&mut self, name: &str, text: &str) {
        let address = format!("https://a.example/{name}");
        let sent = Sent::default();
        let bytes = text.into();
        self.deliver(
            name,
            Delivery::StyleSheet {
                address,
                sent,
                bytes,
            },
        );
    }

    fn picture(&mut self, name: &str, (width, height): (u32, u32), color: [u8; 3]) {
        self.deliver(name, Delivery::Picture(png(width, height, color)));
    }

    fn missing(&mut self, name: &str) {
        self.deliver(name, Delivery::Missing);
    }

    /// What it draws now, if it shows.
    fn draw(&mut self) -> Option<Picture> {
        let mut picture = Picture::new(SCREEN.width, SCREEN.height).unwrap();
        let drawn = self.page.draw(&mut picture)?;
        assert_eq!(drawn, Drawn::Complete);
        Some(picture)
    }

    /// The rows of the page area that have a pixel of this colour: the first, and the one
    /// after the last.
    fn rows(&mut self, color: [u8; 3]) -> Option<(usize, usize)> {
        let picture = self.draw().expect("the page shows");
        let rows = picture.pixels().chunks(SCREEN.width as usize * 4);
        let has = |row: &[u8]| row.chunks(4).any(|pixel| pixel[..3] == color);
        let found: Vec<usize> = rows
            .enumerate()
            .filter(|(_, r)| has(r))
            .map(|(y, _)| y)
            .collect();
        Some((*found.first()?, found.last()? + 1))
    }
}

/// A PNG file in one colour.
fn png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&color.repeat((width * height) as usize))
        .unwrap();
    writer.finish().unwrap();
    file
}

/// A block in one colour.
fn block(color: &str, height: u32) -> String {
    format!("<div style='background: {color}; height: {height}px'></div>")
}

#[test]
fn a_page_shows_and_scrolls_while_late_files_are_on_their_way() {
    let mut tab = Tab::with(
        "<head><link rel=stylesheet href=top.css></head><body style='margin: 0'><p>text</p>",
    );
    assert!(
        !tab.has(&Event::Ready),
        "the style sheet at the top is not here"
    );
    assert!(tab.draw().is_none());
    tab.style_sheet("top.css", "p { margin: 0; height: 20px; background: red }");
    assert!(tab.has(&Event::Ready));
    assert_eq!(tab.rows(RED), Some((0, 20)));

    let rest = format!(
        "<link rel=stylesheet href=late.css><img src=late.png style=display:block>{}",
        block("green", 900)
    );
    tab.add(&rest);
    tab.end();
    assert!(!tab.has(&Event::Complete));
    assert_eq!(tab.rows(GREEN).map(|(from, _)| from), Some(20));
    assert_ne!(tab.page.input(Input::Wheel { x: 0.0, y: 50.0 }), []);
    assert_eq!(tab.rows(RED), None);

    tab.style_sheet("late.css", "div { background: blue !important }");
    assert_eq!(tab.rows([0, 0, 255]), Some((0, 200)));
    tab.missing("late.png");
    assert_eq!(tab.events.last(), Some(&Event::Complete));
}

/// What there is to read at the top of the page area.
fn at_top(tab: &mut Tab) -> String {
    let hit = tab.page.lookup(1.0, 1.0);
    format!("{hit:?}")
}

const TOP: &str = "<head><link rel=stylesheet href=top.css></head><body style='margin: 0'>";

#[test]
fn every_style_sheet_of_the_head_that_counts_holds_the_first_show() {
    let mut tab = Tab::with(
        "<head><link rel=stylesheet href=print.css media=print>\
         <link rel='alternate stylesheet' title=x href=other.css>\
         <link rel=stylesheet href=a.css><style>@import 'b.css';</style></head>\
         <body><p>text</p><link rel=stylesheet href=late.css>",
    );
    tab.style_sheet("/a.css", "@import 'deep/c.css'; p { color: red }");
    assert!(!tab.has(&Event::Ready));
    tab.missing("deep/c.css");
    assert!(!tab.has(&Event::Ready));
    tab.style_sheet("/b.css", "");
    assert!(tab.has(&Event::Ready), "the others do not count");
    assert!(!tab.has(&Event::Complete));
}

#[test]
fn the_first_show_waits_three_seconds_at_the_most() {
    let mut tab = Tab::with(&format!("{TOP}<p>text</p>{}", block("green", 50)));
    assert!(!tab.has(&Event::Ready));
    let wait = tab.page.resumes_in().unwrap();
    assert!(wait > Duration::from_secs(1) && wait <= Duration::from_secs(3));
    tab.settle_within(Duration::from_secs(3));
    assert!(tab.has(&Event::Ready));
    assert!(tab.rows(GREEN).is_some());
    // It applies when it comes after all.
    tab.style_sheet("top.css", "div { background: red !important }");
    assert_eq!(tab.rows(GREEN), None);
    assert!(tab.rows(RED).is_some());
}

#[test]
fn a_page_without_text_shows_with_its_first_picture_or_at_the_end() {
    let html = "<body style='margin: 0'><img src=a.png><img src=b.png>";
    let mut tab = Tab::with(html);
    tab.end();
    assert!(!tab.has(&Event::Ready));
    tab.picture("b.png", (20, 10), RED);
    assert!(tab.has(&Event::Ready) && !tab.has(&Event::Complete));
    assert!(tab.rows(RED).is_some());

    let mut tab = Tab::with(html);
    tab.end();
    tab.missing("a.png");
    assert!(!tab.has(&Event::Ready));
    tab.missing("b.png");
    assert!(tab.has(&Event::Ready) && tab.has(&Event::Complete));
}

/// Stop goes back to the page before if there is none.
#[test]
fn a_page_says_whether_any_text_of_it_has_arrived() {
    for (html, has_text) in [
        ("", false),
        (
            "<title>Title</title><style>p { color: red }</style><p> </p>",
            false,
        ),
        ("<p>Words", true),
        (
            "<ul><li></li></ul><p style='display: none'>Words</p>",
            false,
        ),
        ("<p style='visibility: hidden'>Words</p>", false),
        ("<div style='display: flex'>Words</div>", true),
        ("<table><td>Words</table>", true),
        ("<input type=submit value=Send>", true),
        ("<img src=a.png alt=Words>", false),
    ] {
        let mut tab = Tab::with(html);
        assert!(!tab.page.has_text() || tab.has(&Event::Ready), "{html}");
        tab.end();
        if html.contains("a.png") {
            tab.missing("a.png");
        }
        assert!(tab.has(&Event::Ready));
        assert_eq!(tab.page.has_text(), has_text, "{html}");
    }
    let mut unseen = Page::open("https://a.example/", utf_8(), fonts());
    unseen.add(b"<p>Words");
    unseen.end();
    while unseen.work(Duration::from_millis(8)) {}
    assert!(unseen.has_text());
}

#[test]
fn a_large_page_says_that_it_needs_room_before_it_shows() {
    let sheet = "<link rel=stylesheet href=a.css>";
    let mut tab = Tab::with(&(sheet.to_owned() + &paragraphs(1000)));
    tab.end();
    assert!(!tab.page.needs_room());
    let tab = Tab::with(&(sheet.to_owned() + &"<b></b>".repeat(210_000)));
    assert!(tab.page.needs_room() && !tab.has(&Event::Ready));
}

#[test]
fn a_picture_keeps_its_space_only_if_the_page_states_its_size() {
    let mut tab = Tab::with(&format!(
        "<body style='margin: 0'><style>img {{ display: block }}</style>\
         <img src=stated.png width=40 height=30 alt=stated>\
         <img src=styled.png style='width: 40px; height: 20px' alt=styled>\
         <img src=open.png alt=open>{}<p>text</p>",
        block("green", 10)
    ));
    tab.end();
    assert_eq!(tab.rows(GREEN), Some((50, 60)));
    // Neither a frame nor what it shows instead: these are only for one that failed.
    let picture = tab.draw().unwrap();
    let above = &picture.pixels()[..50 * SCREEN.width as usize * 4];
    assert!(above.iter().all(|&byte| byte == 255));

    tab.picture("open.png", (40, 60), RED);
    assert_eq!(tab.rows(RED), Some((50, 110)));
    assert_eq!(tab.rows(GREEN), Some((110, 120)));
    tab.picture("stated.png", (4, 3), RED);
    assert_eq!(tab.rows(GREEN), Some((110, 120)));
    tab.missing("styled.png");
    assert!(tab.has(&Event::Complete));
    let picture = tab.draw().unwrap();
    let row = SCREEN.width as usize * 4;
    let failed = &picture.pixels()[30 * row..50 * row];
    assert!(failed.iter().any(|&byte| byte != 255), "its description");
}

#[test]
fn pictures_that_a_page_would_load_later_are_asked_for_at_once() {
    let tab = Tab::with(&format!(
        "<p>text</p>{}<img src=far.png loading=lazy>",
        block("green", 9000)
    ));
    assert!(tab.file("far.png").is_some());
}

/// `count` paragraphs of 30 pixels, each with its number.
fn paragraphs(count: usize) -> String {
    let one = |n| format!("<p id=p{n} style='margin: 0; height: 30px'>number {n}</p>");
    (0..count).map(one).collect()
}

#[test]
fn the_text_at_the_top_stays_when_something_above_it_changes() {
    let mut tab = Tab::with(&format!(
        "<body style='margin: 0'><img src=above.png style='display: block'>{}\
         <img src=other.png>",
        paragraphs(40)
    ));
    tab.end();
    tab.page.input(Input::Wheel { x: 0.0, y: 300.0 });
    let before = at_top(&mut tab);
    tab.picture("above.png", (50, 70), RED);
    assert_eq!(at_top(&mut tab), before);
    assert!(tab.has(&Event::Scrolled { x: 0.0, y: 370.0 }));

    // At the very top it is the page's beginning that stays.
    let mut tab = Tab::with(&format!(
        "<body style='margin: 0'><img src=above.png style='display: block'>{}\
         <img src=other.png>",
        paragraphs(40)
    ));
    tab.end();
    tab.picture("above.png", (50, 70), RED);
    assert_eq!(tab.rows(RED), Some((0, 70)));
}

#[test]
fn the_nearest_text_stays_when_the_one_at_the_top_disappears() {
    let mut tab = Tab::with(&format!(
        "<body style='margin: 0'>{}<link rel=stylesheet href=late.css><img src=x.png>",
        paragraphs(40)
    ));
    tab.end();
    tab.page.input(Input::Wheel { x: 0.0, y: 300.0 });
    let eleventh = tab.page.lookup(1.0, 31.0);
    tab.style_sheet("late.css", "#p10, #p2, #p3 { display: none }");
    // The one after it stands where it stood; what is gone above it moved nothing.
    assert_eq!(
        format!("{:?}", tab.page.lookup(1.0, 31.0)),
        format!("{eleventh:?}")
    );
    assert!(tab.has(&Event::Scrolled { x: 0.0, y: 210.0 }));
}

#[test]
fn a_page_goes_back_to_where_it_was_once_it_is_long_enough() {
    let mut tab = Tab::open("https://a.example/");
    tab.page.start_at(0.0, 500.0);
    tab.add(&format!(
        "<body style='margin: 0'>{}<link rel=stylesheet href=a.css>",
        paragraphs(12)
    ));
    assert!(tab.has(&Event::Ready));
    let scrolled = |tab: &Tab| {
        let of = |event: &Event| matches!(event, Event::Scrolled { .. });
        tab.events.iter().any(of)
    };
    let first = at_top(&mut tab);
    tab.add(&paragraphs(40));
    let there = at_top(&mut tab);
    assert_ne!(there, first);
    // It stays there while things above it change, and whoever asked for it knows.
    tab.style_sheet("a.css", "#p1 { height: 90px !important }");
    assert!(!scrolled(&tab));
    tab.end();
    assert!(tab.has(&Event::Complete) && !scrolled(&tab));

    // One that may not be as wide any more does not wait for that, but goes there as well
    // once it is.
    let mut tab = Tab::open("https://a.example/");
    tab.page.start_at(200.0, 300.0);
    tab.add(&format!("<body style='margin: 0'>{}", paragraphs(60)));
    assert!(tab.has(&Event::Scrolled { x: 0.0, y: 300.0 }));
    tab.add("<div style='width: 5000px'>wide</div>");
    assert!(tab.has(&Event::Scrolled { x: 200.0, y: 300.0 }));

    // One that is shorter now goes as far as it reaches.
    let mut tab = Tab::open("https://a.example/");
    tab.page.start_at(0.0, 5000.0);
    tab.add(&format!("<body style='margin: 0'>{}", paragraphs(20)));
    assert!(!scrolled(&tab));
    tab.end();
    assert!(tab.has(&Event::Scrolled { x: 0.0, y: 400.0 }));
}

#[test]
fn a_page_does_not_jump_after_the_person_scrolled() {
    for address in ["https://a.example/", "https://a.example/#p35"] {
        let mut tab = Tab::open(address);
        if !address.contains('#') {
            tab.page.start_at(0.0, 900.0);
        }
        tab.add(&format!(
            "<body style='margin: 0'>{}<link rel=stylesheet href=a.css>",
            paragraphs(12)
        ));
        // It is at the top already, but wants to stay there.
        tab.page.input(Input::Wheel { x: 0.0, y: -10.0 });
        let before = at_top(&mut tab);
        tab.add(&paragraphs(40).replace("id=p", "id=p2"));
        tab.add(&paragraphs(40));
        tab.missing("a.css");
        tab.end();
        assert!(tab.has(&Event::Complete));
        assert_eq!(at_top(&mut tab), before, "{address}");
    }
}

#[test]
fn a_page_goes_to_the_section_of_its_address_and_stays_with_it() {
    let mut tab = Tab::open("https://a.example/#the%20one");
    tab.add(&format!(
        "<body style='margin: 0'><img src=above.png style='display: block'>{}",
        block("green", 400)
    ));
    tab.add("<p>text</p>");
    assert!(tab.has(&Event::Ready));
    assert_eq!(tab.rows(GREEN), Some((0, 200)), "the top shows first");
    let section = format!(
        "<div id='the one' style='background: red; height: 30px'></div>{}",
        paragraphs(40)
    );
    tab.add(&section);
    assert_eq!(tab.rows(RED), Some((0, 30)));
    tab.picture("above.png", (10, 50), [0, 0, 255]);
    assert_eq!(tab.rows(RED), Some((0, 30)));
    tab.end();
    assert_eq!(tab.rows(RED), Some((0, 30)));

    // One that never comes leaves the page at its top.
    let mut tab = Tab::open("https://a.example/#gone");
    tab.add(&format!("<body style='margin: 0'>{}", paragraphs(40)));
    tab.end();
    assert_eq!(tab.page.input(Input::Wheel { x: 0.0, y: -10.0 }), []);
}

#[test]
fn what_arrives_is_shown_together_and_the_finished_page_at_once() {
    let mut tab = Tab::with("<p>text</p>");
    tab.events.clear();
    let started = Instant::now();
    let mut arrived = 0;
    while started.elapsed() < Duration::from_secs(1) {
        tab.page
            .add(b"<p>one more paragraph that is longer than what a reader keeps back</p>");
        arrived += 1;
        while tab.page.work(Duration::from_millis(8)) {}
        tab.events
            .extend(std::iter::from_fn(|| tab.page.next_event()));
        std::thread::sleep(Duration::from_millis(5));
    }
    let changes = tab.events.iter().filter(|e| **e == Event::Changed).count();
    assert!((1..=4).contains(&changes), "{changes} for {arrived}");
    // This does not wait for the next time.
    tab.events.clear();
    tab.page.end();
    while tab.page.work(Duration::from_millis(8)) {}
    tab.events
        .extend(std::iter::from_fn(|| tab.page.next_event()));
    assert_eq!(tab.events, [Event::Changed, Event::Complete]);
}

#[test]
fn text_shows_before_a_tag_follows_it() {
    let mut tab = Tab::with("<body style='margin: 0'><pre>one line of a long file\nthe next");
    assert!(tab.has(&Event::Ready));
    let first = tab.draw().unwrap();
    tab.add("\n\n\nand one more");
    assert!(tab.draw().unwrap() != first);
    tab.end();
    assert!(tab.has(&Event::Complete));
}

#[test]
fn a_page_that_goes_back_keeps_its_text_when_the_person_zooms() {
    let mut tab = Tab::open("https://a.example/");
    tab.page.start_at(0.0, 900.0);
    tab.add(&format!(
        "<body style='margin: 0'><p>{}</p>{}<img src=late.png>",
        "words that take more lines in less room ".repeat(20),
        paragraphs(60)
    ));
    let there = at_top(&mut tab);
    assert!(tab.page.set_viewport(Viewport {
        scale: 1.7,
        ..SCREEN
    }));
    assert_eq!(at_top(&mut tab), there);
    tab.missing("late.png");
    tab.end();
    assert!(tab.has(&Event::Complete));
    assert_eq!(at_top(&mut tab), there);
}

#[test]
fn a_page_left_away_from_its_section_goes_back_to_where_it_was() {
    let section = format!("<h1 id=there>Section</h1>{}", paragraphs(40));
    let page = format!("<body style='margin: 0'>{}{section}", block("green", 400));
    for y in [0.0, 25.0] {
        let mut tab = Tab::open("https://a.example/#there");
        tab.page.start_at(0.0, y);
        tab.add(&page);
        tab.end();
        assert!(tab.has(&Event::Complete));
        assert_eq!(tab.rows(GREEN), Some((0, 200)), "from {y}");
    }
}

/// The style sheets that a page says are missing at its top, by the ends of their
/// addresses.
fn missing_at_top(tab: &Tab) -> Vec<(String, SheetProblem)> {
    let missing = tab.events.iter().filter_map(|event| match event {
        Event::StyleSheetMissing { file, problem } => file.map(|file| (file, *problem)),
        _ => None,
    });
    let name = |file| {
        let named = tab.events.iter().find_map(|event| match event {
            Event::Wanted(wanted) if wanted.file == file => Some(wanted.address.clone()),
            _ => None,
        });
        named.unwrap().replace("https://a.example/", "")
    };
    missing.map(|(file, why)| (name(file), why)).collect()
}

#[test]
fn a_page_says_which_style_sheets_named_at_its_top_are_missing() {
    let mut tab = Tab::with(
        "<link rel=stylesheet href=here.css><link rel=stylesheet href=gone.css>\
         <link rel=stylesheet href=print.css media=print><style>@import 'imported.css';</style>\
         <body><link rel=stylesheet href=below.css><img src=picture.png>Text",
    );
    tab.end();
    assert_eq!(tab.file("print.css"), None);
    tab.style_sheet("here.css", "@import 'deeper.css';");
    for name in ["gone.css", "imported.css", "below.css", "deeper.css"] {
        assert_eq!(missing_at_top(&tab), [], "before all are over");
        tab.missing(name);
    }
    // In the order in which they were asked for, and without waiting for a picture.
    let mut missing = missing_at_top(&tab);
    missing.sort_by(|a, b| a.0.cmp(&b.0));
    let names = ["deeper.css", "gone.css", "imported.css"];
    assert_eq!(
        missing,
        names.map(|name| (name.to_owned(), SheetProblem::Missing))
    );
    let said = tab.events.len();
    tab.missing("picture.png");
    assert_eq!(missing_at_top(&tab).len(), 3);
    assert_eq!(tab.events.last(), Some(&Event::Complete));
    assert!(tab.events.len() > said);
}

#[test]
fn a_style_sheet_at_an_address_that_is_never_asked_for_is_missing_too() {
    let refused = Event::StyleSheetMissing {
        file: None,
        problem: SheetProblem::Missing,
    };
    let said = |html: &str| {
        let mut tab = Tab::with(html);
        tab.end();
        assert!(tab.has(&Event::Complete));
        tab.events.iter().filter(|event| **event == refused).count()
    };
    let link = "<link rel=stylesheet href='data:text/css,p{}'>";
    assert_eq!(said(&format!("{link}{link}Text")), 1);
    assert_eq!(said("<style>@import 'data:text/css,p{}';</style>Text"), 1);
    let long = "long".repeat(2048);
    assert_eq!(said(&format!("<link rel=stylesheet href={long}>Text")), 1);
    assert_eq!(said(&format!("<body>Text{link}")), 0);
    assert_eq!(said("<link rel=stylesheet href=''>Text"), 0);
}

#[test]
fn a_page_with_more_pictures_than_it_may_have_says_so() {
    let left_out = Event::Notice(Notice::FilesLeftOut);
    for (count, says) in [(2304, false), (2305, true)] {
        let picture = |n| format!("<img src={n}.png>");
        let html: String = (0..count).map(picture).collect();
        let files = Resources::default();
        let mut page = Page::load(html.as_bytes(), "https://a.example/", files);
        let mut events = std::iter::from_fn(|| page.next_event());
        assert_eq!(events.any(|event| event == left_out), says, "{count}");
    }
}

#[test]
fn a_style_sheet_that_the_page_turns_out_not_to_use_is_not_missing() {
    let mut tab = Tab::with(
        "<link rel=stylesheet href=early.css><base href=/folder/><link rel=stylesheet href=a.css>Text",
    );
    tab.end();
    tab.missing("example/early.css");
    tab.missing("example/folder/early.css");
    tab.style_sheet("folder/a.css", "");
    let missing = missing_at_top(&tab);
    let expected = ("folder/early.css".to_owned(), SheetProblem::Missing);
    assert_eq!(missing, [expected]);
}

/// What the page used it for counts, not which file named it first.
#[test]
fn what_is_at_the_top_does_not_depend_on_what_arrives_first() {
    for top_last in [false, true] {
        let mut tab = Tab::with(
            "<link rel=stylesheet href=top.css><body><link rel=stylesheet href=both.css>Text",
        );
        tab.end();
        let mut sheets = [
            ("top.css", "@import 'both.css';"),
            ("both.css", "@import 'gone.css';"),
        ];
        if top_last {
            sheets.reverse();
        }
        for (name, text) in sheets {
            tab.style_sheet(name, text);
        }
        tab.missing("gone.css");
        let expected = ("gone.css".to_owned(), SheetProblem::Missing);
        assert_eq!(missing_at_top(&tab), [expected], "{top_last}");
    }
}

const RED_PART: &str = "<div id=part style='background: red; height: 30px'></div>";

#[test]
fn a_link_followed_while_the_page_loads_leads_to_a_part_that_comes_later() {
    let mut tab = Tab::with(&format!(
        "<body style='margin: 0'><img src=above.png style='display: block'>{}<p>text</p>",
        block("green", 400)
    ));
    assert_eq!(tab.page.go_to("https://a.example/#part", None), None);
    assert_eq!(tab.rows(GREEN), Some((0, 200)), "it is not there yet");
    tab.add(&format!("{RED_PART}{}", paragraphs(40)));
    assert_eq!(tab.rows(RED), Some((0, 30)));
    tab.picture("above.png", (10, 50), [0, 0, 255]);
    assert_eq!(tab.rows(RED), Some((0, 30)));
    tab.end();
    assert_eq!(tab.rows(RED), Some((0, 30)));
}

#[test]
fn a_person_who_scrolls_is_not_taken_to_the_part_that_comes_later() {
    let mut tab = Tab::with(&format!(
        "<body style='margin: 0'>{}{}",
        block("green", 400),
        paragraphs(20)
    ));
    tab.page.go_to("https://a.example/#part", None);
    tab.page.input(Input::Wheel { x: 0.0, y: 50.0 });
    tab.add(&format!("{RED_PART}{}", paragraphs(40)));
    tab.end();
    assert_eq!(tab.rows(RED), None);
    let to_top = tab.page.input(Input::Wheel { x: 0.0, y: -50.0 });
    assert_eq!(to_top, [Event::Scrolled { x: 0.0, y: 0.0 }]);
}

#[test]
fn a_part_that_has_not_come_yet_has_no_position_to_remember() {
    let page = format!(
        "<body style='margin: 0'><a href='#part'>part</a>{}",
        paragraphs(40)
    );
    let mut tab = Tab::with(&page);
    assert_eq!(tab.page.go_to("https://a.example/#late", None), None);
    // Whoever leaves it by a link comes back to where it is now.
    let at = [Event::Scrolled { x: 0.0, y: 0.0 }];
    let press = Input::PointerPressed {
        x: 5.0,
        y: 8.0,
        clicks: 1,
        shift: false,
    };
    tab.page.input(press);
    let release = Input::PointerReleased {
        x: 5.0,
        y: 8.0,
        control: false,
    };
    let events = tab.page.input(release);
    assert_eq!(events[..1], at);
    assert!(matches!(events[1], Event::LinkFollowed { .. }));
    // Once the page is complete it is known that the part never comes.
    tab.page.go_to("https://a.example/#late", None);
    tab.events.clear();
    tab.end();
    assert!(tab.has(&at[0]) && tab.has(&Event::Complete));

    // The same for a page that was opened at one.
    let mut tab = Tab::open("https://a.example/#late");
    tab.add(&page);
    assert!(!tab.has(&at[0]));
    tab.end();
    assert!(tab.has(&at[0]));
}

#[test]
fn a_page_opened_at_something_that_stays_in_place_says_where_it_is() {
    let mut tab = Tab::open("https://a.example/#fixed");
    tab.add(&format!(
        "<p id=fixed style='position: fixed'>fixed</p>{}",
        paragraphs(40)
    ));
    tab.end();
    assert!(tab.has(&Event::Scrolled { x: 0.0, y: 0.0 }));
}

/// Works without waiting for anything, not even for as long as the page says.
fn work_on(tab: &mut Tab) {
    while tab.page.work(Duration::from_millis(8)) {}
    tab.events
        .extend(std::iter::from_fn(|| tab.page.next_event()));
}

/// A page whose style sheet comes when drafts may start already, and names a picture that
/// is only asked for then.
fn waits_for_a_late_picture() -> Tab {
    let mut tab = Tab::with("<link rel=stylesheet href=a.css><p>Text");
    tab.end();
    std::thread::sleep(Duration::from_millis(120));
    let sheet = Delivery::StyleSheet {
        address: "https://a.example/a.css".to_owned(),
        sent: Sent::default(),
        bytes: b"p { background: url(b.png) }".to_vec(),
    };
    let file = tab.file("a.css").unwrap();
    assert!(tab.page.deliver(file, sheet));
    work_on(&mut tab);
    tab
}

#[test]
fn files_that_come_as_soon_as_they_are_asked_for_make_no_draft() {
    let mut tab = waits_for_a_late_picture();
    let file = tab.file("b.png").expect("the picture is wanted");
    assert!(!tab.has(&Event::Ready), "it did not wait for the picture");
    let picture = png(10, 10, GREEN);
    assert!(tab.page.deliver(file, Delivery::Picture(picture)));
    work_on(&mut tab);
    assert!(tab.has(&Event::Ready) && tab.has(&Event::Complete));
    assert!(!tab.has(&Event::Changed));
}

#[test]
fn a_page_whose_files_take_longer_shows_without_them() {
    let mut tab = waits_for_a_late_picture();
    let soon = tab.page.resumes_in().expect("a draft is due");
    assert!(soon <= Duration::from_millis(50), "{soon:?}");
    std::thread::sleep(soon);
    work_on(&mut tab);
    assert!(tab.has(&Event::Ready) && !tab.has(&Event::Complete));
}

/// A page that is all there at once, but for a style sheet at its top, with so much that
/// does not show in it.
fn all_at_once(unseen: usize) -> Tab {
    all_at_once_with("", unseen)
}

/// The same with `head` before the style sheet.
fn all_at_once_with(head: &str, unseen: usize) -> Tab {
    let mut tab = Tab::open("https://a.example/");
    let rest = "<p title=".to_owned() + &"x".repeat(1000) + ">more</p>";
    let page = format!(
        "{head}{TOP}{}{}{}",
        block("red", 20),
        "<i></i>".repeat(4000),
        rest.repeat(unseen / 1000)
    );
    tab.page.add(page.as_bytes());
    tab.page.end();
    tab
}

#[test]
fn the_start_of_a_long_page_shows_before_the_rest_is_ready() {
    the_start_shows_first(all_at_once(1 << 20));
    // An address that is as long as the start of the page does not stand for it.
    let icon = format!("<link rel=icon href='data:,{}'>", "x".repeat(1 << 20));
    the_start_shows_first(all_at_once_with(&icon, 1 << 20));
}

fn the_start_shows_first(mut tab: Tab) {
    work_on(&mut tab);
    assert!(!tab.has(&Event::Ready), "the style sheet is not here");
    let sheet = Delivery::StyleSheet {
        address: "https://a.example/top.css".to_owned(),
        sent: Sent::default(),
        bytes: b"p { margin: 0; color: red }".to_vec(),
    };
    let file = tab.file("top.css").unwrap();
    assert!(tab.page.deliver(file, sheet));
    while !tab.has(&Event::Ready) {
        assert!(tab.page.work(Duration::ZERO));
        tab.events
            .extend(std::iter::from_fn(|| tab.page.next_event()));
    }
    assert!(!tab.has(&Event::Complete));
    assert_eq!(tab.rows(RED).map(|(from, _)| from), Some(0));
    work_on(&mut tab);
    assert_eq!(tab.events.last(), Some(&Event::Complete));
    assert!(tab.page.lookup(5.0, 150.0).is_some());
}

#[test]
fn a_page_of_an_ordinary_length_shows_only_once() {
    let mut tab = all_at_once(1 << 18);
    work_on(&mut tab);
    tab.missing("top.css");
    work_on(&mut tab);
    assert!(tab.has(&Event::Ready) && tab.has(&Event::Complete));
    assert!(!tab.has(&Event::Changed));
}

/// Where a page at `https://a.example/there?a` says that it forwards to.
fn forwards(html: &str) -> Vec<String> {
    let mut tab = Tab::open("https://a.example/there?a");
    tab.add(html);
    tab.end();
    assert!(tab.has(&Event::Complete), "{html}");
    let forwards = tab.events.into_iter().filter_map(|event| match event {
        Event::Forwards(address) => Some(address),
        _ => None,
    });
    forwards.collect()
}

#[test]
fn a_page_says_once_where_it_forwards_to() {
    let meta = |content: &str| format!("<meta http-equiv=refresh content=\"{content}\">");
    let to = |address: &str| meta(&format!("0; url={address}"));
    let next = to("next");
    for (html, address) in [
        (next.clone(), "https://a.example/next"),
        (
            meta("300;URL='https://b.example/#part'"),
            "https://b.example/#part",
        ),
        (
            "<META HTTP-EQUIV=Refresh CONTENT='5, /up'>".to_owned(),
            "https://a.example/up",
        ),
        (to("mailto:x@b.example"), "mailto:x@b.example"),
        (to("javascript:go()"), "javascript:go()"),
        // Wherever it is on the page.
        (format!("<body>Text{next}"), "https://a.example/next"),
        (
            format!("<noscript>{next}</noscript>"),
            "https://a.example/next",
        ),
        // From the base that the page has by then.
        (
            format!("<base href=/deep/>{next}"),
            "https://a.example/deep/next",
        ),
        (
            format!("{next}<base href=/deep/>"),
            "https://a.example/next",
        ),
        // Only the first one that leads elsewhere.
        (format!("{next}{}", to("other")), "https://a.example/next"),
        (
            format!("{}{}{next}", meta("300"), to("https://a b/")),
            "https://a.example/next",
        ),
    ] {
        assert_eq!(forwards(&format!("{html}<p>Text")), [address], "{html}");
    }
    for html in [
        // It loads itself again.
        meta("300"),
        meta("0; url="),
        to("https://a.example/there?a"),
        to("http://a.example/there?a#part"),
        format!("<base href=/deep/>{}", to("/there?a")),
        // These say nothing.
        meta("next"),
        "<meta http-equiv=refresh>".to_owned(),
        "<meta name=refresh content='0; url=next'>".to_owned(),
        format!("<template>{next}</template>"),
        format!("<!-- {next} -->"),
        format!("<title>{next}</title>"),
    ] {
        assert_eq!(forwards(&format!("{html}<p>Text")), [""; 0], "{html}");
    }
}

#[test]
fn a_page_says_where_it_forwards_to_as_soon_as_that_is_read() {
    let mut tab = Tab::with("<meta http-equiv=refresh content='0; url=next'><p>Text");
    let forwards = Event::Forwards("https://a.example/next".to_owned());
    assert!(tab.has(&forwards));
    assert!(!tab.has(&Event::Complete));
    tab.end();
    let said = tab.events.iter().filter(|event| **event == forwards);
    assert_eq!(said.count(), 1);
}
