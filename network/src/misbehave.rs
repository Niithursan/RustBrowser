//! The misbehaving mode, in test builds only: each way is something that no correct
//! network process does, so that tests can see the browser end it for the right cause.

use crate::{Browser, Exit, lock};
use page_bridge::network::{
    message::{FromNetwork, MOST_PIECE, Reader, ToNetwork},
    session::WINDOW,
};
use request_rules::{Answer, Request};
use std::{
    io::{Read, Write},
    sync::Arc,
    thread,
};

/// In every network program built with the misbehaving mode, so that the packaging
/// (`packaging/windows/package.ps1`) can refuse to ship one.
pub const TEST_ONLY_MODES: &str = "rust-browser-network: built with test-only modes";

/// An order in [`Misbehaviour::Attack`]: contents that fill all the room for an answer.
pub const ALL_THERE_IS_ROOM_FOR: &str = "contents";

/// The target of a request in [`Misbehaviour::Silent`] whose answer starts and never goes on.
pub const BEGUN: &str = "/begun";

/// Done once the browser asks for something, unless it says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Misbehaviour {
    /// Answers a question nobody asked before it says that it has started.
    Early,
    /// Never says that it has started.
    NeverStarts,
    /// Names a failure that does not exist.
    BadMessage,
    /// Skips a message number.
    OutOfOrder,
    /// Sends contents before their answer.
    ContentsFirst,
    /// Sends contents after their end.
    Late,
    /// Sends contents one byte longer than a message may have.
    Oversized,
    /// Sends one piece more than the browser has room for.
    TooMuch,
    /// Closes its pipe and goes on running.
    HangsUp,
    /// Ends at once, as a crash would.
    Crash,
    /// Stops answering.
    Hang,
    /// Goes on answering "are you still there?", but says nothing about any request: not even
    /// that there is an answer, unless its target is [`BEGUN`].
    Silent,
    /// Takes more memory of its own than its job allows.
    GrowMemory,
    /// Makes shared memory past its limit, which its job does not count.
    GrowSharedMemory,
    /// Takes the target of each request as an order to attack something. How that went
    /// comes back as the answer's only header.
    Attack,
}

impl Misbehaviour {
    pub const ALL: [Misbehaviour; 15] = [
        Misbehaviour::Early,
        Misbehaviour::NeverStarts,
        Misbehaviour::BadMessage,
        Misbehaviour::OutOfOrder,
        Misbehaviour::ContentsFirst,
        Misbehaviour::Late,
        Misbehaviour::Oversized,
        Misbehaviour::TooMuch,
        Misbehaviour::HangsUp,
        Misbehaviour::Crash,
        Misbehaviour::Hang,
        Misbehaviour::Silent,
        Misbehaviour::GrowMemory,
        Misbehaviour::GrowSharedMemory,
        Misbehaviour::Attack,
    ];

    /// Its name on the network program's command line.
    pub fn name(self) -> &'static str {
        match self {
            Misbehaviour::Early => "early",
            Misbehaviour::NeverStarts => "never-starts",
            Misbehaviour::BadMessage => "bad-message",
            Misbehaviour::OutOfOrder => "out-of-order",
            Misbehaviour::ContentsFirst => "contents-first",
            Misbehaviour::Late => "late",
            Misbehaviour::Oversized => "oversized",
            Misbehaviour::TooMuch => "too-much",
            Misbehaviour::HangsUp => "hangs-up",
            Misbehaviour::Crash => "crash",
            Misbehaviour::Hang => "hang",
            Misbehaviour::Silent => "silent",
            Misbehaviour::GrowMemory => "grow-memory",
            Misbehaviour::GrowSharedMemory => "grow-shared-memory",
            Misbehaviour::Attack => "attack",
        }
    }

    pub fn from_name(name: &str) -> Option<Misbehaviour> {
        Misbehaviour::ALL.into_iter().find(|how| how.name() == name)
    }
}

/// How the loop ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Then {
    Exit(Exit),
    /// The program has to do this one, because it needs Windows.
    Do(Misbehaviour),
}

