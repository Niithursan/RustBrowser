//! Pages made on two processor cores (decision record 0007): each has to be exactly the page
//! that one core makes, whichever of the two is done first with which part of it.

mod shipped;

use own_engine::{
    Delivery, Event, FileKind, Fonts, Hit, Input, Page, PageFile, Picture, SecondCore, Sent,
    Viewport,
};
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

const SCREEN: Viewport = Viewport {
    width: 500,
    height: 400,
    scale: 1.25,
    scrollbar: 19,
};
const ADDRESS: &str = "rust-browser:test/two-cores";

/// The second core is one for the whole process, so these tests take turns.
static TURN: Mutex<()> = Mutex::new(());

fn fonts() -> Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let read = |name| std::fs::read(folder.join(name)).unwrap();
    FONTS
        .get_or_init(|| Fonts::new(Fonts::NAMES.map(read)))
        .clone()
}

/// A PNG file of 1,000 pixels a side with nonsense in place of its pixels.
const BROKEN: &[u8] = b"\x89PNG\x0d\x0a\x1a\x0a\x00\x00\x00\x0dIHDR\x00\x00\x03\xe8\x00\x00\x03\xe8\x08\x02\x00\x00\x00\xc2\xc1C\xb3\x00\x00\x00\x08IDATnonsense\xad y\xce\x00\x00\x00\x00IEND\xaeB`\x82";

/// The style sheets and pictures that these pages name.
fn files() -> Vec<PageFile> {
    let mut files = shipped::files("css");
    files.extend(shipped::pictures());
    let plate = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/book/plate.jpg");
    files.push(PageFile {
        address: "rust-browser:test/plate.jpg".into(),
        bytes: std::fs::read(&plate).unwrap(),
    });
    // Both are large enough for the second core. The first shows as far as it goes.
    let mut cut = std::fs::read(plate).unwrap();
    cut.truncate(cut.len() / 2);
    let more = [("cut.jpg", cut), ("broken.png", BROKEN.to_vec())];
    files.extend(more.map(|(name, bytes)| PageFile {
        address: format!("rust-browser:test/{name}"),
        bytes,
    }));
    files
}

fn second_core() -> SecondCore {
    let started = Instant::now();
    loop {
        // What a page left behind may still be at work.
        if let Some(core) = SecondCore::take() {
            return core;
        }
        assert!(started.elapsed() < Duration::from_secs(60));
        std::thread::yield_now();
    }
}

/// All that can be seen of a page, and whether the second core was at work for it.
struct Seen {
    pixels: Vec<Vec<u8>>,
    rest: String,
    was_on_two: bool,
}

/// Opens a page in pieces of work that take about `work`, and stops after `most` of them.
/// Its files arrive one by one between them. `None` if it is not complete by then.
fn open(html: &[u8], files: &[PageFile], work: Duration, most: usize) -> Option<Seen> {
    let mut page = Page::open(ADDRESS, Sent::default(), fonts());
    assert!(page.set_viewport(SCREEN));
    page.add(html);
    page.end();
    let mut wanted = Vec::new();
    let mut was_on_two = false;
    let mut complete = false;
    for _ in 0..most {
        page.work(work);
        was_on_two = was_on_two || SecondCore::take().is_none();
        while let Some(event) = page.next_event() {
            match event {
                Event::Wanted(file) => wanted.push(file),
                Event::Complete => complete = true,
                _ => {}
            }
        }
        if let Some(file) = wanted.pop() {
            let found = files.iter().find(|f| f.address == file.address);
            let delivery = found.map_or(Delivery::Missing, |found| match file.kind {
                FileKind::StyleSheet => Delivery::StyleSheet {
                    address: found.address.clone(),
                    sent: Sent::default(),
                    bytes: found.bytes.clone(),
                },
                FileKind::Picture => Delivery::Picture(found.bytes.clone()),
            });
            assert!(page.deliver(file.file, delivery));
        }
        if complete {
            break;
        }
    }
    if !complete {
        return None;
    }
    while page.work(work) || page.resumes_in().is_some() {}
    let mut pixels = Vec::new();
    let mut hits: Vec<Option<Hit>> = Vec::new();
    for down in [0.0, 300.0, 9_000.0, 1e9] {
        page.input(Input::Wheel { x: 0.0, y: down });
        let mut picture = Picture::new(SCREEN.width, SCREEN.height).unwrap();
        page.draw(&mut picture).unwrap();
        while page.work(work) || page.resumes_in().is_some() {}
        page.draw(&mut picture).unwrap();
        pixels.push(picture.pixels().to_vec());
        hits.extend([(20.0, 20.0), (150.0, 90.0), (300.0, 260.0)].map(|(x, y)| page.lookup(x, y)));
    }
    page.select_all();
    let text = page.selected_text();
    let ignored = page.ignored();
    Some(Seen {
        pixels,
        rest: format!("{hits:?}\n{ignored:?}\n{text:?}"),
        was_on_two,
    })
}

