//! The request rules and this library together against our own server on this
//! computer. No name is looked up outside this program and nothing else is
//! contacted.

mod server;

use fetching::{Fetcher, Patience, TestServer};
use request_rules::{
    Answer, CertificateProblem, End, Failure, Load, MOST_CONTENTS, Next, Page, PageContents,
    Refusal, Request, Rules,
};
use rustls::version::{TLS12, TLS13};
use server::{Dates, Issuer, Reply, Seen, Server};
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use web_address::WebAddress;

/// The public addresses at which the internet of these tests has our server.
const SERVER: &str = "93.184.215.14";
const SERVER_V6: &str = "2606:2800:21f:cb07:6820:80da:af6b:8b2c";
/// A public address where nothing answers.
const SILENT: &str = "93.184.215.15";
const NAME: &str = "page.example";

/// An internet with one server.
struct Internet {
    server: Server,
    fetcher: Fetcher,
    /// The names looked up.
    looked_up: Arc<Mutex<Vec<String>>>,
    /// The addresses contacted, or tried.
    contacted: Arc<Mutex<Vec<SocketAddr>>>,
    /// How long to wait before each request but the first.
    waits: Mutex<Vec<Duration>>,
}

/// Why a page did not come.
#[derive(Debug, PartialEq, Eq)]
enum No {
    Refused(Refusal),
    Failed(Failure),
}

impl Internet {
    /// `addresses` are those of every name, at each lookup.
    fn new(
        server: Server,
        issuer: &Issuer,
        addresses: impl Fn(usize) -> Vec<&'static str> + Send + Sync + 'static,
    ) -> Internet {
        let looked_up = Arc::new(Mutex::new(Vec::new()));
        let contacted = Arc::new(Mutex::new(Vec::new()));
        let (lookups, contacts, here) = (looked_up.clone(), contacted.clone(), server.address);
        let fetcher = Fetcher::for_test_server(TestServer {
            look_up: Box::new(move |name| {
                let mut lookups = lookups.lock().unwrap();
                lookups.push(name.to_owned());
                let addresses = addresses(lookups.len());
                addresses
                    .iter()
                    .map(|address| address.parse().unwrap())
                    .collect()
            }),
            connect_to: Box::new(move |address| {
                contacts.lock().unwrap().push(address);
                let is_server = [SERVER, SERVER_V6].contains(&&*address.ip().to_string());
                // Whatever is not judged first would reach the server too.
                (is_server || !request_rules::is_public(address.ip())).then_some(here)
            }),
            issuer: issuer.certificate(),
        });
        Internet {
            server,
            fetcher: fetcher.unwrap(),
            looked_up,
            contacted,
            waits: Mutex::default(),
        }
    }

    /// One whose server has a good certificate for `NAME`, answers like this and is
    /// where `addresses` say.
    fn answering(
        addresses: &'static [&'static str],
        reply: impl Fn(&str) -> Reply + Send + Sync + 'static,
    ) -> Internet {
        let issuer = Issuer::new();
        let certificate = issuer.issue(NAME, Dates::Now);
        let server = Server::start(certificate, &[&TLS13, &TLS12], reply);
        Internet::new(server, &issuer, |_| addresses.to_vec())
    }

    /// Opens a page of which everything arrives.
    fn open(&self, address: &str, load: Load) -> Result<(Page, Vec<u8>), No> {
        let (page, contents, end) = self.load(address, load)?;
        assert_eq!(end, End::Whole);
        Ok((page, contents))
    }

    /// Opens a page as the browser would, and waits for what a page process gets.
    fn load(&self, address: &str, load: Load) -> Result<(Page, Vec<u8>, End), No> {
        let address = WebAddress::parse(address).unwrap();
        let mut request = Rules::new("0.24.0")
            .ask_for_page(&address, load)
            .map_err(No::Refused)?;
        let (page, mut arriving) = loop {
            let (answer, contents) = match self.fetcher.fetch(request.request()) {
                Ok(fetched) => fetched,
                Err(failure) => {
                    request = request.after(failure).map_err(No::Failed)?;
                    continue;
                }
            };
            match request.judge(&answer).map_err(No::Refused)? {
                Next::Show(page) => break (page, contents),
                Next::Ask {
                    request: next,
                    wait,
                } => {
                    // The browser would wait this long; here only that it says so counts.
                    self.waits.lock().unwrap().push(wait);
                    request = next;
                }
            }
        };
        let (mut contents, mut all) = (PageContents::default(), Vec::new());
        let end = loop {
            let (piece, end) = contents
                .pass_on(arriving.next_piece())
                .map_err(No::Failed)?;
            assert!(piece.len() <= 64 * 1024 && (end.is_some() || !piece.is_empty()));
            all.extend(piece);
            if let Some(end) = end {
                break end;
            }
        };
        Ok((page, all, end))
    }

    /// Asks for a page without asking the rules.
    fn fetch(&self, host: &str) -> Result<Answer, Failure> {
        let answer = self.fetcher.fetch(&Request {
            host: host.to_owned(),
            target: "/".to_owned(),
            headers: vec![("Host".to_owned(), host.to_owned())],
            new_connection: false,
        });
        answer.map(|(answer, _)| answer)
    }

    fn looked_up(&self) -> Vec<String> {
        self.looked_up.lock().unwrap().clone()
    }

    fn contacted(&self) -> Vec<String> {
        let contacted = self.contacted.lock().unwrap();
        contacted
            .iter()
            .map(|address| address.to_string())
            .collect()
    }
}

fn answer(headers: &str, contents: &[u8]) -> Reply {
    let head = format!(
        "HTTP/1.1 200 OK\r\n{headers}Content-Length: {}\r\n\r\n",
        contents.len()
    );
    Reply::Send([head.as_bytes(), contents].concat())
}

