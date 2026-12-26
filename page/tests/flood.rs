//! Seam 2: a page process that sends the browser far more than a correct one does.
//!
//! These tests are in a program of their own and take turns, because they measure the
//! memory of this process, which plays the browser.
#![cfg(windows)]

use page_bridge::{
    host::{Change, HANG, PageProcess, SharedFonts, Status, Stop, TICK},
    message::{FONT_FILES, Opening, Sent},
    windows::{Launcher, Lockdown, Program, own_memory},
};
use page_program::Misbehaviour;
use std::{
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(20);
/// As good as endless.
const ENDLESS: u32 = u32::MAX;
const MIB: u64 = 1 << 20;

fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn launcher() -> Launcher {
    // LPAC, or what CI machines check, as in page_process.rs.
    let lockdown = match std::env::var("PAGE_LOCKDOWN").as_deref() {
        Ok("appcontainer") => Lockdown::AppContainer,
        _ => Lockdown::Lpac,
    };
    let program = Path::new(env!("CARGO_BIN_EXE_rust-browser-page"));
    let mut launcher = Launcher::new(lockdown, &[(Program::Page, program)]).unwrap();
    launcher.misbehave(Misbehaviour::Attack.name());
    launcher
}

fn shared_fonts() -> SharedFonts {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/fonts");
    let files = FONT_FILES.map(|name| std::fs::read(folder.join(name)).unwrap());
    SharedFonts::new(files.each_ref().map(Vec::as_slice)).unwrap()
}

/// A page process that takes orders, and how often it had the browser look.
struct Flooder {
    process: PageProcess,
    woken: Arc<AtomicU32>,
}

impl Flooder {
    /// Shows a page first.
    fn new(launcher: &Launcher, fonts: &SharedFonts) -> Flooder {
        let woken = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&woken);
        let wake = Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let process = PageProcess::start(launcher, fonts, wake).unwrap();
        let mut flooder = Flooder { process, woken };
        flooder.open();
        flooder.process.resize(320, 200, 1.0, 0).unwrap();
        flooder.until(|changes| changes.contains(&Change::Picture));
        flooder
    }

    fn open(&mut self) {
        self.process.open(Opening {
            address: "https://a.example/".into(),
            sent: Sent::default(),
            scroll: None,
        });
        self.process
            .add(b"<!DOCTYPE html><title>Flood</title><p>Text");
        self.process.end();
    }

    fn order(&mut self, what: &str, count: u32) {
        self.process.text(format!("flood {what} {count}"));
    }

    /// Looks whenever it is woken, as the browser does, until `done` holds for all that
    /// changed so far.
    fn until(&mut self, mut done: impl FnMut(&[Change]) -> bool) -> Vec<Change> {
        let since = Instant::now();
        let mut changes = Vec::new();
        loop {
            if self.woken.swap(0, Ordering::SeqCst) > 0 {
                changes.extend(self.process.pump());
                if done(&changes) {
                    return changes;
                }
            }
            assert!(
                since.elapsed() < WAIT,
                "nothing within {WAIT:?}: {} changes, {:?}",
                changes.len(),
                self.process.status()
            );
            thread::sleep(Duration::from_micros(200));
        }
    }

    /// The same for this long.
    fn look_for(&mut self, long: Duration) -> Vec<Change> {
        let since = Instant::now();
        let mut changes = Vec::new();
        while since.elapsed() < long {
            if self.woken.swap(0, Ordering::SeqCst) > 0 {
                changes.extend(self.process.pump());
            }
            thread::sleep(Duration::from_micros(200));
        }
        changes
    }
}

