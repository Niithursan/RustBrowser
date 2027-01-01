//! Our own web server for tests, on this computer. It speaks TLS and answers with
//! whatever bytes a test gives it, so it can also misbehave. Its certificates are
//! made while the test runs and are nowhere but in its memory: none is saved, and
//! none is added to a list of trusted ones.

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::PrivateKeyDer;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{
    HandshakeKind, ServerConfig, ServerConnection, StreamOwned, SupportedProtocolVersion,
};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Someone who issues certificates. Nobody trusts them but a test that says so.
pub struct Issuer(CertifiedIssuer<'static, KeyPair>);

/// When a certificate is valid.
#[derive(Clone, Copy, Debug)]
pub enum Dates {
    Now,
    Past,
    Future,
}

impl Issuer {
    pub fn new() -> Issuer {
        Issuer::named("Test issuer, trusted by nobody")
    }

    pub fn named(name: &str) -> Issuer {
        let mut params = CertificateParams::default();
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        Issuer(CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap())
    }

    /// Its own certificate.
    pub fn certificate(&self) -> Vec<u8> {
        self.0.der().to_vec()
    }

    /// A certificate for the server with this name or number.
    pub fn issue(&self, name: &str, dates: Dates) -> Arc<CertifiedKey> {
        self.issue_for(&[name], dates)
    }

    /// One for a server with several names.
    pub fn issue_for(&self, names: &[&str], dates: Dates) -> Arc<CertifiedKey> {
        Arc::new(self.certified(names, dates))
    }

    /// The same, sent together with the issuer's own.
    pub fn issue_with_own(&self, name: &str, dates: Dates) -> Arc<CertifiedKey> {
        let mut certified = self.certified(&[name], dates);
        certified.cert.push(self.0.der().clone());
        Arc::new(certified)
    }

    /// One that names the server only as its owner, and has no list of names.
    pub fn issue_without_list(&self, name: &str) -> Arc<CertifiedKey> {
        let mut params = CertificateParams::default();
        params.distinguished_name.push(DnType::CommonName, name);
        Arc::new(self.sign(params, Dates::Now))
    }

    /// One whose list has this number, but as the name of a server.
    pub fn issue_for_number_as_name(&self, number: &str) -> Arc<CertifiedKey> {
        let mut params = CertificateParams::default();
        params.subject_alt_names = vec![SanType::DnsName(number.try_into().unwrap())];
        Arc::new(self.sign(params, Dates::Now))
    }

    fn certified(&self, names: &[&str], dates: Dates) -> CertifiedKey {
        let names = names.iter().map(|&name| name.to_owned());
        self.sign(
            CertificateParams::new(names.collect::<Vec<_>>()).unwrap(),
            dates,
        )
    }

    fn sign(&self, mut params: CertificateParams, dates: Dates) -> CertifiedKey {
        params.use_authority_key_identifier_extension = true;
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        (params.not_before, params.not_after) = match dates {
            Dates::Now => (params.not_before, params.not_after),
            Dates::Past => (
                rcgen::date_time_ymd(2020, 1, 1),
                rcgen::date_time_ymd(2021, 1, 1),
            ),
            Dates::Future => (
                rcgen::date_time_ymd(2900, 1, 1),
                rcgen::date_time_ymd(2901, 1, 1),
            ),
        };
        let key = KeyPair::generate().unwrap();
        let certificate = params.signed_by(&key, &self.0).unwrap();
        let key = PrivateKeyDer::try_from(key.serialize_der()).unwrap();
        let key = aws_lc_rs::sign::any_supported_type(&key).unwrap();
        CertifiedKey::new(vec![certificate.der().clone()], key)
    }
}

/// What the server saw, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    /// Someone connected.
    Connection,
    /// TLS was set up. `true`: from what was remembered of an earlier connection.
    Encrypted(bool),
    /// Everything that was sent before the empty line at the end of the headers.
    Request(String),
    /// A connection has ended, whoever ended it.
    Over,
}

/// What the server does once it has a request.
#[derive(Clone)]
pub enum Reply {
    /// Sends these bytes. If they do not say how long they are, it says that it has
    /// finished; otherwise it waits for the next request.
    Send(Vec<u8>),
    /// Sends these bytes and says that it has finished.
    Finish(Vec<u8>),
    /// Sends these bytes, and then the connection breaks.
    BreakOff(Vec<u8>),
    /// Sends these bytes, and then nothing more, but stays.
    Stall(Vec<u8>),
    /// Sends the start, and then the piece again and again with a wait before each, this
    /// many times or until the visitor leaves.
    Drip {
        start: Vec<u8>,
        piece: Vec<u8>,
        wait: Duration,
        times: usize,
    },
    /// Sends these one after the other, and waits for the next request.
    Slowly(Vec<Vec<u8>>),
    /// Sends these at once, but encrypts each on its own, and waits for the next request.
    Together(Vec<Vec<u8>>),
}

