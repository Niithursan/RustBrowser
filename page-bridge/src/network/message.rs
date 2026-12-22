//! The messages between the browser and the network process, in the format that all
//! locked-down processes share (`frame.rs`), with its checks.
//!
//! The browser says what to ask for; an answer comes back as its start and then its
//! contents in pieces. Nothing else the network process could say is a message: no
//! address, file name, handle or memory size of its choosing reaches the browser.

use crate::frame::{Fields, MessageKind, Numbered, put_bytes, put_text};
pub use crate::frame::{HEADER, ReadError, Refused, VERSION, send};
use request_rules::{Answer, CertificateProblem, Failure, Request};
use std::io::Read;

/// The most contents of an answer in one message, in bytes.
pub const MOST_PIECE: usize = 64 * 1024;
/// The most headers of an answer, and the most room their names and values take.
pub const MOST_HEADERS: usize = 128;
pub const MOST_HEADER_BYTES: usize = 64 * 1024;
/// The most bytes of one request. The longest address has 8,192.
const MOST_REQUEST: usize = 64 * 1024;

/// What kind a message is. The number is what is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ask = 1,
    GoOn = 2,
    Stop = 3,
    Forget = 4,
    Ping = 5,
    Close = 6,
    Started = 101,
    StillHere = 102,
    Answered = 103,
    Piece = 104,
    Whole = 105,
    Failed = 106,
}

impl Kind {
    const ALL: [Kind; 12] = [
        Kind::Ask,
        Kind::GoOn,
        Kind::Stop,
        Kind::Forget,
        Kind::Ping,
        Kind::Close,
        Kind::Started,
        Kind::StillHere,
        Kind::Answered,
        Kind::Piece,
        Kind::Whole,
        Kind::Failed,
    ];
}

impl MessageKind for Kind {
    const MAGIC: u32 = u32::from_le_bytes(*b"RBnw");

    fn number(self) -> u16 {
        self as u16
    }

    fn from_number(number: u16) -> Option<Kind> {
        Kind::ALL.into_iter().find(|&kind| kind as u16 == number)
    }

    fn is_from_browser(self) -> bool {
        (self as u16) < 100
    }

    fn limit(self) -> usize {
        match self {
            Kind::Ask => MOST_REQUEST,
            Kind::GoOn | Kind::Stop | Kind::Forget => 8,
            Kind::Ping => 4,
            Kind::Close => 0,
            Kind::Started => 4,
            Kind::StillHere => 4,
            // A number, the status, how many headers, and two lengths for each.
            Kind::Answered => 8 + 2 + 4 + 8 * MOST_HEADERS + MOST_HEADER_BYTES,
            Kind::Piece => 8 + MOST_PIECE,
            Kind::Whole => 8,
            Kind::Failed => 9,
        }
    }
}

/// From the browser to the network process. Each request has a number, which the
/// browser never uses again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToNetwork {
    /// Send this request. Those with the same `connections` may share connections, and
    /// what TLS remembers of them; no others may.
    Ask {
        id: u64,
        connections: u64,
        request: Request,
    },
    /// The browser has used one more piece of this answer, so another may be sent (see
    /// [`WINDOW`](super::session::WINDOW)).
    GoOn {
        id: u64,
    },
    /// End this request, whatever it is doing. Its last message still comes.
    Stop {
        id: u64,
    },
    /// End every request with these connections, close them and remember nothing.
    Forget {
        connections: u64,
    },
    /// "Are you still there?": answered with [`FromNetwork::StillHere`] and the same
    /// number.
    Ping {
        number: u32,
    },
    Close,
}

/// From the network process to the browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FromNetwork {
    /// The first message. `refused` is the Windows error the process got opening the
    /// file it must not open, or 0 if it opened it.
    Started { refused: u32 },
    /// The answer to [`ToNetwork::Ping`] with this number.
    StillHere { number: u32 },
    /// How the answer to a request starts. Its contents follow, up to `Whole` or `Failed`.
    Answered { id: u64, answer: Answer },
    /// The next contents of an answer, never empty and at most [`MOST_PIECE`].
    Piece { id: u64, bytes: Vec<u8> },
    /// That was all of the answer. The last message about its request.
    Whole { id: u64 },
    /// There is no answer, or no more of it. The last message about its request.
    Failed { id: u64, failure: Failure },
}

impl FromNetwork {
    /// Whether an answer is small enough to be passed on.
    pub fn has_room_for(answer: &Answer) -> bool {
        let sizes = answer.headers.iter();
        let bytes: usize = sizes.map(|(name, value)| name.len() + value.len()).sum();
        answer.headers.len() <= MOST_HEADERS && bytes <= MOST_HEADER_BYTES
    }
}