/// Waits until `done`, without looking at what any page process sent.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    let since = Instant::now();
    while !done() {
        assert!(since.elapsed() < WAIT, "not within {WAIT:?}: {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Says that a flood that was ordered is over.
fn is_over(change: &Change) -> bool {
    matches!(change, Change::Title(title) if title.starts_with("flood ") && title.ends_with(": 0"))
}

fn scrolls(changes: &[Change]) -> usize {
    let scrolled = |change: &&Change| matches!(change, Change::Scrolled(_));
    changes.iter().filter(scrolled).count()
}

#[test]
fn what_waits_while_the_browser_is_busy_stays_within_a_few_mib_and_nothing_is_lost() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    // 20 MiB of titles, and scroll positions, of which each takes far more memory than it
    // has contents.
    for (what, count) in [("titles", 10_000), ("scrolls", 100_000)] {
        let mut flooder = Flooder::new(&launcher, &fonts);
        let before = own_memory();
        flooder.order(what, count);
        thread::sleep(Duration::from_secs(1));
        let more = own_memory().saturating_sub(before);
        assert!(more < 4 * MIB, "{what}: {} KiB more", more >> 10);

        let changes = flooder.until(|changes| changes.iter().rev().take(9).any(is_over));
        let handled = match what {
            "titles" => {
                changes
                    .iter()
                    .filter(|c| matches!(c, Change::Title(_)))
                    .count()
                    - 1
            }
            _ => scrolls(&changes),
        };
        assert_eq!(handled, count as usize, "{what}");
        assert_eq!(flooder.process.status(), &Status::Running);
    }
}

#[test]
fn one_look_handles_a_part_and_the_browser_is_woken_for_the_rest() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    let mut flooder = Flooder::new(&launcher, &fonts);
    flooder.order("scrolls", 200);
    thread::sleep(Duration::from_millis(500));
    flooder.woken.store(0, Ordering::SeqCst);
    let first = scrolls(&flooder.process.pump());
    assert!((1..200).contains(&first), "{first} at once");
    // Nothing new arrives, and the clock alone would take seconds.
    let since = Instant::now();
    let changes = flooder.until(|changes| changes.iter().any(is_over));
    assert_eq!(first + scrolls(&changes), 200);
    assert!(
        since.elapsed() < Duration::from_secs(1),
        "{:?}",
        since.elapsed()
    );
}

#[test]
fn however_much_arrives_the_browser_is_woken_once_until_it_looks() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    let mut flooder = Flooder::new(&launcher, &fonts);
    flooder.look_for(Duration::from_millis(100));
    flooder.order("scrolls", 200);
    thread::sleep(Duration::from_millis(900));
    // Once for the messages and at most once by the clock.
    let woken = flooder.woken.load(Ordering::SeqCst);
    assert!((1..=2).contains(&woken), "woken {woken} times");
}

#[test]
fn each_look_copies_at_most_one_picture() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    let mut flooder = Flooder::new(&launcher, &fonts);
    flooder.order("pictures", 20);
    let (mut looks, mut copied) = (0, 0);
    while copied < 20 {
        assert!(looks < 10_000, "{copied} pictures");
        looks += 1;
        let pictures = flooder.process.pump();
        let pictures = pictures.iter().filter(|c| **c == Change::Picture).count();
        assert!(pictures <= 1, "{pictures} at once");
        copied += pictures;
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_page_process_is_not_hung_while_its_answer_waits_behind_its_messages() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    let mut flooder = Flooder::new(&launcher, &fonts);
    // Too many to wait in the browser, so it answers only once the browser goes on.
    flooder.order("scrolls", 1000);
    // Just before a question is due, so that it is asked behind the order.
    thread::sleep(Duration::from_millis(1100));
    let mut changes = flooder.process.pump();
    thread::sleep(HANG + Duration::from_secs(1));
    changes.extend(flooder.until(|changes| changes.iter().any(is_over)));
    changes.extend(flooder.look_for(Duration::from_millis(1200)));
    assert_eq!(scrolls(&changes), 1000);
    let hung = |change: &Change| matches!(change, Change::Hung | Change::Responding);
    assert!(!changes.iter().any(hung), "taken for hung");
}

#[test]
fn giving_picture_memory_back_fills_no_memory_when_the_page_process_does_not_read() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    for goes_back in [false, true] {
        let mut flooder = Flooder::new(&launcher, &fonts);
        flooder.order("pictures", ENDLESS);
        // It never opens this page, so its pictures are of the page before and are copied.
        flooder.open();
        if goes_back {
            // Nor does it hear of this, so none is of a page that counts any more.
            assert!(flooder.process.go_back());
        }
        flooder.look_for(Duration::from_millis(200));
        let before = own_memory();
        let mut pictures = 0;
        for _ in 0..30 {
            // What changed is dropped each time, as it takes memory here too.
            pictures += flooder.look_for(Duration::from_millis(100)).len();
        }
        let more = own_memory().saturating_sub(before);
        assert!(more < MIB, "{} KiB more", more >> 10);
        assert_eq!(pictures == 0, goes_back, "{pictures} pictures");
    }
}

#[test]
fn closing_one_that_waits_to_send_takes_no_time_and_leaves_nothing_behind() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    let mut flooder = Flooder::new(&launcher, &fonts);
    flooder.order("titles", ENDLESS);
    // Long enough that as much waits as may.
    thread::sleep(Duration::from_millis(500));
    let since = Instant::now();
    flooder.process.close();
    assert_eq!(flooder.process.pump(), [Change::Stopped(Stop::Closed)]);
    let took = since.elapsed();
    assert!(took < Duration::from_millis(100), "{took:?}");
    assert!(flooder.process.has_ended(WAIT));
    // A stopped tab keeps its page process's client, but none of its threads, which are
    // what can wake the browser.
    let woken = Arc::clone(&flooder.woken);
    wait_for("its threads end", || Arc::strong_count(&woken) == 2);
}