pub struct Server {
    pub address: SocketAddr,
    seen: Arc<Mutex<Vec<Seen>>>,
}

#[derive(Debug)]
struct Always(Arc<CertifiedKey>);

impl ResolvesServerCert for Always {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
}

impl Server {
    /// Runs until the test program ends.
    pub fn start(
        certificate: Arc<CertifiedKey>,
        versions: &[&'static SupportedProtocolVersion],
        reply: impl Fn(&str) -> Reply + Send + Sync + 'static,
    ) -> Server {
        let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_protocol_versions(versions)
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Always(certificate)));
        let config = Arc::new(config);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (for_thread, reply) = (seen.clone(), Arc::new(reply));
        thread::spawn(move || {
            for connection in listener.incoming().flatten() {
                for_thread.lock().unwrap().push(Seen::Connection);
                let (config, seen, reply) = (config.clone(), for_thread.clone(), reply.clone());
                // A visitor who leaves early is no error of the server.
                thread::spawn(move || {
                    let _ = serve(connection, config, &seen, &*reply);
                    seen.lock().unwrap().push(Seen::Over);
                });
            }
        });
        Server { address, seen }
    }

    /// Takes connections and never says anything over them.
    pub fn mute() -> Server {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let connections: Vec<_> = listener.incoming().collect();
            drop(connections);
        });
        Server {
            address,
            seen: Arc::default(),
        }
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    pub fn requests(&self) -> Vec<String> {
        let seen = self.seen().into_iter();
        seen.filter_map(|seen| match seen {
            Seen::Request(request) => Some(request),
            _ => None,
        })
        .collect()
    }
}

fn serve(
    connection: TcpStream,
    config: Arc<ServerConfig>,
    seen: &Mutex<Vec<Seen>>,
    reply: &(dyn Fn(&str) -> Reply + Send + Sync),
) -> io::Result<()> {
    let tls = ServerConnection::new(config).map_err(io::Error::other)?;
    let mut stream = StreamOwned::new(tls, connection);
    while stream.conn.is_handshaking() {
        stream.conn.complete_io(&mut stream.sock)?;
    }
    let resumed = stream.conn.handshake_kind() == Some(HandshakeKind::Resumed);
    seen.lock().unwrap().push(Seen::Encrypted(resumed));
    // Until the visitor leaves, so that it could use a connection again.
    loop {
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            if stream.read(&mut byte)? == 0 {
                return Ok(());
            }
            request.extend(byte);
        }
        request.truncate(request.len() - 4);
        let request = String::from_utf8(request).map_err(io::Error::other)?;
        seen.lock().unwrap().push(Seen::Request(request.clone()));
        match reply(&request) {
            Reply::Send(bytes) => {
                stream.write_all(&bytes)?;
                if !says_its_length(&bytes) {
                    stream.conn.send_close_notify();
                    return stream.flush();
                }
                stream.flush()?;
            }
            Reply::Finish(bytes) => {
                stream.write_all(&bytes)?;
                stream.conn.send_close_notify();
                return stream.flush();
            }
            Reply::BreakOff(bytes) => {
                stream.write_all(&bytes)?;
                return stream.flush();
            }
            Reply::Stall(bytes) => {
                stream.write_all(&bytes)?;
                stream.flush()?;
                // The visitor says nothing more, so this ends when they leave.
                stream.read_to_end(&mut Vec::new())?;
                return Ok(());
            }
            Reply::Slowly(pieces) => {
                stream.sock.set_nodelay(true)?;
                for piece in pieces {
                    stream.write_all(&piece)?;
                    stream.flush()?;
                    thread::sleep(Duration::from_millis(1));
                }
            }
            Reply::Together(records) => {
                // Otherwise it takes no more than 64 KiB before they are sent.
                stream.conn.set_buffer_limit(None);
                for record in records {
                    stream.conn.writer().write_all(&record)?;
                }
                stream.flush()?;
            }
            Reply::Drip {
                start,
                piece,
                wait,
                times,
            } => {
                stream.write_all(&start)?;
                for _ in 0..times {
                    thread::sleep(wait);
                    stream.write_all(&piece)?;
                    stream.flush()?;
                }
                stream.conn.send_close_notify();
                return stream.flush();
            }
        }
    }
}

/// Whether a visitor can tell where this answer ends without the connection ending.
fn says_its_length(answer: &[u8]) -> bool {
    let answer = String::from_utf8_lossy(answer).to_ascii_lowercase();
    let head = answer.split("\r\n\r\n").next().unwrap_or_default();
    head.contains("\r\ncontent-length:") || head.contains("\r\ntransfer-encoding:")
}
