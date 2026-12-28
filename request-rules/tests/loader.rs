//! What a tab loads, in which order and how much of it, without any server: the tests
//! say what one would. In `fetching/tests/local_server.rs` the same rules meet a real
//! one.

use FileKind::{Picture, StyleSheet};
use request_rules::{
    Answer, Connections, End, Failure, FileId, FileKind, Impossible, Load, Loader, OtherKind, Part,
    Reason, Refusal, Request, RequestId, Rules, Step,
};
use std::time::{Duration, Instant};
use web_address::WebAddress;

const MIB: usize = 1024 * 1024;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
/// As much as the library that fetches hands on at once.
const PIECE: usize = 64 * 1024;

/// A request that was sent and has not ended.
#[derive(Debug)]
struct Sent {
    id: RequestId,
    connections: Connections,
    request: Request,
    wait: Duration,
}

impl Sent {
    fn address(&self) -> String {
        format!("{}{}", self.request.host, self.request.target)
    }
}

/// A tab in which everything it is told to do is done at once.
struct Tab {
    loader: Loader,
    under_way: Vec<Sent>,
    /// The number of requests ever sent.
    sent: usize,
    /// What the page process got, without the contents.
    said: Vec<Step>,
    /// How many bytes of contents it got.
    passed_on: usize,
    now: Instant,
}

impl Tab {
    /// Shows the page `https://a.example/`, which is empty and has ended.
    fn new() -> Tab {
        let mut tab = Tab::on("https://a.example/");
        tab.finish("a.example/", b"");
        tab
    }

    /// Has asked for this page.
    fn on(address: &str) -> Tab {
        let mut tab = Tab {
            loader: Loader::new(Rules::new("0.24.0")),
            under_way: Vec::new(),
            sent: 0,
            said: Vec::new(),
            passed_on: 0,
            now: Instant::now(),
        };
        tab.open(address);
        tab
    }

    fn open(&mut self, address: &str) {
        self.load(address, Load::Open);
    }

    fn load(&mut self, address: &str, load: Load) {
        self.loader.open(&read(address), load, self.now);
        self.go();
    }

    /// Opens a page of `https://a.example/`, which is empty and has ended.
    fn move_on(&mut self, load: Load) {
        self.load("https://a.example/next", load);
        self.finish("a.example/next", b"");
    }

    /// Takes all steps.
    fn go(&mut self) {
        while let Some(step) = self.loader.next_step() {
            match step {
                Step::Ask {
                    id,
                    connections,
                    request,
                    wait,
                } => {
                    self.sent += 1;
                    self.under_way.push(Sent {
                        id,
                        connections,
                        request,
                        wait,
                    });
                }
                Step::End(id) => self.over(id),
                Step::PageContents(piece) | Step::File(_, Part::Contents(piece)) => {
                    self.passed_on += piece.len();
                }
                step => self.said.push(step),
            }
        }
    }

    fn over(&mut self, id: RequestId) {
        let before = self.under_way.len();
        self.under_way.retain(|sent| sent.id != id);
        assert_eq!(self.under_way.len(), before - 1, "it was not under way");
    }

    fn sent_to(&self, address: &str) -> &Sent {
        let mut sent = self.under_way.iter();
        let sent = sent.find(|sent| sent.address() == address);
        sent.unwrap_or_else(|| panic!("{address} is not under way"))
    }

    /// What is asked for now, in the order in which it was.
    fn now(&self) -> Vec<String> {
        self.under_way.iter().map(Sent::address).collect()
    }

    fn want(&mut self, address: &str, kind: FileKind) -> FileId {
        let file = self.loader.want(&read(address), kind).unwrap();
        self.go();
        file
    }

    fn answer(&mut self, address: &str, status: u16, headers: &[(&str, &str)]) {
        let headers = headers.iter();
        let headers = headers.map(|(name, value)| ((*name).to_owned(), value.as_bytes().to_vec()));
        let answer = Answer {
            status,
            headers: headers.collect(),
        };
        let id = self.sent_to(address).id;
        self.loader.answered(id, Ok(&answer)).unwrap();
        self.go();
    }

    fn fail(&mut self, address: &str, failure: Failure) {
        let id = self.sent_to(address).id;
        self.over(id);
        self.loader.answered(id, Err(failure)).unwrap();
        self.go();
    }

    /// Answers with contents of the type that is wanted.
    fn start(&mut self, address: &str) -> RequestId {
        let sent = self.sent_to(address);
        let id = sent.id;
        let mut headers = sent.request.headers.iter();
        let accept = headers.find(|(name, _)| name == "Accept").unwrap();
        let accept = accept.1.clone();
        self.answer(address, 200, &[("content-type", &accept)]);
        id
    }

    /// Whether the request goes on after this piece of its contents.
    fn piece(&mut self, id: RequestId, piece: &[u8]) -> bool {
        self.loader.arrived(id, Ok(Some(piece))).unwrap();
        self.go();
        self.under_way.iter().any(|sent| sent.id == id)
    }

    fn end(&mut self, id: RequestId) {
        self.over(id);
        self.loader.arrived(id, Ok(None)).unwrap();
        self.go();
    }

    /// Everything arrives, if it is wanted.
    fn finish(&mut self, address: &str, contents: &[u8]) {
        let id = self.start(address);
        if contents.chunks(PIECE).all(|piece| self.piece(id, piece)) {
            self.end(id);
        }
    }

    /// Finishes everything, the oldest request first.
    fn finish_all(&mut self) {
        while let Some(first) = self.now().first() {
            self.finish(first, PNG);
        }
    }

