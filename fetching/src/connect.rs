//! The way to a server: from its name to addresses, to a connection, to an encrypted
//! one with the server that was asked for.

use crate::kept::{Kept, Sessions};
use crate::tcp::Tcp;
#[cfg(feature = "test-server")]
use crate::testing::TestServer;
use crate::{Cancel, LONGEST_KEPT};
use request_rules::{CertificateProblem, Failure, is_beside, is_public};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{Resumption, verify_server_name};
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::version::{TLS12, TLS13};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme,
    StreamOwned,
};
use rustls_platform_verifier::Verifier;
use std::cell::RefCell;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use ureq::Error;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{ArrayVec, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, ShutdownHandle, Transport,
    TransportAdapter, time,
};

/// The most addresses tried for one name.
const MOST_ADDRESSES: usize = 16;

/// A failure of ours on its way through `ureq`.
#[derive(Debug)]
pub struct Stopped(pub Failure);

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

impl std::error::Error for Stopped {}

fn stop(failure: Failure) -> Error {
    Error::Other(Box::new(Stopped(failure)))
}

/// The one request that a thread waits for.
struct Asking {
    /// Until when its answer has to have started.
    deadline: Instant,
    cancel: Cancel,
    /// Ends the connection that was made for it.
    connection: Option<Weak<dyn ShutdownHandle>>,
}

thread_local! {
    /// The parts below learn of the request here because `ureq` tells them nothing about
    /// it but its address, and because no limit of its own ends where the contents begin.
    static ASKING: RefCell<Option<Asking>> = const { RefCell::new(None) };
}

/// Says what this thread waits for. Once its time has passed or it was cancelled, the
/// thread contacts and sends nothing more.
pub fn asking(deadline: Instant, cancel: Cancel) {
    ASKING.set(Some(Asking {
        deadline,
        cancel,
        connection: None,
    }));
}

/// The time to wait now: until the deadline, or once there is an answer until the
/// server has been silent for too long, which `ureq` passes along.
fn in_time(timeout: NextTimeout) -> NextTimeout {
    ASKING.with_borrow(|asking| {
        let Some(asking) = asking else {
            return timeout;
        };
        let left = if asking.cancel.is_cancelled() {
            Duration::ZERO
        } else {
            asking.deadline.saturating_duration_since(Instant::now())
        };
        NextTimeout {
            after: timeout.after.min(left.into()),
            per_read: None,
            ..timeout
        }
    })
}

/// Looks a server's name up once and gives only addresses on the public internet that are
/// not in a network of this computer.
/// `ureq` connects to one of these and looks nothing up itself, so the address that
/// was judged is the one connected to.
#[derive(Debug)]
pub struct Names {
    pub port: u16,
    #[cfg(feature = "test-server")]
    pub test: Option<Arc<TestServer>>,
}

impl Resolver for Names {
    fn resolve(
        &self,
        address: &Uri,
        _: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        let host = address.host().ok_or_else(|| stop(Failure::Request))?;
        let found = match without_brackets(host).parse::<IpAddr>() {
            Ok(number) => vec![number],
            Err(_) => self.look_up(host).unwrap_or_default(),
        };
        // Nothing can end a lookup early, but nobody waits for this one any more.
        if in_time(timeout).after.is_zero() {
            return Err(Error::Timeout(timeout.reason));
        }
        if found.is_empty() {
            return Err(stop(Failure::NameNotFound));
        }
        let mut found = found;
        found.retain(|number| is_public(*number));
        if !found.is_empty() {
            // Each time, as the computer may have joined another network. Without them
            // nothing can be told apart, so nothing is contacted.
            let own = self
                .own_addresses()
                .map_err(|_| stop(Failure::NoConnection))?;
            found.retain(|number| !own.iter().any(|own| is_beside(*number, *own)));
        }
        let mut public: ArrayVec<SocketAddr, MOST_ADDRESSES> = self.empty();
        for number in found.into_iter().take(MOST_ADDRESSES) {
            public.push(SocketAddr::new(number, self.port));
        }
        if public.is_empty() {
            return Err(stop(Failure::NotPublic));
        }
        Ok(public)
    }
}

impl Names {
    /// Leads to this port of the servers.
    pub fn at(port: u16) -> Names {
        Names {
            port,
            #[cfg(feature = "test-server")]
            test: None,
        }
    }

