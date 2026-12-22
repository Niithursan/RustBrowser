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
//! It also sets the limits that only it can: how long a server may take ([`Patience`])
//! and how long the headers of an answer may be. How much of the contents is wanted is
//! up to the browser, which stops asking for more.

mod cancel;
mod connect;
mod kept;
#[cfg(feature = "test-server")]
mod testing;

pub use cancel::Cancel;
#[cfg(feature = "test-server")]
pub use testing::{TestServer, made_up_answer};

use connect::{Dial, Names, Stopped, Tls};
use kept::Kept;
use request_rules::{Answer, Failure, Request};
use std::fmt;
use std::io::Read;
use std::panic::resume_unwind;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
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
/// own. End its requests before it goes: dropping it closes all its connections, but on
/// Windows a request that waits for a silent server does not notice.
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
        Ok(Fetcher::with(connector, Names::default(), kept))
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
        // Room for one, so that ending a request can always be said to whoever waits.
        let (say, arrivals) = mpsc::sync_channel(1);
        let say = Arc::new(say);
        cancel.waiting(Arc::downgrade(&say))?;
        let asking = cancel.clone();
        // A thread of its own, because nothing can end a name lookup or this computer's
        // check of a certificate, nor on Windows a read that has begun. It ends by itself
        // when those do.
        let thread = thread::Builder::new()
            .name("fetching".to_owned())
            .spawn(move || {
                connect::asking(deadline, asking);
                let answered = ask(&agent, sent);
                connect::answered();
                pass_on(answered, &say);
            })
            .map_err(|_| Failure::NoConnection)?;
        let mut contents = Contents {
            arrivals,
            thread: Some(thread),
            piece: Vec::new(),
            cancel: cancel.clone(),
            over: None,
        };
        match contents.arrivals.recv_timeout(self.patience.answer) {
            Ok(Ok(Part::Answer(answer))) => Ok((answer, contents)),
            Ok(Err(failure)) => Err(failure),
            Err(RecvTimeoutError::Timeout) => Err(Failure::NoAnswer),
            // Nothing else comes first.
            Ok(Ok(_)) | Err(RecvTimeoutError::Disconnected) => Err(contents.thread_ended()),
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

/// What a request's thread says of its answer, in this order.
enum Part {
    Answer(Answer),
    /// Of the contents, and never empty.
    Piece(Vec<u8>),
    Whole,
}

/// Says all of an answer, until it is over or nobody listens any more. It is at most two
/// pieces ahead of whoever listens, one said and one in hand.
fn pass_on(
    answered: Result<(Answer, ureq::BodyReader<'static>), Failure>,
    say: &SyncSender<Result<Part, Failure>>,
) {
    let (answer, mut contents) = match answered {
        Ok(answered) => answered,
        Err(failure) => {
            let _ = say.send(Err(failure));
            return;
        }
    };
    let mut piece = vec![0; PIECE];
    let mut part = Ok(Part::Answer(answer));
    loop {
        let goes_on = matches!(part, Ok(Part::Answer(_) | Part::Piece(_)));
        if say.send(part).is_err() || !goes_on {
            return;
        }
        part = match contents.read(&mut piece) {
            Ok(0) => Ok(Part::Whole),
            Ok(length) => Ok(Part::Piece(piece[..length].to_vec())),
            Err(error) => Err(failure(error.into(), Failure::FellSilent)),
        };
    }
}

/// Sends the request and waits until the headers of the answer have arrived.
fn ask(
    agent: &ureq::Agent,
    request: http::Request<()>,
) -> Result<(Answer, ureq::BodyReader<'static>), Failure> {
    let answer = agent.run(request);
    let (head, body) = answer
        .map_err(|error| failure(error, Failure::NoAnswer))?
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
    let headers = head.headers.iter();
    let answer = Answer {
        status: head.status.as_u16(),
        headers: headers
            .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
            .collect(),
    };
    Ok((answer, body.into_reader()))
}

/// The contents of an answer, as they arrive. Dropping them ends the request.
pub struct Contents {
    arrivals: Receiver<Result<Part, Failure>>,
    /// The one that says them, until it was seen to have ended.
    thread: Option<JoinHandle<()>>,
    piece: Vec<u8>,
    cancel: Cancel,
    /// How they ended.
    over: Option<Result<(), Failure>>,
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
        if self.over.is_none() {
            let arrived = match self.arrivals.recv() {
                Ok(arrived) => arrived,
                Err(_) => Err(self.thread_ended()),
            };
            self.over = match arrived {
                _ if self.cancel.is_cancelled() => Some(Err(Failure::Ended)),
                Ok(Part::Piece(piece)) => {
                    self.piece = piece;
                    return Ok(Some(&self.piece));
                }
                Ok(Part::Whole) => Some(Ok(())),
                // There is one answer, and it was the first.
                Ok(Part::Answer(_)) => Some(Err(Failure::BadAnswer)),
                Err(failure) => Some(Err(failure)),
            };
        }
        self.over.unwrap_or(Ok(())).map(|()| None)
    }

    /// The thread never ends without saying how but by a panic, which is not hidden.
    fn thread_ended(&mut self) -> Failure {
        if let Some(Err(panic)) = self.thread.take().map(JoinHandle::join) {
            resume_unwind(panic);
        }
        Failure::BadAnswer
    }
}

impl Drop for Contents {
    fn drop(&mut self) {
        self.cancel.cancel();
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
