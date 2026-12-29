//! How much memory the decoded pictures of a page take: only those near the screen are
//! decoded, near the size they are shown at, and what a person sees stays the same.

use own_engine::{
    Delivery, Drawn, Event, Fonts, Input, Page, PageFile, Picture, Resources, Sent, Viewport,
};
use std::time::Duration;

const SCREEN: Viewport = Viewport {
    width: 400,
    height: 300,
    scale: 1.0,
    scrollbar: 0,
};

fn address(name: &str) -> String {
    format!("rust-browser:test/{name}")
}

fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Fast);
    let places = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let pixels: Vec<u8> = places.flat_map(|(x, y)| pixel(x, y)).collect();
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    file
}

/// A picture of its own for each number: stripes that become other colours when it is
/// scaled wrongly or cut.
fn striped(number: u32, width: u32, height: u32) -> PageFile {
    let bytes = png(width, height, |x, y| {
        [(x / 3 * 40) as u8, (y / 5 * 30) as u8, (number * 25) as u8]
    });
    let address = address(&format!("{number}.png"));
    PageFile { address, bytes }
}

fn whole(html: &str, images: &[PageFile]) -> Page {
    let resources = Resources {
        images: images.to_vec(),
        ..Resources::default()
    };
    Page::load(html.as_bytes(), &address("page"), resources)
}

/// Loads a page in the smallest pieces, until it is complete and no further, with `size` for its page area.
fn open(html: &str, images: &[PageFile], size: Viewport) -> Page {
    let mut page = Page::open(&address("page"), Sent::default(), Fonts::default());
    assert!(page.set_viewport(size));
    page.add(html.as_bytes());
    page.end();
    loop {
        let more = page.work(Duration::ZERO);
        let mut asked = false;
        while let Some(event) = page.next_event() {
            match event {
                Event::Wanted(wanted) => {
                    let file = images.iter().find(|file| file.address == wanted.address);
                    let missing = Delivery::Missing;
                    let delivery = file.map_or(missing, |f| Delivery::Picture(f.bytes.clone()));
                    assert!(page.deliver(wanted.file, delivery));
                    asked = true;
                }
                Event::Complete => return page,
                _ => {}
            }
        }
        assert!(more || asked, "it waits for nothing");
    }
}

fn draw(page: &mut Page, size: Viewport) -> Picture {
    let mut picture = Picture::new(size.width, size.height).unwrap();
    assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
    picture
}

/// Does what there is to do until the next input. Whether the page looks different now.
fn rest(page: &mut Page) -> bool {
    while page.work(Duration::ZERO) || page.resumes_in().is_some() {}
    std::iter::from_fn(|| page.next_event()).any(|event| event == Event::Changed)
}

fn scroll(page: &mut Page, y: f32) {
    page.input(Input::Wheel { x: 0.0, y });
}

const BLOCKS: &str = "<!DOCTYPE html><style>body { margin: 0 } img { display: block }</style>";

#[test]
fn only_pictures_near_the_screen_are_decoded_and_they_are_there_before_they_are_seen() {
    let images: Vec<PageFile> = (0..20).map(|n| striped(n, 300, 200)).collect();
    let tags: String = (0..20).map(|n| format!("<img src={n}.png>")).collect();
    let html = format!("{BLOCKS}{tags}");
    let mut page = open(&html, &images, SCREEN);
    let mut same = whole(&html, &images);
    assert!(same.set_viewport(SCREEN));
    draw(&mut page, SCREEN);
    let one = 300 * 200 * 4;
    // Down to the end and up again, 4000 pixels, in steps of a turn of the wheel.
    for y in [100.0; 40].into_iter().chain([-100.0; 40]) {
        rest(&mut page);
        scroll(&mut page, y);
        scroll(&mut same, y);
        // At once, not only after more work.
        assert!(draw(&mut page, SCREEN) == draw(&mut same, SCREEN));
        assert!(!rest(&mut page), "one came late");
        // Two screens above and below, and those that are cut.
        let most = 9 * one;
        assert!((one..=most).contains(&page.picture_memory()));
    }
}

