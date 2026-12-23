//! One question to a server: what is sent, and what the answer is judged by.

use crate::Load;
use crate::{Answer, Failure, FileKind, MOST_REDIRECTS, Refusal, Request, Rules, Text};
use crate::{contactable, content_type, redirect, retry};
use std::time::Duration;
use web_address::{Site, WebAddress};

/// What is asked for.
#[derive(Clone, Debug)]
pub enum Purpose {
    Page,
    /// For a page of this site.
    File(FileKind, Option<Site>),
}

/// It also knows what was asked before it to get the same page or file.
#[derive(Clone, Debug)]
pub struct Question {
    rules: Rules,
    purpose: Purpose,
    load: Load,
    /// As it was typed, or as the server that sent us here named it.
    named: WebAddress,
    address: WebAddress,
    request: Request,
    tried: Tried,
}

/// What was done already to get one page or file, wherever it has moved since.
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
    /// Its contents go to a page process, with this unless it is a picture.
    PassOn(Option<Text>),
    /// It is dropped, and this is asked in its place, after a wait.
    Ask {
        question: Box<Question>,
        wait: Duration,
    },
}

impl Question {
    /// The question for what is at this address, if that may be contacted at all. An
    /// `http` address is asked for over HTTPS.
    pub fn new(
        rules: &Rules,
        address: &WebAddress,
        purpose: Purpose,
        load: Load,
    ) -> Result<Question, Refusal> {
        if !matches!(address.scheme(), "https" | "http") {
            return Err(Refusal::Scheme);
        }
        let named = address.clone();
        let address = address.clone().over_https().ok_or(Refusal::TooLong)?;
        let host = contactable(&address)?;
        let (accept, packing) = match &purpose {
            Purpose::Page => ("text/html", "gzip"),
            Purpose::File(FileKind::StyleSheet, _) => ("text/css", "gzip"),
            Purpose::File(FileKind::Picture, _) => ("image/png,image/jpeg,image/gif", "identity"),
        };
        let mut headers = vec![
            ("Host", host.as_str()),
            ("User-Agent", &rules.user_agent),
            ("Accept", accept),
            ("Accept-Language", "en-US,en;q=0.9"),
            ("Accept-Encoding", packing),
            ("Sec-GPC", "1"),
        ];
        if load == Load::Reload {
            headers.push(("Cache-Control", "no-cache"));
        }
        let headers = headers.into_iter();
        let request = Request {
            target: address.path_and_query(),
            headers: headers
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect(),
            new_connection: false,
            host,
        };
        Ok(Question {
            rules: rules.clone(),
            purpose,
            load,
            named,
            address,
            request,
            tried: Tried::default(),
        })
    }

    /// The address asked at, over HTTPS, with its fragment.
    pub fn address(&self) -> &WebAddress {
        &self.address
    }

    /// The address as it was named, which may be with `http`.
    pub fn named(&self) -> &WebAddress {
        &self.named
    }

    /// Where this answer sends its visitor, whether or not we follow.
    pub fn leads_to(&self, answer: &Answer) -> Option<WebAddress> {
        redirect::new_address(&self.address, answer).ok().flatten()
    }

    /// Whether a server sent us here from another address.
    pub fn has_moved(&self) -> bool {
        self.tried.redirects > 0
    }

    pub fn request(&self) -> &Request {
        &self.request
    }

    /// The server asked. The port is always the same.
    pub fn server(&self) -> &str {
        &self.request.host
    }

    /// What becomes of this answer. A page that says something went wrong, such as
    /// 404, is shown like any other.
    pub fn judge(&self, answer: &Answer) -> Result<Next, Refusal> {
        if let Purpose::File(_, site) = &self.purpose
            && *site != self.address.site()
            && is_kept_back(answer)
        {
            return Err(Refusal::KeptBack);
        }
        if let Some(address) = redirect::new_address(&self.address, answer)? {
            return Ok(Next::Ask {
                question: Box::new(self.follow(&address)?),
                wait: Duration::ZERO,
            });
        }
        if let Some(wait) = retry::short_wait(answer).filter(|_| !self.tried.waited) {
            let mut question = Box::new(self.clone());
            question.tried.waited = true;
            return Ok(Next::Ask { question, wait });
        }
        if matches!(answer.status, 206 | 304) {
            return Err(Refusal::NotAsked);
        }
        let types = || answer.values("content-type");
        let (name, other) = match &self.purpose {
            Purpose::Page => {
                let kind = content_type::other_kind(types());
                ("text/html", Refusal::NotHtml(kind))
            }
            Purpose::File(FileKind::StyleSheet, _) if !(200..300).contains(&answer.status) => {
                return Err(Refusal::NotFound);
            }
            Purpose::File(FileKind::StyleSheet, _) => ("text/css", Refusal::NotCss),
            // We never offer to take one packed. Its own first bytes say what it is.
            Purpose::File(FileKind::Picture, _) => {
                let packed = is_gzip(answer)?;
                return (!packed)
                    .then_some(Next::PassOn(None))
                    .ok_or(Refusal::Packing);
            }
        };
        let declared = content_type::only(name, types()).ok_or(other)?;
        Ok(Next::PassOn(Some(Text {
            address: self.address.clone(),
            charset: declared.charset,
            gzip: is_gzip(answer)?,
        })))
    }

    /// What is asked after a request without an answer. Otherwise the failure stands,
    /// and nothing is asked again unless the person says so.
    pub fn after(&self, failure: Failure) -> Result<Question, Failure> {
        if failure != Failure::KeptConnectionEnded || self.tried.reconnected {
            return Err(failure);
        }
        let mut again = self.clone();
        again.tried.reconnected = true;
        // Another kept one may have ended in the same way.
        again.request.new_connection = true;
        Ok(again)
    }

    /// The question for the address this has moved to, judged like any other.
    fn follow(&self, address: &WebAddress) -> Result<Question, Refusal> {
        if self.tried.redirects == MOST_REDIRECTS {
            return Err(Refusal::TooManyRedirects);
        }
        Ok(Question {
            tried: Tried {
                redirects: self.tried.redirects + 1,
                ..self.tried
            },
            ..Question::new(&self.rules, address, self.purpose.clone(), self.load)?
        })
    }
}

/// Whether the server says that only pages of its own site may use this, by
/// `Cross-Origin-Resource-Policy`. `same-site` would let its other subdomains too, which
/// we cannot tell from strangers (decision record 0010). Read more strictly than the
/// standard does: one such word among others is enough.
fn is_kept_back(answer: &Answer) -> bool {
    let values = answer.values("cross-origin-resource-policy");
    let mut words = values.flat_map(|value| value.split(|&byte| byte == b','));
    words.any(|word| {
        let is = |policy: &[u8]| word.trim_ascii().eq_ignore_ascii_case(policy);
        is(b"same-origin") || is(b"same-site")
    })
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
