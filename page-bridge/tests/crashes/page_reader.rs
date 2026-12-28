//! Reads what a page process that was taken over could say, the way the browser does: the
//! format's checks, and then what may come when. The crash tests
//! (page-bridge/tests/crashes.rs) and fuzzing (engine/fuzz/) share this.

use crate::messages::{PROCESS, with_headers};
use page_bridge::{
    message::{
        FileKind, FilePart, HEADER, MARKED_LINE, MAX_ADDRESS, MAX_COPIED, MAX_FILES, MAX_TITLE,
        MOST_FOUND, Notice, ReadError, Reader, ToBrowser,
    },
    session::{ACCESS_DENIED, MenuAbout, Outcome, Session, Wanted},
};

/// Reads the bytes twice: as they are, and as short messages whose headers are right.
pub fn page(bytes: &[u8]) {
    Browser::new().hear(bytes);
    Browser::new().hear(&with_headers(*b"RBpg", bytes));
}

/// A browser with one tab, which was clicked and scrolled. It opens a page of a site, and
/// one of its own in its place once that is complete. It gives a page every style sheet
/// that it asks for, and never a picture.
struct Browser {
    session: Session,
    page: Page,
    size: u32,
}

/// What the page before it is replaced may still do.
#[derive(Default)]
struct Page {
    number: u32,
    own: bool,
    clicks: u32,
    asked_menu: bool,
    /// It was asked for the marked text and has not answered.
    asked_copy: bool,
    /// The same for the marked line, for the find bar.
    asked_line: bool,
    opened: bool,
    files: u32,
    waits_for_a_picture: bool,
    forwards: bool,
    ready: bool,
    complete: bool,
    /// It was stopped or broke off, so that it may give way to the page before.
    stopped: bool,
    /// A page is kept until this one is ready.
    keeps_before: bool,
    /// It was stopped and gave way to that one, of which nothing more is loaded.
    went_back: bool,
}

impl Browser {
    fn new() -> Browser {
        let mut browser = Browser {
            session: Session::new(),
            page: Page::default(),
            size: 0,
        };
        browser.session.next_size();
        browser.size = browser.session.next_size();
        browser.open("https://a.example/");
        browser.session.next_ping();
        browser.session.wheel(1.0, 1.0);
        browser.session.motion_due();
        browser
    }

    fn open(&mut self, address: &str) {
        self.page = Page {
            number: self.session.next_page(address),
            own: address.starts_with("rust-browser:"),
            clicks: 1,
            asked_menu: true,
            asked_copy: true,
            asked_line: true,
            ..Page::default()
        };
        self.page.keeps_before = self.session.keeps_before();
        self.session.end();
        if self.page.own {
            self.session.stop_page();
        }
        self.page.stopped = self.page.own;
        self.session.clicked(std::time::Instant::now());
        self.session.ask_menu(std::time::Instant::now());
        self.session.ask_copy(std::time::Instant::now());
        self.session.ask_marked_line(std::time::Instant::now());
        self.session.find("words".into());
        self.session.find_next(true);
        self.session.find_due();
    }

    fn hear(&mut self, mut said: &[u8]) {
        let mut reader = Reader::new(PROCESS);
        loop {
            let before = said.len();
            let message = match reader.from_page(&mut said) {
                Ok(message) => message,
                Err(ReadError::Refused(_) | ReadError::Closed | ReadError::Io(_)) => break,
            };
            assert!(before - said.len() >= HEADER);
            let started = self.session.confirmed();
            let outcome = self.session.receive(message.clone());
            let confirms = ToBrowser::Started {
                refused: ACCESS_DENIED,
            };
            if let Outcome::Stop(_) = outcome {
                break;
            }
            assert_eq!(started, message != confirms, "{outcome:?}");
            self.does(outcome);
        }
        // Whatever it said last, a page process that is stopped stays that.
        self.session.receive(ToBrowser::StillHere { number: 9 });
        let after = self.session.receive(ToBrowser::Ready);
        assert!(self.session.stopped() && matches!(after, Outcome::Stop(_)));
    }