fn page(contents: &str) -> Reply {
    answer(
        "Content-Type: text/html; charset=utf-8\r\n",
        contents.as_bytes(),
    )
}

/// The first line of a request, and its headers in the order of the alphabet.
fn parts(request: &str) -> (&str, Vec<&str>) {
    let mut lines = request.split("\r\n");
    let first = lines.next().unwrap();
    let mut headers: Vec<_> = lines.collect();
    headers.sort_unstable();
    (first, headers)
}

#[test]
fn a_page_arrives_and_its_request_says_only_what_the_spec_lists() {
    let internet = Internet::answering(&[SERVER], |_| page("<p>Grüße"));
    let expected = Page {
        address: WebAddress::parse("https://page.example/a?b=c#d").unwrap(),
        charset: Some("utf-8".to_owned()),
        gzip: false,
    };
    for load in [Load::Open, Load::Reload] {
        // `http` becomes `https`.
        let opened = internet.open("http://page.example/a?b=c#d", load);
        assert_eq!(opened, Ok((expected.clone(), "<p>Grüße".into())));
    }
    let requests = internet.server.requests();
    let headers = [
        "accept-encoding: gzip",
        "accept-language: en-US,en;q=0.9",
        "accept: text/html",
        "cache-control: no-cache",
        "host: page.example",
        "sec-gpc: 1",
        "user-agent: RustBrowser/0.24",
    ];
    let open: Vec<_> = headers
        .into_iter()
        .filter(|header| !header.starts_with("cache"))
        .collect();
    assert_eq!(requests.len(), 2);
    assert_eq!(parts(&requests[0]), ("GET /a?b=c HTTP/1.1", open));
    assert_eq!(
        parts(&requests[1]),
        ("GET /a?b=c HTTP/1.1", headers.to_vec())
    );
    assert_eq!(internet.contacted(), ["93.184.215.14:443"]);
}

/// Set for the program that the test below starts.
const PROXY: &str = "HTTPS_PROXY";

#[test]
fn a_proxy_named_in_the_environment_is_not_used() {
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let test = "a_page_arrives_and_its_request_says_only_what_the_spec_lists";
    let run = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env(PROXY, format!("http://{}", proxy.local_addr().unwrap()))
        .env(
            "ALL_PROXY",
            format!("http://{}", proxy.local_addr().unwrap()),
        )
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success() && said.contains("1 passed"), "{said}");
    assert!(proxy.accept().is_err(), "the proxy was contacted");
}

#[test]
fn what_is_asked_for_arrives_letter_for_letter() {
    let internet = Internet::answering(&[SERVER], |_| page(""));
    for target in [
        "/",
        "/?",
        "/a%2Fb/%00/%zz",
        "/a//b/;c=d/@e:f/$&'()*+,!~[]|",
        "/?a=b&c={d}|e`f^g\\h[]",
        "/%C3%BC?%C3%BC",
    ] {
        internet
            .open(&format!("https://{NAME}{target}"), Load::Open)
            .unwrap();
        let requests = internet.server.requests();
        assert_eq!(
            parts(requests.last().unwrap()).0,
            format!("GET {target} HTTP/1.1")
        );
    }
}

/// The page request has most of the headers a library likes to add, which would hide
/// that it does.
#[test]
fn nothing_is_added_to_a_request() {
    let internet = Internet::answering(&[SERVER], |_| page(""));
    internet.fetch(NAME).unwrap();
    let only = format!("GET / HTTP/1.1\r\nhost: {NAME}");
    assert_eq!(internet.server.requests(), [only]);
}

#[test]
fn a_page_that_says_something_went_wrong_is_a_page() {
    for status in [404, 500] {
        let gone = format!(
            "HTTP/1.1 {status} No\r\nContent-Type: text/html\r\nContent-Length: 4\r\n\r\ngone"
        );
        let internet = Internet::answering(&[SERVER], move |_| Reply::Send(gone.clone().into()));
        let (_, contents) = internet.open("https://page.example/", Load::Open).unwrap();
        assert_eq!(contents, b"gone");
        // For the browser alone.
        assert_eq!(internet.fetch(NAME).unwrap().status, status);
    }
}

#[test]
fn a_part_of_a_page_is_not_a_page() {
    for (status, contents) in [
        ("206 Partial Content\r\nContent-Range: bytes 0-2/900", "<p>"),
        ("304 Not Modified", ""),
    ] {
        let sent = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{contents}",
            contents.len()
        );
        let internet = Internet::answering(&[SERVER], move |_| Reply::Send(sent.clone().into()));
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(No::Refused(Refusal::NotAsked)), "{status}");
    }
}

#[test]
fn a_request_the_rules_could_not_have_written_is_not_sent() {
    let internet = Internet::answering(&[SERVER], |_| page(""));
    let good = Request {
        host: NAME.to_owned(),
        target: "/".to_owned(),
        headers: Vec::new(),
        new_connection: false,
    };
    let mut bad = Vec::new();
    for host in [
        "",
        "a@page.example",
        "page.example:80",
        "page.example/",
        "page.example#",
        "a b",
    ] {
        bad.push(Request {
            host: host.to_owned(),
            ..good.clone()
        });
    }
    for target in [
        "",
        "*",
        "a",
        "?a",
        "/#a",
        "/a b",
        "/ HTTP/1.1\r\nX: y",
        "https://b.example/",
    ] {
        bad.push(Request {
            target: target.to_owned(),
            ..good.clone()
        });
    }
    for (name, value) in [("X", "a\r\nY: b"), ("X\r\nY", "a"), ("", "a"), ("X Y", "a")] {
        bad.push(Request {
            headers: vec![(name.to_owned(), value.to_owned())],
            ..good.clone()
        });
    }
    for request in bad {
        let failure = internet.fetcher.fetch(&request).err();
        assert_eq!(failure, Some(Failure::Request), "{request:?}");
    }
    assert_eq!(internet.server.seen(), []);
}

