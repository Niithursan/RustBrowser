//! What the browser decides about real websites in the own engine (decision records
//! 0008 and 0010): which addresses are contacted, every word a request says, and
//! which answers may be passed on to a page process.
//!
//! It decides and touches nothing: no name is looked up and nothing is sent here.
//! [`Request`] goes to the library that fetches, and an [`Answer`] or a [`Failure`]
//! comes back. All three are plain values, because that library will run in a
//! process of its own.

mod content_type;
mod contents;
mod exchange;
mod public;
mod redirect;
mod retry;

pub use contents::{End, MOST_CONTENTS, PageContents};
pub use exchange::{Answer, CertificateProblem, Failure, HTTPS_PORT, Request};
pub use public::is_public;

use std::net::IpAddr;
use std::time::Duration;
use web_address::{Host, WebAddress};

/// The most redirects followed for one page.
pub const MOST_REDIRECTS: u8 = 20;

/// Why the browser does not open an address, or does not pass an answer on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Neither `https` nor `http`.
    Scheme,
    /// A username or password in the address.
    Login,
    /// A port other than 443.
    Port,
    /// Over the longest address, `web_address::MAX_ADDRESS`, once it is `https`.
    TooLong,
    /// A name of this computer or the local network.
    LocalName,
    /// A number outside the public internet.
    NotPublic,
    /// The page has moved, but not to one address that can be read.
    NoNewAddress,
    /// The page has moved more than [`MOST_REDIRECTS`] times in a row.
    TooManyRedirects,
    /// An answer to a question we did not ask: a part of a page, or that a page has
    /// not changed.
    NotAsked,
    /// Anything but an HTML page.
    NotHtml,
    /// Packed in a way we did not offer.
    Packing,
}

/// Why a page is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Open,
    Reload,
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

    /// The request for the page at this address, if it may be contacted at all. An
    /// `http` address is asked for over HTTPS.
    pub fn ask_for_page(&self, address: &WebAddress, load: Load) -> Result<PageRequest, Refusal> {
        if !matches!(address.scheme(), "https" | "http") {
            return Err(Refusal::Scheme);
        }
        let address = address.clone().over_https().ok_or(Refusal::TooLong)?;
        let host = contactable(&address)?;
        let mut headers = vec![
            ("Host", host.clone()),
            ("User-Agent", self.user_agent.clone()),
            ("Accept", "text/html".to_owned()),
            ("Accept-Language", "en-US,en;q=0.9".to_owned()),
            ("Accept-Encoding", "gzip".to_owned()),
            ("Sec-GPC", "1".to_owned()),
        ];
        if load == Load::Reload {
            headers.push(("Cache-Control", "no-cache".to_owned()));
        }
        let headers = headers.into_iter();
        let request = Request {
            host,
            target: address.path_and_query(),
            headers: headers
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
            new_connection: false,
        };
        Ok(PageRequest {
            rules: self.clone(),
            load,
            address,
            request,
            tried: Tried::default(),
        })
    }
}

/// The server of an `https` address, if the address itself says nothing against
/// contacting it. Which number a name leads to is judged when it is looked up.
fn contactable(address: &WebAddress) -> Result<String, Refusal> {
    if address.has_login() {
        return Err(Refusal::Login);
    }
    if address.port() != Some(HTTPS_PORT) {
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

/// One request for a page: what is sent, and what the answer is judged by. It also
/// knows what was asked for before it to open the same page.
#[derive(Clone, Debug)]
pub struct PageRequest {
    rules: Rules,
    load: Load,
    address: WebAddress,
    request: Request,
    tried: Tried,
}

/// What was done already to open one page, wherever it has moved since.
#[derive(Clone, Copy, Debug, Default)]
struct Tried {
    redirects: u8,
    /// A busy server was given the time it asked for.
    waited: bool,
    /// A kept connection had ended, and a new one was asked for.
    reconnected: bool,
}

/// What the browser does with an answer.
#[derive(Clone, Debug)]
pub enum Next {
    /// Its contents go to a page process.
    Show(Page),
    /// It is dropped, and this is asked for in its place, after a wait.
    Ask {
        request: PageRequest,
        wait: Duration,
    },
}

/// What a page process is told about a page besides its contents. Decision record
/// 0010 lists all of it: the status and the other headers stay with the browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub address: WebAddress,
    /// The text encoding the server declared, as it wrote it.
    pub charset: Option<String>,
    /// The contents are packed with gzip.
    pub gzip: bool,
}

impl PageRequest {
    /// The address asked for, over HTTPS, with its fragment.
    pub fn address(&self) -> &WebAddress {
        &self.address
    }

    pub fn request(&self) -> &Request {
        &self.request
    }

    /// What becomes of this answer. A page that says something went wrong, such as
    /// 404, is shown like any other.
    pub fn judge(&self, answer: &Answer) -> Result<Next, Refusal> {
        if let Some(address) = redirect::new_address(&self.address, answer)? {
            return Ok(Next::Ask {
                request: self.follow(&address)?,
                wait: Duration::ZERO,
            });
        }
        if let Some(wait) = retry::short_wait(answer).filter(|_| !self.tried.waited) {
            let request = PageRequest {
                tried: Tried {
                    waited: true,
                    ..self.tried
                },
                ..self.clone()
            };
            return Ok(Next::Ask { request, wait });
        }
        if matches!(answer.status, 206 | 304) {
            return Err(Refusal::NotAsked);
        }
        let html = content_type::html(answer.values("content-type")).ok_or(Refusal::NotHtml)?;
        Ok(Next::Show(Page {
            address: self.address.clone(),
            charset: html.charset,
            gzip: is_gzip(answer)?,
        }))
    }

    /// What is asked for after a request without an answer. Otherwise the failure
    /// stands, and nothing is asked again unless the person says so.
    pub fn after(&self, failure: Failure) -> Result<PageRequest, Failure> {
        if failure != Failure::KeptConnectionEnded || self.tried.reconnected {
            return Err(failure);
        }
        let mut again = self.clone();
        again.tried.reconnected = true;
        // Another kept one may have ended in the same way.
        again.request.new_connection = true;
        Ok(again)
    }

    /// The request for the address this page has moved to, judged like any other.
    fn follow(&self, address: &WebAddress) -> Result<PageRequest, Refusal> {
        if self.tried.redirects == MOST_REDIRECTS {
            return Err(Refusal::TooManyRedirects);
        }
        Ok(PageRequest {
            tried: Tried {
                redirects: self.tried.redirects + 1,
                ..self.tried
            },
            ..self.rules.ask_for_page(address, self.load)?
        })
    }
}

/// Whether the contents are packed, in the one way we offer. Nobody would unpack
/// what is packed for the transfer alone, which we never ask for.
fn is_gzip(answer: &Answer) -> Result<bool, Refusal> {
    let is = |value: &[u8], word: &str| value.trim_ascii().eq_ignore_ascii_case(word.as_bytes());
    let mut transfers = answer.values("transfer-encoding");
    let in_chunks = transfers.next().is_none_or(|value| is(value, "chunked"));
    if !in_chunks || transfers.next().is_some() {
        return Err(Refusal::Packing);
    }
    let mut packings = answer.values("content-encoding");
    match (packings.next(), packings.next()) {
        (None, _) => Ok(false),
        (Some(one), None) if is(one, "gzip") || is(one, "x-gzip") => Ok(true),
        (Some(one), None) if is(one, "identity") || is(one, "") => Ok(false),
        _ => Err(Refusal::Packing),
    }
}

#[cfg(test)]
mod tests;
