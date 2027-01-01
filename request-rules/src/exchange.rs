//! What the browser and the library that fetches tell each other.

/// The only port contacted for a page and its files.
pub const HTTPS_PORT: u16 = 443;
/// The only one contacted for what a certificate names.
pub const HTTP_PORT: u16 = 80;

/// One `GET` over HTTPS, completely written by the browser. Nothing may be added
/// to it but what the connection itself needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// The server: a name, or a number, with brackets around one of IPv6. Its
    /// certificate has to be for this.
    pub host: String,
    /// The path and the query.
    pub target: String,
    /// All of them, `Host` too.
    pub headers: Vec<(String, String)>,
    /// Not to be sent over a connection kept from an earlier request.
    pub new_connection: bool,
}

/// How a server's answer starts. Its contents come after it, in pieces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    /// The names are in lower case; one may appear several times.
    pub headers: Vec<(String, Vec<u8>)>,
}

impl Answer {
    /// Every value of the header with this name, which is in lower case.
    pub fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a [u8]> {
        let headers = self.headers.iter();
        headers.filter_map(move |(header, value)| (header == name).then_some(&value[..]))
    }
}

/// Why a request got no answer, or its contents ended too early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Not a request the rules could have written.
    Request,
    /// No server has this name, or it could not be looked up.
    NameNotFound,
    /// The name leads only to addresses outside the public internet.
    NotPublic,
    /// The server could not be reached.
    NoConnection,
    /// No answer had started in time. That counts from the first moment, so from looking
    /// up the name and connecting too. If the time ran out while the certificate was
    /// checked, it is [`CertificateProblem::Other`].
    NoAnswer,
    /// The server could not show that it is the one asked for.
    Certificate(CertificateProblem),
    /// No encrypted connection came about for another reason.
    Encryption,
    /// The answer breaks the rules of HTTP.
    BadAnswer,
    /// The headers of the answer take more room than is read.
    LongHeaders,
    /// A connection kept from an earlier request ended before any of the answer had
    /// arrived. Servers close those when they like, so asking again may well help.
    KeptConnectionEnded,
    /// The connection ended before all of the answer had arrived.
    BrokeOff,
    /// Contents were still missing, and nothing had arrived for too long.
    FellSilent,
    /// The browser ended it.
    Ended,
    /// The process that fetches has ended, and with it all that it was doing. Only the
    /// browser says this: that process cannot any more.
    ProcessEnded,
}

/// What is wrong with a certificate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertificateProblem {
    /// Today is not within its dates.
    Expired,
    /// It does not list the server, or has no list.
    WrongName,
    /// Nobody this computer trusts has issued it.
    UnknownIssuer,
    Revoked,
    /// Any other, and that it could not be checked, or not in time.
    Other,
}
