//! Fetches from real servers for the own engine (decision record 0009). It looks up
//! names, connects, and speaks TLS and HTTP/1.1; `ureq` and `rustls` do most of
//! that. It decides itself what only it can: it connects to no address outside the public
//! internet, which certificates it believes, and which connections it uses again. Windows' certificate check makes requests of its own; the
//! network program has it make them through [`certificate_file`], where the same holds.
//!
//! Everything else is decided by the browser's rules (`request-rules`), which write
//! the whole [`Request`] and judge the [`Answer`]. Here a redirect is an answer like
//! any other, and contents stay packed as they were sent. The two sides share
//! nothing but those values, because this library will run in a process of its own.
//!
//! It also sets the limits that only it can: how long a server may take ([`Patience`])
//! and how long the headers of an answer may be. How much of the contents is wanted is
//! up to the browser, which stops asking for more.

mod cancel;
mod certificates;
mod connect;
mod kept;
mod tcp;
#[cfg(feature = "test-server")]
mod testing;

pub use cancel::Cancel;
pub use certificates::certificate_file;
#[cfg(feature = "test-server")]
pub use testing::{TestServer, certificate_file_from, made_up_answer};

use connect::{Dial, Names, Stopped, Tls};
use kept::Kept;
use request_rules::{Answer, Failure, HTTPS_PORT, Request};
use std::fmt;
use std::io::Read;
use std::panic::resume_unwind;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};
use ureq::http::header::{CONTENT_LENGTH, TRANSFER_ENCODING};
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

/// The most unused connections kept, in all and to one server.
const MOST_KEPT: usize = 8;
const MOST_KEPT_PER_SERVER: usize = 2;
/// How long a connection may be unused before it is closed.
const LONGEST_KEPT: Duration = Duration::from_secs(15);

type Answered = Result<(Answer, Contents), Failure>;

/// How long a server may take. There is no limit on the whole of an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Patience {
    /// Until an answer starts, from before its server's name is looked up.
    pub answer: Duration,
    /// Without anything arriving, once an answer has started.
    pub silence: Duration,
    /// Until a connection that no request uses is closed, and what TLS remembers of one
    /// is forgotten.
    pub unused: Duration,
}

impl Default for Patience {
    fn default() -> Patience {
        let limit = Duration::from_secs(30);
        Patience {
            answer: limit,
            silence: limit,
            unused: LONGEST_KEPT,
        }
    }
}

/// Fetches for one tab while it shows one site (issue #184): for each
/// `request_rules::Connections`. A server can tell that requests over one connection
/// come from the same person, and so it can when TLS remembers an earlier connection.
/// Both are kept for later requests, so another tab or site needs a `Fetcher` of its
/// own. Dropping it ends all its requests and closes its connections.
///
/// Only test builds have the way to our own test server.
#[cfg_attr(
    not(feature = "test-server"),
    doc = "```compile_fail,E0599\nfetching::Fetcher::for_test_server;\n```"
)]
#[derive(Debug)]
pub struct Fetcher {
    agent: ureq::Agent,
    kept: Arc<Kept>,
    patience: Patience,
}

impl Fetcher {
    /// Fails if this computer's list of trusted certificates cannot be read.
    pub fn new() -> Result<Fetcher, Failure> {
        let tls = Tls::new()?;
        let kept = tls.kept.clone();
        let connector = ().chain(Dial::default()).chain(tls);
        Ok(Fetcher::with(connector, Names::at(HTTPS_PORT), kept))
    }

    fn with(connector: impl Connector, names: impl Resolver, kept: Arc<Kept>) -> Fetcher {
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
            .max_idle_connections(MOST_KEPT)
            .max_idle_connections_per_host(MOST_KEPT_PER_SERVER)
            .max_idle_age(LONGEST_KEPT)
            .build();
        Fetcher {
            agent: ureq::Agent::with_parts(config, connector, names),
            kept,
            patience: Patience::default(),
        }
    }

