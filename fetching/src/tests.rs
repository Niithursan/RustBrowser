//! An ordinary build, which is what people get, knows no exception for the test
//! server. These only run in one: `cargo test -p fetching`, without the feature, and
//! with `--release` for exactly what people get.

#[path = "../tests/server/mod.rs"]
#[expect(dead_code, reason = "the tests of the seam use the rest")]
mod server;

use crate::connect::{Tls, encryption_failure};
use crate::{Cancel, Fetcher};
use request_rules::{CertificateProblem, Failure, Request};
use rustls::ClientConnection;
use rustls::pki_types::ServerName;
use rustls::version::{TLS12, TLS13};
use server::{Dates, Issuer, Reply, Seen, Server};
use std::net::TcpStream;

fn test_server() -> Server {
    let certificate = Issuer::new().issue_with_own("localhost", Dates::Now);
    Server::start(certificate, &[&TLS13, &TLS12], |_| Reply::Send(Vec::new()))
}

#[test]
fn this_computer_is_never_contacted() {
    let fetcher = Fetcher::new().unwrap();
    // `localhost` is looked up by this computer's own list of names.
    for host in ["localhost", "127.0.0.1", "[::1]", "[::ffff:127.0.0.1]"] {
        let request = Request {
            host: host.to_owned(),
            target: "/".to_owned(),
            headers: Vec::new(),
            new_connection: false,
        };
        let answer = fetcher.fetch(&request, &Cancel::default());
        // Judged before a connection is tried, which would be `NoConnection`.
        assert_eq!(answer.err(), Some(Failure::NotPublic), "{host}");
    }
}

/// Even if it could be reached, it would not be believed.
#[test]
fn the_test_servers_certificate_is_refused() {
    let server = test_server();
    let config = Tls::new().unwrap().config;
    let name = ServerName::try_from("localhost").unwrap();
    let mut tls = ClientConnection::new(config, name).unwrap();
    let mut connection = TcpStream::connect(server.address).unwrap();
    let error = tls.complete_io(&mut connection).unwrap_err();
    let expected = Failure::Certificate(CertificateProblem::UnknownIssuer);
    assert_eq!(encryption_failure(&error), expected);
    assert!(!server.seen().contains(&Seen::Encrypted(false)));
}
