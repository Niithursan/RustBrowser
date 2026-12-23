//! The real network program in its lockdown, with our own test server on this computer in
//! place of the internet. The way there is only in builds with the feature `test-server`;
//! `processes.rs` shows that any other refuses it.
#![cfg(windows)]

mod common;
#[allow(dead_code, reason = "it can do more than this test needs")]
#[path = "../../fetching/tests/server/mod.rs"]
mod server;

use common::{Browser, launcher};
use page_bridge::windows::{TestServer, tunnel};
use request_rules::Failure;
use rustls::version::TLS13;
use server::{Dates, Issuer, Reply, Server};

#[test]
fn it_fetches_from_the_test_server_in_its_lockdown() {
    let issuer = Issuer::new();
    let certificate = issuer.issue("page.example", Dates::Now);
    let contents: Vec<u8> = (0..3_000_000_u32).map(|n| (n % 251) as u8).collect();
    let sent = contents.clone();
    let server = Server::start(certificate, &[&TLS13], move |_| {
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", sent.len());
        Reply::Send([head.as_bytes(), &sent].concat())
    });
    let mut launcher = launcher();
    launcher.use_test_server(TestServer {
        tunnel: tunnel::dig(server.address).unwrap(),
        issuer: issuer.certificate(),
    });
    let mut browser = Browser::new(launcher);
    // Several at once, over connections of their own.
    let asked = ["/a", "/b", "/c"].map(|target| browser.ask("page.example", target));
    for asked in asked {
        let answer = browser.answer(asked).map(|answer| answer.status);
        assert_eq!(answer, Ok(200), "the server saw {:?}", server.seen());
        assert!(browser.contents(asked).unwrap() == contents);
    }
    let other = browser.ask("elsewhere.test", "/");
    assert_eq!(browser.failure(other), Failure::NameNotFound);
    let wrong = browser.ask("other.example", "/");
    assert!(matches!(browser.failure(wrong), Failure::Certificate(_)));
}