#[test]
fn a_picture_is_decoded_near_the_size_it_is_shown_at() {
    let images = [striped(1, 1600, 1200)];
    let html = format!("{BLOCKS}<img src=1.png width=160>");
    let mut page = open(&html, &images, SCREEN);
    // Whatever was shown before, it looks as if it always had this size.
    for (scale, memory) in [
        (1.0, 200 * 150 * 4 + 160 * 120 * 4),
        (2.5, 400 * 300 * 4),
        (4.0, 800 * 600 * 4 + 640 * 480 * 4),
        (10.0, 1600 * 1200 * 4),
        (2.5, 400 * 300 * 4),
        (1.0, 200 * 150 * 4 + 160 * 120 * 4),
    ] {
        let size = Viewport { scale, ..SCREEN };
        assert!(page.set_viewport(size));
        let drawn = draw(&mut page, size);
        let mut fresh = whole(&html, &images);
        assert!(fresh.set_viewport(size));
        assert!(drawn == draw(&mut fresh, size), "scale {scale}");
        assert!(!rest(&mut page));
        // The part that is near the exact size, and that size itself.
        let most = memory + 640 * 480 * 4 * usize::from(scale == 4.0);
        assert!(
            page.picture_memory() <= most,
            "scale {scale}: {}",
            page.picture_memory()
        );
    }
}

#[test]
fn a_hidden_page_gives_up_its_decoded_pictures_and_comes_back_as_it_was() {
    let images: Vec<PageFile> = (0..6).map(|n| striped(n, 300, 200)).collect();
    let tags: String = (0..6).map(|n| format!("<img src={n}.png>")).collect();
    let mut page = open(&format!("{BLOCKS}{tags}"), &images, SCREEN);
    scroll(&mut page, 250.0);
    let before = draw(&mut page, SCREEN);
    rest(&mut page);
    page.set_hidden(true);
    assert_eq!(page.picture_memory(), 0);
    assert!(!rest(&mut page));
    assert_eq!(page.picture_memory(), 0);
    page.set_hidden(false);
    assert!(draw(&mut page, SCREEN) == before);
}

/// A PNG file of this size in one colour, small however large that is.
fn plain(name: &str, width: u32, height: u32, color: [u8; 3]) -> PageFile {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::One);
    encoder.set_palette(color.to_vec());
    let mut writer = encoder.write_header().unwrap();
    let pixels = vec![0; (width.div_ceil(8) * height) as usize];
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    let address = address(name);
    PageFile { address, bytes }
}

fn colour(picture: &Picture, x: usize, y: usize) -> [u8; 3] {
    let at = (y * picture.width() as usize + x) * 4;
    picture.pixels()[at..at + 3].try_into().unwrap()
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255; 3];

/// Pictures that would keep the page from being drawn for long come after it.
#[test]
fn a_jump_to_a_large_picture_shows_the_page_first_and_the_picture_soon() {
    let images = [plain("large.png", 4000, 4000, RED)];
    let html = format!("{BLOCKS}<div style='height: 5000px'></div><img src=large.png width=200>");
    let mut page = open(&html, &images, SCREEN);
    draw(&mut page, SCREEN);
    assert!(!rest(&mut page));
    assert_eq!(page.picture_memory(), 0);
    scroll(&mut page, 1e6);
    assert_eq!(colour(&draw(&mut page, SCREEN), 100, 250), WHITE);
    assert!(rest(&mut page), "it says when to draw again");
    assert_eq!(colour(&draw(&mut page, SCREEN), 100, 250), RED);
    assert!(!rest(&mut page));
}

#[test]
fn at_most_256_mib_are_held_at_once_and_what_does_not_fit_keeps_its_space() {
    let images = [
        plain("red.png", 8192, 4096, RED),
        plain("blue.png", 8192, 4096, BLUE),
        plain("third.png", 8192, 4096, WHITE),
        plain("small.png", 40, 40, RED),
    ];
    let img = |name: &str, top: u32| {
        format!("<img src={name}.png style='position: absolute; left: 0; top: {top}px'>")
    };
    // Exactly the limit; one more does not fit beside them, and has to when they are gone.
    let html = [
        img("red", 0),
        img("blue", 100),
        img("third", 200),
        img("small", 9000),
    ];
    let mut page = open(&(BLOCKS.to_owned() + &html.concat()), &images, SCREEN);
    let drawn = |page: &mut Page| {
        draw(page, SCREEN);
        rest(page);
        assert!(page.picture_memory() <= 256 << 20);
        draw(page, SCREEN)
    };
    let picture = drawn(&mut page);
    assert_eq!(page.picture_memory(), 256 << 20);
    assert_eq!(
        [50, 150, 220].map(|y| colour(&picture, 10, y)),
        [RED, BLUE, BLUE]
    );
    scroll(&mut page, 1e6);
    let picture = drawn(&mut page);
    assert_eq!(colour(&picture, 10, 280), RED);
    assert!(page.picture_memory() < 1 << 20);
}