    /// How this file ended.
    fn result(&self, file: FileId) -> Option<Result<(), Reason>> {
        let mut results = self.said.iter().filter_map(|step| match step {
            Step::File(id, Part::Whole) if *id == file => Some(Ok(())),
            Step::File(id, Part::Missing(reason)) if *id == file => Some(Err(*reason)),
            _ => None,
        });
        let result = results.next();
        assert_eq!(results.next(), None, "it ended twice");
        result
    }

    fn all_are(&self, files: &[FileId], result: Option<Result<(), Reason>>) -> bool {
        files.iter().all(|file| self.result(*file) == result)
    }
}

fn read(address: &str) -> WebAddress {
    WebAddress::parse(address).unwrap()
}

/// A picture of this many bytes.
fn picture(length: usize) -> Vec<u8> {
    let mut picture = PNG.to_vec();
    picture.resize(length, 0);
    picture
}

/// Loads this many bytes of pictures.
fn pictures(tab: &mut Tab, mut bytes: usize) -> Vec<FileId> {
    let mut files = Vec::new();
    while bytes > 0 {
        let length = bytes.min(8 * MIB);
        files.push(tab.want("https://a.example/x", Picture));
        tab.finish("a.example/x", &picture(length));
        bytes -= length;
    }
    files
}

const WHOLE: Option<Result<(), Reason>> = Some(Ok(()));
const TOO_LARGE: Option<Result<(), Reason>> = Some(Err(Reason::TooLarge));
const TOO_MUCH: Option<Result<(), Reason>> = Some(Err(Reason::TooMuch));

#[test]
fn two_requests_at_once_for_a_server_and_eight_for_a_tab() {
    let mut tab = Tab::new();
    for host in 'b'..='f' {
        for path in 1..=3 {
            tab.want(&format!("https://{host}.example/{path}"), Picture);
        }
    }
    let first = ["b", "c", "d", "e"].into_iter();
    let first = first.flat_map(|host| [1, 2].map(|path| format!("{host}.example/{path}")));
    assert_eq!(tab.now(), first.collect::<Vec<_>>());
    // Each that ends makes room for the first that may go.
    tab.finish("c.example/2", PNG);
    assert_eq!(tab.now().last().unwrap(), "c.example/3");
    tab.finish("c.example/1", PNG);
    // The servers before it are all asked twice still.
    assert_eq!(tab.now().last().unwrap(), "f.example/1");
    assert_eq!(tab.now().len(), 8);
    // A failure makes room too.
    tab.fail("b.example/1", Failure::NoConnection);
    assert_eq!(tab.now().last().unwrap(), "b.example/3");
}

#[test]
fn the_page_itself_is_one_of_them() {
    let mut tab = Tab::on("https://a.example/");
    let page = tab.start("a.example/");
    assert!(tab.piece(page, b"<p>"));
    for host in ["a", "a", "b", "b", "c", "c", "d", "d", "e"] {
        tab.want(&format!("https://{host}.example/x"), Picture);
    }
    let now = |tab: &Tab| {
        let now = tab.now();
        let here = now.iter().filter(|address| address.starts_with("a."));
        (now.len(), here.count())
    };
    assert_eq!(now(&tab), (8, 2));
    tab.end(page);
    assert_eq!(now(&tab), (8, 2));
}

#[test]
fn style_sheets_go_before_waiting_pictures_and_pictures_in_page_order() {
    let mut tab = Tab::new();
    for path in ["1.png", "2.png", "3.png", "4.png"] {
        tab.want(&format!("https://a.example/{path}"), Picture);
    }
    for path in ["1.css", "2.css"] {
        tab.want(&format!("https://a.example/{path}"), StyleSheet);
    }
    let mut order = tab.now();
    while let Some(first) = tab.now().first() {
        tab.finish(first, PNG);
        let now = tab.now().into_iter();
        order.extend(
            now.filter(|address| !order.contains(address))
                .collect::<Vec<_>>(),
        );
    }
    let expected = ["1.png", "2.png", "1.css", "2.css", "3.png", "4.png"];
    assert_eq!(order, expected.map(|path| format!("a.example/{path}")));
}

#[test]
fn a_file_that_moves_to_a_busy_server_waits_there() {
    let mut tab = Tab::new();
    let moving = tab.want("https://b.example/moving", Picture);
    for path in 1..=4 {
        tab.want(&format!("https://c.example/{path}"), Picture);
    }
    let there = [("location", "https://c.example/moved")];
    tab.answer("b.example/moving", 302, &there);
    assert_eq!(tab.now(), ["c.example/1", "c.example/2"]);
    tab.finish("c.example/1", PNG);
    // It comes before those that are named after it.
    assert_eq!(tab.now(), ["c.example/2", "c.example/moved"]);
    tab.finish("c.example/moved", PNG);
    assert_eq!(tab.result(moving), WHOLE);
}

#[test]
fn a_file_is_asked_for_once_more_where_a_page_would_be() {
    let mut tab = Tab::new();
    let file = tab.want("https://b.example/x", StyleSheet);
    let other = tab.want("https://b.example/y", StyleSheet);
    tab.want("https://b.example/z", StyleSheet);
    let busy = [("retry-after", "5")];
    tab.answer("b.example/x", 429, &busy);
    // It keeps its place: a busy server is not asked for more meanwhile.
    assert_eq!(tab.now(), ["b.example/y", "b.example/x"]);
    assert_eq!(tab.sent_to("b.example/x").wait, Duration::from_secs(5));
    tab.answer("b.example/x", 429, &busy);
    let missing = Some(Err(Reason::Refused(Refusal::NotFound)));
    assert_eq!(tab.result(file), missing);

    let ended = Failure::KeptConnectionEnded;
    assert!(!tab.sent_to("b.example/y").request.new_connection);
    tab.fail("b.example/y", ended);
    assert!(tab.sent_to("b.example/y").request.new_connection);
    tab.fail("b.example/y", ended);
    assert_eq!(tab.result(other), Some(Err(Reason::Failed(ended))));
}