/// Every failure the network process may name, each at its number.
/// [`Failure::ProcessEnded`] is not one: it can only be said about that process.
const FAILURES: [Failure; 16] = [
    Failure::Request,
    Failure::NameNotFound,
    Failure::NotPublic,
    Failure::NoConnection,
    Failure::NoAnswer,
    Failure::Encryption,
    Failure::BadAnswer,
    Failure::LongHeaders,
    Failure::KeptConnectionEnded,
    Failure::BrokeOff,
    Failure::FellSilent,
    Failure::Certificate(CertificateProblem::Expired),
    Failure::Certificate(CertificateProblem::WrongName),
    Failure::Certificate(CertificateProblem::UnknownIssuer),
    Failure::Certificate(CertificateProblem::Revoked),
    Failure::Certificate(CertificateProblem::Other),
];
/// The number of [`Failure::Ended`], which only a request that was stopped has.
const ENDED: u8 = FAILURES.len() as u8;

fn failure_number(failure: Failure) -> u8 {
    let place = FAILURES.iter().position(|&other| other == failure);
    place.map_or(ENDED, |place| place as u8)
}

fn failure_at(number: u8) -> Result<Failure, Refused> {
    if number == ENDED {
        return Ok(Failure::Ended);
    }
    let failure = FAILURES.get(usize::from(number));
    failure.copied().ok_or(Refused::BadValue)
}

/// Writes messages from one side, numbering them.
#[derive(Debug)]
pub struct Writer(Numbered<Kind>);

impl Writer {
    pub fn new(process: u32) -> Writer {
        Writer(Numbered::new(process))
    }

    /// The bytes of the next message to the network process. `None`, and no message, for
    /// a request that is too long, which the rules never write.
    pub fn to_network(&mut self, message: &ToNetwork) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let kind = match message {
            ToNetwork::Ask {
                id,
                connections,
                request,
            } => {
                out.extend(id.to_le_bytes());
                out.extend(connections.to_le_bytes());
                out.push(u8::from(request.new_connection));
                put_text(&mut out, &request.host);
                put_text(&mut out, &request.target);
                out.extend((request.headers.len() as u32).to_le_bytes());
                for (name, value) in &request.headers {
                    put_text(&mut out, name);
                    put_text(&mut out, value);
                }
                Kind::Ask
            }
            ToNetwork::GoOn { id } => {
                out.extend(id.to_le_bytes());
                Kind::GoOn
            }
            ToNetwork::Stop { id } => {
                out.extend(id.to_le_bytes());
                Kind::Stop
            }
            ToNetwork::Forget { connections } => {
                out.extend(connections.to_le_bytes());
                Kind::Forget
            }
            ToNetwork::Ping { number } => {
                out.extend(number.to_le_bytes());
                Kind::Ping
            }
            ToNetwork::Close => Kind::Close,
        };
        (out.len() <= kind.limit()).then(|| self.0.write(kind, &out))
    }

    /// The bytes of the next message to the browser.
    pub fn to_browser(&mut self, message: &FromNetwork) -> Vec<u8> {
        let mut out = Vec::new();
        let kind = match message {
            FromNetwork::Started { refused } => {
                out.extend(refused.to_le_bytes());
                Kind::Started
            }
            FromNetwork::StillHere { number } => {
                out.extend(number.to_le_bytes());
                Kind::StillHere
            }
            FromNetwork::Answered { id, answer } => {
                out.extend(id.to_le_bytes());
                out.extend(answer.status.to_le_bytes());
                out.extend((answer.headers.len() as u32).to_le_bytes());
                for (name, value) in &answer.headers {
                    put_text(&mut out, name);
                    put_bytes(&mut out, value);
                }
                Kind::Answered
            }
            FromNetwork::Piece { id, bytes } => {
                out.extend(id.to_le_bytes());
                out.extend(bytes);
                Kind::Piece
            }
            FromNetwork::Whole { id } => {
                out.extend(id.to_le_bytes());
                Kind::Whole
            }
            FromNetwork::Failed { id, failure } => {
                out.extend(id.to_le_bytes());
                out.push(failure_number(*failure));
                Kind::Failed
            }
        };
        self.0.write(kind, &out)
    }
}

/// Reads and checks the messages from the other side, in order.
#[derive(Debug)]
pub struct Reader(Numbered<Kind>);

