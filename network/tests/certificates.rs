//! What this computer's check of a certificate does inside the lockdown: Windows asks
//! addresses that the certificate itself names, for its issuer and whether it was
//! revoked, and nothing of ours stands between.
#![cfg(windows)]

mod common;

use common::{Browser, launcher, launcher_that};
use network_program::misbehave::{Misbehaviour, check};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, CrlDistributionPoint, CustomExtension,
    DnType, IsCa, KeyPair, KeyUsagePurpose,
};
use request_rules::{CertificateProblem, Failure, Request};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const NAME: &str = "page.example";

struct Issuer(CertifiedIssuer<'static, KeyPair>);

impl Issuer {
    fn new() -> Issuer {
        let mut params = CertificateParams::default();
        let name = format!("Test issuer {:?}", Instant::now());
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        Issuer(CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap())
    }

    /// A certificate for `NAME` that says where its issuer's own can be had, and where
    /// the list of those that were revoked.
    fn issue(&self, issuer_at: Option<&str>, revoked_at: Option<&str>) -> Vec<u8> {
        let mut params = CertificateParams::new(vec![NAME.to_owned()]).unwrap();
        params.use_authority_key_identifier_extension = true;
        if let Some(address) = revoked_at {
            let uris = vec![address.to_owned()];
            params.crl_distribution_points = vec![CrlDistributionPoint { uris }];
        }
        if let Some(address) = issuer_at {
            params.custom_extensions = vec![authority_information(address)];
        }
        let key = KeyPair::generate().unwrap();
        params.signed_by(&key, &self.0).unwrap().der().to_vec()
    }
}

/// The extension that names where an issuer's certificate is (RFC 5280, 4.2.2.1).
fn authority_information(address: &str) -> CustomExtension {
    let tagged = |tag: u8, contents: &[u8]| {
        [&[tag, u8::try_from(contents.len()).unwrap()], contents].concat()
    };
    let ca_issuers = tagged(0x06, &[0x2B, 6, 1, 5, 5, 7, 48, 2]);
    let place = tagged(0x86, address.as_bytes());
    let description = tagged(0x30, &[ca_issuers, place].concat());
    CustomExtension::from_oid_content(&[1, 3, 6, 1, 5, 5, 7, 1, 1], tagged(0x30, &description))
}

/// Has a certificate of the server checked while this one issuer is trusted as well.
fn question(certificate: &[u8], trusted: &Issuer) -> Request {
    let digits = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    Request {
        host: NAME.to_owned(),
        target: "check".to_owned(),
        headers: vec![
            ("certificate".to_owned(), digits(certificate)),
            ("issuer".to_owned(), digits(trusted.0.der())),
        ],
        new_connection: false,
    }
}

/// A server on this computer that says it has nothing, and keeps what it was asked for.
fn listener() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let keep = asked.clone();
    thread::spawn(move || {
        for mut connection in listener.incoming().flatten() {
            let mut request = [0; 1024];
            let length = connection.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..length]).into_owned();
            keep.lock().unwrap().push(request);
            let _ = connection.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        }
    });
    (address, asked)
}

/// The server is trusted, but whether its certificate was revoked cannot be learned.
fn cannot_be_checked(browser: &mut Browser, list_at: &str) {
    let trusted = Issuer::new();
    let certificate = trusted.issue(None, Some(list_at));
    let since = Instant::now();
    let result = browser.order(question(&certificate, &trusted));
    println!("{list_at}: {result} after {:?}", since.elapsed());
    assert_eq!(result, "accepted", "{list_at}");
    // A page waits 30 seconds for its server.
    assert!(since.elapsed() < Duration::from_secs(25), "{list_at}");
}

#[test]
fn a_blocked_and_a_slow_revocation_server_count_as_accepted() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    // The lockdown keeps it from this computer, and nothing answers at the other.
    let (blocked, _) = listener();
    cannot_be_checked(&mut browser, &format!("{blocked}/revoked"));
    cannot_be_checked(&mut browser, "http://192.0.2.1/revoked");
}

/// Windows would ask any address that any server's certificate names, trusted or not.
/// `SECURITY.md` says which private ones the lockdown does not keep it from.
#[test]
fn a_certificate_makes_the_network_process_ask_nothing_of_this_computer() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    let (here, asked) = listener();
    let asked = || asked.lock().unwrap().drain(..).collect::<Vec<_>>();
    let (trusted, stranger) = (Issuer::new(), Issuer::new());
    for (place, expected) in [("outside", 1), ("inside", 0)] {
        let address = format!("{here}/{place}");
        let certificate = stranger.issue(Some(&address), None);
        let question = question(&certificate, &trusted);
        let result = match place {
            "outside" => check(&question),
            _ => browser.order(question),
        };
        assert_eq!(result, "InvalidCertificate(UnknownIssuer)", "{place}");
        assert_eq!(asked().len(), expected, "{place}");
    }
}

/// Visits real servers, so it runs only on the owner's computer and once a night. They
/// are there to be visited by such tests, and are not on the list of sites we read.
#[test]
#[ignore = "visits servers on the internet"]
fn real_revoked_certificates_are_refused_and_a_normal_site_is_accepted() {
    let mut browser = Browser::new(launcher());
    let asked = browser.ask("example.com", "/");
    let normal = browser.answer(asked);
    println!(
        "example.com: {:?}",
        normal.as_ref().map(|answer| answer.status)
    );
    let revoked = Failure::Certificate(CertificateProblem::Revoked);
    let mut refused = 0;
    for host in REVOKED {
        let asked = browser.ask(host, "/");
        let answer = browser.answer(asked).map(|answer| answer.status);
        println!("{host}: {answer:?}");
        refused += usize::from(answer == Err(revoked));
    }
    assert!(normal.is_ok(), "{normal:?}");
    // Some may be gone, or have an expired certificate by now.
    assert!(refused >= 3, "only {refused} were refused as revoked");
}

/// Test servers of those who issue certificates, each with one that they revoked.
const REVOKED: [&str; 5] = [
    "revoked-rsa-dv.ssl.com",
    "revoked-ecc-dv.ssl.com",
    "revoked.badssl.com",
    "revoked.sca1a.amazontrust.com",
    "global-root-g2-revoked.chain-demos.digicert.com",
];