    fn own_addresses(&self) -> io::Result<Vec<IpAddr>> {
        #[cfg(feature = "test-server")]
        if let Some(test) = &self.test {
            return Ok(test.own_addresses.clone());
        }
        own_addresses()
    }

    fn look_up(&self, name: &str) -> io::Result<Vec<IpAddr>> {
        #[cfg(feature = "test-server")]
        if let Some(test) = &self.test {
            return Ok((test.look_up)(name));
        }
        let found = (name, self.port).to_socket_addrs()?;
        Ok(found.map(|address| address.ip()).collect())
    }
}

/// The addresses that this computer has itself. An error if none is found.
pub fn own_addresses() -> io::Result<Vec<IpAddr>> {
    let found = look_up_own()?;
    if found.is_empty() {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(found)
}

/// All of them. Windows answers this name of its own with them and asks nobody. That works
/// in the network process's lockdown, where it was measured, and needs no `unsafe`.
#[cfg(windows)]
fn look_up_own() -> io::Result<Vec<IpAddr>> {
    let found = ("..localmachine", 0).to_socket_addrs()?;
    Ok(found.map(|address| address.ip()).collect())
}

/// The ones with which it would contact the internet, one of each kind. Connecting a UDP
/// socket only chooses that address and sends nothing. No build fetches anything here yet.
#[cfg(not(windows))]
fn look_up_own() -> io::Result<Vec<IpAddr>> {
    use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};
    // Kept for examples, so nobody has them.
    let elsewhere: [(IpAddr, IpAddr); 2] = [
        (
            Ipv4Addr::UNSPECIFIED.into(),
            Ipv4Addr::new(192, 0, 2, 1).into(),
        ),
        (
            Ipv6Addr::UNSPECIFIED.into(),
            Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1).into(),
        ),
    ];
    let own = |(any, there)| {
        let socket = UdpSocket::bind(SocketAddr::new(any, 0)).ok()?;
        socket.connect(SocketAddr::new(there, 443)).ok()?;
        Some(socket.local_addr().ok()?.ip())
    };
    Ok(elsewhere.into_iter().filter_map(own).collect())
}

fn without_brackets(host: &str) -> &str {
    let inside = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'));
    inside.unwrap_or(host)
}

/// Connects to the first of the addresses that answers.
#[derive(Debug, Default)]
pub struct Dial {
    #[cfg(feature = "test-server")]
    pub test: Option<Arc<TestServer>>,
}

impl Connector<()> for Dial {
    type Out = Tcp;

    fn connect(
        &self,
        details: &ConnectionDetails<'_>,
        _: Option<()>,
    ) -> Result<Option<Tcp>, Error> {
        let mut failed = stop(Failure::NoConnection);
        for (index, &address) in details.addrs.iter().enumerate() {
            // For each of them, as the request may have ended while the one before was
            // tried.
            let mut limit = in_time(details.timeout);
            if limit.after.is_zero() {
                return Err(Error::Timeout(limit.reason));
            }
            #[cfg(feature = "test-server")]
            let address = match &self.test {
                Some(test) => match (test.connect_to)(address) {
                    Some(address) => address,
                    None => continue,
                },
                None => address,
            };
            // Half of the time for each but the last, so that one where nobody answers
            // does not take it all.
            if let time::Duration::Exact(left) = limit.after
                && index + 1 < details.addrs.len()
            {
                limit.after = (left / 2).into();
            }
            let connection = match Tcp::connect(address, limit, details.config) {
                Ok(connection) => connection,
                Err(error @ Error::Timeout(_)) => {
                    failed = error;
                    continue;
                }
                Err(_) => {
                    failed = stop(Failure::NoConnection);
                    continue;
                }
            };
            ASKING.with_borrow_mut(|asking| match asking {
                Some(asking) => {
                    asking.connection = Some(connection.handle());
                    asking.cancel.uses(connection.handle()).map_err(stop)
                }
                None => Ok(()),
            })?;
            (details.register_shutdown)(connection.handle())?;
            return Ok(Some(connection));
        }
        Err(failed)
    }
}

/// Encrypts a connection with TLS 1.3 or 1.2, once the server has shown that it is
/// the one asked for.
#[derive(Debug)]
pub struct Tls {
    pub config: Arc<ClientConfig>,
    pub kept: Arc<Kept>,
}

