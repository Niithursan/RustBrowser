//! What a certificate names, from a server of our own in place of the internet.

use fetching::{TestServer, certificate_file_from};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const PUBLIC: [u8; 4] = [93, 184, 216, 34];
/// This computer's own address, at a home where everything has a public one.
const OWN: [&str; 1] = ["2a02:810:1:2::5"];
const LONG: Duration = Duration::from_secs(10);

/// What it was asked, and where connections were tried.
#[derive(Clone, Default)]
struct Seen {
    requests: Arc<Mutex<Vec<String>>>,
    addresses: Arc<Mutex<Vec<SocketAddr>>>,
}

/// Asks for `address` where the name leads to `number` and the server sends `answer`,
/// in these pieces with this time before each.
fn ask(
    address: &str,
    number: impl Into<IpAddr>,
    answer: &[&[u8]],
    pause: Duration,
    (most, wait): (usize, Duration),
) -> (Option<Vec<u8>>, Seen) {
    let seen = Seen::default();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let here = listener.local_addr().unwrap();
    let answer: Vec<Vec<u8>> = answer.iter().map(|piece| piece.to_vec()).collect();
    let requests = seen.requests.clone();
    thread::spawn(move || {
        for mut connection in listener.incoming().flatten() {
            let mut request = [0; 1024];
            let length = connection.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..length]).into_owned();
            requests.lock().unwrap().push(request);
            for piece in &answer {
                thread::sleep(pause);
                let _ = connection.write_all(piece);
            }
        }
    });
    let (number, addresses) = (number.into(), seen.addresses.clone());
    let server = TestServer {
        look_up: Box::new(move |_| vec![number]),
        own_addresses: OWN.map(|own| own.parse().unwrap()).into(),
        connect_to: Box::new(move |address| {
            addresses.lock().unwrap().push(address);
            Some(here)
        }),
        issuer: Vec::new(),
    };
    (certificate_file_from(server, address, most, wait), seen)
}

#[test]
fn it_is_asked_for_and_nothing_is_said_about_us() {
    let answer: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nlist";
    let address = "http://crl.example/a%2Fb.crl?c";
    let (file, seen) = ask(address, PUBLIC, &[answer], Duration::ZERO, (4, LONG));
    assert_eq!(file.as_deref(), Some(b"list".as_slice()));
    let request = seen.requests.lock().unwrap().concat().to_lowercase();
    let (first, headers) = request.split_once("\r\n").unwrap();
    assert_eq!(first, "get /a%2fb.crl?c http/1.1");
    assert_eq!(headers.trim(), "host: crl.example");
    let addresses = seen.addresses.lock().unwrap();
    assert_eq!(*addresses, [SocketAddr::from((PUBLIC, 80))]);
}

#[test]
fn a_name_that_leads_to_a_private_address_or_a_neighbour_is_not_contacted() {
    let answer: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nlist";
    for number in [
        "192.168.1.1",
        "10.0.0.1",
        "172.31.0.1",
        "127.0.0.1",
        // Next to this computer
        "2a02:810:1:2::1",
    ] {
        let number: IpAddr = number.parse().unwrap();
        let limits = (100, LONG);
        let (file, seen) = ask(
            "http://crl.example/",
            number,
            &[answer],
            Duration::ZERO,
            limits,
        );
        assert_eq!(file, None, "{number:?}");
        assert!(seen.addresses.lock().unwrap().is_empty(), "{number:?}");
    }
}

#[test]
fn only_a_whole_file_from_the_named_place_counts() {
    for (what, answer) in [
        (
            "missing",
            "HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\n\r\nlist",
        ),
        (
            "moved",
            "HTTP/1.1 302 Found\r\nLocation: http://other.example/\r\nContent-Length: 4\r\n\r\nlist",
        ),
        (
            "too long",
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nlists",
        ),
        (
            "too long, unannounced",
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nlists",
        ),
        ("cut", "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nli"),
    ] {
        let limits = (4, LONG);
        let answer = answer.as_bytes();
        let (file, seen) = ask(
            "http://crl.example/",
            PUBLIC,
            &[answer],
            Duration::ZERO,
            limits,
        );
        assert_eq!(file, None, "{what}");
        assert_eq!(seen.requests.lock().unwrap().len(), 1, "{what}");
    }
}

/// Always a little more, so that it is never silent.
#[test]
fn a_slow_server_is_given_up_in_time() {
    let head: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n";
    let answer = [&[head][..], &[b"x".as_slice(); 50]].concat();
    let since = Instant::now();
    let limits = (100, Duration::from_secs(1));
    let pause = Duration::from_millis(100);
    let (file, _) = ask("http://crl.example/", PUBLIC, &answer, pause, limits);
    assert_eq!(file, None);
    assert!(
        since.elapsed() < Duration::from_secs(4),
        "{:?}",
        since.elapsed()
    );
}