#[test]
fn what_the_rules_refuse_is_neither_looked_up_nor_contacted() {
    let internet = Internet::answering(&[SERVER], |_| page(""));
    for (address, refusal) in [
        ("https://localhost/", Refusal::LocalName),
        ("https://a.localhost/", Refusal::LocalName),
        ("https://printer.local/", Refusal::LocalName),
        ("https://intranet/", Refusal::LocalName),
        ("https://name:word@page.example/", Refusal::Login),
        ("https://name@page.example/", Refusal::Login),
        ("https://page.example:8443/", Refusal::Port),
        ("http://page.example:8080/", Refusal::Port),
        ("https://127.0.0.1/", Refusal::NotPublic),
        ("https://[::ffff:192.168.1.1]/", Refusal::NotPublic),
        ("ftp://page.example/", Refusal::Scheme),
    ] {
        let opened = internet.open(address, Load::Open);
        assert_eq!(opened, Err(No::Refused(refusal)), "{address}");
    }
    assert_eq!(internet.looked_up(), [""; 0]);
    assert_eq!(internet.contacted(), [""; 0]);
    assert_eq!(internet.server.seen(), []);
}

#[test]
fn a_name_that_leads_outside_the_public_internet_is_not_contacted() {
    for address in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "224.0.0.1",
        "198.18.0.1",
        "203.0.113.1",
        "::",
        "::1",
        "fd00::1",
        "fe80::1",
        "ff02::1",
        "2001:db8::1",
        "2001:2::1",
        "::ffff:127.0.0.1",
        "::10.0.0.1",
        "64:ff9b::192.168.1.1",
        "2002:7f00:1::",
        "2001:0:808:808::80ff:fffe",
    ] {
        let issuer = Issuer::new();
        let server = Server::start(issuer.issue(NAME, Dates::Now), &[&TLS13], |_| page(""));
        let internet = Internet::new(server, &issuer, move |_| vec![address, address]);
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(No::Failed(Failure::NotPublic)), "{address}");
        assert_eq!(internet.looked_up(), [NAME]);
        // As a number, and without the rules, which refuse these themselves.
        let number: IpAddr = address.parse().unwrap();
        let host = if number.is_ipv6() {
            format!("[{number}]")
        } else {
            number.to_string()
        };
        assert_eq!(internet.fetch(&host), Err(Failure::NotPublic), "{address}");
        assert_eq!(internet.looked_up(), [NAME]);
        assert_eq!(internet.contacted(), [""; 0]);
        assert_eq!(internet.server.seen(), []);
    }
}

#[test]
fn only_the_public_addresses_of_a_name_are_used() {
    let mixed = &[
        "10.0.0.1",
        "::1",
        SILENT,
        "127.0.0.1",
        "::ffff:192.168.0.1",
        SERVER_V6,
        "fd00::1",
    ];
    let internet = Internet::answering(mixed, |_| page("x"));
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened.map(|(_, contents)| contents), Ok(b"x".to_vec()));
    let public = [format!("{SILENT}:443"), format!("[{SERVER_V6}]:443")];
    assert_eq!(internet.contacted(), public);
}

#[test]
fn the_address_judged_is_the_one_contacted() {
    // A name that is public when it is looked up, and this computer a moment later.
    let issuer = Issuer::new();
    let server = Server::start(issuer.issue(NAME, Dates::Now), &[&TLS13], |_| page("x"));
    let addresses = |lookup| vec![if lookup == 1 { SERVER } else { "127.0.0.1" }];
    let internet = Internet::new(server, &issuer, addresses);
    assert!(internet.open("https://page.example/", Load::Open).is_ok());
    assert_eq!(internet.looked_up(), [NAME]);
    assert_eq!(internet.contacted(), ["93.184.215.14:443"]);
    // The next request looks it up and judges it again.
    let again = internet.open("https://page.example/", Load::Open);
    assert_eq!(again, Err(No::Failed(Failure::NotPublic)));
    assert_eq!(internet.contacted().len(), 1);
}

#[test]
fn a_server_that_is_not_there() {
    let internet = Internet::answering(&[SILENT], |_| page(""));
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(No::Failed(Failure::NoConnection)));
    let nameless = Internet::answering(&[], |_| page(""));
    let opened = nameless.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(No::Failed(Failure::NameNotFound)));
}

#[test]
fn only_html_is_accepted_as_a_page() {
    for (headers, refusal) in [
        ("Content-Type: text/plain\r\n", Refusal::NotHtml),
        ("Content-Type: application/xhtml+xml\r\n", Refusal::NotHtml),
        ("Content-Type: image/png\r\n", Refusal::NotHtml),
        (
            "Content-Type: text/html\r\nContent-Type: text/plain\r\n",
            Refusal::NotHtml,
        ),
        ("", Refusal::NotHtml),
        (
            "Content-Type: text/html\r\nContent-Encoding: br\r\n",
            Refusal::Packing,
        ),
        (
            "Content-Type: text/html\r\nTransfer-Encoding: gzip, chunked\r\n",
            Refusal::Packing,
        ),
    ] {
        let internet = Internet::answering(&[SERVER], move |_| answer(headers, b"<p>x"));
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(No::Refused(refusal)), "{headers:?}");
    }
}

/// An answer that sends its visitor elsewhere.
fn moved(status: u16, location: &str) -> Reply {
    let head = format!("HTTP/1.1 {status} Moved\r\nLocation: {location}\r\n");
    Reply::Send(format!("{head}Content-Length: 0\r\n\r\n").into())
}

/// The number at the end of the path that is asked for.
fn number(request: &str) -> usize {
    let path = request.split(' ').nth(1).unwrap();
    path.trim_start_matches('/').parse().unwrap()
}