impl Tls {
    /// This computer's own check decides on certificates, and they have to list the
    /// server's name ([`Listed`]). On Windows it also asks the
    /// addresses a certificate names for its issuer and whether it was revoked, unless
    /// the program has it do so through [`certificate_file`](crate::certificate_file).
    pub fn new() -> Result<Tls, Failure> {
        Tls::checked_by(Verifier::new)
    }

    pub fn checked_by<V: ServerCertVerifier + 'static>(
        verifier: impl FnOnce(Arc<CryptoProvider>) -> Result<V, rustls::Error>,
    ) -> Result<Tls, Failure> {
        let cryptography = Arc::new(aws_lc_rs::default_provider());
        let verifier = verifier(cryptography.clone()).map_err(|_| Failure::Encryption)?;
        let mut config = ClientConfig::builder_with_provider(cryptography)
            .with_protocol_versions(&[&TLS13, &TLS12])
            .map_err(|_| Failure::Encryption)?
            // Its name for any check but the one built into `rustls`.
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Listed(verifier)))
            .with_no_client_auth();
        let kept = Kept::new(LONGEST_KEPT);
        config.resumption = Resumption::store(Arc::new(Sessions(kept.clone())));
        Ok(Tls {
            config: Arc::new(config),
            kept,
        })
    }
}

/// Another check, and then that the certificate itself lists the server: a name among its
/// names, a number among its numbers. Windows also takes the name of a certificate's owner
/// if there is no list, and a number written as a name. Public issuers may issue neither.
///
/// From the start of a check until the certificate was found to be good, the request that
/// this thread waits for has it in doubt, which tells why there was no answer in time.
#[derive(Debug)]
struct Listed<V>(V);

impl<V: ServerCertVerifier> ServerCertVerifier for Listed<V> {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        others: &[CertificateDer<'_>],
        server: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let doubt_it = |doubt| {
            ASKING.with_borrow(|asking| {
                if let Some(asking) = asking {
                    asking.cancel.doubt_certificate(doubt);
                }
            });
        };
        doubt_it(true);
        // First, as it says best what is wrong.
        let checked = (self.0).verify_server_cert(certificate, others, server, ocsp, now)?;
        verify_server_name(&ParsedCertificate::try_from(certificate)?, server)?;
        doubt_it(false);
        Ok(checked)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls12_signature(message, certificate, signed)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls13_signature(message, certificate, signed)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_verify_schemes()
    }
}

impl<In: Transport> Connector<In> for Tls {
    type Out = Encrypted<In>;

    fn connect(
        &self,
        details: &ConnectionDetails<'_>,
        connection: Option<In>,
    ) -> Result<Option<Encrypted<In>>, Error> {
        let connection = connection.ok_or_else(|| stop(Failure::NoConnection))?;
        let host = without_brackets(details.uri.host().unwrap_or_default());
        let server = ServerName::try_from(host.to_owned()).map_err(|_| stop(Failure::Request))?;
        let mut tls = ClientConnection::new(self.config.clone(), server)
            .map_err(|_| stop(Failure::Encryption))?;
        let mut socket = TransportAdapter::new(connection, details.current_time.clone());
        socket.set_timeout(in_time(details.timeout));
        tls.complete_io(&mut socket)
            .map_err(|error| match error.into() {
                Error::Io(error) => stop(encryption_failure(&error)),
                error @ Error::Timeout(_) => error,
                _ => stop(Failure::Encryption),
            })?;
        let sizes = (
            details.config.input_buffer_size(),
            details.config.output_buffer_size(),
        );
        Ok(Some(Encrypted {
            buffers: LazyBuffers::new(sizes.0, sizes.1),
            stream: StreamOwned::new(tls, socket),
            connection: ASKING.with_borrow_mut(|asking| asking.as_mut()?.connection.take()),
            kept_in: self.kept.clone(),
            used_for: None,
            is_free: false,
            reused: false,
            answered: false,
        }))
    }
}

