//! The request rules and this library together against our own server on this
//! computer. No name is looked up outside this program and nothing else is
//! contacted.

mod server;

use fetching::{Cancel, Contents, Fetcher, Patience, TestServer};
use own_engine::{Fonts, Page, PageFile, Resources};
use request_rules::{
    Answer, CertificateProblem, Connections, End, Failure, FileId, FileKind, Load, Loader,
    OtherKind, Part, Reason, Refusal, Request, RequestId, Rules, Step, Text,
};
use rustls::SupportedProtocolVersion;
use rustls::version::{TLS12, TLS13};
use server::{Dates, Issuer, Reply, Seen, Server};
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use web_address::WebAddress;

/// The public addresses at which the internet of these tests has our server.
const SERVER: &str = "93.184.215.14";
const SERVER_V6: &str = "2606:2800:21f:cb07:6820:80da:af6b:8b2c";
/// A public address where nothing answers.
const SILENT: &str = "93.184.215.15";
const NAME: &str = "page.example";

type LookUp = Arc<dyn Fn(usize) -> Vec<&'static str> + Send + Sync>;

/// An internet with one server, and one tab that visits it.
struct Internet {
    server: Server,
    issuer: Vec<u8>,
    /// The addresses of every name, at each lookup.
    addresses: LookUp,
    patience: Patience,
    /// How much longer the check of a certificate takes.
    slow_check: Duration,
    tab: Mutex<Tab>,
    /// The names looked up.
    looked_up: Arc<Mutex<Vec<String>>>,
    /// The addresses contacted, or tried.
    contacted: Arc<Mutex<Vec<SocketAddr>>>,
    /// How long to wait before each request that is a repetition.
    waits: Mutex<Vec<Duration>>,
}

/// A tab as the browser has it: the rules, and what fetches for them.
struct Tab {
    loader: Loader,
    fetcher: Option<(Connections, Arc<Fetcher>)>,
}

impl Tab {
    fn new() -> Tab {
        Tab {
            loader: Loader::new(Rules::new("0.24.0")),
            fetcher: None,
        }
    }
}

/// What a page process gets of a page.
#[derive(Debug, PartialEq, Eq)]
struct Loaded {
    page: Text,
    contents: Vec<u8>,
    end: End,
    /// In the order they were wanted.
    files: Vec<Result<File, Reason>>,
}

/// What a page process gets of a style sheet or a picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct File {
    text: Option<Text>,
    contents: Vec<u8>,
}

/// What the process that fetches says about a request.
enum Said {
    Answered(Result<Answer, Failure>),
    Arrived(Result<Option<Vec<u8>>, Failure>),
}

/// This computer's own addresses, at a home where everything has a public one.
const OWN: [&str; 2] = ["192.168.1.5", "2a02:810:1:2::5"];