#[test]
fn a_redirect_is_reported_and_not_followed_by_the_library() {
    let internet = Internet::answering(&[SERVER], |_| moved(302, "/b"));
    let answer = internet.fetch(NAME).unwrap();
    assert_eq!(answer.status, 302);
    assert_eq!(answer.values("location").collect::<Vec<_>>(), [b"/b"]);
    assert_eq!(internet.server.requests().len(), 1);
}

#[test]
fn twenty_redirects_are_followed_and_the_next_is_refused() {
    // `/20` moves to `/19` and so on, until `/0`, which is a page.
    let internet = Internet::answering(&[SERVER], |request| match number(request) {
        0 => page("here"),
        more => moved(302, &format!("/{}", more - 1)),
    });
    let (page, contents) = internet
        .open("https://page.example/20", Load::Open)
        .unwrap();
    assert_eq!(page.address.as_str(), "https://page.example/0");
    assert_eq!(contents, b"here");
    assert_eq!(internet.server.requests().len(), 21);
    // Each of them was looked up and judged again.
    assert_eq!(internet.looked_up().len(), 21);

    let opened = internet.open("https://page.example/21", Load::Open);
    assert_eq!(opened, Err(No::Refused(Refusal::TooManyRedirects)));
    // The page itself was one more redirect away, and was not asked for.
    let requests = internet.server.requests();
    assert_eq!(requests.len(), 42);
    assert_eq!(number(requests.last().unwrap()), 1);
}

#[test]
fn a_redirect_to_http_is_tried_as_https() {
    let internet = Internet::answering(&[SERVER], |request| {
        if request.starts_with("GET /old ") {
            moved(301, "http://page.example/new")
        } else {
            page("new")
        }
    });
    let opened = internet.open("https://page.example/old#part", Load::Reload);
    let (page, contents) = opened.unwrap();
    // The part that was meant is still meant.
    assert_eq!(page.address.as_str(), "https://page.example/new#part");
    assert_eq!(contents, b"new");
    assert_eq!(internet.contacted(), ["93.184.215.14:443"]);
    // The second request says the same as the first.
    let requests = internet.server.requests();
    assert_eq!(parts(&requests[0]).1, parts(&requests[1]).1);
}

#[test]
fn a_redirect_is_judged_like_any_other_address() {
    let start = "https://page.example/";
    let long = |length: usize| format!("{start}{}", "x".repeat(length - start.len()));
    for (location, refusal) in [
        ("https://localhost/", Refusal::LocalName),
        ("https://printer.local/", Refusal::LocalName),
        ("https://name:word@page.example/", Refusal::Login),
        ("https://page.example:8443/", Refusal::Port),
        ("http://page.example:8080/", Refusal::Port),
        ("https://192.168.1.1/", Refusal::NotPublic),
        ("//[::1]/", Refusal::NotPublic),
        ("ftp://page.example/", Refusal::Scheme),
        ("data:text/html,x", Refusal::Scheme),
        ("https://a b/", Refusal::NoNewAddress),
        (&long(8193), Refusal::TooLong),
    ] {
        let reply = location.to_owned();
        let internet = Internet::answering(&[SERVER], move |_| moved(302, &reply));
        let opened = internet.open(start, Load::Open);
        assert_eq!(opened, Err(No::Refused(refusal)), "{location:.40}");
        assert_eq!(internet.looked_up(), [NAME], "{location:.40}");
        assert_eq!(internet.server.requests().len(), 1, "{location:.40}");
    }
    // The longest address there may be.
    let longest = long(8192);
    let reply = longest.clone();
    let internet = Internet::answering(&[SERVER], move |request| {
        if request.starts_with("GET / ") {
            moved(302, &reply)
        } else {
            page("x")
        }
    });
    let (page, _) = internet.open(start, Load::Open).unwrap();
    assert_eq!(page.address.as_str(), longest);
}

#[test]
fn a_redirect_to_a_name_that_is_not_public_is_not_followed() {
    // The name is public for the first request and leads to this network after it.
    let issuer = Issuer::new();
    let server = Server::start(issuer.issue(NAME, Dates::Now), &[&TLS13], |_| {
        moved(302, "/b")
    });
    let internet = Internet::new(server, &issuer, |lookup| {
        vec![if lookup == 1 { SERVER } else { "192.168.1.1" }]
    });
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(No::Failed(Failure::NotPublic)));
    assert_eq!(internet.contacted(), ["93.184.215.14:443"]);
}

/// Answers the first requests with these, in order, and every other with a page.
fn at_first(replies: Vec<Reply>) -> impl Fn(&str) -> Reply + Send + Sync {
    let asked = AtomicUsize::new(0);
    move |_| match replies.get(asked.fetch_add(1, Ordering::SeqCst)) {
        Some(reply) => reply.clone(),
        None => page("here"),
    }
}

/// The page of a server that is too busy.
fn busy(status: u16, headers: &str) -> Reply {
    let sent = format!(
        "HTTP/1.1 {status} Busy\r\nContent-Type: text/html\r\n{headers}Content-Length: 4\r\n\r\nbusy"
    );
    Reply::Send(sent.into())
}

#[test]
fn a_busy_server_that_names_a_short_wait_is_asked_once_more() {
    for status in [429, 503] {
        for (wait, waits) in [
            ("Retry-After: 0\r\n", Some(0)),
            ("Retry-After: 1\r\n", Some(1)),
            ("Retry-After: 10\r\n", Some(10)),
            ("Retry-After: 11\r\n", None),
            ("Retry-After: 99999999999999999999999\r\n", None),
            ("Retry-After: soon\r\n", None),
            ("", None),
        ] {
            let replies = at_first(vec![busy(status, wait)]);
            let internet = Internet::answering(&[SERVER], replies);
            let (_, contents) = internet.open("https://page.example/", Load::Open).unwrap();
            // What it says without a wait is a page like any other.
            let expected: &[u8] = if waits.is_some() { b"here" } else { b"busy" };
            assert_eq!(contents, expected, "{status} {wait:?}");
            let waits: Vec<_> = waits.into_iter().map(Duration::from_secs).collect();
            assert_eq!(*internet.waits.lock().unwrap(), waits, "{status} {wait:?}");
            // Judged again too.
            assert_eq!(internet.looked_up().len(), waits.len() + 1);
        }
    }
}