impl Reader {
    pub fn new(process: u32) -> Reader {
        Reader(Numbered::new(process))
    }

    /// Reads the next message from the browser.
    pub fn from_browser(&mut self, input: &mut impl Read) -> Result<ToNetwork, ReadError> {
        let (kind, contents) = self.0.read(input, true)?;
        Ok(read_to_network(kind, &contents)?)
    }

    /// Reads the next message from the network process.
    pub fn from_network(&mut self, input: &mut impl Read) -> Result<FromNetwork, ReadError> {
        let (kind, contents) = self.0.read(input, false)?;
        Ok(read_from_network(kind, contents)?)
    }
}

fn read_to_network(kind: Kind, contents: &[u8]) -> Result<ToNetwork, Refused> {
    let mut fields = Fields::new(contents);
    let message = match kind {
        Kind::Ask => {
            let (id, connections) = (fields.long()?, fields.long()?);
            let new_connection = fields.flag()?;
            let host = fields.text(MOST_REQUEST)?;
            let target = fields.text(MOST_REQUEST)?;
            let headers = (0..fields.word()?)
                .map(|_| Ok((fields.text(MOST_REQUEST)?, fields.text(MOST_REQUEST)?)))
                .collect::<Result<_, Refused>>()?;
            ToNetwork::Ask {
                id,
                connections,
                request: Request {
                    host,
                    target,
                    headers,
                    new_connection,
                },
            }
        }
        Kind::GoOn => ToNetwork::GoOn { id: fields.long()? },
        Kind::Stop => ToNetwork::Stop { id: fields.long()? },
        Kind::Forget => ToNetwork::Forget {
            connections: fields.long()?,
        },
        Kind::Ping => ToNetwork::Ping {
            number: fields.word()?,
        },
        Kind::Close => ToNetwork::Close,
        _ => return Err(Refused::WrongDirection),
    };
    fields.end()?;
    Ok(message)
}

fn read_from_network(kind: Kind, mut contents: Vec<u8>) -> Result<FromNetwork, Refused> {
    let mut fields = Fields::new(&contents);
    let message = match kind {
        Kind::Started => FromNetwork::Started {
            refused: fields.word()?,
        },
        Kind::StillHere => FromNetwork::StillHere {
            number: fields.word()?,
        },
        Kind::Answered => FromNetwork::Answered {
            id: fields.long()?,
            answer: read_answer(&mut fields)?,
        },
        Kind::Piece => {
            let id = fields.long()?;
            // The rest, however long: the kind's limit was checked before it was read.
            let bytes = contents.split_off(8);
            return if bytes.is_empty() {
                Err(Refused::Malformed)
            } else {
                Ok(FromNetwork::Piece { id, bytes })
            };
        }
        Kind::Whole => FromNetwork::Whole { id: fields.long()? },
        Kind::Failed => FromNetwork::Failed {
            id: fields.long()?,
            failure: failure_at(fields.byte()?)?,
        },
        _ => return Err(Refused::WrongDirection),
    };
    fields.end()?;
    Ok(message)
}

fn read_answer(fields: &mut Fields) -> Result<Answer, Refused> {
    // All three digits HTTP has room for.
    let status = fields.half()?;
    if !(100..=999).contains(&status) {
        return Err(Refused::BadValue);
    }
    let count = fields.word()? as usize;
    if count > MOST_HEADERS {
        return Err(Refused::BadValue);
    }
    let mut headers = Vec::with_capacity(count);
    for _ in 0..count {
        let name = fields.text(MOST_HEADER_BYTES)?;
        // The rules look headers up by their names in lower case, so one that is
        // written in another way would be there without being seen.
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(Refused::BadValue);
        }
        if name.bytes().any(|b| b.is_ascii_uppercase()) {
            return Err(Refused::BadValue);
        }
        headers.push((name, fields.bytes()?.to_vec()));
    }
    let answer = Answer { status, headers };
    if !FromNetwork::has_room_for(&answer) {
        return Err(Refused::TooLong);
    }
    Ok(answer)
}

/// Messages no correct network process sends, for its program's misbehaving mode. Only
/// test builds have it.
#[cfg(feature = "misbehave")]
impl Writer {
    /// A failure that does not exist.
    pub fn failure_nobody_knows(&mut self, id: u64) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.push(u8::MAX);
        self.0.write(Kind::Failed, &out)
    }

    /// Skips a message number, so the next message arrives out of order.
    pub fn skip(&mut self) {
        self.0.skip();
    }
}

#[cfg(test)]
mod tests;