#[test]
fn a_file_moves_at_most_20_times() {
    let too_often = Some(Err(Reason::Refused(Refusal::TooManyRedirects)));
    for (moves, expected) in [(20, WHOLE), (21, too_often)] {
        let mut tab = Tab::new();
        let file = tab.want("https://a.example/0", Picture);
        for next in 1..=moves {
            let from = format!("a.example/{}", next - 1);
            tab.answer(&from, 302, &[("location", &format!("/{next}"))]);
        }
        tab.finish_all();
        assert_eq!(tab.result(file), expected);
    }
}

#[test]
fn a_style_sheet_over_4_mib_and_a_picture_over_16_mib_are_missing() {
    for (kind, most) in [(StyleSheet, 4 * MIB), (Picture, 16 * MIB)] {
        for (length, expected) in [
            (most - 1, WHOLE),
            (most, WHOLE),
            (most + 1, TOO_LARGE),
            (most + 2 * PIECE, TOO_LARGE),
        ] {
            let mut tab = Tab::new();
            let file = tab.want("https://a.example/x", kind);
            let next = tab.want("https://a.example/y", kind);
            tab.finish("a.example/x", &picture(length));
            assert_eq!(tab.result(file), expected, "{kind:?} {length}");
            // It costs only itself.
            assert_eq!(tab.now(), ["a.example/y"]);
            tab.finish("a.example/y", PNG);
            assert_eq!(tab.result(next), WHOLE);
        }
    }
}

#[test]
fn a_page_loads_at_most_56_mib_of_pictures() {
    let mut tab = Tab::new();
    let files = pictures(&mut tab, 56 * MIB);
    assert!(tab.all_are(&files, WHOLE));
    // Three more, one of which has just begun to arrive.
    let more = [1, 2, 3].map(|path| tab.want(&format!("https://a.example/{path}"), Picture));
    let sheet = tab.want("https://a.example/a.css", StyleSheet);
    let begun = tab.start("a.example/1");
    assert!(!tab.piece(begun, PNG));
    assert!(tab.all_are(&more, TOO_MUCH));
    let last = tab.want("https://a.example/4", Picture);
    assert_eq!(tab.result(last), TOO_MUCH);
    // Style sheets have the rest.
    assert_eq!(tab.now(), ["a.example/a.css"]);
    tab.finish("a.example/a.css", &picture(4 * MIB));
    assert_eq!(tab.result(sheet), WHOLE);
}

#[test]
fn a_page_loads_at_most_64_mib_in_all() {
    for over in [0, 1] {
        let mut tab = Tab::on("https://a.example/");
        tab.finish("a.example/", &vec![b'x'; 3 * MIB]);
        let files = pictures(&mut tab, 56 * MIB);
        assert!(tab.all_are(&files, WHOLE));
        let first = tab.want("https://a.example/1.css", StyleSheet);
        tab.finish("a.example/1.css", &picture(4 * MIB));
        assert_eq!(tab.result(first), WHOLE);
        let last = tab.want("https://a.example/2.css", StyleSheet);
        tab.finish("a.example/2.css", &picture(MIB + over));
        let more = tab.want("https://a.example/3.css", StyleSheet);
        if over == 0 {
            assert_eq!(tab.result(last), WHOLE);
            assert_eq!(tab.passed_on, 64 * MIB);
            assert_eq!(tab.now(), ["a.example/3.css"]);
        } else {
            assert!(tab.all_are(&[last, more], TOO_MUCH));
            assert_eq!(tab.now(), [""; 0]);
        }
    }
}

/// Its files were faster, so the page is what no longer fits.
#[test]
fn a_page_that_reaches_the_total_shows_its_beginning() {
    let mut tab = Tab::on("https://a.example/");
    let page = tab.start("a.example/");
    assert!(tab.piece(page, b"<p>"));
    pictures(&mut tab, 56 * MIB);
    let sheet = tab.want("https://a.example/a.css", StyleSheet);
    tab.finish("a.example/a.css", &picture(4 * MIB));
    assert_eq!(tab.result(sheet), WHOLE);
    let waiting = tab.want("https://a.example/b.css", StyleSheet);
    for piece in vec![b'x'; 4 * MIB - 3].chunks(PIECE) {
        assert!(tab.piece(page, piece));
    }
    assert!(!tab.piece(page, b"xy"));
    assert_eq!(tab.passed_on, 64 * MIB);
    assert!(tab.said.contains(&Step::PageEnd(End::TooLong)));
    assert_eq!(tab.result(waiting), TOO_MUCH);
    assert_eq!(tab.now(), [""; 0]);
}

#[test]
fn a_file_that_turns_out_missing_counts_with_what_arrived() {
    let mut tab = Tab::new();
    for _ in 0..3 {
        let file = tab.want("https://a.example/x", Picture);
        tab.finish("a.example/x", &picture(16 * MIB + 1));
        assert_eq!(tab.result(file), TOO_LARGE);
    }
    let files = pictures(&mut tab, 8 * MIB - 3);
    assert!(tab.all_are(&files, WHOLE));
    let last = tab.want("https://a.example/x", Picture);
    let id = tab.start("a.example/x");
    assert!(!tab.piece(id, b"G"));
    assert_eq!(tab.result(last), TOO_MUCH);
}