#[test]
fn a_server_that_stays_busy_is_not_asked_a_third_time() {
    let wait = busy(429, "Retry-After: 1\r\n");
    let internet = Internet::answering(&[SERVER], at_first(vec![wait.clone(), wait.clone()]));
    let (_, contents) = internet.open("https://page.example/", Load::Open).unwrap();
    assert_eq!(contents, b"busy");
    assert_eq!(internet.server.requests().len(), 2);

    // Nor after it moved the page elsewhere in between.
    let internet = Internet::answering(
        &[SERVER],
        at_first(vec![wait.clone(), moved(302, "/b"), wait]),
    );
    let (_, contents) = internet.open("https://page.example/", Load::Open).unwrap();
    assert_eq!(contents, b"busy");
    assert_eq!(internet.server.requests().len(), 3);
}

#[test]
fn packed_contents_stay_packed() {
    // Not really packed: nothing here may look inside.
    let packed = b"\x1f\x8b\x08 anything";
    let headers = "Content-Type: text/html\r\nContent-Encoding: gzip\r\n";
    let internet = Internet::answering(&[SERVER], move |_| answer(headers, packed));
    let (page, contents) = internet.open("https://page.example/", Load::Open).unwrap();
    assert!(page.gzip);
    assert_eq!(contents, packed);
}

#[test]
fn contents_of_every_length_arrive_whole() {
    let long: Vec<u8> = (0..300_000_u32).flat_map(u32::to_le_bytes).collect();
    let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n";
    let start = format!(
        "{html}Transfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        long.len()
    );
    let chunked = [start.as_bytes(), &long, b"\r\n3\r\nend\r\n0\r\n\r\n"];
    let until_it_ends = [format!("{html}\r\n").as_bytes(), &long].concat();
    for (sent, expected) in [
        (chunked.concat(), [&long[..], b"end"].concat()),
        (until_it_ends, long.clone()),
        (
            format!("{html}Content-Length: 0\r\n\r\n").into(),
            Vec::new(),
        ),
        (format!("{html}\r\n").into(), Vec::new()),
    ] {
        let internet = Internet::answering(&[SERVER], move |_| Reply::Send(sent.clone()));
        let (_, contents) = internet.open("https://page.example/", Load::Open).unwrap();
        assert!(
            contents == expected,
            "{} of {}",
            contents.len(),
            expected.len()
        );
    }
}

#[test]
fn a_page_that_breaks_off_is_handed_on_as_far_as_it_came() {
    for rest in [
        "Content-Length: 9\r\n\r\n<p>x",
        "Transfer-Encoding: chunked\r\n\r\n9\r\n<p>x",
        // Without a length, only TLS can say whether that was all.
        "\r\n<p>x",
    ] {
        let sent = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{rest}");
        let internet =
            Internet::answering(&[SERVER], move |_| Reply::BreakOff(sent.clone().into()));
        let (_, contents, end) = internet.load("https://page.example/", Load::Open).unwrap();
        assert_eq!(contents, b"<p>x", "{rest:?}");
        assert_eq!(end, End::Incomplete(Failure::BrokeOff), "{rest:?}");
    }
}

#[test]
fn an_answer_of_which_no_contents_arrive_is_a_failure() {
    let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n";
    for (sent, failure) in [
        (
            format!("{html}Content-Length: 9\r\n\r\n"),
            Failure::BrokeOff,
        ),
        (
            format!("{html}Transfer-Encoding: chunked\r\n\r\n9\r\n"),
            Failure::BrokeOff,
        ),
        (format!("{html}\r\n"), Failure::BrokeOff),
        (html.to_owned(), Failure::BrokeOff),
        (String::new(), Failure::BrokeOff),
        ("<p>x</p>\r\n\r\n".to_owned(), Failure::BadAnswer),
        ("HTTP/2 200 OK\r\n\r\n".to_owned(), Failure::BadAnswer),
        (
            format!("{html}Transfer-Encoding: chunked\r\n\r\nx\r\n"),
            Failure::BadAnswer,
        ),
        (
            "HTTP/1.1 101 Up\r\nUpgrade: x\r\n\r\n".to_owned(),
            Failure::BadAnswer,
        ),
    ] {
        let start = sent.chars().take(100).collect::<String>();
        let internet =
            Internet::answering(&[SERVER], move |_| Reply::BreakOff(sent.clone().into()));
        let opened = internet.load("https://page.example/", Load::Open);
        assert_eq!(opened, Err(No::Failed(failure)), "{start:?}");
    }
}

#[test]
fn of_a_page_over_16_mib_only_the_beginning_is_handed_on() {
    // The spec's number.
    let most = 16 * 1024 * 1024;
    assert_eq!(MOST_CONTENTS, most);
    // How the server says how long it is makes no difference.
    let counted = |contents: &[u8]| answer("Content-Type: text/html\r\n", contents);
    let in_chunks = |contents: &[u8]| {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nTransfer-Encoding: chunked";
        let start = format!("{head}\r\n\r\n{:x}\r\n", contents.len());
        Reply::Send([start.as_bytes(), contents, b"\r\n0\r\n\r\n"].concat())
    };
    for reply in [counted, in_chunks] {
        for (length, expected) in [
            (most - 1, End::Whole),
            (most, End::Whole),
            (most + 1, End::TooLong),
            (most + 200_000, End::TooLong),
        ] {
            let sent: Vec<u8> = (0..=250).cycle().take(length).collect();
            let whole = sent.clone();
            let internet = Internet::answering(&[SERVER], move |_| reply(&sent));
            let (_, contents, end) = internet.load("https://page.example/", Load::Open).unwrap();
            assert_eq!(end, expected, "{length}");
            assert!(contents == whole[..length.min(most)], "{length}");
        }
    }
}