#[test]
fn one_that_never_stops_sending_is_still_found_hung_and_holds_no_other_up() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    let mut flooder = Flooder::new(&launcher, &fonts);
    let mut other = Flooder::new(&launcher, &fonts);
    flooder.order("titles", ENDLESS);
    let since = Instant::now();
    let mut slowest = Duration::ZERO;
    while !flooder.process.hung() {
        assert!(since.elapsed() < HANG * 2, "never hung");
        flooder.process.pump();
        // The other page opens again and again meanwhile.
        let asked = Instant::now();
        other.open();
        while !other.process.pump().contains(&Change::Picture) {
            assert!(asked.elapsed() < WAIT, "the other page does not open");
            flooder.process.pump();
        }
        slowest = slowest.max(asked.elapsed());
    }
    assert!(since.elapsed() >= HANG - TICK, "{:?}", since.elapsed());
    assert!(slowest < Duration::from_secs(1), "{slowest:?}");
    assert!(!other.process.hung());
    flooder.process.close_hung();
    assert!(flooder.process.has_ended(WAIT));
}

#[test]
fn one_that_never_stops_sending_is_still_ended_at_its_memory_limit() {
    let _turn = turn();
    let (mut launcher, fonts) = (launcher(), shared_fonts());
    let limit = 64 * MIB;
    launcher.check_memory_at(limit);
    let mut flooder = Flooder::new(&launcher, &fonts);
    // It takes memory while it sends.
    flooder.order("titles-and-grow", ENDLESS);
    flooder.until(|changes| changes.iter().any(|c| matches!(c, Change::Stopped(_))));
    assert_eq!(flooder.process.status(), &Status::Stopped(Stop::OverMemory));
}

/// A page process that shows a page and from now on reads nothing. The browser cannot
/// tell one that was suspended from one that was taken over and just stops reading.
fn one_that_reads_nothing(launcher: &Launcher, fonts: &SharedFonts) -> Flooder {
    let flooder = Flooder::new(launcher, fonts);
    flooder.process.suspend_for_tests(true).unwrap();
    flooder
}

#[test]
fn a_page_sent_in_tiny_pieces_fills_little_memory_when_the_page_process_does_not_read() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    let mut flooder = one_that_reads_nothing(&launcher, &fonts);
    let before = own_memory();
    flooder.process.open(Opening {
        address: "https://a.example/".into(),
        sent: Sent::default(),
        scroll: None,
    });
    // As a server can send it, one byte in each piece.
    for _ in 0..4 * MIB {
        flooder.process.add(b"x");
    }
    let more = own_memory().saturating_sub(before);
    assert!(more < 16 * MIB, "{} MiB for 4 MiB", more / MIB);
    assert_eq!(flooder.process.status(), &Status::Running);
}

#[test]
fn what_a_page_process_did_not_read_of_a_page_is_dropped_with_the_page() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    let mut flooder = one_that_reads_nothing(&launcher, &fonts);
    let before = own_memory();
    for _ in 0..8 {
        flooder.open();
        flooder.process.open(Opening {
            address: "https://a.example/".into(),
            sent: Sent::default(),
            scroll: None,
        });
        flooder.process.add(&vec![b'x'; 16 << 20]);
    }
    let more = own_memory().saturating_sub(before);
    assert!(more < 40 * MIB, "{} MiB for 16 MiB", more / MIB);
}

#[test]
fn a_page_process_for_which_too_much_waits_unread_is_ended() {
    let _turn = turn();
    let (launcher, fonts) = (launcher(), shared_fonts());
    let mut flooder = one_that_reads_nothing(&launcher, &fonts);
    let before = own_memory();
    flooder.process.open(Opening {
        address: "https://a.example/".into(),
        sent: Sent::default(),
        scroll: None,
    });
    // Far more than the rules let any page have.
    let piece = vec![b'x'; 1 << 20];
    let mut most = 0;
    for _ in 0..256 {
        flooder.process.add(&piece);
        most = most.max(own_memory().saturating_sub(before));
    }
    assert!(most < 128 * MIB, "{} MiB", most / MIB);
    flooder.until(|changes| changes.contains(&Change::Stopped(Stop::Hung)));
    assert!(flooder.process.has_ended(WAIT));
}