#[test]
fn a_page_makes_at_most_900_requests_for_pictures_and_1000_in_all() {
    let mut tab = Tab::new();
    // Two for each, as every one has moved.
    let new = [("location", "/new")];
    for _ in 0..449 {
        let file = tab.want("https://a.example/old", Picture);
        tab.answer("a.example/old", 302, &new);
        tab.finish("a.example/new", PNG);
        assert_eq!(tab.result(file), WHOLE);
    }
    // The last two, so there is none left for one that has moved.
    let moves = tab.want("https://a.example/old", Picture);
    let stays = tab.want("https://a.example/stays", Picture);
    assert_eq!(tab.sent, 901);
    tab.answer("a.example/old", 302, &new);
    let later = tab.want("https://a.example/later", Picture);
    assert!(tab.all_are(&[moves, later], TOO_MUCH));
    tab.finish("a.example/stays", PNG);
    assert_eq!(tab.result(stays), WHOLE);

    // The page itself was the first of all.
    for _ in 0..98 {
        let sheet = tab.want("https://a.example/a.css", StyleSheet);
        tab.finish("a.example/a.css", b"b{}");
        assert_eq!(tab.result(sheet), WHOLE);
    }
    let last = tab.want("https://a.example/a.css", StyleSheet);
    assert_eq!(tab.sent, 1000);
    let more = tab.want("https://a.example/b.css", StyleSheet);
    assert_eq!(tab.result(more), TOO_MUCH);
    tab.finish("a.example/a.css", b"b{}");
    assert_eq!(tab.result(last), WHOLE);
    assert_eq!(tab.sent, 1000);
}

#[test]
fn pictures_give_way_to_style_sheets_that_come_late() {
    let mut tab = Tab::new();
    let mut want = |number, address, kind| -> Vec<_> {
        (0..number).map(|_| tab.want(address, kind)).collect()
    };
    let pictures = want(901, "https://a.example/x", Picture);
    let sheets = want(200, "https://a.example/a.css", StyleSheet);
    // Said at once: there could never have been a request for it.
    assert_eq!(tab.result(pictures[900]), TOO_MUCH);
    tab.finish_all();
    assert_eq!(tab.sent, 1000);
    assert!(tab.all_are(&sheets, WHOLE));
    // Those left out are the last ones.
    assert!(tab.all_are(&pictures[..799], WHOLE));
    assert!(tab.all_are(&pictures[799..], TOO_MUCH));
}

#[test]
fn a_page_has_at_most_256_style_sheets() {
    let mut tab = Tab::new();
    // Not one of them: nobody is asked for it.
    tab.want("https://localhost/a.css", StyleSheet);
    let sheets: Vec<_> = (0..257)
        .map(|_| tab.want("https://a.example/a.css", StyleSheet))
        .collect();
    let picture = tab.want("https://a.example/x", Picture);
    tab.finish_all();
    assert!(tab.all_are(&sheets[..256], WHOLE));
    assert_eq!(tab.result(sheets[256]), TOO_MUCH);
    assert_eq!(tab.result(picture), WHOLE);
}

#[test]
fn the_requests_of_a_page_that_was_left_end_and_count_no_more() {
    let mut tab = Tab::new();
    for _ in 0..3 {
        tab.want("https://b.example/x", Picture);
        tab.finish("b.example/x", &picture(16 * MIB));
    }
    let files = [1, 2, 3].map(|path| tab.want(&format!("https://a.example/{path}"), Picture));
    let begun = tab.start("a.example/1");
    let asked = tab.sent_to("a.example/2").id;
    tab.open("https://a.example/next");
    // The one that waited is not asked for either.
    assert_eq!(tab.now(), ["a.example/next"]);
    tab.finish("a.example/next", b"");

    // What is still said about them counts for nothing.
    tab.loader.arrived(begun, Ok(Some(PNG))).unwrap();
    tab.loader.arrived(begun, Ok(None)).unwrap();
    tab.loader.answered(asked, Err(Failure::NoAnswer)).unwrap();
    tab.go();
    assert!(tab.all_are(&files, None));
    // The new page may load as much as any other.
    let files = pictures(&mut tab, 56 * MIB);
    assert!(tab.all_are(&files, WHOLE));

    tab.want("https://a.example/x", Picture);
    tab.loader.leave();
    tab.go();
    assert_eq!(tab.now(), [""; 0]);
    let more = tab.loader.want(&read("https://a.example/"), Picture);
    assert_eq!(more, Err(Impossible));
}

#[test]
fn what_was_still_to_be_done_for_a_page_that_was_left_is_not_done() {
    let mut tab = Tab::new();
    let file = tab.loader.want(&read("https://a.example/x"), Picture);
    assert!(file.is_ok());
    // Before any step was taken.
    tab.loader
        .open(&read("https://a.example/next"), Load::Open, tab.now);
    // Nor does the request end that nobody ever heard of: it would not be under way.
    tab.go();
    assert_eq!(tab.now(), ["a.example/next"]);
}

#[test]
fn an_address_that_is_refused_leaves_the_page_too() {
    let mut tab = Tab::new();
    tab.want("https://a.example/x", Picture);
    tab.open("https://localhost/");
    let refused = no_page(Reason::Refused(Refusal::LocalName), "https://localhost/");
    assert_eq!(tab.said.last(), Some(&refused));
    assert_eq!(tab.now(), [""; 0]);
}

fn no_page(reason: Reason, at: &str) -> Step {
    let at = read(at);
    Step::NoPage { reason, at }
}