#[test]
fn an_answer_with_headers_over_64_kib_is_refused() {
    let most = 64 * 1024;
    let head = |length: usize| {
        let start = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1\r\nX: ";
        let end = "\r\n\r\n";
        format!(
            "{start}{}{end}",
            "x".repeat(length - start.len() - end.len())
        )
    };
    for (length, expected) in [
        (most - 1, Ok(b"x".to_vec())),
        (most, Ok(b"x".to_vec())),
        (most + 1, Err(No::Failed(Failure::LongHeaders))),
        (3 * most, Err(No::Failed(Failure::LongHeaders))),
    ] {
        let sent = format!("{}x", head(length));
        let internet = Internet::answering(&[SERVER], move |_| Reply::Send(sent.clone().into()));
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened.map(|(_, contents)| contents), expected, "{length}");
    }
    // `ureq` itself reads at most 128 of them, and calls more a broken answer.
    let many = |number: usize| "X: y\r\n".repeat(number);
    for (number, fits) in [(126, true), (127, false)] {
        let headers = format!("Content-Type: text/html\r\n{}", many(number));
        let internet = Internet::answering(&[SERVER], move |_| answer(&headers, b"x"));
        let opened = internet.open("https://page.example/", Load::Open);
        let refused = opened == Err(No::Failed(Failure::BadAnswer));
        assert_eq!((opened.is_ok(), refused), (fits, !fits), "{number}");
    }
}

/// Only HTTP/1.1 has chunks. `ureq` would leave their sizes in the page.
#[test]
fn chunks_in_an_answer_of_http_1_0() {
    for headers in [
        "Transfer-Encoding: chunked",
        "Transfer-Encoding: chunked\r\nContent-Length: 14",
        "Transfer-Encoding: gzip, chunked",
    ] {
        let sent = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n{headers}\r\n\r\n4\r\n<p>x\r\n0\r\n\r\n"
        );
        let internet = Internet::answering(&[SERVER], move |_| Reply::Finish(sent.clone().into()));
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(No::Failed(Failure::BadAnswer)), "{headers:?}");
    }
}

/// A server that finishes properly, but before what it said it would send.
#[test]
fn an_answer_shorter_than_it_says() {
    for rest in [
        "Content-Length: 9\r\n\r\n<p>x",
        "Transfer-Encoding: chunked\r\n\r\n9\r\n<p>x",
        "Transfer-Encoding: chunked\r\n\r\n4\r\n<p>x\r\n",
    ] {
        let sent = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{rest}");
        let internet = Internet::answering(&[SERVER], move |_| Reply::Finish(sent.clone().into()));
        let (_, contents, end) = internet.load("https://page.example/", Load::Open).unwrap();
        assert_eq!(contents, b"<p>x", "{rest:?}");
        assert_eq!(end, End::Incomplete(Failure::BrokeOff), "{rest:?}");
    }
}

#[test]
fn a_server_is_only_believed_with_a_good_certificate() {
    let issuer = Issuer::new();
    let stranger = Issuer::named("Another issuer");
    // Has the name of the one who is trusted, but not the key.
    let impostor = Issuer::new();
    let bad = |problem| Err(No::Failed(Failure::Certificate(problem)));
    let numbered = "https://93.184.215.14/";
    let open = |what: &str, address: &str, certificate| {
        let server = Server::start(certificate, &[&TLS13, &TLS12], |_| page(""));
        let internet = Internet::new(server, &issuer, |_| vec![SERVER]);
        let opened = internet.open(address, Load::Open).map(|_| ());
        // The server was contacted, and told nothing if it was not believed.
        assert_eq!(internet.contacted(), [format!("{SERVER}:443")], "{what}");
        let requests = internet.server.requests().len();
        assert_eq!(requests, usize::from(opened.is_ok()), "{what}");
        opened
    };
    for (what, address, certificate, expected) in [
        (
            "good",
            "https://page.example/",
            issuer.issue(NAME, Dates::Now),
            Ok(()),
        ),
        (
            "for a number",
            numbered,
            issuer.issue(SERVER, Dates::Now),
            Ok(()),
        ),
        (
            "expired",
            "https://page.example/",
            issuer.issue(NAME, Dates::Past),
            bad(CertificateProblem::Expired),
        ),
        (
            "not valid yet",
            "https://page.example/",
            issuer.issue(NAME, Dates::Future),
            bad(CertificateProblem::Expired),
        ),
        (
            "for another server",
            "https://page.example/",
            issuer.issue("other.example", Dates::Now),
            bad(CertificateProblem::WrongName),
        ),
        (
            "for another number",
            numbered,
            issuer.issue(SILENT, Dates::Now),
            bad(CertificateProblem::WrongName),
        ),
        (
            "from an unknown issuer",
            "https://page.example/",
            stranger.issue_with_own(NAME, Dates::Now),
            bad(CertificateProblem::UnknownIssuer),
        ),
    ] {
        assert_eq!(open(what, address, certificate), expected, "{what}");
    }
    // Refused by both systems, which give different reasons.
    for (what, certificate) in [
        (
            "whose issuer it does not send",
            stranger.issue(NAME, Dates::Now),
        ),
        ("from an impostor", impostor.issue(NAME, Dates::Now)),
    ] {
        let opened = open(what, "https://page.example/", certificate);
        let refused = [CertificateProblem::UnknownIssuer, CertificateProblem::Other].map(bad);
        assert!(refused.contains(&opened), "{what}: {opened:?}");
    }
}