    /// Sends the request and waits until the headers of the answer have arrived, but no
    /// longer than [`Patience::answer`]. `cancel` is for this request alone.
    pub fn fetch(&self, request: &Request, cancel: &Cancel) -> Answered {
        let (agent, sent) = (self.agent.clone(), self.written(request)?);
        let deadline = Instant::now() + self.patience.answer;
        let (answered, answer) = mpsc::sync_channel(1);
        let answered = Arc::new(answered);
        cancel.waiting(Arc::downgrade(&answered))?;
        let asked = cancel.clone();
        // A thread of its own, because nothing can end a name lookup or this computer's
        // check of a certificate. It ends by itself when those do.
        let asking = thread::Builder::new()
            .name("fetching".to_owned())
            .spawn(move || {
                connect::asking(deadline, asked.clone());
                // Whoever asked may have given up.
                let _ = answered.send(ask(&agent, sent, asked));
            })
            .map_err(|_| Failure::NoConnection)?;
        match answer.recv_timeout(self.patience.answer) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Timeout) => Err(cancel.why_too_late()),
            // It never leaves without an answer but by a panic, which is not hidden.
            Err(RecvTimeoutError::Disconnected) => match asking.join() {
                Ok(()) => Err(Failure::NoAnswer),
                Err(panic) => resume_unwind(panic),
            },
        }
    }

    /// The request for `ureq`, with what holds for this one only: the silence allowed in
    /// the contents of its answer, and whether a kept connection will do.
    fn written(&self, request: &Request) -> Result<http::Request<()>, Failure> {
        let mut written = http::Request::get(address(request).ok_or(Failure::Request)?);
        for (name, value) in &request.headers {
            written = written.header(name, value);
        }
        let written = written.body(()).map_err(|_| Failure::Request)?;
        let config = self.agent.configure_request(written);
        let config = config.timeout_per_read(Some(self.patience.silence));
        let config = config.max_idle_age(if request.new_connection {
            Duration::ZERO
        } else {
            self.patience.unused
        });
        Ok(config.build())
    }
}

impl Drop for Fetcher {
    fn drop(&mut self) {
        self.agent.clone().shutdown();
        self.kept.end();
    }
}

/// Sends the request and waits until the headers of the answer have arrived.
fn ask(agent: &ureq::Agent, request: http::Request<()>, cancel: Cancel) -> Answered {
    let answer = agent.run(request);
    let (head, body) = answer
        .map_err(|error| failure(error, cancel.why_too_late()))?
        .into_parts();
    // The server would now speak something other than HTTP.
    if head.status == StatusCode::SWITCHING_PROTOCOLS {
        return Err(Failure::BadAnswer);
    }
    // There are no chunks before HTTP/1.1, and `ureq` would leave their sizes in
    // the contents (RFC 9112, section 6.1).
    if head.version == Version::HTTP_10 && head.headers.contains_key(TRANSFER_ENCODING) {
        return Err(Failure::BadAnswer);
    }
    // With chunks and a length, somebody in between may have gone by the other one, and then
    // sees another answer start elsewhere (RFC 9112, section 6.1).
    let has_two_ends =
        head.headers.contains_key(TRANSFER_ENCODING) && head.headers.contains_key(CONTENT_LENGTH);
    cancel.allow_reuse(!has_two_ends);
    let headers = head.headers.iter();
    let answer = Answer {
        status: head.status.as_u16(),
        headers: headers
            .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
            .collect(),
    };
    let contents = Contents {
        reader: body.into_reader(),
        piece: vec![0; PIECE],
        cancel,
        failed: None,
    };
    Ok((answer, contents))
}

/// The contents of an answer, as they arrive. Dropping them ends the request.
pub struct Contents {
    reader: ureq::BodyReader<'static>,
    piece: Vec<u8>,
    cancel: Cancel,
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
        let length = self.reader.read(&mut self.piece);
        let length = length.map_err(|error| failure(error.into(), Failure::FellSilent));
        let length = if self.cancel.is_cancelled() {
            Err(Failure::Ended)
        } else {
            length
        };
        self.failed = length.err();
        let length = length?;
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
fn failure(error: ureq::Error, too_late: Failure) -> Failure {
    match error {
        ureq::Error::Timeout(_) => too_late,
        // Ours, given to `ureq` while it was connecting or reading.
        ureq::Error::Other(error) => match error.downcast::<Stopped>() {
            Ok(stopped) => stopped.0,
            Err(_) => Failure::BadAnswer,
        },
        // By then there was a connection.
        ureq::Error::Io(_) => Failure::BrokeOff,
        ureq::Error::Http(_) | ureq::Error::BadUri(_) => Failure::Request,
        ureq::Error::LargeResponseHeader(..) => Failure::LongHeaders,
        _ => Failure::BadAnswer,
    }
}

#[cfg(all(test, not(feature = "test-server")))]
mod tests;