/// The browser says so on its own page, and an `http` address there means that the site
/// has no secure connection.
#[test]
fn where_there_was_no_page_is_told_as_it_was_named() {
    let failed = Reason::Failed(Failure::NoConnection);
    let mut tab = Tab::on("http://a.example/x#y");
    tab.fail("a.example/x", Failure::NoConnection);
    assert_eq!(tab.said, [no_page(failed, "http://a.example/x#y")]);

    // Each address it moves to takes the place of the one before.
    let mut tab = Tab::on("http://a.example/");
    tab.answer("a.example/", 301, &[("location", "https://b.example/1")]);
    tab.answer("b.example/1", 302, &[("location", "http://c.example/2")]);
    tab.fail("c.example/2", Failure::NoConnection);
    assert_eq!(tab.said, [no_page(failed, "http://c.example/2")]);

    // Also one that is refused, and what is wrong with an answer is so where it came from.
    for (location, reason, at) in [
        (
            "https://localhost/a",
            Refusal::LocalName,
            "https://localhost/a",
        ),
        (
            "//b.example:8443/",
            Refusal::Port,
            "https://b.example:8443/",
        ),
        ("mailto:a@b.example", Refusal::Scheme, "mailto:a@b.example"),
        ("https://[1/", Refusal::NoNewAddress, "https://a.example/"),
    ] {
        let mut tab = Tab::on("https://a.example/");
        tab.answer("a.example/", 301, &[("location", location)]);
        assert_eq!(
            tab.said,
            [no_page(Reason::Refused(reason), at)],
            "{location}"
        );
    }
    let mut tab = Tab::on("https://a.example/");
    tab.answer("a.example/", 301, &[("location", "/b")]);
    tab.answer("a.example/b", 200, &[]);
    let refused = Reason::Refused(Refusal::NotHtml(OtherKind::Unclear));
    assert_eq!(tab.said, [no_page(refused, "https://a.example/b")]);
    // Nothing of its contents had come.
    let mut tab = Tab::on("https://a.example/c");
    let page = tab.start("a.example/c");
    tab.over(page);
    tab.loader.arrived(page, Err(Failure::BrokeOff)).unwrap();
    tab.go();
    let failed = Reason::Failed(Failure::BrokeOff);
    assert_eq!(tab.said, [no_page(failed, "https://a.example/c")]);
}

/// A site that cannot be reached is not asked again in another way, such as without
/// encryption: a VPN that stands in the way does not lower the protection.
#[test]
fn a_page_that_failed_is_not_asked_for_again() {
    use request_rules::CertificateProblem::WrongName;
    for failure in [
        Failure::NameNotFound,
        Failure::NotPublic,
        Failure::NoConnection,
        Failure::NoAnswer,
        Failure::Encryption,
        Failure::Certificate(WrongName),
        Failure::BadAnswer,
        Failure::ProcessEnded,
    ] {
        for address in ["https://a.example/", "http://a.example/"] {
            let mut tab = Tab::on(address);
            tab.fail("a.example/", failure);
            assert_eq!(tab.said, [no_page(Reason::Failed(failure), address)]);
            assert_eq!(tab.now(), [""; 0], "{failure:?}");
        }
    }
}

const ENDED: Option<Result<(), Reason>> = Some(Err(Reason::Failed(Failure::ProcessEnded)));

#[test]
fn a_page_that_is_cut_off_keeps_what_arrived_and_loads_nothing_more() {
    let mut tab = Tab::new();
    let here = tab.want("https://a.example/here", Picture);
    tab.finish("a.example/here", PNG);
    let files: Vec<_> = (1..=4)
        .map(|n| tab.want(&format!("https://a.example/{n}"), Picture))
        .collect();
    // Two are under way, one of them partly here, and two wait.
    let partly = tab.start("a.example/1");
    tab.piece(partly, PNG);
    assert_eq!(tab.now().len(), 2);
    tab.loader.cut_off(Failure::ProcessEnded);
    tab.go();
    assert_eq!(tab.now(), [""; 0]);
    assert_eq!(tab.result(here), WHOLE);
    assert!(tab.all_are(&files, ENDED));
    // A page that is still being read may want more.
    let sent = tab.sent;
    let late = tab.want("https://a.example/late", StyleSheet);
    assert_eq!(tab.result(late), ENDED);
    assert_eq!(tab.sent, sent);
    // Only that page is.
    tab.open("https://a.example/next");
    tab.finish("a.example/next", b"");
    let next = tab.want("https://a.example/5", Picture);
    tab.finish("a.example/5", PNG);
    assert_eq!(tab.result(next), WHOLE);
}

#[test]
fn a_page_cut_off_while_it_arrives_ends_there_and_one_without_an_answer_never_was() {
    let mut tab = Tab::on("https://a.example/");
    let page = tab.start("a.example/");
    tab.piece(page, b"ab");
    tab.loader.cut_off(Failure::Ended);
    tab.go();
    let end = Step::PageEnd(End::Incomplete(Failure::Ended));
    assert_eq!(tab.said.last(), Some(&end));
    assert_eq!((tab.passed_on, tab.now().len()), (2, 0));

    for answered in [false, true] {
        let mut tab = Tab::on("https://a.example/");
        if answered {
            tab.start("a.example/");
        }
        tab.loader.cut_off(Failure::ProcessEnded);
        tab.go();
        let failed = Reason::Failed(Failure::ProcessEnded);
        let nothing = no_page(failed, "https://a.example/");
        assert_eq!((tab.said, tab.under_way.len()), (vec![nothing], 0));
    }
}