/// Scaling one while the page scrolls would hold that up.
#[test]
fn a_picture_below_the_screen_is_scaled_to_its_exact_size_before_it_is_seen() {
    let images = [striped(1, 300, 200)];
    let html = format!("{BLOCKS}<div style='height: 400px'></div><img src=1.png width=210>");
    let mut page = open(&html, &images, SCREEN);
    draw(&mut page, SCREEN);
    assert!(!rest(&mut page));
    // What it was made from is gone.
    assert_eq!(page.picture_memory(), 210 * 140 * 4);
    // At another size, the copy for the size before goes.
    let zoomed = Viewport {
        scale: 1.2,
        ..SCREEN
    };
    assert!(page.set_viewport(zoomed));
    draw(&mut page, zoomed);
    assert!(!rest(&mut page));
    assert_eq!(page.picture_memory(), 252 * 168 * 4);
}

/// Whoever draws a page again and again would otherwise never be done with it.
#[test]
fn drawing_a_page_again_leaves_nothing_new_to_do() {
    let images = [striped(1, 300, 200)];
    let below = [
        // Smaller, at its own size, larger, too large for a copy, and at two sizes.
        "<img src=1.png width=210>",
        "<img src=1.png>",
        "<img src=1.png width=450>",
        "<img src=1.png width=9000 height=9000>",
        "<img src=1.png width=210><img src=1.png width=190>",
        // Its icon.
        "<img src=missing.png width=60 height=60>",
    ];
    for below in below {
        let html = format!("{BLOCKS}<div style='height: 310px'></div>{below}");
        let mut page = open(&html, &images, SCREEN);
        draw(&mut page, SCREEN);
        rest(&mut page);
        draw(&mut page, SCREEN);
        assert_eq!(page.resumes_in(), None, "{below}");
        assert!(!page.work(Duration::ZERO), "{below}");
    }
}

#[test]
fn a_picture_looks_the_same_from_the_copy_that_is_kept_past_the_edge() {
    let images = [striped(1, 300, 200)];
    let page = |below: &str| {
        format!("{BLOCKS}<div style='height: 400px'></div><img src=1.png width=210>{below}")
    };
    // Alone it is one copy; shown at two sizes, what both are made from stays too.
    for below in ["", "<img src=1.png width=190>"] {
        let html = page(&format!("{below}<div style='height: 2000px'></div>"));
        let mut scrolled = open(&html, &images, SCREEN);
        draw(&mut scrolled, SCREEN);
        while rest(&mut scrolled) {}
        let mut at_once = whole(&html, &images);
        at_once.set_viewport(SCREEN);
        for y in [300.0, 200.0, 100.0, -150.0] {
            scroll(&mut scrolled, y);
            scroll(&mut at_once, y);
            let [one, other] = [&mut scrolled, &mut at_once].map(|page| draw(page, SCREEN));
            assert!(one.pixels() == other.pixels(), "{below} {y}");
        }
        // The same when it shows at another size than the one that was kept.
        let zoomed = Viewport {
            scale: 1.2,
            ..SCREEN
        };
        for page in [&mut scrolled, &mut at_once] {
            page.set_viewport(zoomed);
        }
        let [one, other] = [&mut scrolled, &mut at_once].map(|page| draw(page, zoomed));
        assert!(one.pixels() == other.pixels(), "{below}");
    }
}

#[test]
fn pictures_beside_the_screen_are_there_before_the_page_scrolls_to_them() {
    let images: Vec<PageFile> = (0..12).map(|n| striped(n, 300, 200)).collect();
    let img = |n: u32| {
        format!(
            "<img src={n}.png style='position: absolute; left: {}px'>",
            n * 300
        )
    };
    let html = BLOCKS.to_owned() + &(0..12).map(img).collect::<String>();
    let mut page = open(&html, &images, SCREEN);
    let mut same = whole(&html, &images);
    assert!(same.set_viewport(SCREEN));
    draw(&mut page, SCREEN);
    for _ in 0..30 {
        assert!(!rest(&mut page), "one came late");
        assert!(page.picture_memory() <= 7 * 300 * 200 * 4);
        for page in [&mut page, &mut same] {
            page.input(Input::Wheel { x: 100.0, y: 0.0 });
        }
        assert!(draw(&mut page, SCREEN) == draw(&mut same, SCREEN));
    }
}

#[test]
fn a_background_that_does_not_repeat_is_dropped_when_it_is_far_away() {
    let images = [striped(1, 300, 200)];
    let html = format!(
        "{BLOCKS}<div style='height: 5000px; background: url(1.png) no-repeat'></div>\
         <div style='height: 900px; width: 900px; background: url(1.png) repeat-x 0 700px'></div>"
    );
    let mut page = open(&html, &images, SCREEN);
    draw(&mut page, SCREEN);
    assert_eq!(page.picture_memory(), 300 * 200 * 4);
    scroll(&mut page, 2000.0);
    draw(&mut page, SCREEN);
    assert!(!rest(&mut page));
    assert_eq!(page.picture_memory(), 0);
    scroll(&mut page, 1e6);
    draw(&mut page, SCREEN);
    assert_eq!(page.picture_memory(), 300 * 200 * 4);
}