    /// Does what follows from a message, and checks that it may.
    fn does(&mut self, outcome: Outcome) {
        let page = &mut self.page;
        match outcome {
            Outcome::Confirmed | Outcome::StillHere | Outcome::MotionHandled => {}
            Outcome::Late => {}
            Outcome::MarkedLine(line) => {
                assert!(page.opened && std::mem::take(&mut page.asked_line));
                assert!(line.len() <= MARKED_LINE && !line.contains(char::is_control));
            }
            Outcome::Found(found) => {
                assert!(page.opened && found.current <= found.count && found.count <= MOST_FOUND);
                self.session.find_due();
            }
            Outcome::Opened => {
                assert!(!page.opened);
                page.opened = true;
            }
            Outcome::GiveBack { size } => assert!(!page.opened && size == self.size),
            Outcome::Copy { size, .. } => {
                assert!(page.opened && page.ready || page.keeps_before);
                assert_eq!(size, self.size);
            }
            Outcome::Title(title) => assert!(page.opened && title.len() <= MAX_TITLE),
            Outcome::Notice(notice) => {
                assert!(page.opened);
                page.stopped |= notice == Notice::Incomplete;
            }
            Outcome::StyleSheetMissing { file, .. } => {
                assert!(page.opened);
                assert!(file.is_none_or(|file| (1..=page.files).contains(&file.number())));
            }
            Outcome::Forwards(address) => {
                assert!(page.opened && address.len() <= MAX_ADDRESS);
                assert!(!page.complete || page.went_back);
                assert!(!std::mem::replace(&mut page.forwards, true));
            }
            Outcome::Scrolled(to) | Outcome::ScrolledBefore { to, .. } => {
                assert!(page.opened && to.iter().all(|at| *at >= 0.0 && at.is_finite()));
            }
            Outcome::LinkFollowed { .. } => {
                assert!(page.opened && page.ready && page.clicks > 0);
                page.clicks -= 1;
            }
            // The one question it was asked.
            Outcome::MenuAt(MenuAbout { marked, link }) => {
                assert!(page.opened && page.asked_menu);
                assert!(link.is_none() && !marked || page.ready);
                page.asked_menu = false;
            }
            Outcome::MoreText => assert!(page.opened && page.ready && page.asked_copy),
            Outcome::Copied(copied) => {
                assert!(page.opened && page.asked_copy);
                let length = copied.map_or(0, |text| text.len());
                assert!(length == 0 || page.ready && length <= MAX_COPIED);
                page.asked_copy = false;
            }
            Outcome::Wanted(Wanted {
                file,
                kind,
                address,
            }) => {
                // Also once it is complete: another size can need other pictures.
                assert!(page.opened);
                page.files += 1;
                assert_eq!(file.number(), page.files);
                assert!(page.files as usize <= MAX_FILES);
                let own = page.own && address.is_own();
                assert!(own || address.scheme() == "https", "{address:?}");
                assert!(!address.as_str().contains('#'));
                if kind == FileKind::Picture {
                    page.waits_for_a_picture = true;
                    return;
                }
                assert!(self.session.may_tell(file, &FilePart::Contents(vec![1])));
                assert!(self.session.may_tell(file, &FilePart::Whole));
                assert!(!self.session.may_tell(file, &FilePart::Whole));
            }
            Outcome::Ready => {
                assert!(page.opened && !page.ready);
                page.ready = true;
            }
            Outcome::BeforeGone => {
                assert!(page.keeps_before);
                page.keeps_before = false;
            }
            Outcome::PageGone => panic!("the browser went back to no page"),
            Outcome::NoText => {
                assert!(page.stopped && page.opened && !page.ready && !page.went_back);
                assert!(!page.waits_for_a_picture);
                page.went_back = true;
                page.forwards = false;
                (page.ready, page.complete) = (page.keeps_before, true);
                page.keeps_before = false;
            }
            Outcome::Complete => {
                assert!(page.opened && page.ready && !page.complete);
                assert!(!page.waits_for_a_picture);
                page.complete = true;
                if page.number == 1 {
                    self.open("rust-browser:test/start");
                }
            }
            Outcome::Stop(_) => unreachable!("it is no longer heard"),
        }
    }
}