#[test]
fn both_versions_of_tls_work() {
    for version in [&TLS12, &TLS13] {
        let issuer = Issuer::new();
        let server = Server::start(issuer.issue(NAME, Dates::Now), &[version], |_| page("x"));
        let internet = Internet::new(server, &issuer, |_| vec![SERVER]);
        assert!(
            internet.open("https://page.example/", Load::Open).is_ok(),
            "{version:?}"
        );
    }
}

/// How many connections were made, and how many requests came over them. TLS never
/// remembers an earlier one.
fn connections_and_requests(internet: &Internet) -> (usize, usize) {
    let seen = internet.server.seen();
    let count = |what: fn(&Seen) -> bool| seen.iter().filter(|seen| what(seen)).count();
    assert_eq!(count(|seen| *seen == Seen::Encrypted(true)), 0);
    (
        count(|seen| *seen == Seen::Connection),
        count(|seen| matches!(seen, Seen::Request(_))),
    )
}

#[test]
fn a_connection_is_kept_for_the_next_request_to_the_same_server() {
    let internet = Internet::answering(&[SERVER], |_| page("x"));
    for _ in 0..3 {
        internet.open("https://page.example/", Load::Open).unwrap();
    }
    assert_eq!(connections_and_requests(&internet), (1, 3));
    // A server that is no longer public is not asked over a kept one either.
    assert_eq!(internet.looked_up().len(), 3);
}

#[test]
fn a_connection_the_server_has_finished_is_not_kept() {
    let whole = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1\r\n\r\nx";
    let internet = Internet::answering(&[SERVER], move |_| Reply::Finish(whole.into()));
    for _ in 0..2 {
        internet.open("https://page.example/", Load::Open).unwrap();
    }
    assert_eq!(connections_and_requests(&internet), (2, 2));
}

#[test]
fn a_connection_that_was_not_read_to_its_end_is_not_kept() {
    // More than it says: what follows would be taken for the next answer.
    let more = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1\r\n\r\nxHTTP/1.1 ";
    let internet = Internet::answering(&[SERVER], move |_| Reply::Send(more.into()));
    for _ in 0..2 {
        internet.open("https://page.example/", Load::Open).unwrap();
    }
    assert_eq!(connections_and_requests(&internet), (2, 2));

    // Contents that nobody wanted.
    let internet = Internet::answering(&[SERVER], |_| page("x"));
    for _ in 0..2 {
        internet.fetch(NAME).unwrap();
    }
    assert_eq!(connections_and_requests(&internet), (2, 2));
}

/// Otherwise what followed would be taken for the answer to the next request.
#[test]
fn an_answer_nobody_asked_for_is_never_taken_for_one() {
    let whole = |contents: &[u8]| {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n";
        let head = format!("{head}Content-Length: {}\r\n\r\n", contents.len());
        [head.as_bytes(), contents].concat()
    };
    // Whether the rest waits with `ureq` or below TLS depends on how long both are.
    let lengths = [1, 5_000, 40_000, 200_000];
    for (length, more) in lengths
        .into_iter()
        .flat_map(|length| lengths.map(|more| (length, more)))
    {
        let first = vec![b'1'; length];
        let sent = [whole(&first), whole(&vec![b'2'; more])];
        let internet = Internet::answering(&[SERVER], move |request| {
            if request.starts_with("GET /1 ") {
                Reply::Together(sent.to_vec())
            } else {
                page("new")
            }
        });
        let open = |address| internet.open(address, Load::Open).unwrap().1;
        assert!(open("https://page.example/1") == first, "{length}, {more}");
        assert!(open("https://page.example/2") == b"new", "{length}, {more}");
        assert_eq!(connections_and_requests(&internet), (2, 2));
    }
}

#[test]
fn a_connection_that_ended_is_not_replaced_with_another_kept_one() {
    // Answers all but the third request, which finds its connection ended.
    let asked = AtomicUsize::new(0);
    let internet = Internet::answering(&[SERVER], move |_| {
        if asked.fetch_add(1, Ordering::SeqCst) == 2 {
            Reply::BreakOff(Vec::new())
        } else {
            page("x")
        }
    });
    let address = WebAddress::parse("https://page.example/").unwrap();
    let request = Rules::new("0.24.0").ask_for_page(&address, Load::Open);
    let request = request.unwrap();
    // Both at once, so that there are two connections to keep.
    let both = [(); 2].map(|()| internet.fetcher.fetch(request.request()).unwrap());
    for (_, mut contents) in both {
        while contents.next_piece().unwrap().is_some() {}
    }
    assert_eq!(connections_and_requests(&internet), (2, 2));

    let end = || internet.fetcher.fetch(request.request()).err();
    assert_eq!(end(), Some(Failure::KeptConnectionEnded));
    let again = request.after(Failure::KeptConnectionEnded).unwrap();
    assert!(internet.fetcher.fetch(again.request()).is_ok());
    assert_eq!(connections_and_requests(&internet), (3, 4));
}

#[test]
fn a_kept_connection_that_closes_without_an_answer_is_replaced_once() {
    // Requests by their number, over all connections.
    let closing_at = |closing: &'static [usize]| {
        let asked = AtomicUsize::new(0);
        Internet::answering(&[SERVER], move |_| {
            if closing.contains(&asked.fetch_add(1, Ordering::SeqCst)) {
                Reply::BreakOff(Vec::new())
            } else {
                page("x")
            }
        })
    };
    let open = |internet: &Internet| internet.open("https://page.example/", Load::Open);
    let broke_off = Err(No::Failed(Failure::BrokeOff));

    let internet = closing_at(&[1]);
    open(&internet).unwrap();
    open(&internet).unwrap();
    assert_eq!(connections_and_requests(&internet), (2, 3));
    // The address was judged again for the new one.
    assert_eq!(internet.looked_up().len(), 3);

    // The new connection closes too.
    let internet = closing_at(&[1, 2]);
    open(&internet).unwrap();
    assert_eq!(open(&internet), broke_off);
    assert_eq!(connections_and_requests(&internet), (2, 3));

    // It was new, so nothing says that asking again would help.
    let internet = closing_at(&[0]);
    assert_eq!(open(&internet), broke_off);
    assert_eq!(connections_and_requests(&internet), (1, 1));
}