#[test]
fn what_was_still_to_be_asked_when_a_page_is_cut_off_is_not_asked() {
    let mut tab = Tab::new();
    let file = tab.loader.want(&read("https://a.example/1"), Picture);
    // The request fails with the process, and the next one would be sent to a new one.
    tab.loader.cut_off(Failure::ProcessEnded);
    let sent = tab.sent;
    tab.go();
    assert_eq!(tab.sent, sent);
    assert_eq!(tab.result(file.unwrap()), ENDED);
}

#[test]
fn connections_are_for_the_one_site_that_the_tab_shows() {
    let mut tab = Tab::on("https://a.example/");
    let used = |tab: &Tab| tab.under_way.last().unwrap().connections;
    let first = used(&tab);
    tab.finish("a.example/", b"");
    // Files from anywhere, and other pages of the site.
    tab.want("https://b.example/x", Picture);
    assert_eq!(used(&tab), first);
    tab.open("http://a.example/2");
    assert_eq!(used(&tab), first);
    tab.finish("a.example/2", b"");
    // Another site, and back again.
    tab.open("https://b.example/");
    let second = used(&tab);
    assert_ne!(second, first);
    tab.answer("b.example/", 302, &[("location", "https://a.example/3")]);
    let third = used(&tab);
    assert!(third != first && third != second);
    // Nor are those of another tab ever the same, whoever fetches for both.
    let other = used(&Tab::on("https://a.example/"));
    assert!(![first, second, third].contains(&other));
}

#[test]
fn no_page_process_as_we_ship_it_asks_for_these() {
    let mut tab = Tab::new();
    for address in [
        "http://a.example/x",
        "data:image/png,x",
        "file:///C:/x.png",
        "rust-browser:test/x.png",
    ] {
        let wanted = tab.loader.want(&read(address), Picture);
        assert_eq!(wanted, Err(Impossible), "{address}");
    }
    // Nor for anything before its page is there.
    let mut tab = Tab::on("https://a.example/");
    let file = read("https://a.example/x");
    assert_eq!(tab.loader.want(&file, Picture), Err(Impossible));
    let page = tab.start("a.example/");
    assert_eq!(tab.loader.want(&file, Picture), Err(Impossible));
    tab.piece(page, b"<p>");
    assert!(tab.loader.want(&file, Picture).is_ok());
}

#[test]
fn what_nobody_who_fetches_could_say_is_reported() {
    let ok = Answer {
        status: 200,
        headers: vec![("content-type".to_owned(), b"text/html".to_vec())],
    };
    let mut tab = Tab::on("https://a.example/");
    let page = tab.sent_to("a.example/").id;
    // Contents, or their end, without an answer.
    for piece in [Ok(Some(PNG)), Ok(None), Err(Failure::BrokeOff)] {
        assert_eq!(tab.loader.arrived(page, piece), Err(Impossible));
    }
    assert_eq!(tab.loader.answered(page, Ok(&ok)), Ok(()));
    // A second answer.
    assert_eq!(tab.loader.answered(page, Ok(&ok)), Err(Impossible));
    let failure = Err(Failure::NoAnswer);
    assert_eq!(tab.loader.answered(page, failure), Err(Impossible));
    // It harms nothing, and something about a request that is over may just be late.
    tab.end(page);
    assert!(tab.said.contains(&Step::PageEnd(End::Whole)));
    assert_eq!(tab.loader.answered(page, Ok(&ok)), Ok(()));
    assert_eq!(tab.loader.arrived(page, Ok(None)), Ok(()));
}

const FOR_AN_HOUR: (&str, &str) = ("cache-control", "public, Max-Age=3600");
const SHEET: &str = "https://a.example/s";

/// Whether a file with these headers is still used by a page opened so much later,
/// without a request.
fn is_kept(kind: FileKind, contents: &[u8], headers: &[(&str, &str)], later: u64) -> bool {
    let mut tab = Tab::new();
    load_with(&mut tab, SHEET, kind, contents, headers);
    tab.now += Duration::from_secs(later);
    tab.move_on(Load::Open);
    let (sent, passed_on) = (tab.sent, tab.passed_on);
    let file = tab.want(SHEET, kind);
    let is_kept = tab.sent == sent;
    if is_kept {
        assert_eq!(tab.result(file), WHOLE);
        assert_eq!(tab.passed_on - passed_on, contents.len());
    }
    is_kept
}

/// Loads a file that is answered with these headers.
fn load_with(
    tab: &mut Tab,
    address: &str,
    kind: FileKind,
    contents: &[u8],
    headers: &[(&str, &str)],
) {
    tab.want(address, kind);
    let address = address.strip_prefix("https://").unwrap();
    let id = tab.sent_to(address).id;
    let all = [&[("content-type", "text/css; charset=x")], headers].concat();
    tab.answer(address, 200, &all);
    for piece in contents.chunks(PIECE) {
        tab.piece(id, piece);
    }
    tab.end(id);
}

