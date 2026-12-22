//! The request rules and this library together against our own server on this
//! computer. No name is looked up outside this program and nothing else is
//! contacted.

mod server;

use fetching::{Fetcher, TestServer};
use request_rules::{Answer, CertificateProblem, Failure, Load, Page, Refusal, Request, Rules};
use rustls::version::{TLS12, TLS13};
use server::{Dates, Issuer, Reply, Seen, Server};
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::process::Command;
use std::sync::{Arc, Mutex};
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

    /// Opens a page as the browser would, and waits for all of it.
    fn open(&self, address: &str, load: Load) -> Result<(Page, Vec<u8>), No> {
        let address = WebAddress::parse(address).unwrap();
        let page = Rules::new("0.24.0")
            .ask_for_page(&address, load)
            .map_err(No::Refused)?;
        let (answer, mut contents) = self.fetcher.fetch(page.request()).map_err(No::Failed)?;
        let judged = page.judge(&answer).map_err(No::Refused)?;
        let mut all = Vec::new();
        while let Some(piece) = contents.next_piece().map_err(No::Failed)? {
            assert!(!piece.is_empty() && piece.len() <= 64 * 1024);
            all.extend(piece);
        }
        Ok((judged, all))
    }

    /// Asks for a page without asking the rules.
    fn fetch(&self, host: &str) -> Result<Answer, Failure> {
        let answer = self.fetcher.fetch(&Request {
            host: host.to_owned(),
            target: "/".to_owned(),
            headers: vec![("Host".to_owned(), host.to_owned())],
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
    assert_eq!(internet.contacted(), ["93.184.215.14:443"; 2]);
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

#[test]
fn a_redirect_is_reported_and_not_followed() {
    let internet = Internet::answering(&[SERVER], |_| {
        let moved = "HTTP/1.1 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n";
        Reply::Send(moved.into())
    });
    let answer = internet.fetch(NAME).unwrap();
    assert_eq!(answer.status, 302);
    assert_eq!(answer.values("location").collect::<Vec<_>>(), [b"/b"]);
    assert_eq!(internet.server.requests().len(), 1);
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(No::Refused(Refusal::Moved)));
    assert_eq!(internet.server.requests().len(), 2);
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
fn an_answer_that_stops_too_early_or_is_none() {
    let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n";
    for (sent, failure) in [
        (
            format!("{html}Content-Length: 9\r\n\r\n<p>x"),
            Failure::BrokeOff,
        ),
        (
            format!("{html}Transfer-Encoding: chunked\r\n\r\n9\r\n<p>x"),
            Failure::BrokeOff,
        ),
        // Without a length, only TLS can say whether that was all.
        (format!("{html}\r\n<p>x"), Failure::BrokeOff),
        (html.to_owned(), Failure::BrokeOff),
        (String::new(), Failure::BrokeOff),
        ("<p>x</p>\r\n\r\n".to_owned(), Failure::BadAnswer),
        ("HTTP/2 200 OK\r\n\r\n".to_owned(), Failure::BadAnswer),
        (
            format!("{html}Transfer-Encoding: chunked\r\n\r\nx\r\n"),
            Failure::BadAnswer,
        ),
        (
            format!("{html}X: {}\r\n\r\n", "y".repeat(64 * 1024)),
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
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(No::Failed(failure)), "{start:?}");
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
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(No::Failed(Failure::BrokeOff)), "{rest:?}");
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

#[test]
fn every_request_has_a_connection_of_its_own() {
    let internet = Internet::answering(&[SERVER], |_| page("x"));
    for _ in 0..2 {
        internet.open("https://page.example/", Load::Open).unwrap();
    }
    let seen = internet.server.seen();
    let expected = |seen: &Seen| match seen {
        Seen::Connection => 0,
        Seen::Encrypted(false) => 1,
        Seen::Request(_) => 2,
        Seen::Encrypted(true) => panic!("TLS remembered the connection before"),
    };
    assert_eq!(
        seen.iter().map(expected).collect::<Vec<_>>(),
        [0, 1, 2, 0, 1, 2]
    );
}