/// Why no encrypted connection came about.
pub fn encryption_failure(error: &io::Error) -> Failure {
    let error = error
        .get_ref()
        .and_then(|error| error.downcast_ref::<rustls::Error>());
    let error = match error {
        Some(rustls::Error::InvalidCertificate(error)) => error,
        // What the verifier says when the system could not check the certificate at all.
        // Little else has no error of its own, and none of it speaks for the server.
        Some(rustls::Error::General(_)) => {
            return Failure::Certificate(CertificateProblem::Other);
        }
        _ => return Failure::Encryption,
    };
    Failure::Certificate(match error {
        CertificateError::Expired
        | CertificateError::ExpiredContext { .. }
        | CertificateError::NotValidYet
        | CertificateError::NotValidYetContext { .. } => CertificateProblem::Expired,
        CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
            CertificateProblem::WrongName
        }
        CertificateError::UnknownIssuer => CertificateProblem::UnknownIssuer,
        CertificateError::Revoked => CertificateProblem::Revoked,
        _ => CertificateProblem::Other,
    })
}

/// An encrypted connection.
pub struct Encrypted<In: Transport> {
    buffers: LazyBuffers,
    stream: StreamOwned<ClientConnection, TransportAdapter<In>>,
    /// Ends it from another thread.
    connection: Option<Weak<dyn ShutdownHandle>>,
    kept_in: Arc<Kept>,
    /// The request it is used for, or was used for last.
    used_for: Option<Cancel>,
    /// That request is done with it.
    is_free: bool,
    /// An earlier request was answered over it.
    reused: bool,
    /// Something has arrived since the last request was sent.
    answered: bool,
}

impl<In: Transport> Encrypted<In> {
    /// `ureq` takes a connection that breaks for the end of contents without a stated
    /// length. TLS says when a server has finished, so here it is never one.
    fn broke_off(&self, error: io::Error) -> Error {
        match error.into() {
            Error::Io(_) if self.ended_unanswered() => stop(Failure::KeptConnectionEnded),
            Error::Io(_) => stop(Failure::BrokeOff),
            // Its own, such as a limit on time.
            error => error,
        }
    }

    /// Whether an end now would be that of a kept connection before any answer.
    fn ended_unanswered(&self) -> bool {
        self.reused && !self.answered
    }
}

impl<In: Transport> Transport for Encrypted<In> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        self.reused |= self.answered;
        self.answered = false;
        ASKING.with_borrow(|asking| {
            if let (Some(asking), Some(connection)) = (asking, &self.connection) {
                self.kept_in.used(connection);
                asking.cancel.uses(connection.clone()).map_err(stop)?;
                self.used_for = Some(asking.cancel.clone());
                self.is_free = false;
            }
            Ok::<_, Error>(())
        })?;
        self.stream.sock.set_timeout(in_time(timeout));
        self.stream
            .write_all(&self.buffers.output()[..amount])
            .map_err(|error| self.broke_off(error))
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        self.stream.sock.set_timeout(in_time(timeout));
        let amount = self
            .stream
            .read(self.buffers.input_append_buf())
            .map_err(|error| self.broke_off(error))?;
        if amount == 0 && self.ended_unanswered() {
            return Err(stop(Failure::KeptConnectionEnded));
        }
        self.answered |= amount > 0;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    /// Whether it can be kept for another request. What has arrived already but was not
    /// read may wait in any layer, and would be taken for the next answer.
    fn is_open(&mut self) -> bool {
        // `ureq` asks once a request is done with it, and before the next one. First, so
        // that ending the one before from now on does not close it for the next.
        // `ureq` is done with an answer without contents before anyone could look at it. The
        // next request can only have its connection once somebody has.
        let was_free = std::mem::replace(&mut self.is_free, true);
        let may_be_used = self.used_for.as_ref().is_none_or(|done| {
            done.lets_go();
            done.allows_reuse().unwrap_or(!was_free)
        });
        let tls = self.stream.conn.process_new_packets();
        let nothing_waits =
            tls.is_ok_and(|state| state.plaintext_bytes_to_read() == 0 && !state.peer_has_closed());
        let below = self.stream.sock.get_mut();
        let is_open =
            may_be_used && nothing_waits && below.buffers().input().is_empty() && below.is_open();
        // `ureq` closes any other.
        if let (true, Some(connection)) = (is_open, &self.connection) {
            self.kept_in.unused(connection);
        }
        is_open
    }

    fn is_tls(&self) -> bool {
        true
    }
}

impl<In: Transport> fmt::Debug for Encrypted<In> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Encrypted").finish_non_exhaustive()
    }
}