#[test]
fn a_file_is_used_again_for_as_long_as_its_server_allows() {
    assert!(is_kept(StyleSheet, b"abc", &[FOR_AN_HOUR], 0));
    assert!(is_kept(StyleSheet, b"", &[FOR_AN_HOUR], 0));
    assert!(is_kept(Picture, PNG, &[FOR_AN_HOUR], 3599));
    assert!(!is_kept(Picture, PNG, &[FOR_AN_HOUR], 3600));
    // It was in a cache on the way for this long.
    let age = ("age", "3000");
    assert!(is_kept(Picture, PNG, &[FOR_AN_HOUR, age], 599));
    assert!(!is_kept(Picture, PNG, &[FOR_AN_HOUR, age], 600));
    assert!(!is_kept(Picture, PNG, &[FOR_AN_HOUR, ("age", "x")], 0));
    for (cache_control, is) in [
        ("max-age=60", true),
        ("private, max-age=60, immutable", true),
        ("max-age=99999999999", true),
        ("max-age=\"60\"", false),
        ("max-age=0", false),
        ("max-age=-1", false),
        ("max-age=+60", false),
        ("max-age", false),
        ("s-maxage=60", false),
        ("public", false),
        ("", false),
        ("max-age=60, max-age=60", false),
        ("max-age=60, no-store", false),
        ("No-Cache, max-age=60", false),
        ("no-cache=\"x\", max-age=60", false),
    ] {
        let headers = [("cache-control", cache_control)];
        assert_eq!(
            is_kept(StyleSheet, b"abc", &headers, 0),
            is,
            "{cache_control}"
        );
    }
    let no_store = ("cache-control", "no-store");
    assert!(!is_kept(StyleSheet, b"abc", &[FOR_AN_HOUR, no_store], 0));
    assert!(!is_kept(StyleSheet, b"abc", &[], 0));
    // It could be another one the next time.
    let varies = |by| [FOR_AN_HOUR, ("vary", by)];
    assert!(is_kept(StyleSheet, b"abc", &varies("Accept-Encoding"), 0));
    assert!(!is_kept(StyleSheet, b"abc", &varies("Accept, *"), 0));
}

#[test]
fn a_style_sheet_used_again_is_told_as_it_was_the_first_time() {
    let mut tab = Tab::new();
    let headers = [FOR_AN_HOUR, ("content-encoding", "gzip")];
    load_with(&mut tab, SHEET, StyleSheet, b"abc", &headers);
    let said = |tab: &Tab| {
        let told = tab.said.iter().rev().find_map(|step| match step {
            Step::File(_, Part::StyleSheet(text)) => Some(text.clone()),
            _ => None,
        });
        told.unwrap()
    };
    let first = said(&tab);
    assert_eq!((first.charset.as_deref(), first.gzip), (Some("x"), true));
    tab.said.clear();
    tab.move_on(Load::Open);
    tab.want(SHEET, StyleSheet);
    assert_eq!(said(&tab), first);
    // As a picture it is another file.
    tab.want(SHEET, Picture);
    assert_eq!(tab.now(), ["a.example/s"]);
}

#[test]
fn reload_asks_for_every_file_again() {
    let mut tab = Tab::new();
    load_with(&mut tab, SHEET, StyleSheet, b"old", &[FOR_AN_HOUR]);
    tab.move_on(Load::Reload);
    tab.want(SHEET, StyleSheet);
    assert_eq!(tab.now(), ["a.example/s"]);
    // Nor is the old one used by the page after it.
    tab.move_on(Load::Open);
    tab.want(SHEET, StyleSheet);
    assert_eq!(tab.now(), ["a.example/s"]);
}

#[test]
fn files_are_kept_only_while_the_tab_stays_on_the_site() {
    let mut tab = Tab::new();
    let elsewhere = "https://b.example/x";
    load_with(&mut tab, elsewhere, Picture, PNG, &[FOR_AN_HOUR]);
    tab.move_on(Load::Open);
    let sent = tab.sent;
    tab.want(elsewhere, Picture);
    assert_eq!(tab.sent, sent);
    // Another site could tell from the time it takes that this was seen before.
    tab.open("https://c.example/");
    tab.finish("c.example/", b"");
    tab.want(elsewhere, Picture);
    assert_eq!(tab.now(), ["b.example/x"]);
    tab.move_on(Load::Open);
    tab.want(elsewhere, Picture);
    assert_eq!(tab.now(), ["b.example/x"]);
    // Another tab knows nothing of it.
    let mut other = Tab::new();
    other.want(elsewhere, Picture);
    assert_eq!(other.now(), ["b.example/x"]);
}

#[test]
fn only_a_whole_file_from_where_it_was_asked_for_is_kept() {
    let again = |tab: &mut Tab| {
        tab.move_on(Load::Open);
        tab.want(SHEET, Picture);
        tab.now() == ["a.example/s"]
    };
    // It broke off.
    let mut tab = Tab::new();
    tab.want(SHEET, Picture);
    let id = tab.sent_to("a.example/s").id;
    tab.answer("a.example/s", 200, &[FOR_AN_HOUR]);
    tab.piece(id, PNG);
    tab.over(id);
    tab.loader.arrived(id, Err(Failure::BrokeOff)).unwrap();
    tab.go();
    assert!(again(&mut tab));
    // It is a picture that says something went wrong.
    let mut tab = Tab::new();
    tab.want(SHEET, Picture);
    let id = tab.sent_to("a.example/s").id;
    tab.answer("a.example/s", 404, &[FOR_AN_HOUR]);
    tab.piece(id, PNG);
    tab.end(id);
    assert!(again(&mut tab));
    // It has moved, and may move elsewhere the next time.
    let mut tab = Tab::new();
    tab.want(SHEET, Picture);
    tab.answer("a.example/s", 302, &[("location", "/t"), FOR_AN_HOUR]);
    let id = tab.sent_to("a.example/t").id;
    tab.answer("a.example/t", 200, &[FOR_AN_HOUR]);
    tab.piece(id, PNG);
    tab.end(id);
    assert!(again(&mut tab));
}

