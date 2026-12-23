//! This computer's check of a certificate in the network process. Windows wants what the
//! certificate itself names, its issuer's own certificate and whether it was revoked, and
//! gets it only from public addresses.
#![cfg(windows)]

mod common;

use common::{Browser, launcher, launcher_that};
use network_program::misbehave::{Misbehaviour, check};
use page_bridge::windows::retrieve_for_certificates;
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, CrlDistributionPoint, CustomExtension,
    DnType, IsCa, KeyPair, KeyUsagePurpose,
};
use request_rules::{CertificateProblem, Failure, Request};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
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
    let address = listener.local_addr().unwrap().to_string();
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
fn cannot_be_checked(check: impl FnOnce(&Request) -> String, list_at: &str) -> Duration {
    let trusted = Issuer::new();
    let certificate = trusted.issue(None, Some(list_at));
    let since = Instant::now();
    let result = check(&question(&certificate, &trusted));
    println!("{list_at}: {result} after {:?}", since.elapsed());
    assert_eq!(result, "accepted", "{list_at}");
    since.elapsed()
}

/// Stands for a public server that never answers.
const SLOW: &str = "http://slow.example/revoked";

const SCHEMES: [&str; 8] = [
    "http", "HTTP", "https", "ldap", "ldaps", "file", "ftp", "gopher",
];

/// A folder that another computer shares, which has no scheme and no port of ours.
const SHARE: &str = r"\\127.0.0.1\share\revoked";
static SHARE_ASKED: AtomicBool = AtomicBool::new(false);

fn certificate_file(address: &str, most: usize, wait: Duration) -> Option<Vec<u8>> {
    if address == SHARE {
        SHARE_ASKED.store(true, Ordering::Relaxed);
    }
    if address == SLOW {
        return from_a_silent_server(address, most, wait);
    }
    fetching::certificate_file(address, most, wait)
}

/// A server on this computer that takes the request and says nothing.
#[cfg(feature = "test-server")]
fn from_a_silent_server(address: &str, most: usize, wait: Duration) -> Option<Vec<u8>> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let here = listener.local_addr().unwrap();
    let server = fetching::TestServer {
        look_up: Box::new(|_| vec![[93, 184, 215, 14].into()]),
        own_addresses: Vec::new(),
        connect_to: Box::new(move |_| Some(here)),
        issuer: Vec::new(),
    };
    let found = fetching::certificate_file_from(server, address, most, wait);
    let (mut asked, _) = listener.accept().unwrap();
    assert_ne!(asked.read(&mut [0; 16]).unwrap(), 0, "it was asked");
    found
}

/// Without the way to a server of ours, only what Windows makes of the wait.
#[cfg(not(feature = "test-server"))]
fn from_a_silent_server(_: &str, _: usize, wait: Duration) -> Option<Vec<u8>> {
    thread::sleep(wait);
    None
}

/// Windows by itself asks any address that any server's certificate names, trusted or
/// not. The network program has it ask where only public ones are asked. One test, because
/// that holds for a whole process from then on.
#[test]
fn a_certificate_has_nothing_asked_of_a_private_address() {
    let (here, asked) = listener();
    let asked = || asked.lock().unwrap().drain(..).count();
    let (trusted, stranger) = (Issuer::new(), Issuer::new());
    let issuer_at = |address: &str| {
        let certificate = stranger.issue(Some(address), None);
        let result = check(&question(&certificate, &trusted));
        assert_eq!(result, "InvalidCertificate(UnknownIssuer)", "{address}");
    };

    // What Windows does if it is left to itself.
    issuer_at(&format!("http://{here}/issuer"));
    assert_eq!(asked(), 1);
    cannot_be_checked(check, &format!("http://{here}/revoked"));
    assert_eq!(asked(), 1);
    let mut by_itself = Vec::new();
    for scheme in SCHEMES {
        // Of its own for each: Windows remembers for a while what it did not get.
        issuer_at(&format!("{scheme}://{here}/issuer-over-{scheme}"));
        if asked() > 0 {
            by_itself.push(scheme);
        }
    }
    println!("Windows by itself asks over {by_itself:?}");
    assert_eq!(by_itself, ["http", "HTTP", "ldap"]);

    retrieve_for_certificates(certificate_file).unwrap();
    for scheme in SCHEMES {
        issuer_at(&format!("{scheme}://{here}/issuer-then"));
        cannot_be_checked(check, &format!("{scheme}://{here}/revoked-then"));
        assert_eq!(asked(), 0, "{scheme}");
    }

    cannot_be_checked(check, SHARE);
    assert!(SHARE_ASKED.load(Ordering::Relaxed));

    // It is waited for, but not for as long as a page waits for its server.
    let waited = cannot_be_checked(check, SLOW);
    assert!(waited > Duration::from_secs(3), "{waited:?}");
    assert!(waited < Duration::from_secs(25), "{waited:?}");
}

/// In the lockdown a connection to this computer is not refused: nothing ever comes of
/// it, for 5 seconds and more. That there is no such wait shows that none was tried.
#[test]
fn the_network_program_has_windows_ask_there() {
    let mut browser = Browser::new(launcher_that(Misbehaviour::Attack));
    let (here, asked) = listener();
    // The first check of a process takes longer.
    cannot_be_checked(
        |question| browser.order(question.clone()),
        "http://192.168.1.1/",
    );
    let address = format!("http://{here}/revoked");
    let waited = cannot_be_checked(|question| browser.order(question.clone()), &address);
    assert!(waited < Duration::from_secs(3), "{waited:?}");
    assert!(asked.lock().unwrap().is_empty());
}

/// Visits real servers, so it runs only on the owner's computer and once a night. They
/// are there to be visited by such tests, and are not on the list of sites we read.
#[test]
#[ignore = "visits servers on the internet"]
fn real_revoked_certificates_are_refused_and_a_normal_site_is_accepted() {
    let mut browser = Browser::new(launcher());
    let asked = browser.ask("example.com", "/");
    let normal = browser.answer(asked);
    let page = browser.contents(asked).expect("the whole page");
    assert!(page.ends_with(b"</html>\n"), "{} bytes", page.len());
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
