//! Pages of a real site in an own-engine tab, from our own test server in place of the
//! internet: the address typed, the browser's rules, the network process, a page process
//! and the picture in the window.
//!
//! Needs the page program, and the network program with its way to the test server:
//! `cargo build -p rust-browser-page` and
//! `cargo build -p rust-browser-network --features test-server`. CI machines run it with
//! `PAGE_LOCKDOWN=appcontainer`.
use super::*;
use crate::own_engine::OwnEngine;
use page_bridge::windows::{TestServer, tunnel};
use rustls::version::TLS13;
use server::{Dates, Issuer, Reply, Server};
use std::{
    sync::{Condvar, OnceLock},
    time::UNIX_EPOCH,
};
use windows::Win32::{
    Foundation::{CloseHandle, WAIT_TIMEOUT},
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};

#[path = "own_beside.rs"]
mod beside;
#[path = "own_finding.rs"]
mod finding;
#[path = "own_forwards.rs"]
mod forwards;
#[allow(dead_code, reason = "it can do more than this test needs")]
#[path = "../../fetching/tests/server/mod.rs"]
mod server;
#[path = "own_stalls.rs"]
mod stalls;
#[path = "own_ways.rs"]
mod ways;

/// In the page's and its style sheet's own text and nowhere else, so that a copy kept on disk shows.
const MARK: &str = "marmalade-7f3e19";
const BLUE: [u8; 3] = [0x20, 0x60, 0xA0];
const GREEN: [u8; 3] = [0x20, 0x80, 0x40];
const RED: [u8; 3] = [0xC0, 0x30, 0x20];
/// One pixel in that red.
const PICTURE: &[u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90\x77\x53\xde\x00\x00\x00\x0c\x49\x44\x41\x54\x78\xda\x63\x38\x60\xa0\x00\x00\x02\xc4\x01\x11\xf2\x77\xe8\xf2\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

const PAGE: &str = "https://page.example/";

struct Site {
    server: Server,
    way: TestServer,
}

/// Steps capture nothing.
static SITE: OnceLock<Site> = OnceLock::new();
/// Whether the server answers what it holds back.
static OPEN: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

fn hold_back(hold: bool) {
    *OPEN.0.lock().unwrap() = !hold;
    OPEN.1.notify_all();
}

/// Whether the server was asked for this, and how often.
fn asked(line: &str) -> usize {
    let requests = SITE.get().map(|site| site.server.requests());
    let requests = requests.unwrap_or_default().into_iter();
    requests.filter(|request| request.starts_with(line)).count()
}

fn answer(kind: &str, contents: &[u8]) -> Reply {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
        contents.len()
    );
    Reply::Send([head.as_bytes(), contents].concat())
}

fn page(title: &str, sheet: &str, body: &str) -> Reply {
    let html = format!(
        "<!DOCTYPE html><title>{title}</title><link rel=stylesheet href={sheet}><body>{body}<p>{MARK}"
    );
    answer("text/html; charset=utf-8", html.as_bytes())
}

fn pictures(count: usize) -> String {
    (0..count).map(|n| format!("<img src=/{n}.png>")).collect()
}

/// A page of this many bytes.
fn long_page(title: &str, length: usize) -> Reply {
    let start = format!("<!DOCTYPE html><title>{title}</title><p>Some words<!--");
    let spaces = " ".repeat(length - start.len() - 3);
    answer("text/html", (start + &spaces + "-->").as_bytes())
}

fn moved(to: &str) -> Reply {
    let head = format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n");
    Reply::Send(head.into_bytes())
}

const LINK_HEIGHT: f64 = 60.0;

/// The links of the page `/list`, each of this height in CSS pixels. The first is at the top once
/// the page is scrolled as far as this test does.
const LINKS: [&str; 7] = [
    "/story",
    "https://other.example/held-essay",
    // To the other site and from there back to the story.
    "/away",
    "rust-browser:test/start",
    "mailto:someone@page.example",
    "#part",
    "https://localhost/",
];

fn list() -> String {
    let links = LINKS.map(|link| format!("<a href='{link}'>{link}</a>"));
    let above = format!("<div style=height:{SCROLLED}px></div>");
    above + &links.concat() + "<div style=height:4000px></div>"
}

fn start_site() -> Site {
    let issuer = Issuer::new();
    let certificate = issuer.issue_for(&["page.example", "other.example"], Dates::Now);
    let server = Server::start(certificate, &[&TLS13], |request| {
        let target = request.split(' ').nth(1).unwrap_or_default();
        if target.contains("held") {
            let open = OPEN.0.lock().unwrap();
            drop(OPEN.1.wait_timeout_while(open, STALLED, |open| !*open));
        }
        match target {
            "/" => page(
                "Marmalade",
                "/blue.css",
                "<img src=/held.png><img style=left:500px src=http://127.0.0.1/no.png>",
            ),
            "/second" => page("Second", "/blue.css", ""),
            "/never-ready" | "/never-complete" => page("Never", "/blue.css", ""),
            "/held-page" => page("Late", "/blue.css", ""),
            "/broken-off" => page("Broken off", "/blue.css", "<img src=/held-too.png>"),
            // Only half of it ever comes. Its last words are not read before its end.
            "/half" => {
                let html = "<!DOCTYPE html><title>Half</title><style>html{background:#2060a0}</style>\
                    <p>Some words of a long page</p><p>and more of them, and more of them</p>\
                    <style>html{background:#208040}</style>";
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: 9000\r\n\r\n";
                Reply::Stall([head, html].concat().into_bytes())
            }
            "/moved" => moved("https://other.example/new"),
            "/new" => page("Elsewhere", "green.css", ""),
            "/blue.css" => answer(
                "text/css",
                b"/*marmalade-7f3e19*/html{background:#2060a0}img{position:absolute;top:0;left:0;width:99px;height:99px}",
            ),
            "/green.css" => answer("text/css", b"html{background:#208040}"),
            "/list" => page("List", "/kept.css", &list()),
            "/story" => page("Story", "/kept.css", ""),
            "/beside" => page("Beside", "/kept.css", beside::html()),
            "/held-essay" => page("Essay", "green.css", ""),
            "/tall" => page("Tall", "/blue.css", "<div style=height:4000px></div>"),
            "/soon" => page("Soon", "/held-soon.css", ""),
            "/late" => page("Late", "/held-late.css", ""),
            "/never" => page("Never", "/held-never.css", ""),
            "/stopped" => page("Stopped", "/held-stopped.css", ""),
            "/held-soon.css" | "/held-late.css" => answer("text/css", b"html{background:#208040}"),
            // Its text never comes.
            "/nothing" => {
                let html = "<!DOCTYPE html><title>Nothing</title>\
                    <link rel=stylesheet href=/held-nothing.css>\
                    <style>/* The last words are not read before the page's end. */ p{color:red}</style>";
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: 9000\r\n\r\n";
                Reply::Stall([head, html].concat().into_bytes())
            }
            "/find" => finding::answer(),
            _ if target.starts_with("/forward-") => forwards::answer(target),
            "/words" => answer("text/plain", b"Only words"),
            "/to-quince" => moved(REMEMBERED),
            "/quince-4c81d2" => page("Quince 4c81d2", "/blue.css", ""),
            "/gone" => {
                let html = "<!DOCTYPE html><title>Gone</title><style>html{background:#208040}</style>";
                let length = html.len();
                let head = format!("HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nContent-Length: {length}\r\n\r\n");
                Reply::Send([head.as_bytes(), html.as_bytes()].concat())
            }
            "/cut-off" | "/cut-off-early" => {
                let words = if target == "/cut-off" { "<p>Some words" } else { "" };
                let html = format!(
                    "<!DOCTYPE html><title>Cut off</title><link rel=stylesheet href=/no.css>{words}"
                );
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 9000\r\n\r\n";
                Reply::BreakOff([head, &html].concat().into_bytes())
            }
            "/forbidden" => {
                let html = "<!DOCTYPE html><title>Forbidden</title><p>Who are you?";
                let length = html.len();
                let head = format!("HTTP/1.1 403 Forbidden\r\nContent-Type: text/html\r\nContent-Length: {length}\r\n\r\n");
                Reply::Send([&head, html].concat().into_bytes())
            }
            "/no-style" => page("No style", "/no.css", ""),
            "/large-style" => page("Large style", "/large.css", ""),
            "/large.css" => answer("text/css", &vec![b' '; 4 * 1024 * 1024 + 1]),
            "/no-picture" => page("No picture", "/green.css", "<img src=/no.png>"),
            "/no.css" | "/no.png" => Reply::Send(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
            ),
            "/wrong-style" => page("Wrong style", "/words", ""),
            "/largest-style" => page("Largest style", "/largest.css", ""),
            "/largest.css" => answer("text/css", &vec![b' '; 4 * 1024 * 1024]),
            "/most-pictures" => page("Most pictures", "/green.css", &pictures(900)),
            "/many-pictures" => page("Many pictures", "/green.css", &pictures(901)),
            "/longest" => long_page("Longest", 16 * 1024 * 1024),
            "/long" => long_page("Long", 16 * 1024 * 1024 + 1),
            // Its sum and length never come.
            "/cut-packed" => {
                let html = b"<!DOCTYPE html><title>Cut packed</title><p>Some words";
                let length = html.len() as u16;
                let head = b"\x1f\x8b\x08\0\0\0\0\0\0\xff\x01";
                let lengths = [length.to_le_bytes(), (!length).to_le_bytes()].concat();
                let packed = [&head[..], &lengths, html].concat();
                answer("text/html\r\nContent-Encoding: gzip", &packed)
            }
            "/two-styles" => page(
                "Two styles",
                "/no.css",
                "<style>html{background:#2060a0}</style><link rel=stylesheet href=/held-two.css>",
            ),
            "/with-login" => moved("https://name:secret@other.example/new"),
            "/away" => moved("https://other.example/back"),
            "/back" => moved("https://page.example/story"),
            "/kept.css" => {
                let sheet = format!(
                    "body{{margin:0}}a{{display:block;height:{LINK_HEIGHT}px;font-size:30px}}"
                );
                let kind = "text/css\r\nCache-Control: max-age=600";
                answer(kind, sheet.as_bytes())
            }
            _ => answer("image/png", PICTURE),
        }
    });
    let way = TestServer {
        tunnel: tunnel::dig(server.address).unwrap(),
        issuer: issuer.certificate(),
    };
    Site { server, way }
}