#[test]
fn a_tab_keeps_files_of_1_mib_and_8_mib_in_all() {
    assert!(is_kept(Picture, &picture(MIB), &[FOR_AN_HOUR], 0));
    assert!(!is_kept(Picture, &picture(MIB + 1), &[FOR_AN_HOUR], 0));

    // Nine do not fit; the one that was not used for the longest time goes.
    let address = |number| format!("https://a.example/{number}");
    let mut tab = Tab::new();
    let most = picture(MIB - 2048);
    for number in 0..8 {
        load_with(&mut tab, &address(number), Picture, &most, &[FOR_AN_HOUR]);
    }
    tab.move_on(Load::Open);
    let sent = tab.sent;
    tab.want(&address(0), Picture);
    assert_eq!(tab.sent, sent);
    load_with(&mut tab, &address(8), Picture, &most, &[FOR_AN_HOUR]);
    tab.move_on(Load::Open);
    for number in 0..9 {
        tab.want(&address(number), Picture);
    }
    assert_eq!(tab.now(), ["a.example/1"]);
}

#[test]
fn everything_that_is_kept_of_a_file_counts() {
    // Empty, but what its server says about it is as long as headers may be.
    let long = format!("text/css; charset={}", "x".repeat(60_000));
    let mut tab = Tab::new();
    let address = |number| format!("https://a.example/{number}");
    for number in 0..200 {
        tab.want(&address(number), StyleSheet);
        let there = format!("a.example/{number}");
        let id = tab.sent_to(&there).id;
        tab.answer(&there, 200, &[("content-type", &long), FOR_AN_HOUR]);
        tab.end(id);
    }
    tab.move_on(Load::Open);
    let sent = tab.sent;
    for number in (0..200).rev() {
        tab.want(&address(number), StyleSheet);
        tab.finish_all();
    }
    // 8 MiB hold 137 of them.
    let again = tab.sent - sent;
    assert!((60..70).contains(&again), "{again}");
}

#[test]
fn files_used_again_count_by_size_and_style_sheets_by_number_too() {
    let mut tab = Tab::new();
    let most = picture(MIB);
    load_with(&mut tab, SHEET, Picture, &most, &[FOR_AN_HOUR]);
    tab.move_on(Load::Open);
    let files: Vec<_> = (0..57).map(|_| tab.want(SHEET, Picture)).collect();
    assert!(tab.all_are(&files[..56], WHOLE));
    assert_eq!(tab.result(files[56]), TOO_MUCH);

    let mut tab = Tab::new();
    load_with(&mut tab, SHEET, StyleSheet, b"", &[FOR_AN_HOUR]);
    tab.move_on(Load::Open);
    let files: Vec<_> = (0..257).map(|_| tab.want(SHEET, StyleSheet)).collect();
    assert!(tab.all_are(&files[..256], WHOLE));
    assert_eq!(tab.result(files[256]), TOO_MUCH);

    // Stop also ends these.
    let mut tab = Tab::new();
    load_with(&mut tab, SHEET, StyleSheet, b"", &[FOR_AN_HOUR]);
    tab.move_on(Load::Open);
    tab.loader.cut_off(Failure::Ended);
    let file = tab.want(SHEET, StyleSheet);
    assert_eq!(tab.result(file), Some(Err(Reason::Failed(Failure::Ended))));
}

/// The page process is not told, but the browser keeps no visit to an error page.
#[test]
fn a_page_is_told_with_the_status_of_its_last_answer() {
    let html = [("content-type", "text/html")];
    for status in [200, 403, 404, 503] {
        let mut tab = Tab::on("https://a.example/");
        tab.answer("a.example/", 302, &[("location", "/there")]);
        tab.answer("a.example/there", status, &html);
        let id = tab.sent_to("a.example/there").id;
        tab.end(id);
        let told = tab.said.iter().find_map(|step| match step {
            Step::Page { text, status, .. } => Some((text.address.as_str(), *status)),
            _ => None,
        });
        assert_eq!(told, Some(("https://a.example/there", status)));
    }
}

/// A page that forwards by a header is a page like any other, and only told of.
#[test]
fn a_page_is_told_with_where_its_header_forwards_to() {
    let from = "https://a.example/there?a";
    for (header, address) in [
        ("0; url=/next", Some("https://a.example/next")),
        (
            "300;https://b.example/#part",
            Some("https://b.example/#part"),
        ),
        ("5; url='http://b.example'", Some("http://b.example/")),
        ("0; url=/ü", Some("https://a.example/%C3%BC")),
        ("0; url=mailto:x@b.example", Some("mailto:x@b.example")),
        // It loads itself again.
        ("300", None),
        ("0; url=", None),
        ("0; url=?a", None),
        ("0; url=#part", None),
        ("0; url=http://a.example/there?a", None),
        // These say nothing.
        ("", None),
        ("/next", None),
        ("0; url=https://a b/", None),
    ] {
        let mut tab = Tab::on("https://a.example/");
        // Only the last answer is a page.
        let away = [("location", "/there?a"), ("refresh", "0; url=/other")];
        tab.answer("a.example/", 302, &away);
        let html = [("content-type", "text/html"), ("refresh", header)];
        tab.answer("a.example/there?a", 200, &html);
        let id = tab.sent_to("a.example/there?a").id;
        tab.end(id);
        let told = tab.said.iter().find_map(|step| match step {
            Step::Page {
                text, forwards_to, ..
            } => Some((text.address.as_str(), forwards_to.as_ref())),
            _ => None,
        });
        let (shown, forwards_to) = told.unwrap();
        assert_eq!(shown, from);
        assert_eq!(forwards_to.map(WebAddress::as_str), address, "{header}");
        assert_eq!(tab.sent, 2, "{header}: it was followed");
    }
}