#[test]
fn a_page_shown_again_has_its_large_pictures_in_the_first_drawing() {
    let images = [plain("large.png", 4000, 4000, RED)];
    let html = format!("{BLOCKS}<img src=large.png width=200>");
    let mut page = open(&html, &images, SCREEN);
    draw(&mut page, SCREEN);
    rest(&mut page);
    page.set_hidden(true);
    page.set_hidden(false);
    assert_eq!(colour(&draw(&mut page, SCREEN), 100, 100), RED);
    assert!(!rest(&mut page));
}

#[test]
fn which_pictures_fit_does_not_depend_on_what_was_shown_before() {
    let images = [
        plain("red.png", 8192, 4096, RED),
        plain("blue.png", 8192, 4096, BLUE),
        plain("green.png", 8192, 4096, [0, 128, 0]),
    ];
    let img = |name: &str, top: u32| {
        format!("<img src={name}.png style='position: absolute; left: 0; top: {top}px'>")
    };
    // Below, only the last two show; above, all three, and there is room for two.
    let html = img("red", 0).replace("top: 0", "height: 300px; top: 0")
        + &img("blue", 200)
        + &img("green", 400)
        + "<div style='height: 6000px'></div>";
    let mut page = open(&(BLOCKS.to_owned() + &html), &images, SCREEN);
    let tall = Viewport {
        height: 500,
        ..SCREEN
    };
    assert!(page.set_viewport(tall));
    let shown = |page: &mut Page| {
        draw(page, tall);
        rest(page);
        let picture = draw(page, tall);
        [50, 250, 450].map(|y| colour(&picture, 10, y))
    };
    let first = shown(&mut page);
    assert_eq!(first, [RED, BLUE, BLUE]);
    scroll(&mut page, 350.0);
    shown(&mut page);
    scroll(&mut page, -350.0);
    assert_eq!(shown(&mut page), first);
}

/// All of them would keep the page from answering for long.
#[test]
fn one_drawing_decodes_only_so_many_small_pictures() {
    let dot = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";
    let tags: String = (0..6000)
        .map(|n| format!("<img src='{dot}#{n}' style='position: absolute; top: 5000px'>"))
        .collect();
    let mut page = open(&(BLOCKS.to_owned() + &tags), &[], SCREEN);
    draw(&mut page, SCREEN);
    assert_eq!(page.picture_memory(), 0);
    scroll(&mut page, 1e6);
    draw(&mut page, SCREEN);
    let at_once = page.picture_memory() / 4;
    assert!((1..6000).contains(&at_once), "{at_once}");
    rest(&mut page);
    draw(&mut page, SCREEN);
    assert_eq!(page.picture_memory(), 6000 * 4);
}

/// The page process gives up the page before for one that needs room.
#[test]
fn a_small_page_needs_no_room_at_any_moment_of_its_loading() {
    let mut page = Page::open(&address("page"), Sent::default(), Fonts::default());
    assert!(page.set_viewport(SCREEN));
    page.add(b"<!DOCTYPE html><title>Small</title><p>Text");
    page.end();
    loop {
        assert!(!page.needs_room());
        page.work(Duration::ZERO);
        while let Some(event) = page.next_event() {
            if event == Event::Complete {
                assert!(!page.needs_room());
                return;
            }
        }
    }
}

/// Only the first pictures are tried before the page is complete. A damaged one further down
/// is found soon after, and the page ends as if it had been known from the start.
#[test]
fn a_damaged_picture_far_down_is_found_after_the_page_is_complete() {
    const COUNT: u32 = 24;
    let mut files: Vec<PageFile> = (0..COUNT).map(|n| striped(n, 700, 700)).collect();
    let damaged = &mut files[20].bytes;
    damaged.truncate(damaged.len() / 2);
    let html: String = (0..COUNT)
        .map(|n| format!("<p>Before {n}<br><img src={n}.png>"))
        .collect();
    let mut page = open(&html, &files, SCREEN);
    draw(&mut page, SCREEN);
    scroll(&mut page, 6000.0);
    draw(&mut page, SCREEN);
    assert!(
        rest(&mut page),
        "nothing changed after the page was complete"
    );
    let mut expected = whole(&html, &files);
    assert!(expected.set_viewport(SCREEN));
    scroll(&mut expected, 6000.0);
    for _ in 0..16 {
        let (ours, theirs) = (draw(&mut page, SCREEN), draw(&mut expected, SCREEN));
        assert!(ours.pixels() == theirs.pixels());
        scroll(&mut page, 1000.0);
        scroll(&mut expected, 1000.0);
        rest(&mut page);
    }
}