/// The selected tab's address, title and the colours at its left and right top, once it
/// has loaded.
fn shown(s: &Session) -> Option<(&str, &str, [u8; 3], [u8; 3])> {
    let tab = s.tabs.active()?;
    let own = tab.content.engine.own()?;
    if own.loading() || tab.content.state.loading || !own.area().is_visible() {
        return None;
    }
    let (left, right) = (
        own.area().shown_pixel(4, 4)?,
        own.area().shown_pixel(300, 4)?,
    );
    Some((&tab.url, &tab.title, left, right))
}

fn own<T>(s: &Session, act: impl Fn(&crate::own_tab::OwnTab) -> T) -> Result<T, String> {
    let tab = s.tabs.active().and_then(|tab| tab.content.engine.own());
    tab.map(act).ok_or_else(|| "No own-engine tab".into())
}

fn page_process(s: &Session) -> Result<usize, String> {
    let number = own(s, |own| own.process_number())?;
    number.map(|n| n as usize).ok_or("No page process".into())
}

/// The number of the network process in Windows, if one runs.
fn network(s: &Session) -> Option<usize> {
    let own_engine = s.own_engine.as_ref()?;
    let id = own_engine.fetching().with_network(|network| {
        let runs = network.is_running();
        runs.then(|| network.id_for_tests())
    });
    id.map(|id| id as usize)
}

/// What the toolbar page says of the selected tab.
const TAB: &str = "(()=>{const t=document.querySelector('.tab.active');return JSON.stringify([!!t.querySelector('.favicon .icon-favicon'),!!t.querySelector('.icon-loading'),document.getElementById('load-progress').getAttribute('aria-hidden')==='false',document.getElementById('address').value])})()";

/// Whether the toolbar shows the globe, this loading state and this address; asks again
/// until it does.
fn toolbar_shows(p: &mut Probe, loading: bool, address: &str) -> Result<bool, String> {
    let expected = serde_json::json!([true, loading, loading, address]);
    let Some(answer) = toolbar_answer(p) else {
        return Ok(false);
    };
    if serde_json::from_str::<serde_json::Value>(&answer).ok() == Some(expected) {
        return Ok(true);
    }
    ask_toolbar(p, TAB)?;
    Ok(false)
}

pub(super) fn expect(what: &str, is: bool) -> Result<(), String> {
    is.then_some(()).ok_or_else(|| what.to_owned())
}