/// Runs the network process and misbehaves. `attack` carries out an order.
pub fn serve(
    process: u32,
    refused: u32,
    input: &mut impl Read,
    output: impl Write + Send + 'static,
    how: Misbehaviour,
    attack: fn(&Request) -> String,
) -> Then {
    let browser = Arc::new(Browser::new(process, output));
    // Whether the browser still listens is up to it.
    let say = |message: &FromNetwork| drop(browser.say(message));
    match how {
        Misbehaviour::Early => say(&FromNetwork::StillHere { number: 1 }),
        Misbehaviour::NeverStarts => return leave_to_the_program(how, browser),
        _ => {}
    }
    say(&FromNetwork::Started { refused });
    let mut reader = Reader::new(process);
    while let Ok(message) = reader.from_browser(input) {
        let (id, request) = match message {
            ToNetwork::Ask { id, request, .. } => (id, request),
            ToNetwork::Ping { number } => {
                say(&FromNetwork::StillHere { number });
                continue;
            }
            _ => continue,
        };
        let answered = FromNetwork::Answered {
            id,
            answer: Answer {
                status: 200,
                headers: Vec::new(),
            },
        };
        let piece = |length| FromNetwork::Piece {
            id,
            bytes: vec![b'x'; length],
        };
        match how {
            Misbehaviour::Early | Misbehaviour::NeverStarts => {}
            Misbehaviour::BadMessage => {
                let (writer, output) = &mut *lock(&browser.0);
                let _ = output.write_all(&writer.failure_nobody_knows(id));
            }
            Misbehaviour::OutOfOrder => {
                lock(&browser.0).0.skip();
                say(&answered);
            }
            Misbehaviour::ContentsFirst => say(&piece(1)),
            Misbehaviour::Late => {
                say(&answered);
                say(&FromNetwork::Whole { id });
                say(&piece(1));
            }
            Misbehaviour::Oversized => {
                say(&answered);
                say(&piece(MOST_PIECE + 1));
            }
            Misbehaviour::TooMuch => {
                say(&answered);
                (0..=WINDOW).for_each(|_| say(&piece(1)));
            }
            Misbehaviour::Silent if request.target == BEGUN => say(&answered),
            Misbehaviour::Silent => {}
            Misbehaviour::HangsUp => return Then::Do(how),
            Misbehaviour::Crash
            | Misbehaviour::Hang
            | Misbehaviour::GrowMemory
            | Misbehaviour::GrowSharedMemory => return leave_to_the_program(how, browser),
            Misbehaviour::Attack => {
                let browser = browser.clone();
                // Some take their time, and it has to go on answering.
                thread::spawn(move || {
                    let result = ("result".to_owned(), attack(&request).into_bytes());
                    let answer = Answer {
                        status: 200,
                        headers: vec![result],
                    };
                    let _ = browser.say(&FromNetwork::Answered { id, answer });
                    // As much as the browser has room for, if that is the order.
                    if request.target == ALL_THERE_IS_ROOM_FOR {
                        for number in 0..WINDOW {
                            let bytes = vec![number as u8; MOST_PIECE];
                            let _ = browser.say(&FromNetwork::Piece { id, bytes });
                        }
                    }
                    let _ = browser.say(&FromNetwork::Whole { id });
                });
            }
        }
    }
    Then::Exit(Exit::Broken)
}

/// The pipe stays open until the process ends: that it closed would end it as well, and
/// the browser would not see the misbehaviour.
fn leave_to_the_program(how: Misbehaviour, browser: Arc<Browser>) -> Then {
    std::mem::forget(browser);
    Then::Do(how)
}

/// Has this computer check the certificates in the request's headers, in hexadecimal:
/// `issuer`, which is trusted for this once, and `certificate`, the server's.
#[cfg(windows)]
pub fn check(request: &Request) -> String {
    let header = |wanted: &str| {
        let found = request.headers.iter().find(|(name, _)| name == wanted);
        let (_, digits) = found.expect("a certificate");
        let pairs = digits.as_bytes().chunks(2);
        let bytes = pairs.map(|pair| {
            let pair = std::str::from_utf8(pair).expect("digits");
            u8::from_str_radix(pair, 16).expect("digits")
        });
        rustls::pki_types::CertificateDer::from(bytes.collect::<Vec<u8>>())
    };
    use rustls::client::danger::ServerCertVerifier;
    use rustls::pki_types::{ServerName, UnixTime};

    let cryptography = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let verifier =
        rustls_platform_verifier::Verifier::new_with_extra_roots([header("issuer")], cryptography);
    let server = ServerName::try_from(request.host.clone()).expect("a name");
    let checked = verifier.expect("a verifier").verify_server_cert(
        &header("certificate"),
        &[],
        &server,
        &[],
        UnixTime::now(),
    );
    match checked {
        Ok(_) => "accepted".to_owned(),
        Err(error) => format!("{error:?}"),
    }
}
