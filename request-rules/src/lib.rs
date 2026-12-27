//! What the browser decides about real websites in the own engine (decision records
//! 0008 and 0010): which addresses are contacted, every word a request says, and
//! which answers may be passed on to a page process.
//!
//! It decides and touches nothing: no name is looked up and nothing is sent here.
//! [`Request`] goes to the library that fetches, and an [`Answer`] or a [`Failure`]
//! comes back. All three are plain values, because that library runs in a process of
//! its own (`network/`).

pub mod content_type;
mod exchange;
pub mod first_bytes;
mod kept;
mod loader;
mod public;
mod question;
mod redirect;
mod retry;

pub use exchange::{Answer, CertificateProblem, Failure, HTTP_PORT, HTTPS_PORT, Request};
pub use loader::{Connections, End, FileId, Impossible, Loader, Part, Reason, RequestId, Step};
pub use public::{is_beside, is_public};

use std::net::IpAddr;
use web_address::{Host, WebAddress};

/// The most redirects followed for one page or file.
pub const MOST_REDIRECTS: u8 = 20;

/// Why the browser does not ask at an address, or does not pass an answer on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Neither `https` nor `http`.
    Scheme,
    /// A username or password in the address.
    Login,
    /// A port other than 443, or than 80 where a certificate names the address.
    Port,
    /// Over the longest address, `web_address::MAX_ADDRESS`, once it is `https`.
    TooLong,
    /// A name of this computer or the local network.
    LocalName,
    /// A number outside the public internet.
    NotPublic,
    /// It has moved, but not to one address that can be read.
    NoNewAddress,
    /// It has moved more than [`MOST_REDIRECTS`] times in a row.
    TooManyRedirects,
    /// An answer to a question we did not ask: a part of something, or that it has
    /// not changed.
    NotAsked,
    /// Anything but HTML, where a page was asked for.
    NotHtml(OtherKind),
    /// Anything but CSS, where a style sheet was asked for.
    NotCss,
    /// The server says that there is no such style sheet, or that something is wrong.
    NotFound,
    /// It does not start like a picture in a format we accept.
    NotPicture,
    /// Another site says that only its own pages may use it.
    KeptBack,
    /// Packed in a way we did not offer.
    Packing,
}

/// What a server sent in place of an HTML page, by its own word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherKind {
    /// It names no type, or several.
    Unclear,
    /// Plain text or another kind of text that other browsers show as a page, XHTML too.
    Text,
    /// Anything else, such as a document or a picture.
    File,
}

/// Why a page is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Open,
    Reload,
}

/// What a page process may ask for. A style sheet goes before a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileKind {
    StyleSheet,
    Picture,
}

/// What a page process is told about a page or a style sheet besides its contents.
/// Decision record 0010 lists all of it: the status and the other headers stay with
/// the browser. About a picture it is told nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    /// Where it was in the end.
    pub address: WebAddress,
    /// The text encoding the server declared, as it wrote it.
    pub charset: Option<String>,
    /// The contents are packed with gzip.
    pub gzip: bool,
}

/// The rules of one build of the browser.
#[derive(Clone, Debug)]
pub struct Rules {
    user_agent: String,
}

impl Rules {
    /// For the browser of this version, such as `0.24.0`. Sites are told the first
    /// two numbers.
    pub fn new(version: &str) -> Rules {
        let mut numbers = version.split('.');
        let (major, minor) = (numbers.next(), numbers.next());
        Rules {
            user_agent: format!(
                "RustBrowser/{}.{}",
                major.unwrap_or_default(),
                minor.unwrap_or("0")
            ),
        }
    }
}

/// The server of an `https` address, if the address itself says nothing against
/// contacting it. Which number a name leads to is judged when it is looked up.
fn contactable(address: &WebAddress) -> Result<String, Refusal> {
    server(address, HTTPS_PORT)
}

/// The server and what to ask it for, at an address that a certificate names for its
/// issuer's own certificate or for whether it was revoked. This computer's check of
/// certificates wants those before it trusts anyone, so any server can name any address.
/// They are signed themselves and therefore fetched without encryption.
pub fn named_by_certificate(address: &str) -> Result<(String, String), Refusal> {
    let address = WebAddress::parse(address).map_err(|_| Refusal::Scheme)?;
    if address.scheme() != "http" {
        return Err(Refusal::Scheme);
    }
    Ok((server(&address, HTTP_PORT)?, address.path_and_query()))
}

fn server(address: &WebAddress, port: u16) -> Result<String, Refusal> {
    if address.has_login() {
        return Err(Refusal::Login);
    }
    if address.port() != Some(port) {
        return Err(Refusal::Port);
    }
    let host = address.host().ok_or(Refusal::Scheme)?;
    let public = match host {
        Host::Domain(name) if is_local(name) => return Err(Refusal::LocalName),
        Host::Domain(_) => true,
        Host::Ipv4(number) => is_public(IpAddr::V4(number)),
        Host::Ipv6(number) => is_public(IpAddr::V6(number)),
    };
    if !public {
        return Err(Refusal::NotPublic);
    }
    Ok(host.to_string())
}

/// `name` is in lower case. A dot at the end only says that it is complete.
fn is_local(name: &str) -> bool {
    let name = name.trim_end_matches('.');
    match name.rsplit_once('.') {
        Some((_, last)) => matches!(last, "localhost" | "local"),
        // `localhost` too.
        None => true,
    }
}

#[cfg(test)]
mod tests;