impl Internet {
    /// `addresses` are those of every name, at each lookup.
    fn new(
        server: Server,
        issuer: &Issuer,
        addresses: impl Fn(usize) -> Vec<&'static str> + Send + Sync + 'static,
    ) -> Internet {
        Internet {
            server,
            issuer: issuer.certificate(),
            addresses: Arc::new(addresses),
            patience: Patience::default(),
            slow_check: Duration::ZERO,
            tab: Mutex::new(Tab::new()),
            looked_up: Arc::default(),
            contacted: Arc::default(),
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

    /// One whose server is every one of these.
    fn of(names: &[&str], reply: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Internet {
        let issuer = Issuer::new();
        let certificate = issuer.issue_for(names, Dates::Now);
        let server = Server::start(certificate, &[&TLS13, &TLS12], reply);
        Internet::new(server, &issuer, |_| vec![SERVER])
    }

    fn fetcher(&self) -> Fetcher {
        let (lookups, contacts) = (self.looked_up.clone(), self.contacted.clone());
        let (addresses, here) = (self.addresses.clone(), self.server.address);
        let server = TestServer {
            look_up: Box::new(move |name| {
                let lookup = {
                    let mut lookups = lookups.lock().unwrap();
                    lookups.push(name.to_owned());
                    lookups.len()
                };
                let addresses = addresses(lookup);
                addresses
                    .iter()
                    .map(|address| address.parse().unwrap())
                    .collect()
            }),
            own_addresses: OWN.map(|own| own.parse().unwrap()).into(),
            connect_to: Box::new(move |address| {
                contacts.lock().unwrap().push(address);
                let is_server = [SERVER, SERVER_V6].contains(&&*address.ip().to_string());
                // Whatever is not judged first would reach the server too.
                (is_server || !request_rules::is_public(address.ip())).then_some(here)
            }),
            issuer: self.issuer.clone(),
        };
        let mut fetcher = Fetcher::with_slow_check(server, self.slow_check).unwrap();
        fetcher.be_patient(self.patience);
        fetcher
    }

    /// Goes on in another tab.
    fn new_tab(&self) {
        *self.tab.lock().unwrap() = Tab::new();
    }

    /// Opens a page of which everything arrives.
    fn open(&self, address: &str, load: Load) -> Result<(Text, Vec<u8>), Reason> {
        let (page, contents, end) = self.load(address, load)?;
        assert_eq!(end, End::Whole);
        Ok((page, contents))
    }

    /// Opens a page without any files.
    fn load(&self, address: &str, load: Load) -> Result<(Text, Vec<u8>, End), Reason> {
        let loaded = self.load_with(address, load, &[])?;
        Ok((loaded.page, loaded.contents, loaded.end))
    }

    /// Opens a page that wants these files, whose addresses may be relative.
    fn files(&self, wanted: &[(&str, FileKind)]) -> Vec<Result<File, Reason>> {
        let loaded = self.load_with("https://page.example/", Load::Open, wanted);
        loaded.unwrap().files
    }

    /// Opens a page as the browser would, and waits for what a page process gets.
    fn load_with(
        &self,
        address: &str,
        load: Load,
        wanted: &[(&str, FileKind)],
    ) -> Result<Loaded, Reason> {
        self.load_unless(address, load, wanted, || None)
    }

    /// The same, but goes to another page without files as soon as `leaves` names one,
    /// which is asked after each step of the first.
    fn load_unless(
        &self,
        address: &str,
        load: Load,
        mut wanted: &[(&str, FileKind)],
        leaves: impl Fn() -> Option<&'static str>,
    ) -> Result<Loaded, Reason> {
        let mut tab = self.tab.lock().unwrap();
        let mut left = false;
        let address = WebAddress::parse(address).unwrap();
        tab.loader.open(&address, load, Instant::now());
        let mut loaded = Err(Reason::Failed(Failure::Ended));
        let (mut files, mut arriving) = (BTreeMap::new(), BTreeMap::new());
        let (say, hear) = mpsc::channel();
        let mut under_way: HashMap<RequestId, Cancel> = HashMap::new();
        loop {
            while let Some(step) = tab.loader.next_step() {
                match step {
                    Step::Ask {
                        id,
                        connections,
                        request,
                        wait,
                    } => {
                        // The browser would wait this long; here only that it says so
                        // counts.
                        if !wait.is_zero() {
                            self.waits.lock().unwrap().push(wait);
                        }
                        let cancel = Cancel::default();
                        under_way.insert(id, cancel.clone());
                        let fetcher = self.fetcher_for(&mut tab, connections);
                        let say = say.clone();
                        thread::spawn(move || {
                            fetch(&fetcher, &request, &cancel, |said| {
                                // Nobody listens once the page is loaded.
                                let _ = say.send((id, said));
                            });
                        });
                    }
                    Step::End(id) => {
                        under_way.remove(&id).unwrap().cancel();
                    }
                    Step::Page { text: page, .. } => {
                        for (address, kind) in wanted {
                            let address = page.address.resolve(address).unwrap();
                            tab.loader.want(&address, *kind).unwrap();
                        }
                        loaded = Ok(Loaded {
                            page,
                            contents: Vec::new(),
                            end: End::TooLong,
                            files: Vec::new(),
                        });
                    }
                    Step::PageContents(piece) => {
                        assert!(piece.len() <= 64 * 1024 && !piece.is_empty());
                        loaded.as_mut().unwrap().contents.extend(piece);
                    }
                    Step::PageEnd(end) => loaded.as_mut().unwrap().end = end,
                    Step::NoPage { reason, .. } => loaded = Err(reason),
                    Step::File(id, part) => take(&mut arriving, &mut files, id, part),
                }
            }
            if under_way.is_empty() {
                break;
            }
            if let Some(address) = leaves().filter(|_| !left) {
                left = true;
                wanted = &[];
                (files, arriving) = Default::default();
                let address = WebAddress::parse(address).unwrap();
                tab.loader.open(&address, load, Instant::now());
                continue;
            }
            let Ok((id, said)) = hear.recv_timeout(Duration::from_millis(20)) else {
                continue;
            };
            match said {
                Said::Answered(answer) => {
                    if answer.is_err() {
                        under_way.remove(&id);
                    }
                    let answer = answer.as_ref().map_err(|failure| *failure);
                    tab.loader.answered(id, answer).unwrap();
                }
                Said::Arrived(piece) => {
                    if !matches!(piece, Ok(Some(_))) {
                        under_way.remove(&id);
                    }
                    let piece = piece.as_ref().map(|piece| piece.as_deref());
                    let piece = piece.map_err(|failure| *failure);
                    tab.loader.arrived(id, piece).unwrap();
                }
            }
        }
        let mut loaded = loaded?;
        assert!(arriving.is_empty() && files.len() == wanted.len());
        loaded.files = files.into_values().collect();
        Ok(loaded)
    }

    /// What fetches over these connections. Those before are never needed again.
    fn fetcher_for(&self, tab: &mut Tab, connections: Connections) -> Arc<Fetcher> {
        match &tab.fetcher {
            Some((same, fetcher)) if *same == connections => fetcher.clone(),
            _ => {
                let fetcher = Arc::new(self.fetcher());
                tab.fetcher = Some((connections, fetcher.clone()));
                fetcher
            }
        }
    }

    /// Asks for a page without asking the rules, from a tab of its own.
    fn fetch(&self, host: &str) -> Result<Answer, Failure> {
        let answer = self.fetcher().fetch(&request(host), &Cancel::default());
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

/// Does what the process that fetches will do for one request.
fn fetch(fetcher: &Fetcher, request: &Request, cancel: &Cancel, say: impl Fn(Said)) {
    let mut contents = match fetcher.fetch(request, cancel) {
        Ok((answer, contents)) => {
            say(Said::Answered(Ok(answer)));
            contents
        }
        Err(failure) => return say(Said::Answered(Err(failure))),
    };
    loop {
        let piece = contents.next_piece().map(|piece| piece.map(<[u8]>::to_vec));
        let more = matches!(piece, Ok(Some(_)));
        say(Said::Arrived(piece));
        if !more {
            return;
        }
    }
}

/// Reads all there is.
fn whole(mut contents: Contents) -> Vec<u8> {
    let mut all = Vec::new();
    while let Some(piece) = contents.next_piece().unwrap() {
        all.extend(piece);
    }
    all
}

/// Keeps what a page process gets of a file until it ends.
fn take(
    arriving: &mut BTreeMap<FileId, File>,
    files: &mut BTreeMap<FileId, Result<File, Reason>>,
    id: FileId,
    part: Part,
) {
    match part {
        Part::StyleSheet(text) => {
            let file = File {
                text: Some(text),
                contents: Vec::new(),
            };
            assert_eq!(arriving.insert(id, file), None);
        }
        Part::Contents(piece) => {
            assert!(!piece.is_empty());
            arriving.entry(id).or_default().contents.extend(piece);
        }
        Part::Whole => {
            let file = arriving.remove(&id).unwrap();
            assert_eq!(files.insert(id, Ok(file)), None);
        }
        Part::Missing(reason) => {
            // Whatever came of it is of no use.
            arriving.remove(&id);
            assert_eq!(files.insert(id, Err(reason)), None);
        }
    }
}

/// One that says nothing but what it has to.
fn request(host: &str) -> Request {
    Request {
        host: host.to_owned(),
        target: "/".to_owned(),
        headers: vec![("Host".to_owned(), host.to_owned())],
        new_connection: false,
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
    let expected = Text {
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
        assert_eq!(opened, Err(Reason::Refused(Refusal::NotAsked)), "{status}");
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
        let failure = internet.fetcher().fetch(&request, &Cancel::default()).err();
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
        assert_eq!(opened, Err(Reason::Refused(refusal)), "{address}");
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
        // This computer's own, and one next to it
        "2a02:810:1:2::5",
        "2a02:810:1:2::1",
    ] {
        let issuer = Issuer::new();
        let server = Server::start(issuer.issue(NAME, Dates::Now), &[&TLS13], |_| page(""));
        let internet = Internet::new(server, &issuer, move |_| vec![address, address]);
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(Reason::Failed(Failure::NotPublic)), "{address}");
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
    assert_eq!(again, Err(Reason::Failed(Failure::NotPublic)));
    assert_eq!(internet.contacted().len(), 1);
}

#[test]
fn a_server_that_is_not_there() {
    let internet = Internet::answering(&[SILENT], |_| page(""));
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(Reason::Failed(Failure::NoConnection)));
    let nameless = Internet::answering(&[], |_| page(""));
    let opened = nameless.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(Reason::Failed(Failure::NameNotFound)));
}

#[test]
fn only_html_is_accepted_as_a_page() {
    let not_html = Refusal::NotHtml;
    for (headers, refusal) in [
        ("Content-Type: text/plain\r\n", not_html(OtherKind::Text)),
        (
            "Content-Type: application/xhtml+xml\r\n",
            not_html(OtherKind::Text),
        ),
        ("Content-Type: image/png\r\n", not_html(OtherKind::File)),
        (
            "Content-Type: text/html\r\nContent-Type: text/plain\r\n",
            not_html(OtherKind::Unclear),
        ),
        ("", not_html(OtherKind::Unclear)),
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
        assert_eq!(opened, Err(Reason::Refused(refusal)), "{headers:?}");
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
    assert_eq!(opened, Err(Reason::Refused(Refusal::TooManyRedirects)));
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
        ("rust-browser:test/start", Refusal::Scheme),
        ("https://a b/", Refusal::NoNewAddress),
        (&long(8193), Refusal::TooLong),
    ] {
        let reply = location.to_owned();
        let internet = Internet::answering(&[SERVER], move |_| moved(302, &reply));
        let opened = internet.open(start, Load::Open);
        assert_eq!(opened, Err(Reason::Refused(refusal)), "{location:.40}");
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
    assert_eq!(opened, Err(Reason::Failed(Failure::NotPublic)));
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
            // Judged again too.
            let asked = 1 + usize::from(waits.is_some());
            assert_eq!(internet.looked_up().len(), asked);
            let waits = waits.filter(|&seconds| seconds > 0);
            let waits: Vec<_> = waits.into_iter().map(Duration::from_secs).collect();
            assert_eq!(*internet.waits.lock().unwrap(), waits, "{status} {wait:?}");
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
        assert_eq!(opened, Err(Reason::Failed(failure)), "{start:?}");
    }
}

#[test]
fn of_a_page_over_16_mib_only_the_beginning_is_handed_on() {
    // The spec's number.
    let most = 16 * 1024 * 1024;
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
        (most + 1, Err(Reason::Failed(Failure::LongHeaders))),
        (3 * most, Err(Reason::Failed(Failure::LongHeaders))),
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
        let refused = opened == Err(Reason::Failed(Failure::BadAnswer));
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
        assert_eq!(
            opened,
            Err(Reason::Failed(Failure::BadAnswer)),
            "{headers:?}"
        );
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
    let bad = |problem| Err(Reason::Failed(Failure::Certificate(problem)));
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
        // No public issuer may issue these two, but Windows takes them.
        (
            "without a list of names",
            "https://page.example/",
            issuer.issue_without_list(NAME),
            bad(CertificateProblem::WrongName),
        ),
        (
            "for a number written as a name",
            numbered,
            issuer.issue_for_number_as_name(SERVER),
            bad(CertificateProblem::WrongName),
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

/// How often the server saw something like this.
fn count(internet: &Internet, what: fn(&Seen) -> bool) -> usize {
    internet
        .server
        .seen()
        .iter()
        .filter(|seen| what(seen))
        .count()
}

/// How many connections were made, and how many requests came over them.
fn connections_and_requests(internet: &Internet) -> (usize, usize) {
    (
        count(internet, |seen| *seen == Seen::Connection),
        count(internet, |seen| matches!(seen, Seen::Request(_))),
    )
}

/// Each answer is judged for itself, whatever its connection was used for before.
#[test]
fn a_connection_is_kept_until_an_answer_speaks_against_it() {
    let served = AtomicUsize::new(0);
    let internet = Internet::answering(&[SERVER], move |_| {
        let head = match served.fetch_add(1, Ordering::SeqCst) {
            0 => return page("x"),
            1 => "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n",
            _ => {
                "HTTP/1.1 204 No Content\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n"
            }
        };
        Reply::Send(head.into())
    });
    let fetcher = internet.fetcher();
    for connections in [1, 1, 1, 2] {
        let answer = fetcher.fetch(&request(NAME), &Cancel::default());
        whole(answer.unwrap().1);
        assert_eq!(connections_and_requests(&internet).0, connections);
    }
}

/// Waits until this many connections have ended.
fn wait_for_ends(internet: &Internet, ends: usize) {
    let start = Instant::now();
    while count(internet, |seen| *seen == Seen::Over) < ends {
        assert!(start.elapsed() < LONG, "{:?}", internet.server.seen());
        thread::sleep(Duration::from_millis(5));
    }
}

/// Longer than anything here takes on a busy machine.
const LONG: Duration = Duration::from_secs(30);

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

/// Somebody in between could take the length for where the next answer starts (RFC 9112,
/// section 6.1).
#[test]
fn a_connection_is_closed_after_an_answer_with_a_length_and_chunks() {
    const CHUNKS: &str = "1\r\nx\r\n0\r\n\r\n";
    let bad = Err(Failure::BadAnswer);
    for (head, contents, expected) in [
        (
            "1.1 200 OK\r\nContent-Length: 1\r\nTransfer-Encoding: chunked",
            CHUNKS,
            Ok("x"),
        ),
        (
            "1.1 200 OK\r\nTransfer-Encoding: gzip, chunked\r\nContent-Length: 6",
            CHUNKS,
            Ok("x"),
        ),
        // Without contents, whatever it says.
        (
            "1.1 204 No Content\r\nContent-Length: 1\r\nTransfer-Encoding: chunked",
            "",
            Ok(""),
        ),
        // There were no chunks yet.
        (
            "1.0 204 No Content\r\nConnection: keep-alive\r\nTransfer-Encoding: chunked",
            "",
            bad,
        ),
        (
            "1.0 200 OK\r\nConnection: keep-alive\r\nContent-Length: 0\r\nTransfer-Encoding: chunked",
            "",
            bad,
        ),
    ] {
        let sent = format!("HTTP/{head}\r\nContent-Type: text/html\r\n\r\n{contents}");
        let mut internet =
            Internet::answering(&[SERVER], move |_| Reply::Send(sent.clone().into()));
        // So it is not closed for being old.
        internet.patience.unused = 10 * LONG;
        let fetcher = internet.fetcher();
        for _ in 0..2 {
            let answer = fetcher.fetch(&request(NAME), &Cancel::default());
            let contents = answer.map(|(_, contents)| whole(contents));
            assert_eq!(contents, expected.map(|x| x.as_bytes().to_vec()), "{head}");
        }
        assert_eq!(connections_and_requests(&internet), (2, 2), "{head}");
        // At once, but without contents only when the next request comes.
        wait_for_ends(&internet, if contents.is_empty() { 1 } else { 2 });
    }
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
    let fetcher = internet.fetcher();
    for _ in 0..2 {
        fetcher.fetch(&request(NAME), &Cancel::default()).unwrap();
    }
    assert_eq!(connections_and_requests(&internet), (2, 2));
}

/// Otherwise what followed would be taken for the answer to the next request.
#[test]
fn an_answer_nobody_asked_for_is_never_taken_for_one() {
    let sent_whole = |contents: &[u8]| {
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
        let sent = [sent_whole(&first), sent_whole(&vec![b'2'; more])];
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
fn an_answer_that_comes_after_the_last_one_is_never_taken_for_the_next() {
    let internet = Internet::answering(&[SERVER], |request| {
        let answer = |contents: &str| {
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 3\r\n\r\n";
            [head, contents].concat().into_bytes()
        };
        match target(request) {
            // The second once the connection is kept already.
            "/1" => Reply::Drip {
                start: answer("one"),
                piece: answer("two"),
                wait: SHORT / 2,
                times: 1,
            },
            _ => page("new"),
        }
    });
    let open = |address| internet.open(address, Load::Open).unwrap().1;
    assert_eq!(open("https://page.example/1"), b"one");
    thread::sleep(2 * SHORT);
    assert_eq!(open("https://page.example/2"), b"new");
    assert_eq!(connections_and_requests(&internet), (2, 2));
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
    let fetcher = internet.fetcher();
    let ask = |request: &Request| fetcher.fetch(request, &Cancel::default());
    // Both at once, so that there are two connections to keep.
    for (_, contents) in [(); 2].map(|()| ask(&request(NAME)).unwrap()) {
        whole(contents);
    }
    assert_eq!(connections_and_requests(&internet), (2, 2));

    let ended = ask(&request(NAME)).err();
    assert_eq!(ended, Some(Failure::KeptConnectionEnded));
    let again = Request {
        new_connection: true,
        ..request(NAME)
    };
    assert!(ask(&again).is_ok());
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
    let broke_off = Err(Reason::Failed(Failure::BrokeOff));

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
    assert_eq!(opened, Err(Reason::Failed(Failure::BrokeOff)));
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

/// Time enough to connect and check a certificate on a busy machine.
fn less_hasty() -> Patience {
    Patience {
        answer: Duration::from_secs(3),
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
    let fails = |reply: fn() -> Reply| {
        let mut internet = Internet::answering(&[SERVER], move |_| reply());
        internet.patience = less_hasty();
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(Reason::Failed(Failure::NoAnswer)));
        // Asking again would take as long again, so only the person can.
        assert!(internet.server.requests().len() <= 1);
    };
    thread::scope(|scope| {
        for reply in [nothing, half_of_its_headers, only_hints] {
            scope.spawn(move || fails(reply));
        }
    });
}

#[test]
fn connecting_has_to_be_in_time_as_well() {
    let mut internet = Internet::new(Server::mute(), &Issuer::new(), |_| vec![SERVER]);
    internet.patience = hasty();
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(Reason::Failed(Failure::NoAnswer)));
    assert_eq!(internet.contacted(), ["93.184.215.14:443"]);
}

/// It may be a bad one, whose page offers no way around it.
#[test]
fn a_certificate_that_is_not_checked_in_time_counts_as_bad() {
    let other = Failure::Certificate(CertificateProblem::Other);
    let issuer = Issuer::new();
    let fails = |name: &str| {
        let server = Server::start(issuer.issue(name, Dates::Now), &[&TLS13], |_| page("x"));
        let mut internet = Internet::new(server, &issuer, |_| vec![SERVER]);
        internet.patience = less_hasty();
        internet.slow_check = LONG;
        let opened = internet.open("https://page.example/", Load::Open);
        assert_eq!(opened, Err(Reason::Failed(other)), "{name}");
    };
    thread::scope(|scope| {
        scope.spawn(|| fails(NAME));
        scope.spawn(|| fails("other.example"));
    });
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
    internet.patience = hasty();
    let opened = internet.open("https://page.example/", Load::Open);
    assert_eq!(opened, Err(Reason::Failed(Failure::NoAnswer)));

    let contacted = internet.contacted.clone();
    drop(internet);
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
        internet.patience = patience;
        let loaded = internet.load("https://page.example/", Load::Open);
        loaded.map(|(_, contents, end)| (contents, end))
    };
    let silent = End::Incomplete(Failure::FellSilent);
    assert_eq!(load(format!("{html}<p>x")), Ok((b"<p>x".to_vec(), silent)));
    let nothing = load(html.to_owned());
    assert_eq!(nothing, Err(Reason::Failed(Failure::FellSilent)));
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
    internet.patience = Patience {
        silence: SHORT,
        ..Patience::default()
    };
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
    internet.patience = Patience {
        answer: limit,
        silence: limit,
        ..Patience::default()
    };
    let start = Instant::now();
    let (_, contents) = internet.open("https://page.example/", Load::Open).unwrap();
    assert_eq!(contents, [b'x'; 12]);
    assert!(start.elapsed() > limit);
}

#[test]
fn people_wait_for_30_seconds_and_connections_for_15() {
    let seconds = Duration::from_secs(30);
    let expected = Patience {
        answer: seconds,
        silence: seconds,
        unused: Duration::from_secs(15),
    };
    assert_eq!(Patience::default(), expected);
}

use FileKind::{Picture, StyleSheet};

/// The start of every PNG file.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn css(contents: &str) -> Reply {
    answer("Content-Type: text/css\r\n", contents.as_bytes())
}

/// What is asked for, without `GET` and what follows.
fn target(request: &str) -> &str {
    request.split(' ').nth(1).unwrap()
}

/// A picture of which only the contents are passed on.
fn picture(contents: &[u8]) -> Result<File, Reason> {
    Ok(File {
        text: None,
        contents: contents.to_vec(),
    })
}

#[test]
fn files_arrive_and_their_requests_say_only_what_the_spec_lists() {
    let internet = Internet::answering(&[SERVER], |request| match target(request) {
        "/" => page("<p>x"),
        "/a.css?b" => answer(
            "Content-Type: text/css; charset=latin1\r\nContent-Encoding: gzip\r\n",
            b"packed",
        ),
        "/c.png" => answer("Content-Type: text/plain\r\n", PNG),
        other => panic!("{other}"),
    });
    let sheet = File {
        text: Some(Text {
            address: WebAddress::parse("https://page.example/a.css?b").unwrap(),
            charset: Some("latin1".to_owned()),
            gzip: true,
        }),
        contents: b"packed".to_vec(),
    };
    for load in [Load::Open, Load::Reload] {
        let wanted = [("a.css?b", StyleSheet), ("c.png", Picture)];
        let loaded = internet.load_with("https://page.example/", load, &wanted);
        assert_eq!(loaded.unwrap().files, [Ok(sheet.clone()), picture(PNG)]);

        let requests = internet.server.requests();
        let last: HashMap<_, _> = requests[requests.len() - 3..]
            .iter()
            .map(|request| (target(request), parts(request).1))
            .collect();
        let listed = |accept: &'static str, packing: &'static str| {
            let all = [
                packing,
                "accept-language: en-US,en;q=0.9",
                accept,
                "cache-control: no-cache",
                "host: page.example",
                "sec-gpc: 1",
                "user-agent: RustBrowser/0.24",
            ];
            let mut headers = all.to_vec();
            headers.retain(|header| load == Load::Reload || !header.starts_with("cache"));
            headers
        };
        let sheet = listed("accept: text/css", "accept-encoding: gzip");
        assert_eq!(last["/a.css?b"], sheet);
        let picture = listed(
            "accept: image/png,image/jpeg,image/gif",
            "accept-encoding: identity",
        );
        assert_eq!(last["/c.png"], picture);
    }
}

#[test]
fn files_are_asked_for_once_by_one_tab_and_again_by_reload_or_another() {
    let kept = "Cache-Control: max-age=600\r\n";
    let internet = Internet::answering(&[SERVER], move |request| match target(request) {
        "/s" => answer(&format!("Content-Type: text/css\r\n{kept}"), b"a{}"),
        "/p" => answer(kept, PNG),
        _ => page("x"),
    });
    let load = |path: &str, load| {
        let address = format!("https://page.example/{path}");
        let wanted = [("/s", FileKind::StyleSheet), ("/p", FileKind::Picture)];
        let files = internet.load_with(&address, load, &wanted).unwrap().files;
        let contents = files
            .iter()
            .map(|file| &file.as_ref().unwrap().contents[..]);
        assert_eq!(contents.collect::<Vec<_>>(), [b"a{}", PNG]);
        let mut asked: Vec<_> = internet.server.requests();
        let before = asked.len();
        asked.retain(|request| target(request) == "/s");
        (before, asked.len())
    };
    // All requests so far, and those for the style sheet.
    assert_eq!(load("1", Load::Open), (3, 1));
    assert_eq!(load("2", Load::Open), (4, 1));
    assert_eq!(load("2", Load::Reload), (7, 2));
    assert_eq!(load("1", Load::Open), (8, 2));
    internet.new_tab();
    assert_eq!(load("1", Load::Open), (11, 3));
    let is_reload = |request: &String| parts(request).1.contains(&"cache-control: no-cache");
    let reloads: Vec<_> = internet.server.requests().iter().map(is_reload).collect();
    let of_reload = |number| (4..7).contains(&number);
    assert_eq!(reloads, (0..11).map(of_reload).collect::<Vec<_>>());
}

/// A server of a page that names one file, `/file`, answered like this.
fn with_file(reply: impl Fn() -> Reply + Send + Sync + 'static) -> Internet {
    Internet::of(&[NAME, "other.example"], move |request| {
        if target(request) == "/" {
            page("<p>x")
        } else {
            reply()
        }
    })
}

fn refused(refusal: Refusal) -> Result<File, Reason> {
    Err(Reason::Refused(refusal))
}

#[test]
fn only_css_is_accepted_as_a_style_sheet() {
    for (status, headers, refusal) in [
        ("200", "Content-Type: text/plain\r\n", Refusal::NotCss),
        ("200", "Content-Type: text/html\r\n", Refusal::NotCss),
        (
            "200",
            "Content-Type: text/css, text/plain\r\n",
            Refusal::NotCss,
        ),
        ("200", "", Refusal::NotCss),
        (
            "200",
            "Content-Type: text/css\r\nContent-Encoding: br\r\n",
            Refusal::Packing,
        ),
        // The words of a server that has none are not styles.
        ("404", "Content-Type: text/css\r\n", Refusal::NotFound),
        ("500", "Content-Type: text/css\r\n", Refusal::NotFound),
        ("206", "Content-Type: text/css\r\n", Refusal::NotAsked),
        ("304", "Content-Type: text/css\r\n", Refusal::NotAsked),
    ] {
        let sent = format!("HTTP/1.1 {status} X\r\n{headers}Content-Length: 1\r\n\r\nx");
        let internet = with_file(move || Reply::Send(sent.clone().into()));
        let files = internet.files(&[("/file", StyleSheet)]);
        assert_eq!(files, [refused(refusal)], "{status} {headers:?}");
    }
    // Empty, and with nothing said about its encoding.
    let internet = with_file(|| css(""));
    let files = internet.files(&[("/file", StyleSheet)]);
    let file = files[0].clone().unwrap();
    assert_eq!((file.contents, file.text.unwrap().charset), (vec![], None));
}

#[test]
fn a_picture_is_known_by_its_first_bytes_whatever_is_declared() {
    let jpeg = b"\xff\xd8\xff\xe0";
    for start in [PNG, jpeg, b"GIF87a", b"GIF89a"] {
        for more in [&b""[..], b"more"] {
            let sent = [start, more].concat();
            for declared in ["", "Content-Type: text/html\r\n"] {
                let reply = sent.clone();
                let internet = with_file(move || answer(declared, &reply));
                let files = internet.files(&[("/file", Picture)]);
                assert_eq!(files, [picture(&sent)], "{sent:?}");
            }
            // However it arrives.
            let (first, rest) = (sent[..1].to_vec(), sent[1..].to_vec());
            let head = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
            let bytes = first.into_iter().chain(rest);
            let mut pieces = vec![head.into()];
            pieces.extend(bytes.map(|byte| [b"1\r\n", &[byte][..], b"\r\n"].concat()));
            pieces.push(b"0\r\n\r\n".into());
            let internet = with_file(move || Reply::Slowly(pieces.clone()));
            let files = internet.files(&[("/file", Picture)]);
            assert_eq!(files, [picture(&sent)], "{sent:?}");
        }
    }
    for sent in [
        &b""[..],
        b"\x89PNG\r\n\x1a",
        b"\x89PNG\n\x1a\n more",
        b"\xff\xd8",
        b"GIF88a",
        b" GIF89a",
        b"RIFF\x04\0\0\0WEBPVP8 ",
        b"\0\0\0\x20ftypavif",
        b"BM",
        b"<svg xmlns='http://www.w3.org/2000/svg'/>",
        b"<!DOCTYPE html>",
    ] {
        let internet = with_file(|| answer("Content-Type: image/png\r\n", sent));
        let files = internet.files(&[("/file", Picture)]);
        assert_eq!(files, [refused(Refusal::NotPicture)], "{sent:?}");
    }
}

#[test]
fn only_unpacked_pictures_are_accepted() {
    for (status, headers, refusal) in [
        ("200", "Content-Encoding: gzip\r\n", Some(Refusal::Packing)),
        ("200", "Content-Encoding: br\r\n", Some(Refusal::Packing)),
        ("200", "Content-Encoding: identity\r\n", None),
        ("206", "", Some(Refusal::NotAsked)),
        // Other browsers show a picture that is sent with an error.
        ("404", "", None),
    ] {
        let head = format!("HTTP/1.1 {status} X\r\n{headers}Content-Length: 8\r\n\r\n");
        let sent = [head.as_bytes(), PNG].concat();
        let internet = with_file(move || Reply::Send(sent.clone()));
        let files = internet.files(&[("/file", Picture)]);
        let expected = refusal.map_or_else(|| picture(PNG), refused);
        assert_eq!(files, [expected], "{status} {headers:?}");
    }
}

#[test]
fn a_file_that_another_site_keeps_to_itself_is_missing() {
    let kept = [
        "same-origin",
        "same-site",
        "Same-Origin",
        " same-origin ",
        "cross-origin, same-origin",
        "same-origin\r\nCross-Origin-Resource-Policy: cross-origin",
    ];
    let free = ["cross-origin", "", "none", "same-origins"];
    let all = kept.map(|value| (value, false)).into_iter();
    for (policy, passes) in all.chain(free.map(|value| (value, true))) {
        let headers =
            format!("Content-Type: text/css\r\nCross-Origin-Resource-Policy: {policy}\r\n");
        let internet = with_file(move || answer(&headers, PNG));
        for kind in [StyleSheet, Picture] {
            let wanted = [("/file", kind), ("https://other.example/file", kind)];
            let files = internet.files(&wanted);
            // The page's own site always gives them.
            assert!(files[0].is_ok(), "{policy:?}");
            if passes {
                assert!(files[1].is_ok(), "{policy:?}");
            } else {
                assert_eq!(files[1], refused(Refusal::KeptBack), "{policy:?}");
            }
        }
    }
}

#[test]
fn a_redirect_that_another_site_keeps_to_itself_leads_nowhere() {
    let internet = Internet::of(&[NAME, "other.example"], |request| match target(request) {
        "/" => page("<p>x"),
        "/away" => {
            let head = "HTTP/1.1 302 Moved\r\nLocation: https://page.example/a.png\r\n";
            let policy = "Cross-Origin-Resource-Policy: same-origin\r\n";
            Reply::Send(format!("{head}{policy}Content-Length: 0\r\n\r\n").into())
        }
        _ => answer("", PNG),
    });
    let wanted = [("/away", Picture), ("https://other.example/away", Picture)];
    let files = internet.files(&wanted);
    assert_eq!(files, [picture(PNG), refused(Refusal::KeptBack)]);
}

#[test]
fn a_file_at_an_address_that_is_refused_is_missing_and_never_asked_for() {
    let start = "https://page.example/";
    for (address, refusal) in [
        ("https://localhost/a.png", Refusal::LocalName),
        ("https://printer.local/a.png", Refusal::LocalName),
        ("https://name:word@page.example/a.png", Refusal::Login),
        ("https://page.example:8443/a.png", Refusal::Port),
        ("https://192.168.1.1/a.png", Refusal::NotPublic),
    ] {
        for kind in [StyleSheet, Picture] {
            let internet = with_file(|| answer("", PNG));
            assert_eq!(internet.files(&[(address, kind)]), [refused(refusal)]);
            assert_eq!(internet.server.requests().len(), 1, "{address}");
            assert_eq!(internet.looked_up(), [NAME], "{address}");
            // Nor if a server sends there.
            let internet = with_file(move || moved(302, address));
            assert_eq!(internet.files(&[("/file", kind)]), [refused(refusal)]);
            assert_eq!(internet.server.requests().len(), 2, "{address}");
        }
    }
    // Nor if its name turns out not to be public.
    let issuer = Issuer::new();
    let certificate = issuer.issue(NAME, Dates::Now);
    let server = Server::start(certificate, &[&TLS13], |_| page("<p>x"));
    let internet = Internet::new(server, &issuer, |lookup| {
        vec![if lookup == 1 { SERVER } else { "10.0.0.1" }]
    });
    let files = internet.load_with(start, Load::Open, &[("https://b.example/", Picture)]);
    let not_public = Reason::Failed(Failure::NotPublic);
    assert_eq!(files.unwrap().files, [Err(not_public)]);
}

#[test]
fn a_half_received_file_is_missing() {
    let sheet = "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: 900\r\n\r\nb{}";
    let picture = [&b"HTTP/1.1 200 OK\r\nContent-Length: 900\r\n\r\n"[..], PNG].concat();
    for (kind, sent) in [(StyleSheet, sheet.into()), (Picture, picture)] {
        let internet = with_file(move || Reply::BreakOff(sent.clone()));
        let files = internet.files(&[("/file", kind)]);
        assert_eq!(files, [Err(Reason::Failed(Failure::BrokeOff))]);
    }
}

/// Without the first, which has nothing to remember.
fn remembered(internet: &Internet) -> Vec<bool> {
    let seen = internet.server.seen().into_iter();
    let encrypted = seen.filter_map(|seen| match seen {
        Seen::Encrypted(remembered) => Some(remembered),
        _ => None,
    });
    encrypted.skip(1).collect()
}

/// A server that ends the connection after each page.
fn short_of_connections(version: &'static SupportedProtocolVersion) -> Internet {
    let issuer = Issuer::new();
    let whole = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1\r\n\r\nx";
    let certificate = issuer.issue_for(&[NAME, "other.example"], Dates::Now);
    let server = Server::start(certificate, &[version], move |_| {
        Reply::Finish(whole.into())
    });
    Internet::new(server, &issuer, |_| vec![SERVER])
}

#[test]
fn tls_remembers_a_server_within_one_tab_and_site_only() {
    for version in [&TLS12, &TLS13] {
        let internet = short_of_connections(version);
        let open = |address| internet.open(address, Load::Open).unwrap();
        open("https://page.example/");
        open("https://page.example/");
        assert_eq!(remembered(&internet), [true], "{version:?}");
        // Another site, and the same one again.
        open("https://other.example/");
        open("https://page.example/");
        assert_eq!(remembered(&internet), [true, false, false], "{version:?}");
        internet.new_tab();
        open("https://page.example/");
        assert_eq!(remembered(&internet)[3..], [false], "{version:?}");
    }
}

#[test]
fn what_tls_remembers_is_forgotten_when_it_was_not_used() {
    for version in [&TLS12, &TLS13] {
        let mut internet = short_of_connections(version);
        internet.patience.unused = SHORT;
        for _ in 0..2 {
            internet.open("https://page.example/", Load::Open).unwrap();
            thread::sleep(2 * SHORT);
        }
        assert_eq!(remembered(&internet), [false], "{version:?}");
    }
}

#[test]
fn an_unused_connection_is_closed_without_another_request() {
    let mut internet = Internet::answering(&[SERVER], |_| page("x"));
    internet.patience.unused = SHORT;
    let start = Instant::now();
    internet.open("https://page.example/", Load::Open).unwrap();
    wait_for_ends(&internet, 1);
    assert!(start.elapsed() >= SHORT);
    // The next one takes a new one.
    internet.open("https://page.example/", Load::Open).unwrap();
    assert_eq!(connections_and_requests(&internet), (2, 2));
}

#[test]
fn a_connection_in_use_is_not_closed_for_being_old() {
    let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 2\r\n\r\n";
    let asked = AtomicUsize::new(0);
    let mut internet = Internet::answering(&[SERVER], move |_| {
        // The second of each two takes long, and its connection ends with it.
        if asked.fetch_add(1, Ordering::SeqCst).is_multiple_of(2) {
            page("x")
        } else {
            Reply::Drip {
                start: html.into(),
                piece: b"x".into(),
                wait: 2 * SHORT,
                times: 2,
            }
        }
    });
    internet.patience.unused = SHORT;
    // Each arrives whole. On a busy machine the next may come too late for the connection
    // before it, and then says nothing about one in use.
    let start = Instant::now();
    loop {
        for _ in 0..2 {
            internet.open("https://page.example/", Load::Open).unwrap();
        }
        let (connections, requests) = connections_and_requests(&internet);
        if connections < requests {
            break;
        }
        assert!(start.elapsed() < LONG, "no connection was used again");
    }
}

#[test]
fn tabs_and_sites_share_no_connection() {
    let internet = Internet::of(
        &[NAME, "other.example", "files.example"],
        |request| match target(request) {
            "/" => page("<p>x"),
            _ => answer("", PNG),
        },
    );
    let open = |address: &str| {
        let before = connections_and_requests(&internet).0;
        let wanted = [("https://files.example/a.png", Picture)];
        let loaded = internet.load_with(address, Load::Open, &wanted).unwrap();
        assert_eq!(loaded.files, [picture(PNG)]);
        connections_and_requests(&internet).0 - before
    };
    assert_eq!(open("https://page.example/"), 2);
    assert_eq!(open("https://page.example/"), 0);
    // The same server of pictures cannot tell that these are the same person.
    assert_eq!(open("https://other.example/"), 2);
    wait_for_ends(&internet, 2);
    assert_eq!(open("https://page.example/"), 2);
    internet.new_tab();
    assert_eq!(open("https://page.example/"), 2);
    // The tab that went away and the site that was left keep none open.
    wait_for_ends(&internet, 6);
    assert_eq!(remembered(&internet), [false; 7]);
}

/// Waits for this in a thread of its own, so that a test can do something meanwhile.
fn meanwhile<T: Send + 'static>(what: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (say, hear) = mpsc::channel();
    thread::spawn(move || say.send(what()));
    hear
}

#[test]
fn a_request_can_be_ended_while_its_answer_is_waited_for() {
    let internet = Internet::answering(&[SERVER], |_| Reply::Stall(Vec::new()));
    let (fetcher, cancel) = (Arc::new(internet.fetcher()), Cancel::default());
    let (same, ending) = (fetcher.clone(), cancel.clone());
    let failed = meanwhile(move || same.fetch(&request(NAME), &ending).err());
    while internet.server.requests().is_empty() {
        thread::sleep(Duration::from_millis(5));
    }
    cancel.cancel();
    assert_eq!(failed.recv_timeout(LONG), Ok(Some(Failure::Ended)));
    // The server learns of it too, while the fetcher goes on.
    wait_for_ends(&internet, 1);
    // One that was ended before it began is never sent.
    let again = fetcher.fetch(&request(NAME), &cancel).err();
    assert_eq!(again, Some(Failure::Ended));
    assert_eq!(connections_and_requests(&internet), (1, 1));
}

#[test]
fn a_request_can_be_ended_while_its_contents_arrive() {
    let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n";
    for rest in [
        "Content-Length: 9\r\n\r\n<p>x",
        "Transfer-Encoding: chunked\r\n\r\n9\r\n<p>x",
        "\r\n<p>x",
    ] {
        let sent = format!("{html}{rest}");
        let internet = Internet::answering(&[SERVER], move |_| Reply::Stall(sent.clone().into()));
        let (fetcher, cancel) = (internet.fetcher(), Cancel::default());
        let (_, mut contents) = fetcher.fetch(&request(NAME), &cancel).unwrap();
        assert_eq!(contents.next_piece(), Ok(Some(&b"<p>x"[..])));
        let failed = meanwhile(move || {
            let failed = contents.next_piece().err();
            (failed, contents.next_piece().err())
        });
        // Most likely it waits by now; if not, it has to end all the same.
        thread::sleep(SHORT / 10);
        cancel.cancel();
        let ended = Some(Failure::Ended);
        assert_eq!(failed.recv_timeout(LONG), Ok((ended, ended)), "{rest:?}");
        wait_for_ends(&internet, 1);
    }
}

#[test]
fn no_other_address_is_contacted_once_a_request_was_ended() {
    // The first of its addresses, where nobody answers, is being tried by then.
    for (ends, expected) in [
        (false, vec!["93.184.215.99:443", "93.184.215.14:443"]),
        (true, vec!["93.184.215.99:443"]),
    ] {
        let internet = Internet::answering(&["93.184.215.99", SERVER], |_| page("x"));
        let (cancel, contacted) = (Cancel::default(), internet.contacted.clone());
        let (ending, here) = (cancel.clone(), internet.server.address);
        let fetcher = Fetcher::for_test_server(TestServer {
            look_up: Box::new(|_| {
                ["93.184.215.99", SERVER]
                    .map(|ip| ip.parse().unwrap())
                    .into()
            }),
            own_addresses: Vec::new(),
            connect_to: Box::new(move |address| {
                contacted.lock().unwrap().push(address);
                if ends {
                    ending.cancel();
                }
                (address.ip().to_string() == SERVER).then_some(here)
            }),
            issuer: internet.issuer.clone(),
        });
        let failed = fetcher.unwrap().fetch(&request(NAME), &cancel).err();
        assert_eq!(failed, ends.then_some(Failure::Ended));
        // Time to go on to the next, if it did.
        thread::sleep(SHORT);
        assert_eq!(internet.contacted(), expected);
    }
}

/// A server that has begun to answer, and neither goes on nor notices that nobody waits.
fn unmoved(_: &str) -> Reply {
    Reply::Drip {
        start: "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 9\r\n\r\n<p>x".into(),
        piece: b"y".into(),
        wait: LONG,
        times: 1,
    }
}

#[test]
fn a_server_cannot_hold_a_request_that_was_ended() {
    let internet = Internet::answering(&[SERVER], unmoved);
    let (fetcher, cancel) = (internet.fetcher(), Cancel::default());
    let (_, mut contents) = fetcher.fetch(&request(NAME), &cancel).unwrap();
    assert_eq!(contents.next_piece(), Ok(Some(&b"<p>x"[..])));
    let failed = meanwhile(move || contents.next_piece().err());
    thread::sleep(SHORT);
    cancel.cancel();
    // Long before it says anything more, or has been silent for too long.
    let failed = failed.recv_timeout(LONG / 6);
    assert_eq!(failed, Ok(Some(Failure::Ended)));
}

/// Its thread would hold memory and a connection, and a page could leave hundreds behind.
#[test]
fn nothing_is_left_of_a_request_that_was_ended() {
    let silent = |_: &str| Reply::Drip {
        start: Vec::new(),
        piece: b"y".into(),
        wait: LONG,
        times: 1,
    };
    let issuer = Issuer::new();
    let server = |reply: fn(&str) -> Reply| {
        Server::start(issuer.issue(NAME, Dates::Now), &[&TLS13, &TLS12], reply)
    };
    // During the handshake, while an answer is waited for and while its contents are.
    let servers = [
        (Server::mute(), false),
        (server(silent), false),
        (server(unmoved), true),
    ];
    for (stage, (server, answers)) in servers.into_iter().enumerate() {
        // Closed once nothing of the fetcher is left, its threads included.
        let (in_use, unused) = mpsc::channel::<()>();
        let in_use = Mutex::new(in_use);
        let internet = Internet::new(server, &issuer, move |_| {
            let _in_use = &in_use;
            vec![SERVER]
        });
        let (fetcher, cancel) = (internet.fetcher(), Cancel::default());
        drop(internet);
        let ending = cancel.clone();
        let ended = meanwhile(move || {
            let answered = fetcher.fetch(&request(NAME), &ending);
            assert_eq!(answered.is_ok(), answers);
            answered.map(|(_, mut contents)| {
                contents.next_piece().unwrap();
                contents.next_piece().map(|_| ())
            })
        });
        thread::sleep(2 * SHORT);
        cancel.cancel();
        let expected = if answers {
            Ok(Err(Failure::Ended))
        } else {
            Err(Failure::Ended)
        };
        assert_eq!(ended.recv_timeout(LONG / 6), Ok(expected), "{stage}");
        let left = unused.recv_timeout(LONG / 6);
        assert_eq!(left, Err(mpsc::RecvTimeoutError::Disconnected), "{stage}");
    }
}

#[test]
fn what_arrived_before_a_request_was_ended_is_not_handed_on_after_it() {
    let internet = Internet::answering(&[SERVER], |_| page("x"));
    let (fetcher, cancel) = (internet.fetcher(), Cancel::default());
    let (_, mut contents) = fetcher.fetch(&request(NAME), &cancel).unwrap();
    cancel.cancel();
    for _ in 0..2 {
        assert_eq!(contents.next_piece(), Err(Failure::Ended));
    }
}

#[test]
fn contents_that_nobody_wants_any_more_end_their_request() {
    let start = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>x";
    let internet = Internet::answering(&[SERVER], move |_| Reply::Stall(start.into()));
    let fetcher = internet.fetcher();
    let cancel = Cancel::default();
    drop(fetcher.fetch(&request(NAME), &cancel).unwrap());
    wait_for_ends(&internet, 1);
    // So does the fetcher when it goes, though these are still wanted.
    let cancel = Cancel::default();
    let wanted = fetcher.fetch(&request(NAME), &cancel).unwrap();
    drop(fetcher);
    wait_for_ends(&internet, 2);
    drop(wanted);
}

#[test]
fn ending_a_request_that_is_over_does_not_harm_the_next() {
    let internet = Internet::answering(&[SERVER], |_| page("x"));
    let (fetcher, cancel) = (internet.fetcher(), Cancel::default());
    let ask = |cancel: &Cancel| fetcher.fetch(&request(NAME), cancel).unwrap().1;
    assert_eq!(whole(ask(&cancel)), b"x");
    // The connection is kept, and used by another by now.
    let next = ask(&Cancel::default());
    cancel.cancel();
    assert_eq!(whole(next), b"x");
    assert_eq!(whole(ask(&Cancel::default())), b"x");
    assert_eq!(connections_and_requests(&internet), (1, 3));
}

#[test]
fn a_name_that_is_found_after_its_request_was_ended_is_not_contacted() {
    let (found, lookup) = mpsc::channel::<()>();
    let (started, begun) = mpsc::channel::<()>();
    let lookup = Mutex::new((lookup, started));
    let issuer = Issuer::new();
    let server = Server::start(issuer.issue(NAME, Dates::Now), &[&TLS13], |_| page("x"));
    let internet = Internet::new(server, &issuer, move |_| {
        let lookup = lookup.lock().unwrap();
        lookup.1.send(()).unwrap();
        let _ = lookup.0.recv();
        vec![SERVER]
    });
    let (fetcher, cancel) = (Arc::new(internet.fetcher()), Cancel::default());
    let (same, ending) = (fetcher.clone(), cancel.clone());
    let failed = meanwhile(move || same.fetch(&request(NAME), &ending).err());
    begun.recv_timeout(LONG).unwrap();
    cancel.cancel();
    assert_eq!(failed.recv_timeout(LONG), Ok(Some(Failure::Ended)));
    found.send(()).unwrap();
    // The same thread would contact it at once, so another request comes long after.
    drop(found);
    whole(fetcher.fetch(&request(NAME), &Cancel::default()).unwrap().1);
    assert_eq!(connections_and_requests(&internet), (1, 1));
}

/// How many requests a server has at once.
#[derive(Default)]
struct AtOnce {
    now: HashMap<String, usize>,
    most_for_one: usize,
    most: usize,
    /// Nobody has to wait any more.
    released: bool,
}

#[test]
fn a_server_sees_two_requests_at_once_and_a_tab_makes_eight() {
    let hosts = ["a", "b", "c", "d", "e", "f"].map(|name| format!("{name}.example"));
    let mut names: Vec<_> = hosts.iter().map(String::as_str).collect();
    names.push(NAME);
    let requests = Arc::new((Mutex::new(AtOnce::default()), Condvar::new()));
    let here = requests.clone();
    let internet = Internet::of(&names, move |request| {
        if target(request) == "/" {
            return page("<p>x");
        }
        let host = parts(request).1.into_iter();
        let host = host.filter(|header| header.starts_with("host: "));
        let host = host.collect::<String>();
        let (at_once, changed) = &*here;
        let mut at_once = at_once.lock().unwrap();
        *at_once.now.entry(host.clone()).or_default() += 1;
        at_once.most_for_one = at_once.most_for_one.max(at_once.now[&host]);
        let all = at_once.now.values().sum();
        at_once.most = at_once.most.max(all);
        if all >= 8 {
            // Time for another, if there were one.
            at_once = changed.wait_timeout(at_once, SHORT).unwrap().0;
            at_once.released = true;
            changed.notify_all();
        }
        let waited = changed.wait_timeout_while(at_once, LONG, |at_once| !at_once.released);
        *waited.unwrap().0.now.get_mut(&host).unwrap() -= 1;
        answer("", PNG)
    });
    let wanted: Vec<_> = names
        .iter()
        .flat_map(|host| (1..=4).map(move |path| format!("https://{host}/{path}")))
        .collect();
    let wanted: Vec<_> = wanted.iter().map(|address| (&**address, Picture)).collect();
    let files = internet.files(&wanted);
    assert!(files.iter().all(|file| *file == picture(PNG)));
    let at_once = requests.0.lock().unwrap();
    assert_eq!((at_once.most_for_one, at_once.most), (2, 8));
}

/// Everything by which a page asks for more than its style sheets and pictures.
const GREEDY: &str = r#"<!DOCTYPE html>
<link rel="icon" href="/icon.png"><link rel="shortcut icon" href="/icon.ico">
<link rel="apple-touch-icon" href="/touch.png"><link rel="mask-icon" href="/mask.svg">
<link rel="manifest" href="/manifest.json">
<link rel="preconnect" href="https://other.example">
<link rel="dns-prefetch" href="//other.example">
<link rel="preload" as="style" href="/preload.css">
<link rel="preload" as="image" href="/preload.png">
<link rel="modulepreload" href="/module.js"><link rel="prefetch" href="/next.html">
<link rel="prerender" href="/next.html"><link rel="alternate stylesheet" href="/other.css">
<meta http-equiv="refresh" content="0; url=/refresh.html">
<link rel="stylesheet" href="/a.css"><script src="/a.js"></script>
<style>@font-face { font-family: x; src: url(/font.woff2) } p { font-family: x }</style>
<p>Text <a href="/next.html" ping="/ping">link</a>
<img src="/a.png" srcset="/large.png 2x" alt="x">
<iframe src="/frame.html"></iframe><embed src="/embed.png"><object data="/object.png"></object>
<video src="/a.mp4" poster="/poster.png"></video><audio src="/a.mp3"></audio>"#;

/// The addresses of the files that our engine wants for this page.
fn named_by(contents: &[u8], style_sheets: Vec<PageFile>) -> Vec<String> {
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/fonts");
    let resources = Resources {
        fonts: Fonts::new(Fonts::NAMES.map(|name| std::fs::read(fonts.join(name)).unwrap())),
        style_sheets,
        images: Vec::new(),
    };
    let page = Page::load(contents, "https://page.example/", resources);
    page.missing_files().to_vec()
}

#[test]
fn a_page_causes_no_request_but_for_its_style_sheets_and_pictures() {
    let internet = Internet::answering(&[SERVER], |request| match target(request) {
        "/" => {
            // Headers can ask for the same.
            let link = "Link: </hint.css>; rel=preload; as=style, <https://other.example>; rel=preconnect\r\n";
            let head = format!(
                "HTTP/1.1 103 Early Hints\r\n{link}\r\nHTTP/1.1 200 OK\r\n{link}\
                 Content-Type: text/html\r\nRefresh: 0; url=/refresh.html\r\n\
                 Set-Cookie: a=b\r\nAccept-CH: Sec-CH-UA-Platform\r\nETag: \"x\"\r\n\
                 Alt-Svc: h3=\":443\"\r\nContent-Length: {}\r\n\r\n",
                GREEDY.len()
            );
            Reply::Together(vec![head.into(), GREEDY.into()])
        }
        "/a.css" => css("@import 'b.css'; p { background: url(b.png) }"),
        "/b.css" => css("p { color: red }"),
        _ => answer("Set-Cookie: c=d\r\n", PNG),
    });
    let start = "https://page.example/";
    let (page, contents) = internet.open(start, Load::Open).unwrap();
    assert_eq!(contents, GREEDY.as_bytes());
    let first = named_by(&contents, Vec::new());
    let expected = ["a.css", "a.png"].map(|file| format!("{start}{file}"));
    assert_eq!(first, expected);
    let style_sheet = PageFile {
        address: expected[0].clone(),
        bytes: b"@import 'b.css'; p { background: url(b.png) }".to_vec(),
    };
    let second = named_by(&contents, vec![style_sheet]);
    assert_eq!(second.len(), 3, "{second:?}");

    let mut wanted = vec![(&*first[0], StyleSheet), (&*first[1], Picture)];
    wanted.push(("/b.css", StyleSheet));
    wanted.push(("/b.png", Picture));
    let asked_before = internet.server.requests().len();
    let loaded = internet.load_with(page.address.as_str(), Load::Open, &wanted);
    assert!(loaded.unwrap().files.iter().all(Result::is_ok));
    let requests = internet.server.requests().split_off(asked_before);
    let mut targets: Vec<_> = requests.iter().map(|request| target(request)).collect();
    targets.sort_unstable();
    assert_eq!(targets, ["/", "/a.css", "/a.png", "/b.css", "/b.png"]);
    // Nor is anybody else looked up, or told what the answers before said.
    assert!(internet.looked_up().iter().all(|name| name == NAME));
    for request in &requests {
        let headers = parts(request).1.into_iter();
        let names: Vec<_> = headers
            .map(|header| header.split(':').next().unwrap())
            .collect();
        let listed = [
            "accept",
            "accept-encoding",
            "accept-language",
            "host",
            "sec-gpc",
            "user-agent",
        ];
        let mut names = names;
        names.sort_unstable();
        assert_eq!(names, listed);
    }
}

#[test]
fn a_page_that_is_left_ends_its_requests_at_the_server() {
    let held = Arc::new(AtomicUsize::new(0));
    let holding = held.clone();
    let names = ["a.example", "b.example", "c.example", "d.example", NAME];
    let internet = Internet::of(&names, move |request| match target(request) {
        "/" | "/next" => page(target(request)),
        _ => {
            holding.fetch_add(1, Ordering::SeqCst);
            Reply::Stall(Vec::new())
        }
    });
    let wanted: Vec<_> = names[..4]
        .iter()
        .flat_map(|host| (1..=3).map(move |path| format!("https://{host}/{path}")))
        .collect();
    let wanted: Vec<_> = wanted.iter().map(|address| (&**address, Picture)).collect();
    // Once as many are held as a tab may have at once.
    let leaves = || (held.load(Ordering::SeqCst) == 8).then_some("https://page.example/next");
    let loaded = internet.load_unless("https://page.example/", Load::Open, &wanted, leaves);
    let loaded = loaded.unwrap();
    assert_eq!((&*loaded.contents, loaded.end), (&b"/next"[..], End::Whole));
    wait_for_ends(&internet, 8);
    // The four that waited are never asked for.
    assert_eq!(held.load(Ordering::SeqCst), 8);
}