/// Marks: the page process and the network process seen last.
fn steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let site = SITE.get().ok_or("No server")?;
    let go = |p: &mut Probe, to: &str| p.command(el, 0, Command::Navigate(to.into()));
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.next();
        }
        1 => {
            if start_page_shown(p.s()?).is_some() {
                expect(
                    "A test page started the network process",
                    network(p.s()?).is_none(),
                )?;
                p.marks = vec![page_process(p.s()?)?, 0];
                p.next();
            }
        }
        2 | 3 => typed_and_entered(p, 2, PAGE)?,
        // Its picture is held back: everything else is there and shows, and it is still
        // loading.
        4 => {
            let early = own(p.s()?, |own| {
                let area = own.area();
                (area.shown_pixel(4, 4), area.shown_pixel(300, 4))
            })?;
            if asked("GET /held.png ") == 1 && early.1 == Some(BLUE) {
                expect("Something stands for its picture", early.0 == Some(BLUE))?;
                ask_toolbar(p, TAB)?;
                p.next();
            }
        }
        5 => {
            if toolbar_shows(p, true, PAGE)? {
                expect(
                    "It loaded without its picture",
                    own(p.s()?, |own| own.loading())?,
                )?;
                hold_back(false);
                p.next();
            }
        }
        6 => {
            if let Some(page) = shown(p.s()?) {
                if page != (PAGE, "Marmalade", RED, BLUE) {
                    return Err(format!("The page shows {page:?}"));
                }
                let marks = vec![page_process(p.s()?)?, network(p.s()?).ok_or("No network")?];
                expect("A test page's process has a site", marks[0] != p.marks[0])?;
                p.marks = marks;
                ask_toolbar(p, TAB)?;
                p.next();
            }
        }
        // The same site keeps its page process.
        7 => {
            if toolbar_shows(p, false, PAGE)? {
                go(p, "https://page.example/second")?;
                p.next();
            }
        }
        8 => {
            if shown(p.s()?).is_some_and(|page| page.1 == "Second") {
                let same = page_process(p.s()?)? == p.marks[0];
                expect("The same site got another page process", same)?;
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
        }
        9 => {
            if shown(p.s()?).is_some_and(|page| page.1 == "Second") {
                let process = page_process(p.s()?)?;
                expect("Reload kept the page process", process != p.marks[0])?;
                expect("Reload asked for nothing", asked("GET /second ") == 2)?;
                p.marks[0] = process;
                go(p, "https://page.example/moved")?;
                p.next();
            }
        }
        // Another site, reached through a redirect, has one of its own.
        10 => {
            if let Some(page) = shown(p.s()?).filter(|page| page.1 != "Second") {
                if page != ("https://other.example/new", "Elsewhere", GREEN, GREEN) {
                    return Err(format!("The other site shows {page:?}"));
                }
                let process = page_process(p.s()?)?;
                expect("Two sites had one page process", process != p.marks[0])?;
                expect(
                    "The network process changed",
                    network(p.s()?) == Some(p.marks[1]),
                )?;
                p.marks[0] = process;
                hold_back(true);
                // Replaced before it answers, so it leaves nothing in the list.
                go(p, "https://page.example/held-first")?;
                go(p, "https://page.example/held-page")?;
                p.next();
            }
        }
        // Stopped before the site answers, the page before stays in its place.
        11 => {
            if asked("GET /held-page ") == 1 {
                p.command(el, 0, Command::Stop)?;
                let page = shown(p.s()?).ok_or("Stop left nothing")?;
                if page != ("https://other.example/new", "Elsewhere", GREEN, GREEN) {
                    return Err(format!("Stop went back to {page:?}"));
                }
                expect(
                    "Stop ended the page before",
                    page_process(p.s()?)? == p.marks[0],
                )?;
                let state = &p.s()?.tabs.active().ok_or("No tab")?.content.state;
                expect(
                    "Stop left an entry",
                    (state.back, state.forward) == (true, false),
                )?;
                let before = own(p.s()?, |own| own.list_for_tests())?;
                let expected = [
                    "rust-browser:test/start",
                    PAGE,
                    "https://page.example/second",
                    "https://other.example/new",
                ];
                if before != expected {
                    return Err(format!("The list is {before:?}"));
                }
                go(p, "https://page.example/broken-off")?;
                p.next();
            }
        }
        // Stopped after that, the page shows what has arrived.
        12 => {
            if asked("GET /held-too.png ") == 1 {
                // A second press takes nothing away.
                p.command(el, 0, Command::Stop)?;
                p.command(el, 0, Command::Stop)?;
                p.next();
            }
        }
        13 => {
            if let Some(page) = shown(p.s()?) {
                if (page.1, page.3) != ("Broken off", BLUE) || page.2 == RED {
                    return Err(format!("Stopped while it loaded, it shows {page:?}"));
                }
                expect(
                    "Stop ended the network process",
                    network(p.s()?) == Some(p.marks[1]),
                )?;
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
        }
        // The network process ends while a picture is still to come: the page shows what
        // there is, and nothing starts another by itself.
        14 => {
            if asked("GET /held-too.png ") == 2 {
                let own_engine = p.s()?.own_engine.as_ref().ok_or("No own engine")?;
                own_engine
                    .fetching()
                    .with_network(|network| network.kill_for_tests());
                p.next();
            }
        }
        15 => {
            if let Some(page) = shown(p.s()?) {
                if (page.1, page.3) != ("Broken off", BLUE) || page.2 == RED {
                    return Err(format!("Without the network process it shows {page:?}"));
                }
                expect("It started again by itself", network(p.s()?).is_none())?;
                hold_back(false);
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
        }
        16 => {
            if let Some(page) = shown(p.s()?).filter(|page| page.2 == RED) {
                expect("Reload shows another page", page.1 == "Broken off")?;
                let network = network(p.s()?).ok_or("No network process after Reload")?;
                expect("The same network process", network != p.marks[1])?;
                p.marks[1] = network;
                // A second tab on a site shares it, and closing one leaves it to the other.
                p.command(el, 0, Command::NewOwnEngineTab)?;
                go(p, "https://other.example/new")?;
                p.next();
            }
        }
        17 => {
            if shown(p.s()?).is_some_and(|page| page.1 == "Elsewhere") {
                expect("A second one runs", network(p.s()?) == Some(p.marks[1]))?;
                p.command(el, 0, Command::CloseActive)?;
                expect("It ended too early", network(p.s()?) == Some(p.marks[1]))?;
                p.next();
            }
        }
        // Its network process ends without a load under way: both tabs keep their pages.
        18 => {
            if shown(p.s()?).is_some_and(|page| page.1 == "Broken off") {
                p.command(el, 0, Command::NewOwnEngineTab)?;
                go(p, "https://other.example/new")?;
                p.next();
            }
        }
        19 => {
            if shown(p.s()?).is_some_and(|page| page.1 == "Elsewhere") {
                let own_engine = p.s()?.own_engine.as_ref().ok_or("No own engine")?;
                own_engine
                    .fetching()
                    .with_network(|network| network.kill_for_tests());
                p.next();
            }
        }
        20 => {
            if network(p.s()?).is_none() {
                let page = shown(p.s()?).ok_or("The page went with the network process")?;
                expect(
                    "It shows another page",
                    page.1 == "Elsewhere" && page.2 == GREEN,
                )?;
                p.command(el, 0, Command::CloseActive)?;
                p.next();
            }
        }
        // Hidden, it had given up its picture.
        21 => {
            if shown(p.s()?).is_some_and(|page| page.1 == "Broken off" && page.2 == RED) {
                expect("It started again by itself", network(p.s()?).is_none())?;
                go(p, "https://nowhere.test/")?;
                p.next();
            }
        }
        // An address without a page gives the browser's own.
        22 => {
            if own(p.s()?, |own| own.refused())? == Some(Refusal::NameNotFound) {
                let s = p.s()?;
                expect(
                    "No refusal page",
                    s.effective_panel() == Some(Panel::Instead),
                )?;
                expect("A page process stayed", page_process(s).is_err())?;
                expect("It runs for no site", network(s).is_none())?;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        23 => {
            if shown(p.s()?).is_some_and(|page| page.1 == "Broken off") {
                p.marks[0] = page_process(p.s()?)?;
                expect("Back needs it again", network(p.s()?).is_some())?;
                go(p, &test_pages::address(test_pages::START))?;
                p.next();
            }
        }
        24 => {
            let process = page_process(p.s()?);
            if start_page_shown(p.s()?).is_some() {
                let process = process?;
                expect("A test page is in a site's process", process != p.marks[0])?;
                expect("It outlived the last site", network(p.s()?).is_none())?;
                expect("The computer itself was asked", asked("GET /no.png ") == 0)?;
                go(p, PAGE)?;
                p.next();
            }
        }
        // Closing the last tab with a site ends it at once.
        25 => {
            let runs = network(p.s()?).is_some();
            if shown(p.s()?).is_some_and(|page| page.1 == "Marmalade") {
                expect("A site without the network process", runs)?;
                go(p, "https://page.example/half")?;
                p.next();
            }
        }
        // Left for a page that never answers, a page that was still loading is what had
        // arrived of it.
        26 => {
            let half = own(p.s()?, |own| own.area().shown_pixel(4, 4))?;
            if asked("GET /half ") == 1 && half == Some(BLUE) {
                let title = &p.s()?.tabs.active().ok_or("No tab")?.title;
                if title == "Half" {
                    hold_back(true);
                    go(p, "https://page.example/held-last")?;
                    p.next();
                }
            }
        }
        27 => {
            if asked("GET /held-last ") == 1 {
                p.command(el, 0, Command::Stop)?;
                p.next();
            }
        }
        28 => {
            let page = shown(p.s()?);
            if page.is_some_and(|page| page.1 == "Half" && page.2 == GREEN) {
                p.command(el, 0, Command::CloseActive)?;
                expect("It outlived the last tab", network(p.s()?).is_none())?;
                p.log.push("own engine: pages from the test server".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let answer = toolbar_answer(p);
        let requests = site.server.requests();
        let lines: Vec<_> = requests.iter().filter_map(|r| r.lines().next()).collect();
        let phase = p.phase;
        let s = p.s()?;
        let network = s
            .own_engine
            .as_ref()
            .and_then(|own| own.fetching().stopped());
        return Err(format!(
            "Phase {} did not finish: {:?}, refused {:?}, stopped {:?}, network {network:?}, {answer:?}, asked {lines:?}",
            phase,
            shown(s),
            own(s, |own| own.refused()),
            own(s, |own| own.stopped()),
        ));
    }
    Ok(())
}

const LIST: &str = "https://page.example/list";
/// How far the list is scrolled in this test: one press of the Down key.
const SCROLLED: f32 = 40.0;

/// Presses and releases the main button on this link of the scrolled list.
fn click_link(s: &Session, link: &str) -> Result<(), String> {
    let number = LINKS.iter().position(|other| *other == link);
    click_row(s, number.ok_or("No such link")?)
}

/// The same for the link that is this many of [`LINK_HEIGHT`] below the top of the page area.
fn click_row(s: &Session, number: usize) -> Result<(), String> {
    let scale = s.window.scale_factor();
    let y = (number as f64 + 0.5) * LINK_HEIGHT * scale;
    let point = LPARAM((y as isize) << 16 | (20.0 * scale) as isize);
    own(s, |own| {
        for (message, held) in [(WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
            // SAFETY: sends a message to this thread's own window.
            unsafe { SendMessageW(own.area().hwnd(), message, Some(WPARAM(held)), Some(point)) };
        }
    })
}

const TALL: &str = "https://page.example/tall";
const WHITE: [u8; 3] = [0xFF; 3];

/// Whether a process with this number in Windows still runs.
fn runs(id: usize) -> bool {
    // SAFETY: only looks at the process, by a handle closed right after.
    unsafe {
        let access = PROCESS_SYNCHRONIZE;
        let Ok(process) = OpenProcess(access, false, id as u32) else {
            return false;
        };
        let runs = WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
        let _ = CloseHandle(process);
        runs
    }
}

/// The page processes of the page opened last and of the one before it, 0 for none.
fn processes(s: &Session) -> Result<[usize; 2], String> {
    let ids = own(s, |own| own.process_ids())?;
    Ok(ids.map(|id| id.unwrap_or(0) as usize))
}

/// Presses a key, by its number in Windows: 0x26 is Up, 0x28 Down.
fn press(s: &Session, key: usize) -> Result<(), String> {
    own(s, |own| {
        let (key, none) = (Some(WPARAM(key)), Some(LPARAM(0)));
        // SAFETY: sends a message to this thread's own window.
        unsafe { SendMessageW(own.area().hwnd(), WM_KEYDOWN, key, none) };
    })
}

/// Whether the tab still shows the tall page while it opens this one, and then with all that
/// has to hold meanwhile.
fn stays(s: &Session, address: &str) -> Result<bool, String> {
    let (stays, hung, loading, seen) = own(s, |own| {
        let seen = own.area().shown_pixel(4, 4);
        (own.shows_before(), own.hung(), own.loading(), seen)
    })?;
    expect("It counts as hung", !hung)?;
    if stays {
        if seen != Some(BLUE) {
            return Err(format!("The page before {address} shows {seen:?}"));
        }
        expect("Nothing loads", loading)?;
        let tab = s.tabs.active().ok_or("No tab")?;
        if (tab.url.as_str(), tab.title.as_str()) != (address, "Tall") {
            return Err(format!("It goes by {}, {}", tab.url, tab.title));
        }
    }
    Ok(stays)
}

/// Whether the tall page is the tab's again, in the page process that it had.
fn is_back(s: &Session, process: usize) -> Result<bool, String> {
    let Some(page) = shown(s) else {
        return Ok(false);
    };
    if page != (TALL, "Tall", BLUE, BLUE) || processes(s)? != [process, 0] {
        return Err(format!("It went back to {page:?}, {:?}", processes(s)?));
    }
    let list = own(s, |own| own.list_for_tests())?;
    let has_entry = list.last().is_some_and(|last| last.ends_with("/nothing"));
    expect("It left an entry", !has_entry)?;
    Ok(true)
}

/// The page before stays until the next one shows, on the same site and on another, for
/// style sheets that come soon, late or never; and Stop, a move and closing the tab meanwhile.
/// Marks: the tall page's process, whether it was seen to stay, and the other process.
fn before_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let site = SITE.get().ok_or("No server")?;
    let go = |p: &mut Probe, to: &str| {
        p.marks[1..].fill(0);
        p.command(el, 0, Command::Navigate(to.into()))
    };
    let title = |s: &Session| shown(s).map(|page| page.1.to_owned());
    let pixel = |s: &Session| own(s, |own| own.area().shown_pixel(4, 4));
    const NOTHING: &str = "https://other.example/nothing";
    let tall = p.marks.first().copied().unwrap_or_default();
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.marks = vec![0; 3];
            p.next();
        }
        1 => {
            if start_page_shown(p.s()?).is_some() {
                go(p, TALL)?;
                p.next();
            }
        }
        // Under 3 seconds: the other site's page shows with its style sheet at once.
        2 => {
            if title(p.s()?).as_deref() == Some("Tall") {
                p.marks[0] = processes(p.s()?)?[0];
                hold_back(true);
                go(p, "https://other.example/soon")?;
                p.next();
            }
        }
        3 => {
            let s = p.s()?;
            if stays(s, "https://other.example/soon")? {
                let [new, before] = processes(s)?;
                expect("The page before has no process", before == p.marks[0])?;
                expect("It has no process of its own", new != 0 && new != before)?;
                p.marks[1] = 1;
                if asked("GET /held-soon.css ") == 1 {
                    hold_back(false);
                }
            } else if pixel(p.s()?)? == Some(WHITE) {
                // Unless this computer was busy for that long.
                let in_time = p.at.elapsed() < Duration::from_millis(2500);
                expect("It showed without its styles", !in_time)?;
            } else if pixel(p.s()?)? == Some(GREEN) {
                expect("It never stayed", p.marks[1] == 1)?;
                expect("The old process is kept", processes(p.s()?)?[1] == 0)?;
                p.next();
            }
        }
        4 => {
            if !runs(p.marks[0]) && title(p.s()?).as_deref() == Some("Soon") {
                // Quicker than any of these pages shows, it is still that page's.
                for command in [
                    Command::Back,
                    Command::Back,
                    Command::Forward,
                    Command::Stop,
                ] {
                    p.command(el, 0, command)?;
                }
                let address = own(p.s()?, |own| own.address())?;
                if address != "https://other.example/soon" || pixel(p.s()?)? != Some(GREEN) {
                    return Err(format!(
                        "After Back, Back, Forward and Stop it is {address}"
                    ));
                }
                hold_back(true);
                go(p, TALL)?;
                p.next();
            }
        }
        // Over 3 seconds: it shows without, and changes when it comes.
        5 | 8 => {
            if title(p.s()?).as_deref() == Some("Tall") {
                p.marks[0] = processes(p.s()?)?[0];
                hold_back(true);
                let name = if p.phase == 5 { "late" } else { "never" };
                go(p, &format!("https://page.example/{name}"))?;
                p.next();
            }
        }
        6 | 9 => {
            let name = if p.phase == 6 { "late" } else { "never" };
            let took = p.at.elapsed();
            let s = p.s()?;
            let is_there = own(s, |own| own.shows_before())?;
            if is_there && stays(s, &format!("https://page.example/{name}"))? {
                expect("Another process", processes(s)? == [p.marks[0], 0])?;
                p.marks[1] = 1;
            } else if asked(&format!("GET /held-{name}.css ")) == 1 && pixel(p.s()?)? == Some(WHITE)
            {
                expect("It never stayed", p.marks[1] == 1)?;
                expect("It showed too early", took > Duration::from_millis(2500))?;
                expect("It no longer loads", own(p.s()?, |own| own.loading())?)?;
                if p.phase == 6 {
                    hold_back(false);
                }
                p.next();
            }
        }
        7 => {
            if title(p.s()?).as_deref() == Some("Late") {
                let seen = pixel(p.s()?)?;
                expect("It came without its late styles", seen == Some(GREEN))?;
                go(p, TALL)?;
                p.next();
            }
        }
        // Never: it goes on loading without counting as hung, until it is stopped.
        10 => {
            let (loading, hung) = own(p.s()?, |own| (own.loading(), own.hung()))?;
            expect("It gave up or hung", loading && !hung)?;
            if p.at.elapsed() > Duration::from_secs(6) {
                p.command(el, 0, Command::Stop)?;
                p.next();
            }
        }
        11 => {
            if title(p.s()?).as_deref() == Some("Never") {
                expect("It shows no more", pixel(p.s()?)? == Some(WHITE))?;
                go(p, TALL)?;
                p.next();
            }
        }
        12 => {
            if title(p.s()?).as_deref() == Some("Tall") {
                p.marks[0] = processes(p.s()?)?[0];
                go(p, "https://page.example/nothing")?;
                p.next();
            }
        }
        // Stopped without text, on the same site and on another, the page before stays, and
        // what was pressed meanwhile did not reach it.
        13 | 15 => {
            let same_site = p.phase == 13;
            let address = if same_site {
                "https://page.example/nothing"
            } else {
                NOTHING
            };
            let count = if same_site { 1 } else { 2 };
            let is_asked = asked("GET /held-nothing.css ") == count;
            let s = p.s()?;
            let is_there = own(s, |own| own.shows_before())?;
            if is_asked && is_there && stays(s, address)? {
                press(s, 0x28)?;
                p.marks[2] = processes(s)?[0];
                p.next();
                p.phase += if same_site { 0 } else { 100 };
            }
        }
        14 | 116 => {
            // The key was seen before it is stopped.
            if p.marks[1] == 0 {
                p.marks[1] = 1;
                p.command(el, 0, Command::Stop)?;
                p.command(el, 0, Command::Stop)?;
            } else if is_back(p.s()?, tall)? {
                let scroll = own(p.s()?, |own| own.scroll())?;
                expect("It took a key", scroll == 0.0)?;
                if p.phase == 14 {
                    go(p, NOTHING)?;
                    p.phase = 15;
                    p.at = Instant::now();
                } else if !runs(p.marks[2]) {
                    // It takes keys again.
                    press(p.s()?, 0x28)?;
                    p.phase = 16;
                    p.at = Instant::now();
                }
            }
        }
        16 => {
            if own(p.s()?, |own| own.scroll())? == SCROLLED {
                go(p, "https://other.example/stopped")?;
                p.next();
            }
        }
        // Stopped with text, it shows that at once.
        17 => {
            let is_asked = asked("GET /held-stopped.css ") == 1;
            let s = p.s()?;
            let is_there = own(s, |own| own.shows_before())?;
            if is_asked && is_there && stays(s, "https://other.example/stopped")? {
                p.command(el, 0, Command::Stop)?;
                p.next();
            }
        }
        18 => {
            if title(p.s()?).as_deref() == Some("Stopped") {
                expect("It shows no more", pixel(p.s()?)? == Some(WHITE))?;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        19 => {
            if title(p.s()?).as_deref() == Some("Tall") {
                let scroll = own(p.s()?, |own| own.scroll())?;
                expect("Back is not where it was", scroll == SCROLLED)?;
                p.marks[0] = processes(p.s()?)?[0];
                go(p, NOTHING)?;
                p.next();
            }
        }
        // A move meanwhile is one from the page before.
        20 => {
            let s = p.s()?;
            if own(s, |own| own.shows_before())? && stays(s, NOTHING)? {
                let other = processes(s)?[0];
                go(p, "https://page.example/held-next")?;
                expect("It kept both", processes(p.s()?)? == [p.marks[0], 0])?;
                expect("It is gone", pixel(p.s()?)? == Some(BLUE))?;
                p.marks[2] = other;
                p.next();
            }
        }
        21 => {
            if asked("GET /held-next ") == 1 && !runs(p.marks[2]) {
                p.command(el, 0, Command::Stop)?;
                expect("Stop left it", is_back(p.s()?, tall)?)?;
                go(p, NOTHING)?;
                p.next();
                p.phase = 200;
            }
        }
        // Zoomed meanwhile, it is still the page before, now larger. If the new page's process
        // crashes, both end.
        200 => {
            let s = p.s()?;
            if own(s, |own| own.shows_before())? && stays(s, NOTHING)? {
                p.marks[2] = processes(s)?[0];
                p.command(el, 0, Command::ZoomIn)?;
                p.next();
            }
        }
        201 => {
            expect("It no longer stays", stays(p.s()?, NOTHING)?)?;
            // Long enough for the new picture to come.
            if p.at.elapsed() > Duration::from_millis(300) {
                own(p.s()?, |own| own.crash_for_tests())?;
                p.next();
            }
        }
        202 => {
            let s = p.s()?;
            let stopped = own(s, |own| (own.stopped(), own.address(), own.shows_before()))?;
            if stopped == (Some(crate::own_tab::Cause::Crashed), NOTHING.into(), false)
                && !runs(p.marks[0])
                && !runs(p.marks[2])
            {
                p.command(el, 0, Command::ResetZoom)?;
                go(p, TALL)?;
                p.next();
            }
        }
        203 => {
            if title(p.s()?).as_deref() == Some("Tall") {
                p.marks[0] = processes(p.s()?)?[0];
                go(p, NOTHING)?;
                p.next();
            }
        }
        // If the new page's process hangs, Stop does not wait for it.
        204 => {
            let s = p.s()?;
            if own(s, |own| own.shows_before())? && stays(s, NOTHING)? {
                own(s, |own| own.suspend_for_tests(true))?;
                p.next();
            }
        }
        205 => {
            if own(p.s()?, |own| own.hung())? {
                p.command(el, 0, Command::Stop)?;
                expect("Stop left it", is_back(p.s()?, tall)?)?;
                expect("It hangs", !own(p.s()?, |own| own.hung())?)?;
                go(p, NOTHING)?;
                p.phase = 22;
                p.at = Instant::now();
            }
        }
        // Another tab in front changes nothing, and closing the tab ends both processes.
        22 => {
            let s = p.s()?;
            if own(s, |own| own.shows_before())? && stays(s, NOTHING)? {
                p.marks[2] = processes(s)?[0];
                p.command(el, 0, Command::NewOwnEngineTab)?;
                p.next();
            }
        }
        23 => {
            if start_page_shown(p.s()?).is_some() {
                expect("It ended", runs(p.marks[0]) && runs(p.marks[2]))?;
                p.command(el, 0, Command::CloseActive)?;
                expect("It no longer stays", stays(p.s()?, NOTHING)?)?;
                p.command(el, 0, Command::CloseActive)?;
                p.next();
            }
        }
        24 if !runs(p.marks[0]) && !runs(p.marks[2]) => {
            expect("The network process runs", network(p.s()?).is_none())?;
            hold_back(false);
            p.log.push("own engine: the page before".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let phase = p.phase;
        let marks = p.marks.clone();
        let s = p.s()?;
        return Err(format!(
            "Phase {phase} did not finish: {:?}, {:?}, marks {marks:?}, refused {:?}, stopped {:?}",
            shown(s),
            own(s, |own| (
                own.process_ids(),
                own.shows_before(),
                own.loading()
            )),
            own(s, |own| own.refused()),
            own(s, |own| own.stopped()),
        ));
    }
    Ok(())
}

/// Whether the list is shown again, exactly as it was when it was left. The marks: the
/// page process seen last, then what the page looked like.
fn list_is_back(p: &mut Probe) -> Result<bool, String> {
    let before = p.marks[1..].to_vec();
    let s = p.s()?;
    if shown(s).is_none_or(|page| page.1 != "List") {
        return Ok(false);
    }
    let Some((_, scroll, rows)) = own_page_rows(s) else {
        return Ok(false);
    };
    if scroll != SCROLLED || rows != before {
        return Err(format!(
            "The list came back at {scroll}, or looks different"
        ));
    }
    Ok(true)
}

/// The first row of the page area with a part of a letter near its left edge.
fn first_letter(s: &Session) -> Result<usize, String> {
    let row = own(s, |own| {
        let is_letter = |y: &u32| {
            let mut pixels = (4..40).map(|x| own.area().shown_pixel(x, *y));
            pixels.any(|pixel| pixel.is_some_and(|pixel| pixel != WHITE))
        };
        (0..300).find(is_letter)
    })?;
    Ok(row.ok_or("No letter")? as usize)
}

/// Links within a site, to another and through one, Back, Forward and Reload, each with
/// the page process it needs, and links that a website may not have.
fn link_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let site = SITE.get().ok_or("No server")?;
    let has_loaded = |s: &Session, title: &str| shown(s).is_some_and(|page| page.1 == title);
    let ways = |s: &Session| {
        let tab = s.tabs.active();
        tab.map(|tab| (tab.content.state.back, tab.content.state.forward))
    };
    let phase = p.phase;
    match phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.next();
        }
        1 => {
            if start_page_shown(p.s()?).is_some() {
                p.command(el, 0, Command::Navigate(LIST.into()))?;
                p.next();
            }
        }
        2 => {
            let s = p.s()?;
            if has_loaded(s, "List")
                && let Some((own, _, rows)) = own_page_rows(s)
            {
                // SAFETY: sends a message to this thread's own window.
                unsafe {
                    SendMessageW(
                        own.area().hwnd(),
                        WM_KEYDOWN,
                        Some(WPARAM(0x28)),
                        Some(LPARAM(0)),
                    )
                };
                p.marks = rows;
                p.next();
            }
        }
        3 => {
            let top = p.marks.clone();
            let s = p.s()?;
            let scrolled = own_page_rows(s).filter(|(_, scroll, _)| *scroll == SCROLLED);
            if let Some((_, _, rows)) = scrolled.filter(|(.., rows)| *rows != top) {
                let mut marks = vec![page_process(s)?];
                marks.extend(rows);
                click_link(s, "/story")?;
                p.marks = marks;
                p.next();
            }
        }
        // Within the site: the same page process, and the style sheet is still there.
        4 => {
            if has_loaded(p.s()?, "Story") {
                let process = page_process(p.s()?)?;
                expect("A link changed the page process", process == p.marks[0])?;
                expect(
                    "The story is not at its top",
                    own(p.s()?, |own| own.scroll())? == 0.0,
                )?;
                expect("The ways are wrong", ways(p.s()?) == Some((true, false)))?;
                expect(
                    "Its style sheet was asked for",
                    asked("GET /kept.css ") == 1,
                )?;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        5 => {
            if list_is_back(p)? {
                let process = page_process(p.s()?)?;
                expect("Back changed the page process", process == p.marks[0])?;
                expect("Back did not ask again", asked("GET /list ") == 2)?;
                expect("The ways are wrong", ways(p.s()?) == Some((true, true)))?;
                p.command(el, 0, Command::Forward)?;
                p.next();
            }
        }
        6 => {
            if has_loaded(p.s()?, "Story") {
                let process = page_process(p.s()?)?;
                expect("Forward changed the page process", process == p.marks[0])?;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        7 => {
            if list_is_back(p)? {
                click_link(p.s()?, "https://other.example/held-essay")?;
                ask_toolbar(p, TAB)?;
                p.next();
            }
        }
        // Until the other site answers, the page that led there goes by its own address.
        8 => {
            if asked("GET /held-essay ") == 1 && p.at.elapsed() > Duration::from_millis(500) {
                expect("Nothing loads", own(p.s()?, |own| own.loading())?)?;
                let url = p.s()?.tabs.active().map(|tab| tab.url.clone());
                if url.as_deref() != Some(LIST) {
                    return Err(format!("The page before goes by {url:?}"));
                }
                if toolbar_shows(p, true, LIST)? {
                    // And moves go from there: after it comes the story.
                    expect("The ways are wrong", ways(p.s()?) == Some((true, true)))?;
                    let letter = first_letter(p.s()?)?;
                    p.marks.push(letter);
                    press(p.s()?, 0x28)?;
                    p.next();
                    p.phase = 100;
                }
            }
        }
        // It still takes keys, and is drawn for them.
        100 | 101 => {
            let scroll = own(p.s()?, |own| own.scroll())?;
            let is_moved = Some(&first_letter(p.s()?)?) != p.marks.last();
            if phase == 100 && scroll == 2.0 * SCROLLED && is_moved {
                press(p.s()?, 0x26)?;
                p.next();
            } else if phase == 101 && scroll == SCROLLED && !is_moved {
                p.marks.pop();
                p.command(el, 0, Command::Forward)?;
                p.next();
                p.phase = 9;
            }
        }
        9 => {
            if has_loaded(p.s()?, "Story") {
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        10 => {
            if list_is_back(p)? {
                let process = page_process(p.s()?)?;
                expect("A link not waited for ended it", process == p.marks[0])?;
                click_link(p.s()?, "https://other.example/held-essay")?;
                p.next();
                p.phase = 110;
            }
        }
        // A part of the page still shown is gone to at once, and the other site forgotten.
        110 => {
            if asked("GET /held-essay ") == 2 {
                expect("Nothing loads", own(p.s()?, |own| own.loading())?)?;
                click_link(p.s()?, "#part")?;
                p.next();
            }
        }
        111 => {
            let url = p.s()?.tabs.active().map(|tab| tab.url.clone());
            let is_there = url.is_some_and(|url| url == format!("{LIST}#part"));
            if is_there && own(p.s()?, |own| own.scroll())? == SCROLLED {
                let s = p.s()?;
                expect("The other site still loads", !own(s, |own| own.loading())?)?;
                expect("The ways are wrong", ways(s) == Some((true, false)))?;
                let process = page_process(s)?;
                expect("The part got another process", process == p.marks[0])?;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        112 => {
            if list_is_back(p)? {
                click_link(p.s()?, "https://other.example/held-essay")?;
                hold_back(false);
                p.next();
                p.phase = 11;
            }
        }
        11 => {
            if has_loaded(p.s()?, "Essay") {
                let process = page_process(p.s()?)?;
                expect("Two sites had one page process", process != p.marks[0])?;
                p.marks[0] = process;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        12 => {
            if list_is_back(p)? {
                let process = page_process(p.s()?)?;
                expect("Back left it in the other site's", process != p.marks[0])?;
                // The story asked again too: files go as soon as another site is asked for.
                expect("Files outlived the site", asked("GET /kept.css ") == 3)?;
                p.marks[0] = process;
                p.command(el, 0, Command::Forward)?;
                p.next();
            }
        }
        13 => {
            if has_loaded(p.s()?, "Essay") {
                let process = page_process(p.s()?)?;
                expect("Forward left it in the other site's", process != p.marks[0])?;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        14 => {
            if list_is_back(p)? {
                p.marks[0] = page_process(p.s()?)?;
                click_link(p.s()?, "/away")?;
                p.next();
            }
        }
        // Only where it ends decides.
        15 => {
            if has_loaded(p.s()?, "Story") {
                let process = page_process(p.s()?)?;
                expect("Its own site got another process", process == p.marks[0])?;
                expect("It did not go through the other", asked("GET /back ") == 1)?;
                let url = p.s()?.tabs.active().map(|tab| tab.url.clone());
                expect(
                    "It has the address of the link",
                    url.as_deref() == Some("https://page.example/story"),
                )?;
                expect("Something was reloaded", reloads(site) == 0)?;
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
        }
        16 => {
            if has_loaded(p.s()?, "Story") {
                let process = page_process(p.s()?)?;
                expect("Reload kept the page process", process != p.marks[0])?;
                expect("Reload is not one to the site", reloads(site) == 2)?;
                p.marks[0] = process;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        // None of these leads anywhere, and a notice says so.
        17 => {
            if list_is_back(p)? {
                let process = page_process(p.s()?)?;
                expect("Back changed the page process", process == p.marks[0])?;
                click_link(p.s()?, "rust-browser:test/start")?;
                p.next();
            }
        }
        18 | 19 => {
            let (refused, next) = [
                (own_place::NO_SUCH_LINKS, "mailto:someone@page.example"),
                (own_place::NO_SUCH_LINKS, "#part"),
            ][phase as usize - 18];
            if p.s()?.notice == refused {
                // Not what it looks like: the notice's bar is taking room from the page.
                expect("It led somewhere", has_loaded(p.s()?, "List"))?;
                expect(
                    "The page moved",
                    own(p.s()?, |own| own.scroll())? == SCROLLED,
                )?;
                let process = page_process(p.s()?)?;
                expect("It changed the page process", process == p.marks[0])?;
                p.command(el, 0, Command::DismissNotice)?;
                click_link(p.s()?, next)?;
                p.next();
            }
        }
        // The page has no such part, so it stays where it is, one step further in the list.
        20 => {
            let list = own(p.s()?, |own| own.list_for_tests())?;
            let is_there = list
                .last()
                .is_some_and(|last| *last == format!("{LIST}#part"));
            if is_there && own(p.s()?, |own| own.scroll())? == SCROLLED {
                let s = p.s()?;
                expect("The part was loaded", has_loaded(s, "List"))?;
                expect("The part gave a notice", s.notice.is_empty())?;
                let process = page_process(s)?;
                expect("The part got another process", process == p.marks[0])?;
                click_link(p.s()?, "https://localhost/")?;
                p.next();
            }
        }
        21 | 23 => {
            if own(p.s()?, |own| own.refused())? == Some(Refusal::NotPublic) {
                let s = p.s()?;
                expect(
                    "No refusal page",
                    s.effective_panel() == Some(Panel::Instead),
                )?;
                expect("A page process stayed", page_process(s).is_err())?;
                expect("The ways are wrong", ways(s) == Some((true, false)))?;
                let list = own(s, |own| own.list_for_tests())?;
                let part = format!("{LIST}#part");
                if list != ["rust-browser:test/start", LIST, &part, "https://localhost/"] {
                    return Err(format!("The list is {list:?}"));
                }
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        22 => {
            if list_is_back(p)? {
                p.command(el, 0, Command::Forward)?;
                p.next();
            }
        }
        // Test pages are in the same list.
        24 => {
            if list_is_back(p)? {
                p.marks[0] = page_process(p.s()?)?;
                p.command(el, 0, Command::Back)?;
                p.next();
                p.phase = 120;
            }
        }
        // From the part to the page as it was before.
        120 => {
            let url = p.s()?.tabs.active().map(|tab| tab.url.clone());
            if url.as_deref() == Some(LIST) && list_is_back(p)? {
                let process = page_process(p.s()?)?;
                expect("Back loaded the page again", process == p.marks[0])?;
                p.command(el, 0, Command::Back)?;
                p.next();
                p.phase = 25;
            }
        }
        25 => {
            if start_page_shown(p.s()?).is_some() {
                let process = page_process(p.s()?)?;
                expect("A test page is in a site's process", process != p.marks[0])?;
                p.command(el, 0, Command::Forward)?;
                p.next();
            }
        }
        26 if list_is_back(p)? => {
            expect("Something else was reloaded", reloads(site) == 2)?;
            expect("Another tab opened", p.s()?.tabs.items.len() == 2)?;
            p.log.push("own engine: links across sites".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let s = p.s()?;
        return Err(format!(
            "Phase {phase} did not finish: {:?}, at {:?}, refused {:?}, notice {:?}",
            shown(s),
            own(s, |own| own.scroll()),
            own(s, |own| own.refused()),
            s.notice,
        ));
    }
    Ok(())
}

/// How many requests came from Reload.
fn reloads(site: &Site) -> usize {
    let requests = site.server.requests().into_iter();
    let is_reload = |request: &String| request.to_lowercase().contains("cache-control: no-cache");
    requests.filter(is_reload).count()
}

/// Has the browser take itself for a public build made this many days ago.
fn built_days_ago(s: &Session, days: u64) -> Result<(), String> {
    let now = UNIX_EPOCH.elapsed().map_err(|e| e.to_string())?.as_secs();
    let own_engine = s.own_engine.as_ref().ok_or("No own engine")?;
    own_engine.change_sites(|sites| sites.built = Some(now - days * 24 * 60 * 60));
    Ok(())
}

/// A public build's last days, its end, and a Windows on which no website opens. The
/// mark is how many requests the server had before.
fn expiry_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    const NOTICE: &str = "This version stops opening websites in the own engine in 10 days. Install a newer version of Rust Browser.";
    const SECOND: &str = "https://page.example/second";
    let site = SITE.get().ok_or("No server")?;
    let go = |p: &mut Probe, to: &str| p.command(el, 0, Command::Navigate(to.into()));
    let loaded = |s: &Session, title: &str| shown(s).is_some_and(|page| page.1 == title);
    let start = test_pages::address(test_pages::START);
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            built_days_ago(p.s()?, 45)?;
            p.command(el, 0, Command::NewOwnEngineTab)?;
            go(p, PAGE)?;
            p.next();
        }
        // Two weeks and a day before the end there is nothing to say.
        1 => {
            if loaded(p.s()?, "Marmalade") && notice_bar_shows(p, "")? {
                built_days_ago(p.s()?, 50)?;
                go(p, SECOND)?;
                p.next();
            }
        }
        2 => {
            if loaded(p.s()?, "Second") && notice_bar_shows(p, NOTICE)? {
                ask_toolbar(p, "document.getElementById('notice-row').dataset.kind")?;
                p.next();
            }
        }
        3 => {
            if let Some(kind) = toolbar_answer(p) {
                expect("The notice looks like a problem", kind == "info")?;
                go(p, &start)?;
                p.next();
            }
        }
        // Test pages have no end.
        4 => {
            if start_page_shown(p.s()?).is_some() && notice_bar_shows(p, "")? {
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        5 => {
            if loaded(p.s()?, "Second") && notice_bar_shows(p, NOTICE)? {
                p.command(el, 0, Command::DismissNotice)?;
                go(p, PAGE)?;
                p.next();
            }
        }
        // Put away once, it stays away also from the next page and tab.
        6 => {
            if loaded(p.s()?, "Marmalade") && notice_bar_shows(p, "")? {
                p.command(el, 0, Command::NewOwnEngineTab)?;
                go(p, SECOND)?;
                p.next();
            }
        }
        7 => {
            if loaded(p.s()?, "Second") && notice_bar_shows(p, "")? {
                p.command(el, 0, Command::CloseActive)?;
                built_days_ago(p.s()?, 60)?;
                p.next();
            }
        }
        // The page that is open stays; opening it again does not work any more.
        8 => {
            if loaded(p.s()?, "Marmalade") {
                p.marks = vec![site.server.requests().len()];
                p.command(el, 0, Command::Reload)?;
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        9 => {
            // The address field had the keyboard, and Reload leaves it there.
            if refusal_page_reads(p, Refusal::Expired, PAGE, "address", 0)? {
                expect("It runs for no site", network(p.s()?).is_none())?;
                // The same with a clock that is a day behind the build.
                let own_engine = p.s()?.own_engine.as_ref().ok_or("No own engine")?;
                own_engine.change_sites(|sites| {
                    sites.built = sites.built.map(|built| built + 61 * 24 * 60 * 60);
                });
                p.command(el, 0, Command::Reload)?;
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        10 => {
            if refusal_page_reads(p, Refusal::ClockBeforeBuild, PAGE, "address", 0)? {
                go(p, &start)?;
                p.next();
            }
        }
        11 => {
            if start_page_shown(p.s()?).is_some() {
                let own_engine = p.s()?.own_engine.as_ref().ok_or("No own engine")?;
                own_engine.change_sites(|sites| {
                    sites.built = None;
                    sites.windows_build = Some(19_045);
                });
                p.next();
            }
        }
        12 | 13 => typed_and_entered(p, 12, SECOND)?,
        14 => {
            if refusal_page_reads(p, Refusal::OldWindows, SECOND, "instead-title", 0)? {
                expect("It runs for no site", network(p.s()?).is_none())?;
                let requests = site.server.requests().len();
                expect("The site was asked", requests == p.marks[0])?;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        15 => {
            let is_back = start_page_shown(p.s()?).is_some();
            if is_back {
                p.log.push("own engine: a public build's end".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let (phase, answer) = (p.phase, toolbar_answer(p));
        let s = p.s()?;
        return Err(format!(
            "Phase {phase} did not finish: {:?}, refused {:?}, {answer:?}",
            shown(s),
            own(s, |own| own.refused()),
        ));
    }
    Ok(())
}

/// A server without encryption, to which every address leads.
fn without_encryption() -> Result<TestServer, String> {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        for mut visitor in listener.incoming().flatten() {
            let _ = visitor.read(&mut [0; 1024]);
            let _ = visitor.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        }
    });
    Ok(TestServer {
        tunnel: tunnel::dig(address).map_err(|e| e.to_string())?,
        issuer: SITE.get().ok_or("No server")?.way.issuer.clone(),
    })
}

/// One refusal page of each set of buttons, and a site's stopped page. The marks: how
/// many requests the server had, and how many tabs there were.
fn refusal_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    const WORDS: &str = "https://page.example/words";
    const NOWHERE: &str = "https://nowhere.test/";
    const UNNAMED: &str = "https://unnamed.example/";
    const PLAIN: &str = "http://plain.example/";
    const FORWARDS: &str = "https://page.example/with-login";
    const SECOND: &str = "https://page.example/second";
    let site = SITE.get().ok_or("No server")?;
    let go = |p: &mut Probe, to: &str| {
        p.command(el, 0, Command::Navigate(to.into()))?;
        ask_toolbar(p, INSTEAD_PAGE)
    };
    let refused = |p: &mut Probe, why: Refusal, address: &str| {
        Ok::<_, String>(
            refusal_page_reads(p, why, address, "instead-title", 0)?
                && recorded(p.s()?, why.code()),
        )
    };
    let long = format!("https://page.example/{}", "long".repeat(1500));
    let phase = p.phase;
    match phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
            go(p, WORDS)?;
            p.next();
        }
        1 => {
            if refused(p, Refusal::OtherText, WORDS)? {
                go(p, NOWHERE)?;
                p.next();
            }
        }
        2 => {
            if refused(p, Refusal::NameNotFound, NOWHERE)? {
                go(p, UNNAMED)?;
                p.next();
            }
        }
        // Nothing leads past a bad certificate, not even the command of the button that
        // is not there.
        3 => {
            if refused(p, Refusal::CertificateWrongName, UNNAMED)? {
                let tabs = p.s()?.tabs.items.len();
                p.command(el, 0, Command::OpenInSystemEngine)?;
                expect(
                    "The system engine opened it",
                    p.s()?.tabs.items.len() == tabs,
                )?;
                go(p, FORWARDS)?;
                p.next();
            }
        }
        // What the site forwarded to is told, without the password.
        4 => {
            if refused(p, Refusal::Login, FORWARDS)? {
                ask_toolbar(p, "document.getElementById('instead-forwarded').innerText")?;
                p.next();
            }
        }
        5 => {
            if let Some(text) = toolbar_answer(p) {
                if text != "It forwarded to https://other.example/new" {
                    return Err(format!("The page says {text:?}"));
                }
                // A proxy that was set since the last page keeps the next from opening.
                p.marks = vec![site.server.requests().len()];
                let own_engine = p.s()?.own_engine.as_ref().ok_or("No own engine")?;
                own_engine.use_proxy(|| own_place::Proxy::Set);
                go(p, SECOND)?;
                p.next();
            }
        }
        6 => {
            if refused(p, Refusal::Proxy, SECOND)? {
                let requests = site.server.requests().len();
                expect("The site was asked past the proxy", requests == p.marks[0])?;
                expect("It runs for no site", network(p.s()?).is_none())?;
                let own_engine = p.s()?.own_engine.as_ref().ok_or("No own engine")?;
                own_engine.use_proxy(|| own_place::Proxy::None);
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
        }
        // Tried again without one, it opens. Then its page process crashes.
        7 => {
            if shown(p.s()?).is_some_and(|page| page.1 == "Second") {
                own(p.s()?, |own| own.crash_for_tests())?;
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        8 => {
            let page = own_place::InsteadPage {
                title: "This page stopped",
                reason: crate::own_tab::Cause::Crashed.sentence(),
                hint: "Try again starts it in a new page process.",
                ways: &[
                    own_place::WayOn::TryAgain,
                    own_place::WayOn::OpenInSystemEngine,
                ],
            };
            if instead_page_reads(p, &page, SECOND, "instead-title")? {
                // From here every address leads to a server without encryption.
                let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
                own_engine.use_test_server(without_encryption()?);
                p.s()?.own_engine = Some(own_engine);
                p.command(el, 0, Command::NewOwnEngineTab)?;
                go(p, PLAIN)?;
                p.next();
            }
        }
        9 => {
            if refused(p, Refusal::NoHttps, PLAIN)? {
                // Without a memory limit that holds, no website opens at all.
                let own_engine = p.s()?.own_engine.as_ref().ok_or("No own engine")?;
                own_engine.simulate_older_windows();
                go(p, SECOND)?;
                p.next();
            }
        }
        10 if refused(p, Refusal::MemoryUnread, SECOND)? => {
            expect("It runs for no site", network(p.s()?).is_none())?;
            go(p, &long.replace("//", "//name:secret@"))?;
            p.next();
        }
        // However long the address is, the button is in view.
        11 if refused(p, Refusal::Login, &long)? => {
            p.log.push("own engine: refusal pages".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let (phase, answer) = (p.phase, toolbar_answer(p));
        let s = p.s()?;
        return Err(format!(
            "Phase {phase} did not finish: {:?}, refused {:?}, {answer:?}",
            shown(s),
            own(s, |own| own.refused()),
        ));
    }
    Ok(())
}

/// What the notice bar says, and its button if it shows.
const NOTICE: &str = "(()=>{const b=document.getElementById('notice-way');return JSON.stringify([document.getElementById('notice').textContent,b.hidden?'':b.textContent])})()";

/// Every cause for a notice about a page of which something is missing: the page, its title,
/// the notice and its button. Those just within a limit have none.
const MISSING: [(&str, &str, &str, &str); 12] = [
    (
        "https://page.example/forbidden",
        "Forbidden",
        "This site refused the request (403). It may not accept the own engine.",
        "Open in system engine",
    ),
    (
        "https://page.example/no-style",
        "No style",
        "Some of this page's styles could not be loaded.",
        "Try again",
    ),
    ("https://page.example/no-picture", "No picture", "", ""),
    (
        "https://page.example/wrong-style",
        "Wrong style",
        "Some of this page's styles could not be loaded.",
        "Try again",
    ),
    (
        "https://page.example/largest-style",
        "Largest style",
        "",
        "",
    ),
    (
        "https://page.example/large-style",
        "Large style",
        "Some of this page's styles could not be loaded.",
        "Open in system engine",
    ),
    (
        "https://page.example/most-pictures",
        "Most pictures",
        "",
        "",
    ),
    (
        "https://page.example/many-pictures",
        "Many pictures",
        "This page has more files than the own engine loads. Some pictures or styles are missing.",
        "Open in system engine",
    ),
    ("https://page.example/longest", "Longest", "", ""),
    (
        "https://page.example/long",
        "Long",
        "This page is too large for the own engine. Only its beginning is shown.",
        "Open in system engine",
    ),
    (
        "https://page.example/cut-packed",
        "Cut packed",
        "The connection broke off, so this page is incomplete.",
        "Try again",
    ),
    // A style sheet at its top is missing too.
    (
        "https://page.example/cut-off",
        "Cut off",
        "The connection broke off, so this page is incomplete.",
        "Try again",
    ),
];

/// Whether the selected tab shows this page, loaded, with this notice and button; asks again
/// until it does.
fn notice_reads(p: &mut Probe, title: &str, text: &str, way: &str) -> Result<bool, String> {
    let Some(answer) = toolbar_answer(p) else {
        return Ok(false);
    };
    let is_shown = shown(p.s()?).is_some_and(|page| page.1 == title);
    let expected = serde_json::json!([text, way]);
    if is_shown && serde_json::from_str::<serde_json::Value>(&answer).ok() == Some(expected) {
        return Ok(true);
    }
    ask_toolbar(p, NOTICE)?;
    Ok(false)
}

/// The mark: how many of the pages were seen.
fn missing_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    const HALF: &str = "https://page.example/half";
    const EARLY: &str = "https://page.example/cut-off-early";
    const PRESS: &str = "(()=>{document.getElementById('notice-way').click();return '[]'})()";
    let site = SITE.get().ok_or("No server")?;
    let go = |p: &mut Probe, to: &str| {
        p.command(el, 0, Command::Navigate(to.into()))?;
        ask_toolbar(p, NOTICE)
    };
    let (forbidden, cut_off) = (MISSING[0], MISSING[MISSING.len() - 1]);
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
            go(p, forbidden.0)?;
            p.marks = vec![0];
            p.next();
        }
        1 => {
            let (_, title, text, way) = MISSING[p.marks[0]];
            if notice_reads(p, title, text, way)? {
                p.marks[0] += 1;
                match MISSING.get(p.marks[0]) {
                    Some(next) => {
                        go(p, next.0)?;
                        p.at = Instant::now();
                    }
                    None => {
                        ask_toolbar(p, PRESS)?;
                        p.next();
                    }
                }
            }
        }
        // Try again asks the site for the page again.
        2 => {
            if asked("GET /cut-off ") == 2 && notice_reads(p, cut_off.1, cut_off.2, cut_off.3)? {
                go(p, HALF)?;
                p.next();
            }
        }
        // What the person stopped is no news.
        3 => {
            if own(p.s()?, |own| own.area().shown_pixel(4, 4))? == Some(BLUE) {
                p.command(el, 0, Command::Stop)?;
                ask_toolbar(p, NOTICE)?;
                p.next();
            }
        }
        4 => {
            if notice_reads(p, "Half", "", "")? {
                go(p, EARLY)?;
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        // Nothing readable arrived.
        5 => {
            if refusal_page_reads(p, Refusal::BrokeOff, EARLY, "instead-title", 0)? {
                expect(
                    "The refusal was not recorded",
                    recorded(p.s()?, Refusal::BrokeOff.code()),
                )?;
                hold_back(true);
                go(p, "https://page.example/two-styles")?;
                p.next();
            }
        }
        // What a page lacks is known once it is over, here because the person went on.
        6 => {
            let shows = own(p.s()?, |own| own.area().shown_pixel(4, 4))? == Some(BLUE);
            if shows && asked("GET /held-two.css ") == 1 {
                go(p, "https://page.example/held-page")?;
                p.next();
            }
        }
        7 => {
            if asked("GET /held-page ") == 1 {
                p.command(el, 0, Command::Stop)?;
                ask_toolbar(p, NOTICE)?;
                p.next();
            }
        }
        8 => {
            let (_, _, styles, way) = MISSING[1];
            if notice_reads(p, "Two styles", styles, way)? {
                hold_back(false);
                go(p, forbidden.0)?;
                p.next();
            }
        }
        9 => {
            if notice_reads(p, forbidden.1, forbidden.2, forbidden.3)? {
                p.marks = vec![p.s()?.tabs.items.len()];
                ask_toolbar(p, PRESS)?;
                p.next();
            }
        }
        10 => {
            let before = p.marks[0];
            let tabs = &p.s()?.tabs;
            let tab = tabs.active().ok_or("No tab")?;
            if tabs.items.len() == before + 1 {
                expect(
                    "The own engine opened it",
                    tab.content.engine.own().is_none(),
                )?;
                expect("Another page opened", tab.url == forbidden.0)?;
                p.log.push("own engine: what is missing from a page".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let (phase, marks, answer) = (p.phase, p.marks.clone(), toolbar_answer(p));
        let s = p.s()?;
        return Err(format!(
            "Phase {phase} {marks:?} did not finish: {:?}, refused {:?}, {answer:?}",
            shown(s),
            own(s, |own| own.refused()),
        ));
    }
    Ok(())
}

/// An address that is remembered. Its last part is in its page's title too.
const REMEMBERED: &str = "https://page.example/quince-4c81d2";
const REMEMBERED_MARK: &str = "4c81d2";

/// Whether the selected tab shows this in the own engine and has loaded.
fn is_shown(s: &Session, address: &str, title: &str) -> bool {
    shown(s).is_some_and(|page| (page.0, page.1) == (address, title))
}

/// The titles and addresses in the browser history, the oldest first.
fn history(s: &Session) -> Vec<(String, String)> {
    let visits = s.library_data.history.iter().rev();
    visits
        .map(|visit| (visit.title.clone(), visit.url.clone()))
        .collect()
}

/// Mark: the requests for the remembered page when it was copied.
fn remembered_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let site = SITE.get().ok_or("No server")?;
    let go = |p: &mut Probe, to: &str| p.command(el, 0, Command::Navigate(to.into()));
    let visits = || asked("GET /quince-4c81d2 ");
    let refused = |s: &Session| own(s, |own| own.refused());
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let mut own_engine = OwnEngine::new(p.s()?.network_wake())?;
            own_engine.use_test_server(site.way.clone());
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
            go(p, "https://page.example/second")?;
            p.next();
        }
        1 => {
            if is_shown(p.s()?, "https://page.example/second", "Second") {
                go(p, "https://page.example/to-quince")?;
                p.next();
            }
        }
        2 => {
            if is_shown(p.s()?, REMEMBERED, "Quince 4c81d2") {
                go(p, "https://page.example/gone")?;
                p.next();
            }
        }
        // The site's error page, and then an address that gives a refusal page.
        3 => {
            if is_shown(p.s()?, "https://page.example/gone", "Gone") {
                go(p, "https://page.example/words")?;
                p.next();
            }
        }
        4 => {
            if refused(p.s()?)? == Some(Refusal::OtherText) {
                p.marks = vec![visits()];
                p.command(el, 0, Command::NewOwnEngineTab)?;
                go(p, REMEMBERED)?;
                p.next();
            }
        }
        // A copy, and the same tab closed and reopened, are asked for again.
        5 => {
            if is_shown(p.s()?, REMEMBERED, "Quince 4c81d2") {
                let id = p.s()?.tabs.active().ok_or("No tab")?.id;
                p.command(el, 0, Command::DuplicateTab(id))?;
                expect("The copy has no tab", p.s()?.tabs.items.len() == 4)?;
                p.next();
            }
        }
        6 => {
            if is_shown(p.s()?, REMEMBERED, "Quince 4c81d2") {
                expect("The copy was not asked for", visits() == p.marks[0] + 2)?;
                p.command(el, 0, Command::CloseActive)?;
                expect("It is still open", p.s()?.tabs.items.len() == 3)?;
                p.command(el, 0, Command::ReopenClosedTab)?;
                expect("It did not reopen", p.s()?.tabs.items.len() == 4)?;
                p.next();
            }
        }
        7 => {
            if is_shown(p.s()?, REMEMBERED, "Quince 4c81d2") {
                expect("Reopening asked for nothing", visits() == p.marks[0] + 3)?;
                p.command(el, 0, Command::CloseActive)?;
                p.s()?
                    .library_action(Action::Refresh)
                    .map_err(|e| e.to_string())?;
                p.next();
            }
        }
        8 => {
            let visited = history(p.s()?);
            if !visited.is_empty() {
                let expected = [
                    ("Second".into(), "https://page.example/second".into()),
                    ("Quince 4c81d2".into(), REMEMBERED.into()),
                ];
                // Visits of one address within 30 seconds are one.
                let mut unique = visited.clone();
                unique.dedup();
                if unique != expected {
                    return Err(format!("The history has {visited:?}"));
                }
                p.log
                    .push("own engine: visits, copy and reopened tab".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    gave_up(p)
}

/// The same profile started again. `kept`: both tabs are back in the own engine and asked for
/// again. `dropped`: the switch is off, so neither is, and everything is cleared.
/// `alone`: the page program is missing, and the browser starts without the own engine.
fn remembered_restart_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let stage = std::env::var("RUST_BROWSER_OWN_ENGINE_STAGE").unwrap_or_default();
    let kept = stage == "kept";
    if stage == "alone" {
        let windows = &p.s()?.windows;
        let tabs: Vec<_> = windows.iter().map(urls).collect();
        let notices: Vec<_> = windows.iter().map(|w| w.notice.as_str()).collect();
        let said = notices.iter().all(|notice| notice.contains("is missing"));
        let selected = windows[0].tabs.active_index();
        if tabs != [vec![navigation::HOME; 2], vec![navigation::HOME]] || !said || selected != 1 {
            return Err(format!("{tabs:?}, tab {selected}, says {notices:?}"));
        }
        // A closed own-engine tab stays for later and is not in the way of the one before.
        let own = KeptTab::Own(Place::typed(REMEMBERED)?);
        let page = "http://127.0.0.1:9/";
        p.s()?.windows[0].closed.push(KeptTab::System(page.into()));
        p.s()?.windows[0].closed.push(own.clone());
        let window = p.s()?.windows[0].window.id();
        p.command(el, 0, Command::ReopenClosedTab)?;
        let s = p.s()?;
        expect("Not the main window", s.window.id() == window)?;
        let url = s.tabs.active().map(|tab| tab.url.as_str());
        expect("The tab before did not reopen", url == Some(page))?;
        expect("The own-engine tab was lost", s.closed.pop() == Some(own))?;
        p.command(el, 0, Command::CloseActive)?;
        p.log.push("own engine: started without it".into());
        p.done = true;
        el.exit();
        return Ok(());
    }
    let own_tabs = |s: &Session| -> Vec<TabId> {
        let tabs = s.tabs.items.iter();
        let own = tabs.filter(|tab| tab.content.engine.own().is_some());
        own.map(|tab| tab.id).collect()
    };
    match (p.phase, kept) {
        (0, true) => {
            let tabs = own_tabs(p.s()?);
            expect("Not both tabs came back", tabs.len() == 2)?;
            p.command(el, 0, Command::SelectTab(tabs[1]))?;
            p.next();
        }
        (1, true) => {
            if is_shown(p.s()?, REMEMBERED, "Quince 4c81d2") {
                let tabs = own_tabs(p.s()?);
                p.command(el, 0, Command::SelectTab(tabs[0]))?;
                p.next();
            }
        }
        (2, true) => {
            if own(p.s()?, |own| own.refused())? == Some(Refusal::OtherText) {
                expect("It was not asked for again", asked("GET /words ") == 1)?;
                p.command(el, 0, Command::SetOwnEngine(false))?;
                p.log.push("own engine: addresses restored".into());
                p.done = true;
                el.exit();
            }
        }
        (0, false) => {
            let s = p.s()?;
            expect("A tab came back", own_tabs(s).is_empty())?;
            expect("Not only the new tab is left", s.tabs.items.len() == 1)?;
            expect("The server was asked", asked("") == 0)?;
            s.library_action(Action::Refresh)
                .map_err(|e| e.to_string())?;
            p.next();
        }
        (1, false) => {
            if !history(p.s()?).is_empty() {
                let request = ClearRequest {
                    history: true,
                    session: true,
                    confirmed: true,
                    ..ClearRequest::default()
                };
                p.command(el, 0, Command::ClearData(request))?;
                p.next();
            }
        }
        (2, false) if p.s()?.clearing.is_none() => {
            expect("The history is still there", history(p.s()?).is_empty())?;
            let line = "own engine: addresses dropped and cleared";
            p.log.push(line.into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    gave_up(p)
}

fn gave_up(p: &mut Probe) -> Result<(), String> {
    if p.phase == 0 || p.at.elapsed() <= STALLED {
        return Ok(());
    }
    let phase = p.phase;
    let s = p.s()?;
    Err(format!(
        "Phase {phase} did not finish: {:?}, refused {:?}, history {:?}",
        shown(s),
        own(s, |own| own.refused()),
        history(s),
    ))
}

#[test]
#[ignore = "Started by native_own_engine_remembers_only_history_and_session"]
fn remembered_restart_child() {
    let root = std::env::var_os("RUST_BROWSER_OWN_ENGINE_ROOT").expect("run by its test");
    let site = SITE.get_or_init(start_site);
    let _ = crate::own_engine::TEST_SERVER.set(site.way.clone());
    run_in(PathBuf::from(root), remembered_restart_steps);
}

/// The names of the files in the profile that hold the remembered address or title.
fn remembering(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    with_mark(root, REMEMBERED_MARK, &mut found);
    let names = found.iter().map(|path| path.strip_prefix(root).unwrap());
    let mut names: Vec<_> = names.map(|name| name.display().to_string()).collect();
    names.sort();
    names
}

#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server; starts three more test processes"]
fn native_own_engine_remembers_only_history_and_session() {
    SITE.get_or_init(start_site);
    hold_back(false);
    let (root, _) = run("own-engine-remembered", remembered_steps, |_, _| {});
    let saved = storage::load(&root.join("session.json")).unwrap();
    let refused = "https://page.example/words";
    assert_eq!(
        saved.own_addresses,
        [None, Some(refused.into()), Some(REMEMBERED.into())]
    );
    // What earlier versions open in their place.
    assert_eq!(saved.tabs, [navigation::HOME; 3]);
    let both = ["library.sqlite", "session.json"];
    assert_eq!(remembering(&root), both);
    // Where the page program is missing, each such tab gives way to a new-tab page with its
    // pin, in every window, and the session is still saved with the addresses.
    let alone = root.with_extension("alone");
    let program = alone.join("bin").join("browser-test.exe");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    let own = KeptTab::Own(Place::typed(REMEMBERED).unwrap());
    let mut main = storage::WindowSnapshot {
        active: 1,
        pinned: vec![true, true],
        ..Default::default()
    };
    main.push(&own);
    main.push(&KeptTab::System(navigation::HOME.into()));
    let mut other = storage::WindowSnapshot::default();
    other.push(&own);
    let session = Snapshot::new(saved.settings.clone(), main, vec![other]);
    let file = alone.join("session.json");
    storage::save(&file, &session).unwrap();
    let child = "own_sites::remembered_restart_child";
    start_child(&program, &alone, child, "alone");
    let left = storage::load(&file).unwrap();
    assert_eq!(left.pinned, [true, true]);
    let address = Some(REMEMBERED.to_string());
    assert_eq!(left.own_addresses, [address.clone(), None]);
    assert_eq!(left.other_windows[0].own_addresses, [address]);
    let _ = std::fs::remove_dir_all(alone);

    restart_own_engine(&root, child, "kept");
    assert_eq!(remembering(&root), both);
    restart_own_engine(&root, child, "dropped");
    assert_eq!(remembering(&root), [] as [&str; 0]);
    let mut found = Vec::new();
    with_mark(&root, MARK, &mut found);
    assert_eq!(found, [] as [PathBuf; 0], "the page was kept on disk");
    let _ = std::fs::remove_dir_all(root);
}

/// Reads a file that WebView2's processes may still hold for a moment after the browser
/// closed; `None` if they removed it.
fn read_released(path: &Path) -> Option<Vec<u8>> {
    let since = Instant::now();
    loop {
        match std::fs::read(path) {
            Ok(bytes) => return Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            Err(error) if since.elapsed() > STALLED => {
                panic!("{} cannot be searched: {error}", path.display())
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// The files under `folder` that have `mark` in them.
fn with_mark(folder: &Path, mark: &str, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            with_mark(&path, mark, found);
        } else if path.extension().is_some_and(|kind| kind == "exe") {
            // A copy of one of our programs, which is large.
        } else if let Some(bytes) = read_released(&path) {
            let has = |mark: &[u8]| bytes.windows(mark.len()).any(|part| part == mark);
            let wide: Vec<u8> = mark.encode_utf16().flat_map(u16::to_le_bytes).collect();
            if has(mark.as_bytes()) || has(&wide) {
                found.push(path);
            }
        }
    }
}

#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_stops_opening_websites_when_a_public_build_is_old() {
    SITE.get_or_init(start_site);
    hold_back(false);
    let (root, _) = run("own-engine-expiry", expiry_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_says_why_a_website_does_not_open() {
    SITE.get_or_init(start_site);
    let (root, _) = run("own-engine-refusals", refusal_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_says_what_is_missing_from_a_page() {
    SITE.get_or_init(start_site);
    let (root, _) = run("own-engine-missing", missing_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_follows_links_across_sites() {
    SITE.get_or_init(start_site);
    let (root, _) = run("own-engine-site-links", link_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_opens_a_page_from_the_test_server() {
    SITE.get_or_init(start_site);
    let (root, _) = run("own-engine-sites", steps, |_, _| {});
    // The profile, and where the two processes run from and would have a folder.
    let mut found = Vec::new();
    with_mark(&root, MARK, &mut found);
    let packages = std::env::var_os("LOCALAPPDATA").map(|data| Path::new(&data).join("Packages"));
    for (folder, start) in [
        (std::env::temp_dir(), "rust-browser-page-"),
        (std::env::temp_dir(), "rust-browser-network-"),
        (packages.unwrap(), "RustBrowser."),
    ] {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            if entry.file_name().to_string_lossy().starts_with(start) {
                with_mark(&entry.path(), MARK, &mut found);
            }
        }
    }
    assert_eq!(found, [] as [PathBuf; 0], "the page was kept on disk");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires Windows/WebView2, the page program and the network program with test-server"]
fn native_own_engine_keeps_the_page_before_until_the_next_shows() {
    SITE.get_or_init(start_site);
    hold_back(false);
    let (root, _) = run("own-engine-page-before", before_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}
