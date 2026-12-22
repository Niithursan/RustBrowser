//! What only test builds have: a way to our own test server, and answers that no
//! server sent.

use crate::connect::{Dial, Names, Tls};
use crate::{Contents, Fetcher};
use request_rules::{Answer, Failure, HTTPS_PORT, Request};
use rustls::pki_types::CertificateDer;
use rustls_platform_verifier::Verifier;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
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

impl TestServer {
    /// The connection to make in place of this one.
    pub(crate) fn instead_of<'a>(&self, details: &ConnectionDetails<'a>) -> ConnectionDetails<'a> {
        let mut addrs = details.resolver.empty();
        for address in &details.addrs {
            if let Some(address) = (self.connect_to)(*address) {
                addrs.push(address);
            }
        }
        ConnectionDetails {
            uri: details.uri,
            addrs,
            config: details.config,
            request_level: details.request_level,
            resolver: details.resolver,
            now: details.now,
            timeout: details.timeout,
            current_time: details.current_time.clone(),
            run_connector: details.run_connector.clone(),
            register_shutdown: details.register_shutdown.clone(),
        }
    }
}

impl Fetcher {
    pub fn for_test_server(server: TestServer) -> Result<Fetcher, Failure> {
        let issuer = CertificateDer::from(server.issuer.clone());
        let tls =
            Tls::checked_by(|cryptography| Verifier::new_with_extra_roots([issuer], cryptography))?;
        let server = Arc::new(server);
        let mut dial = Dial::default();
        dial.test = Some(server.clone());
        Ok(Fetcher::with(
            ().chain(dial).chain(tls),
            Names { test: Some(server) },
        ))
    }
}

/// Reads bytes as a server's answer, given to the reader in pieces of this size.
pub fn made_up_answer(bytes: &[u8], piece: usize) -> Result<(Answer, Contents), Failure> {
    let made_up = MadeUp {
        bytes: bytes.to_vec(),
        piece: piece.max(1),
    };
    let request = Request {
        host: "a.example".to_owned(),
        target: "/".to_owned(),
        headers: Vec::new(),
    };
    Fetcher::with(made_up, Nowhere).fetch(&request)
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
