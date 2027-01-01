//! What only test builds have: a way to our own test server, and answers that no
//! server sent.

use crate::certificates;
use crate::connect::{Dial, Names, Tls};
use crate::kept::Kept;
use crate::{Answered, Cancel, Fetcher, LONGEST_KEPT, Patience, ask};
use request_rules::{Failure, HTTP_PORT, HTTPS_PORT, Request};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use rustls_platform_verifier::Verifier;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use ureq::Error;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, Transport,
};

type LookUp = Box<dyn Fn(&str) -> Vec<IpAddr> + Send + Sync>;

/// Stands in for the internet: nothing is looked up or contacted but what this says.
/// Every rule still holds. The test server is on this computer, so a public address
/// has to lead to it.
pub struct TestServer {
    /// The addresses a name has.
    pub look_up: LookUp,
    /// The addresses that this computer has itself, in place of its real ones.
    pub own_addresses: Vec<IpAddr>,
    /// Where a connection to an address really goes. `None`: nothing answers there.
    pub connect_to: Box<dyn Fn(SocketAddr) -> Option<SocketAddr> + Send + Sync>,
    /// A certificate that is trusted as an issuer beside this computer's own, for
    /// this one [`Fetcher`] only.
    pub issuer: Vec<u8>,
}

impl fmt::Debug for TestServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TestServer").finish_non_exhaustive()
    }
}

/// [`certificate_file`](crate::certificate_file) with this in place of the internet.
pub fn certificate_file_from(
    server: TestServer,
    address: &str,
    most: usize,
    wait: Duration,
) -> Option<Vec<u8>> {
    let server = Arc::new(server);
    let dial = Dial {
        test: Some(server.clone()),
    };
    let names = Names {
        port: HTTP_PORT,
        test: Some(server),
    };
    certificates::fetch(dial, names, address, most, wait)
}

impl Fetcher {
    pub fn for_test_server(server: TestServer) -> Result<Fetcher, Failure> {
        Fetcher::with_slow_check(server, Duration::ZERO)
    }

    /// One for which the check of each certificate takes this much longer.
    pub fn with_slow_check(server: TestServer, longer: Duration) -> Result<Fetcher, Failure> {
        let issuer = CertificateDer::from(server.issuer.clone());
        let tls = Tls::checked_by(|cryptography| {
            let verifier = Verifier::new_with_extra_roots([issuer], cryptography)?;
            Ok(Slowly { verifier, longer })
        })?;
        let server = Arc::new(server);
        let dial = Dial {
            test: Some(server.clone()),
        };
        let kept = tls.kept.clone();
        Ok(Fetcher::with(
            ().chain(dial).chain(tls),
            Names {
                port: HTTPS_PORT,
                test: Some(server),
            },
            kept,
        ))
    }

    /// Waits this long from now on, so that a test need not wait as long as people do.
    pub fn be_patient(&mut self, patience: Patience) {
        self.kept.keep_for(patience.unused);
        self.patience = patience;
    }
}

/// This computer's own check, after a wait.
#[derive(Debug)]
struct Slowly {
    verifier: Verifier,
    longer: Duration,
}

impl ServerCertVerifier for Slowly {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        others: &[CertificateDer<'_>],
        server: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        thread::sleep(self.longer);
        let verifier = &self.verifier;
        verifier.verify_server_cert(certificate, others, server, ocsp, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let verifier = &self.verifier;
        verifier.verify_tls12_signature(message, certificate, signed)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let verifier = &self.verifier;
        verifier.verify_tls13_signature(message, certificate, signed)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.verifier.supported_verify_schemes()
    }
}

/// Reads bytes as a server's answer, given to the reader in pieces of this size.
pub fn made_up_answer(bytes: &[u8], piece: usize) -> Answered {
    let made_up = MadeUp {
        bytes: bytes.to_vec(),
        piece: piece.max(1),
    };
    let request = Request {
        host: "a.example".to_owned(),
        target: "/".to_owned(),
        headers: Vec::new(),
        new_connection: false,
    };
    let fetcher = Fetcher::with(made_up, Nowhere, Kept::new(LONGEST_KEPT));
    // Here nothing has to be waited for, so this does without a thread of its own.
    ask(
        &fetcher.agent,
        fetcher.written(&request)?,
        Cancel::default(),
    )
}

/// A server that has sent everything already and does not listen.
#[derive(Clone, Debug)]
struct MadeUp {
    bytes: Vec<u8>,
    piece: usize,
}

impl Connector for MadeUp {
    type Out = Sent;

    fn connect(&self, _: &ConnectionDetails<'_>, _: Option<()>) -> Result<Option<Sent>, Error> {
        // Smaller than for a real server, as `ureq` goes over all of it for every
        // piece, but with room for the whole answer.
        let size = self.bytes.len() + 1024;
        Ok(Some(Sent {
            rest: self.clone(),
            buffers: LazyBuffers::new(size, size),
        }))
    }
}

#[derive(Debug)]
struct Sent {
    rest: MadeUp,
    buffers: LazyBuffers,
}

impl Transport for Sent {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, _: usize, _: NextTimeout) -> Result<(), Error> {
        Ok(())
    }

    fn await_input(&mut self, _: NextTimeout) -> Result<bool, Error> {
        let free = self.buffers.input_append_buf();
        let amount = self.rest.piece.min(self.rest.bytes.len()).min(free.len());
        for (free, byte) in free.iter_mut().zip(self.rest.bytes.drain(..amount)) {
            *free = byte;
        }
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        true
    }

    /// `ureq` insists on it.
    fn is_tls(&self) -> bool {
        true
    }
}

/// An address for a connection that goes nowhere.
#[derive(Debug)]
struct Nowhere;

impl Resolver for Nowhere {
    fn resolve(&self, _: &Uri, _: &Config, _: NextTimeout) -> Result<ResolvedSocketAddrs, Error> {
        let mut addresses = self.empty();
        addresses.push(SocketAddr::new([0, 0, 0, 0].into(), HTTPS_PORT));
        Ok(addresses)
    }
}
