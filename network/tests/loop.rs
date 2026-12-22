//! The network program's loop with our own test server on this computer, on every
//! system. Here the loop runs on a thread of the test; `processes.rs` has the real
//! program in its lockdown, from where this computer cannot be reached.

#[allow(dead_code, reason = "it can do more than these tests need")]
#[path = "../../fetching/tests/server/mod.rs"]
mod server;

use fetching::{Fetcher, TestServer};
use network_program::{Exit, serve};
use page_bridge::network::message::{FromNetwork, ReadError, Reader, ToNetwork, Writer, send};
use request_rules::{Failure, Request};
use rustls::version::TLS13;
use server::{Dates, Issuer, Reply, Seen, Server};
use std::io::{PipeReader, PipeWriter, Write, pipe};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const PROCESS: u32 = 5;
const NAME: &str = "page.example";
/// The public address at which the internet of these tests has our server.
const SERVER: &str = "93.184.215.14";
const PIECE: usize = 64 * 1024;

/// The browser's end, and the server.
struct Browser {
    to_loop: PipeWriter,
    from_loop: PipeReader,
    writer: Writer,
    reader: Reader,
    running: JoinHandle<Exit>,
    server: Server,
}

impl Browser {
    fn start(reply: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Browser {
        Browser::finding(SERVER, reply)
    }

    /// With an internet in which every name leads to this address.
    fn finding(
        address: &'static str,
        reply: impl Fn(&str) -> Reply + Send + Sync + 'static,
    ) -> Browser {
        let issuer = Issuer::new();
        let server = Server::start(issuer.issue(NAME, Dates::Now), &[&TLS13], reply);
        let (issuer, here) = (issuer.certificate(), server.address);
        let new_fetcher = move || {
            Fetcher::for_test_server(TestServer {
                look_up: Box::new(move |_| vec![address.parse().unwrap()]),
                connect_to: Box::new(move |_| Some(here)),
                issuer: issuer.clone(),
            })
        };
        let (mut from_browser, to_loop) = pipe().unwrap();
        let (from_loop, to_browser) = pipe().unwrap();
        let running = thread::spawn(move || {
            serve(
                PROCESS,
                5,
                &mut from_browser,
                to_browser,
                Box::new(new_fetcher),
            )
        });
        let mut browser = Browser {
            to_loop,
            from_loop,
            writer: Writer::new(PROCESS),
            reader: Reader::new(PROCESS),
            running,
            server,
        };
        assert_eq!(browser.hear(), FromNetwork::Started { refused: 5 });
        browser
    }

    fn say(&mut self, message: ToNetwork) {
        let bytes = self.writer.to_network(&message).unwrap();
        send(&mut self.to_loop, &bytes).unwrap();
    }

    fn ask(&mut self, id: u64, connections: u64) {
        let request = Request {
            host: NAME.to_owned(),
            target: format!("/{id}"),
            headers: vec![("Host".to_owned(), NAME.to_owned())],
            new_connection: false,
        };
        self.say(ToNetwork::Ask {
            id,
            connections,
            request,
        });
    }

    fn hear(&mut self) -> FromNetwork {
        self.reader.from_network(&mut self.from_loop).unwrap()
    }

    /// Everything the loop has sent before it answers "are you still there?". That says
    /// nothing about what a request's own thread is about to send.
    fn hear_until_it_answers(&mut self) -> Vec<FromNetwork> {
        self.say(ToNetwork::Ping { number: 1 });
        let mut heard = Vec::new();
        loop {
            match self.hear() {
                FromNetwork::StillHere { number: 1 } => return heard,
                other => heard.push(other),
            }
        }
    }

    /// The contents of the answer to this request, whose browser uses each piece at once.
    fn contents(&mut self, id: u64) -> Vec<u8> {
        let answered = self.hear();
        assert!(
            matches!(&answered, FromNetwork::Answered { id: of, answer } if *of == id && answer.status == 200),
            "{answered:?}"
        );
        let mut contents = Vec::new();
        loop {
            match self.hear() {
                FromNetwork::Piece { id: of, bytes } if of == id => {
                    assert!((1..=PIECE).contains(&bytes.len()));
                    contents.extend(bytes);
                    self.say(ToNetwork::GoOn { id });
                }
                FromNetwork::Whole { id: of } if of == id => return contents,
                other => panic!("{other:?}"),
            }
        }
    }

    fn count(&self, what: fn(&Seen) -> bool) -> usize {
        self.server.seen().iter().filter(|seen| what(seen)).count()
    }

    /// Waits until this many of the server's connections have ended.
    fn wait_for_ends(&self, ends: usize) {
        let since = Instant::now();
        while self.count(|seen| *seen == Seen::Over) < ends {
            assert!(
                since.elapsed() < Duration::from_secs(10),
                "{:?}",
                self.server.seen()
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn answer(contents: &[u8]) -> Reply {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
        contents.len()
    );
    Reply::Send([head.as_bytes(), contents].concat())
}

fn failed(id: u64, failure: Failure) -> FromNetwork {
    FromNetwork::Failed { id, failure }
}

#[test]
fn an_answer_arrives_in_pieces_of_limited_size() {
    let contents: Vec<u8> = (0..3_000_000_u32).map(|n| (n % 251) as u8).collect();
    let sent = contents.clone();
    let mut browser = Browser::start(move |_| answer(&sent));
    browser.ask(1, 1);
    assert!(browser.contents(1) == contents);
    // Nothing at all is an answer too.
    let mut browser = Browser::start(|_| answer(b""));
    browser.ask(1, 1);
    assert_eq!(browser.contents(1), b"");
}

#[test]
fn it_answers_while_a_server_does_not() {
    let mut browser = Browser::start(|_| Reply::Stall(Vec::new()));
    browser.ask(1, 1);
    while browser.server.requests().is_empty() {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(browser.hear_until_it_answers(), []);
}

#[test]
fn it_sends_no_more_contents_than_the_browser_has_room_for() {
    let mut browser = Browser::start(|_| answer(&vec![7; 64 * PIECE]));
    browser.ask(1, 1);
    assert!(matches!(browser.hear(), FromNetwork::Answered { .. }));
    for _ in 0..16 {
        assert!(matches!(browser.hear(), FromNetwork::Piece { .. }));
    }
    // Long enough for the other 48, were they sent.
    thread::sleep(Duration::from_millis(300));
    assert_eq!(browser.hear_until_it_answers(), []);
    // And it still answers and does other work.
    browser.say(ToNetwork::GoOn { id: 1 });
    assert!(matches!(browser.hear(), FromNetwork::Piece { .. }));
    thread::sleep(Duration::from_millis(100));
    assert_eq!(browser.hear_until_it_answers(), []);
}

#[test]
fn a_request_that_is_stopped_ends_wherever_it_is() {
    // Waiting for an answer.
    let mut browser = Browser::start(|_| Reply::Stall(Vec::new()));
    browser.ask(1, 1);
    while browser.server.requests().is_empty() {
        thread::sleep(Duration::from_millis(5));
    }
    browser.say(ToNetwork::Stop { id: 1 });
    assert_eq!(browser.hear(), failed(1, Failure::Ended));
    browser.wait_for_ends(1);

    // Waiting for room in the browser.
    let mut browser = Browser::start(|_| answer(&vec![7; 64 * PIECE]));
    browser.ask(1, 1);
    for _ in 0..17 {
        browser.hear();
    }
    browser.say(ToNetwork::Stop { id: 1 });
    assert_eq!(browser.hear(), failed(1, Failure::Ended));
    browser.wait_for_ends(1);

    // Waiting for more contents. Stopping it again changes nothing.
    let start = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nab".to_vec();
    let mut browser = Browser::start(move |_| Reply::Stall(start.clone()));
    browser.ask(1, 1);
    browser.hear();
    browser.hear();
    browser.say(ToNetwork::Stop { id: 1 });
    browser.say(ToNetwork::Stop { id: 1 });
    assert_eq!(browser.hear(), failed(1, Failure::Ended));
    browser.wait_for_ends(1);
    browser.say(ToNetwork::GoOn { id: 1 });
    assert_eq!(browser.hear_until_it_answers(), []);
}

#[test]
fn only_requests_of_the_same_connections_share_one_until_they_are_forgotten() {
    let mut browser = Browser::start(|_| answer(b"x"));
    let connections = |browser: &Browser| browser.count(|seen| *seen == Seen::Connection);
    for (id, over, expected) in [(1, 1, 1), (2, 1, 1), (3, 2, 2)] {
        browser.ask(id, over);
        browser.contents(id);
        assert_eq!(connections(&browser), expected, "request {id}");
    }
    browser.say(ToNetwork::Forget { connections: 1 });
    browser.wait_for_ends(1);
    // Nothing is remembered of them, by TLS either.
    browser.ask(4, 1);
    browser.contents(4);
    assert_eq!(connections(&browser), 3);
    assert_eq!(browser.count(|seen| *seen == Seen::Encrypted(true)), 0);
    // The others are as they were.
    browser.ask(5, 2);
    browser.contents(5);
    assert_eq!(connections(&browser), 3);
}

#[test]
fn forgetting_connections_ends_their_requests_and_no_others() {
    let mut browser = Browser::start(|request| {
        if request.contains("/3 ") {
            answer(b"x")
        } else {
            Reply::Stall(Vec::new())
        }
    });
    browser.ask(1, 1);
    browser.ask(2, 1);
    while browser.server.requests().len() < 2 {
        thread::sleep(Duration::from_millis(5));
    }
    browser.say(ToNetwork::Forget { connections: 1 });
    let mut ended = [browser.hear(), browser.hear()];
    ended.sort_by_key(|message| format!("{message:?}"));
    let expected = [failed(1, Failure::Ended), failed(2, Failure::Ended)];
    assert_eq!(ended, expected);
    browser.wait_for_ends(2);
    browser.ask(3, 2);
    assert_eq!(browser.contents(3), b"x");
}

#[test]
fn why_there_is_no_answer_is_passed_on() {
    let mut browser = Browser::finding("192.168.0.1", |_| answer(b"x"));
    browser.ask(1, 1);
    assert_eq!(browser.hear(), failed(1, Failure::NotPublic));
    assert_eq!(browser.server.seen(), []);
    let start = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nab".to_vec();
    let mut browser = Browser::start(move |_| Reply::BreakOff(start.clone()));
    browser.ask(1, 1);
    browser.hear();
    browser.hear();
    assert_eq!(browser.hear(), failed(1, Failure::BrokeOff));
}

#[test]
fn it_ends_when_the_browser_closes_it_goes_or_makes_no_sense() {
    let mut browser = Browser::start(|_| Reply::Stall(Vec::new()));
    browser.ask(1, 1);
    browser.say(ToNetwork::Close);
    assert_eq!(browser.running.join().unwrap(), Exit::Closed);
    // Its requests end with it.
    let last = browser.reader.from_network(&mut browser.from_loop);
    assert_eq!(last.unwrap(), failed(1, Failure::Ended));
    let last = browser.reader.from_network(&mut browser.from_loop);
    assert!(matches!(last, Err(ReadError::Closed)));

    let browser = Browser::start(|_| answer(b"x"));
    drop(browser.to_loop);
    assert_eq!(browser.running.join().unwrap(), Exit::Closed);

    let mut browser = Browser::start(|_| answer(b"x"));
    browser.to_loop.write_all(&[0; 20]).unwrap();
    assert_eq!(browser.running.join().unwrap(), Exit::BadMessage);
}