#[test]
fn a_kept_connection_that_closes_during_an_answer_is_not_replaced() {
    let asked = AtomicUsize::new(0);
    let internet = Internet::answering(&[SERVER], move |_| {
        if asked.fetch_add(1, Ordering::SeqCst) == 0 {
            page("x")
        } else {
            Reply::BreakOff(b"HTTP/1.1 200".into())
        }
    });
    internet.open("https://page.example/", Load::Open).unwrap();
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(No::Failed(Failure::BrokeOff)));
    assert_eq!(connections_and_requests(&internet), (1, 2));
}

/// Short enough for a test that waits for it to pass.
const SHORT: Duration = Duration::from_millis(300);

/// Waits only a short time for an answer, and as long as people do in its contents.
fn hasty() -> Patience {
    Patience {
        answer: SHORT,
        ..Patience::default()
    }
}

#[test]
fn a_server_that_does_not_answer_in_time() {
    const START: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n";
    const HINT: &[u8] = b"HTTP/1.1 103 Early Hints\r\nLink: </a.css>\r\n\r\n";
    let nothing: fn() -> Reply = || Reply::Stall(Vec::new());
    let half_of_its_headers = || Reply::Stall(START.to_vec());
    // Each is a sign of life, but none is an answer.
    let only_hints = || Reply::Drip {
        start: HINT.to_vec(),
        piece: HINT.to_vec(),
        wait: SHORT / 30,
        times: usize::MAX,
    };
    for reply in [nothing, half_of_its_headers, only_hints] {
        let mut internet = Internet::answering(&[SERVER], move |_| reply());
        internet.fetcher.be_patient(hasty());
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(No::Failed(Failure::NoAnswer)));
        // Asking again would take as long again, so only the person can.
        assert!(internet.server.requests().len() <= 1);
    }
}

#[test]
fn connecting_has_to_be_in_time_as_well() {
    let mut internet = Internet::new(Server::mute(), &Issuer::new(), |_| vec![SERVER]);
    internet.fetcher.be_patient(hasty());
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(No::Failed(Failure::NoAnswer)));
    assert_eq!(internet.contacted(), ["93.184.215.14:443"]);
}

#[test]
fn a_name_that_is_found_too_late_is_not_contacted() {
    let (found, lookup) = mpsc::channel::<()>();
    // Closed once nothing of the fetcher is left, its thread included.
    let (in_use, unused) = mpsc::channel::<()>();
    let lookup = Mutex::new((lookup, in_use));
    let issuer = Issuer::new();
    let server = Server::start(issuer.issue(NAME, Dates::Now), &[&TLS13], |_| page("x"));
    let mut internet = Internet::new(server, &issuer, move |_| {
        let _ = lookup.lock().unwrap().0.recv();
        vec![SERVER]
    });
    internet.fetcher.be_patient(hasty());
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(No::Failed(Failure::NoAnswer)));

    let Internet {
        fetcher, contacted, ..
    } = internet;
    drop(fetcher);
    drop(found);
    let ended = unused.recv_timeout(Duration::from_secs(30));
    assert_eq!(ended, Err(mpsc::RecvTimeoutError::Disconnected));
    assert_eq!(*contacted.lock().unwrap(), []);
}

#[test]
fn a_page_that_falls_silent_is_handed_on_as_far_as_it_came() {
    let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 9\r\n\r\n";
    let patience = Patience {
        silence: SHORT,
        ..Patience::default()
    };
    let load = |sent: String| {
        let mut internet =
            Internet::answering(&[SERVER], move |_| Reply::Stall(sent.clone().into()));
        internet.fetcher.be_patient(patience);
        let loaded = internet.load("https://page.example/", Load::Open);
        loaded.map(|(_, contents, end)| (contents, end))
    };
    let silent = End::Incomplete(Failure::FellSilent);
    assert_eq!(load(format!("{html}<p>x")), Ok((b"<p>x".to_vec(), silent)));
    let nothing = load(html.to_owned());
    assert_eq!(nothing, Err(No::Failed(Failure::FellSilent)));
}

/// The limit on silence is for contents; before them only the one on the answer holds.
#[test]
fn a_server_may_think_before_it_answers() {
    let sent = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1\r\n\r\nx";
    let mut internet = Internet::answering(&[SERVER], move |_| Reply::Drip {
        start: Vec::new(),
        piece: sent.into(),
        wait: 2 * SHORT,
        times: 1,
    });
    internet.fetcher.be_patient(Patience {
        silence: SHORT,
        ..Patience::default()
    });
    let (_, contents) = internet.open("https://page.example/", Load::Open).unwrap();
    assert_eq!(contents, b"x");
}

#[test]
fn a_slow_page_may_take_as_long_as_it_likes() {
    // Longer in all than either limit, but never silent for nearly as long.
    let limit = Duration::from_secs(3);
    let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n";
    let mut internet = Internet::answering(&[SERVER], move |_| Reply::Drip {
        start: html.into(),
        piece: b"x".into(),
        wait: limit / 10,
        times: 12,
    });
    internet.fetcher.be_patient(Patience {
        answer: limit,
        silence: limit,
    });
    let start = Instant::now();
    let (_, contents) = internet.open("https://page.example/", Load::Open).unwrap();
    assert_eq!(contents, [b'x'; 12]);
    assert!(start.elapsed() > limit);
}

#[test]
fn people_wait_for_30_seconds() {
    let seconds = Duration::from_secs(30);
    let expected = Patience {
        answer: seconds,
        silence: seconds,
    };
    assert_eq!(Patience::default(), expected);
}
