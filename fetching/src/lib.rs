//! Fetches from real servers for the own engine (decision record 0009). It looks up
//! names, connects, and speaks TLS and HTTP/1.1; `ureq` and `rustls` do most of
//! that. It decides one thing itself, because only it can: it connects to no address
//! outside the public internet. (Windows' certificate check makes requests of its own,
//! which this does not cover; see `docs/library-records.md`.)
//!
//! Everything else is decided by the browser's rules (`request-rules`), which write
//! the whole [`Request`] and judge the [`Answer`]. Here a redirect is an answer like
//! any other, and contents stay packed as they were sent. The two sides share
//! nothing but those values, because this library will run in a process of its own.
//!
//! No limit on time is set yet, and none on how much a server sends; that comes with
//! the handling of slow and broken servers (issue #210).

mod connect;
#[cfg(feature = "test-server")]
mod testing;

#[cfg(feature = "test-server")]
pub use testing::{TestServer, made_up_answer};

use connect::{Dial, Names, Stopped, Tls};
use request_rules::{Answer, Failure, Request};
use std::fmt;
use std::io::Read;
use ureq::http::header::TRANSFER_ENCODING;
use ureq::http::{self, StatusCode, Uri, Version};
use ureq::unversioned::resolver::Resolver;
use ureq::unversioned::transport::Connector;

// Whoever uses this package may turn its features on for everyone in the same build.
// What people get is always a release build, so there it stops the build.
#[cfg(all(feature = "test-server", not(debug_assertions)))]
compile_error!("the exception for the test server must never be in a release build");

/// The most of one answer's headers, in bytes.
const MOST_HEADERS: usize = 64 * 1024;
/// The most contents handed on at once, in bytes.
const PIECE: usize = 64 * 1024;

/// Fetches, one connection for each request: neither connections nor what TLS
/// remembers of them are used again.
///
/// Only test builds have the way to our own test server.
#[cfg_attr(
    not(feature = "test-server"),
    doc = "```compile_fail,E0599\nfetching::Fetcher::for_test_server;\n```"
)]
#[derive(Debug)]
pub struct Fetcher {
    agent: ureq::Agent,
}

impl Fetcher {
    /// Fails if this computer's list of trusted certificates cannot be read.
    pub fn new() -> Result<Fetcher, Failure> {
        let connector = ().chain(Dial::default()).chain(Tls::new()?);
        Ok(Fetcher::with(connector, Names::default()))
    }

    fn with(connector: impl Connector, names: impl Resolver) -> Fetcher {
        let config = ureq::config::Config::builder()
            .https_only(true)
            .max_redirects(0)
            // By default it would take one from the environment.
            .proxy(None)
            .http_status_as_error(false)
            // The request has all its headers; nothing is added.
            .user_agent("")
            .accept("")
            .accept_encoding("")
            .max_response_header_size(MOST_HEADERS)
            .max_idle_connections(0)
            .max_idle_connections_per_host(0)
            .build();
        Fetcher {
            agent: ureq::Agent::with_parts(config, connector, names),
        }
    }

    /// Sends the request and waits until the headers of the answer have arrived.
    pub fn fetch(&self, request: &Request) -> Result<(Answer, Contents), Failure> {
        let mut sent = http::Request::get(address(request).ok_or(Failure::Request)?);
        for (name, value) in &request.headers {
            sent = sent.header(name, value);
        }
        let sent = sent.body(()).map_err(|_| Failure::Request)?;
        let (head, body) = self.agent.run(sent).map_err(failure)?.into_parts();
        // The server would now speak something other than HTTP.
        if head.status == StatusCode::SWITCHING_PROTOCOLS {
            return Err(Failure::BadAnswer);
        }
        // There are no chunks before HTTP/1.1, and `ureq` would leave their sizes in
        // the contents (RFC 9112, section 6.1).
        if head.version == Version::HTTP_10 && head.headers.contains_key(TRANSFER_ENCODING) {
            return Err(Failure::BadAnswer);
        }
        let headers = head.headers.iter();
        let answer = Answer {
            status: head.status.as_u16(),
            headers: headers
                .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
                .collect(),
        };
        let reader = body.into_reader();
        let piece = vec![0; PIECE];
        let failed = None;
        Ok((
            answer,
            Contents {
                reader,
                piece,
                failed,
            },
        ))
    }
}

/// The contents of an answer, as they arrive.
pub struct Contents {
    reader: ureq::BodyReader<'static>,
    piece: Vec<u8>,
    failed: Option<Failure>,
}

impl fmt::Debug for Contents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Contents").finish_non_exhaustive()
    }
}

impl Contents {
    /// Waits for the next piece, which is never empty. `None` once everything has
    /// arrived. After a failure there is nothing but that failure.
    pub fn next_piece(&mut self) -> Result<Option<&[u8]>, Failure> {
        // `ureq` would now say that everything has arrived.
        if let Some(failed) = self.failed {
            return Err(failed);
        }
        let length = self.reader.read(&mut self.piece).map_err(|error| {
            let failed = failure(error.into());
            self.failed = Some(failed);
            failed
        })?;
        Ok(self.piece.get(..length).filter(|piece| !piece.is_empty()))
    }
}

/// `None` if `ureq` would contact or ask for anything but what the request says.
fn address(request: &Request) -> Option<Uri> {
    let address = Uri::builder()
        .scheme("https")
        .authority(request.host.as_str())
        .path_and_query(request.target.as_str())
        .build()
        .ok()?;
    let as_written = address.host() == Some(&request.host)
        && address.authority()?.as_str() == request.host
        && address.path_and_query()?.as_str() == request.target
        && request.target.starts_with('/');
    as_written.then_some(address)
}

/// What went wrong, without the words of the library or the server.
fn failure(error: ureq::Error) -> Failure {
    match error {
        // Ours, given to `ureq` while it was connecting or reading.
        ureq::Error::Other(error) => match error.downcast::<Stopped>() {
            Ok(stopped) => stopped.0,
            Err(_) => Failure::BadAnswer,
        },
        // By then there was a connection.
        ureq::Error::Io(_) => Failure::BrokeOff,
        ureq::Error::Http(_) | ureq::Error::BadUri(_) => Failure::Request,
        _ => Failure::BadAnswer,
    }
}

#[cfg(all(test, not(feature = "test-server")))]
mod tests;