/// Pieces of work of several lengths, so that the two threads meet in different places.
const WORK: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_millis(2),
    Duration::from_secs(3600),
];

fn is_the_same_on_two(name: &str, html: &[u8]) {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let files = files();
    let core = second_core();
    let one = open(html, &files, WORK[2], usize::MAX).unwrap();
    drop(core);
    let mut was_on_two = false;
    for work in WORK {
        let two = open(html, &files, work, usize::MAX).unwrap();
        was_on_two |= two.was_on_two;
        assert!(
            two.pixels == one.pixels,
            "{name}, {work:?}: another picture"
        );
        assert!(
            two.rest == one.rest,
            "{name}, {work:?}: other text or places"
        );
    }
    assert!(was_on_two, "{name}: the second core did nothing");
}

/// So often one after the other that there is enough text for two.
fn long(html: &[u8]) -> Vec<u8> {
    html.repeat((60_000 / html.len()).max(4))
}

#[test]
fn a_shipped_page_is_the_same_on_two_cores() {
    for page in shipped::files("html") {
        is_the_same_on_two(shipped::name(&page), &long(&page.bytes));
    }
}

/// Numbers that look random and are the same on every run.
struct Random(u64);

impl Random {
    fn one_of(&mut self, of: &[&'static str]) -> &'static str {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        of[(self.0 % of.len() as u64) as usize]
    }
}

/// Text in several scripts, fonts and kinds of boxes, with a picture that is worth decoding
/// on the second core.
fn random_page(seed: u64) -> String {
    let mut random = Random(seed * 7919 + 13);
    let mut html = "<!DOCTYPE html><style>.f{float:left;width:40%}.g{display:grid;\
        grid-template-columns:1fr auto}.c{columns:2}.x{display:flex}i.y{display:inline-block}\
        .z{word-break:break-all;hyphens:manual}q::before{content:'\u{2192} '}</style>\
        <img src=plate.jpg width=200>"
        .to_owned();
    while html.len() < 70_000 {
        let class = random.one_of(&["", "", "", "f", "g", "c", "x", "z"]);
        let name = random.one_of(&["p", "div", "li", "h2", "pre", "blockquote", "td", "table"]);
        html += &format!("<{name} class='{class}'>");
        for _ in 0..40 {
            html += random.one_of(&[
                "lorem ",
                "ipsum, ",
                "do\u{ad}lor ",
                "<b>sit</b> ",
                "<i class=y>a met</i> ",
                "\u{3b1}\u{3b2}\u{3b3} ",
                "\u{431}\u{443}\u{43a} ",
                "\u{4e2d}\u{6587}",
                "x-y ",
                "<q>AV fi</q> ",
                "\t",
                "<br>",
                "https://a.example/b?c=d ",
                "<code>1/2</code> ",
                "<a href=x>link</a> ",
                "<sup>7</sup>",
                "\u{5d0}\u{5d1} ",
            ]);
        }
        html += &format!("</{name}>");
    }
    html
}

#[test]
fn a_generated_page_is_the_same_on_two_cores() {
    for seed in 0..if cfg!(debug_assertions) { 4 } else { 40 } {
        is_the_same_on_two(&format!("page {seed}"), random_page(seed).as_bytes());
    }
}

/// The second core decodes it before the page knows whether and how large it shows.
#[test]
fn a_first_picture_is_the_same_on_two_cores_whatever_becomes_of_it() {
    let pictures = [
        "<img src=plate.jpg>",
        "<img src=plate.jpg width=90><img src=plate.jpg width=300>",
        "<img src=cut.jpg alt=words>",
        "<img src=broken.png alt=words width=200 height=90>",
        "<img src=plate.jpg style='display: none'><img src=broken.png width=80>",
        "<div style='height: 5000px'></div><img src=plate.jpg width=100%>",
        "<style>body { background: url(plate.jpg) }</style>",
    ];
    for picture in pictures {
        is_the_same_on_two(
            picture,
            format!("<!DOCTYPE html>{picture}<p>text").as_bytes(),
        );
    }
}

/// Its work on the second core goes on for a while, and must not reach the next page.
#[test]
fn a_page_that_is_left_half_made_changes_nothing_for_the_next() {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let files = files();
    let (left, next) = (random_page(100), random_page(101));
    let core = second_core();
    let one = open(next.as_bytes(), &files, WORK[2], usize::MAX).unwrap();
    drop(core);
    for most in [40, 150, 400, 800] {
        let half = open(left.as_bytes(), &files, WORK[0], most);
        drop(half);
        let two = open(next.as_bytes(), &files, WORK[1], usize::MAX).unwrap();
        assert!(
            two.pixels == one.pixels && two.rest == one.rest,
            "after {most} pieces"
        );
    }
    // It is free again once what was begun is done.
    drop(second_core());
}
