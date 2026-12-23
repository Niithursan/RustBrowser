//! An ordinary build, which is what people get, knows no exception for the test
//! server. These only run in one: `cargo test -p fetching`, without the feature, and
//! with `--release` for exactly what people get.

#[path = "../tests/server/mod.rs"]
#[expect(dead_code, reason = "the tests of the seam use the rest")]
mod server;

use crate::connect::{Tls, encryption_failure, own_addresses};
use crate::tcp::Tcp;
use crate::{Cancel, Fetcher, certificate_file};
use request_rules::{CertificateProblem, Failure, Request};
use rustls::ClientConnection;
use rustls::pki_types::ServerName;
use rustls::version::{TLS12, TLS13};
use server::{Dates, Issuer, Reply, Seen, Server};
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::time::Duration;
use ureq::Error;
use ureq::config::Config;
use ureq::unversioned::transport::{NextTimeout, Transport};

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

/// Windows could not say anything about it, so it may be a bad one.
#[test]
fn a_certificate_that_could_not_be_checked_is_not_accepted_as_good() {
    let failed = rustls::Error::General("failed to call native verifier".to_owned());
    let expected = Failure::Certificate(CertificateProblem::Other);
    let error = std::io::Error::new(std::io::ErrorKind::InvalidData, failed);
    assert_eq!(encryption_failure(&error), expected);
    // Nothing about a certificate is wrong here.
    let error = rustls::Error::HandshakeNotComplete;
    let error = std::io::Error::new(std::io::ErrorKind::InvalidData, error);
    assert_eq!(encryption_failure(&error), Failure::Encryption);
}

/// Such as one whose certificate was checked for too long.
#[test]
fn nothing_is_sent_or_read_once_the_time_is_up() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let limit = |after: Duration| NextTimeout {
        after: after.into(),
        reason: ureq::Timeout::Global,
        per_read: None,
        per_write: None,
    };
    let (long, over) = (limit(Duration::from_secs(30)), limit(Duration::ZERO));
    let address = listener.local_addr().unwrap();
    let mut connection = Tcp::connect(address, long, &Config::default()).unwrap();
    let mut server = listener.accept().unwrap().0;
    server.write_all(b"hello").unwrap();

    let mut say = |text: &[u8], limit| {
        connection.buffers().output()[..text.len()].copy_from_slice(text);
        connection.transmit_output(text.len(), limit)
    };
    assert!(matches!(say(b"late", over), Err(Error::Timeout(_))));
    say(b"good", long).unwrap();
    assert!(matches!(
        connection.await_input(over),
        Err(Error::Timeout(_))
    ));
    assert!(connection.await_input(long).unwrap());
    let mut heard = [0; 4];
    server.read_exact(&mut heard).unwrap();
    assert_eq!(&heard, b"good");
}

/// Whatever they are, also public ones: nothing listens there that would refuse.
#[test]
fn no_address_of_this_computer_is_contacted() {
    let fetcher = Fetcher::new().unwrap();
    for own in own_addresses().unwrap() {
        let host = match own {
            IpAddr::V4(own) => own.to_string(),
            IpAddr::V6(own) => format!("[{own}]"),
        };
        let request = Request {
            host: host.clone(),
            target: "/".to_owned(),
            headers: Vec::new(),
            new_connection: false,
        };
        let answer = fetcher.fetch(&request, &Cancel::default());
        assert_eq!(answer.err(), Some(Failure::NotPublic));
    }
}

#[test]
fn a_certificate_leads_to_nothing_on_this_computer() {
    // Something else may already listen there.
    let listener = TcpListener::bind("127.0.0.1:80").ok();
    for host in ["localhost", "127.0.0.1", "[::ffff:127.0.0.1]"] {
        let address = format!("http://{host}/");
        let found = certificate_file(&address, 1000, Duration::from_secs(5));
        assert_eq!(found, None, "{address}");
    }
    if let Some(listener) = listener {
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err());
    }
}
