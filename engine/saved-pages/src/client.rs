//! Asks sites for the files of their pages, one at a time, with pauses, and only for what
//! their `robots.txt` allows programs.

use crate::folder::{Got, kept_headers};
use crate::list::people_only;
use crate::robots::Robots;
use fetching::{Cancel, Fetcher};
use request_rules::{Answer, Request};
use std::collections::HashMap;
use std::thread::sleep;
use std::time::{Duration, Instant};
use web_address::WebAddress;

/// Honest, but without the names of this project and its owner: a person runs this a few
/// times in the life of a page.
const NAME: &str = "GenericReader/1.0";
/// Wikimedia asks programs to say where their people can be reached. The owner agreed to
/// that for Wikimedia alone (2026-12-26).
const NAME_FOR_WIKIMEDIA: &str = "GenericReader/1.0 (+https://github.com/Niithursan/RustBrowser)";
/// Between two requests to one server, unless it asks for more.
const PAUSE: Duration = Duration::from_secs(2);
/// A server that asks for longer pauses than this is not asked at all.
const LONGEST_PAUSE: Duration = Duration::from_secs(120);
/// How long a busy server is left alone if it does not say.
const BUSY: Duration = Duration::from_secs(60);
const MOST_REDIRECTS: usize = 10;
const MOST_BYTES: usize = 64 * 1024 * 1024;

/// What a file is for, which decides what the request says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Page,
    Picture,
    Other,
}

/// Why there is no file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Its server may not be asked for it. The page is saved without it.
    NotAsked(String),
    /// It should have come. The page is not saved, as nobody would notice later.
    Failed(String),
}

impl<T: Into<String>> From<T> for Missing {
    fn from(why: T) -> Missing {
        Missing::Failed(why.into())
    }
}

/// How one request over the network is made. Tests have a site of their own.
pub trait Network {
    fn fetch(&mut self, request: &Request) -> Result<(Answer, Vec<u8>), String>;
    fn pause(&mut self, time: Duration);
}

/// The real one.
#[derive(Default)]
pub struct Internet {
    /// One for each server, as the browser has one for each site.
    fetchers: HashMap<String, Fetcher>,
}

impl Network for Internet {
    fn fetch(&mut self, request: &Request) -> Result<(Answer, Vec<u8>), String> {
        let failed = |failure| format!("{}{}: {failure:?}", request.host, request.target);
        if !self.fetchers.contains_key(&request.host) {
            let fetcher = Fetcher::new().map_err(failed)?;
            self.fetchers.insert(request.host.clone(), fetcher);
        }
        let fetcher = &self.fetchers[&request.host];
        let (answer, mut contents) = fetcher.fetch(request, &Cancel::default()).map_err(failed)?;
        let mut bytes = Vec::new();
        while let Some(piece) = contents.next_piece().map_err(failed)? {
            bytes.extend_from_slice(piece);
            if bytes.len() > MOST_BYTES {
                return Err(format!("{}{}: too long", request.host, request.target));
            }
        }
        Ok((answer, bytes))
    }

    fn pause(&mut self, time: Duration) {
        sleep(time);
    }
}

pub struct Client<N> {
    network: N,
    /// What each server asks of programs, or why it is not asked for anything.
    rules: HashMap<String, Result<Robots, Missing>>,
    /// When the last answer of each had arrived.
    last: HashMap<String, Instant>,
    /// What was asked for already, or saved the same day: many pages of a site share it.
    known: HashMap<String, Got>,
}

impl<N: Network> Client<N> {
    pub fn new(network: N) -> Client<N> {
        Client {
            network,
            rules: HashMap::new(),
            last: HashMap::new(),
            known: HashMap::new(),
        }
    }

    /// Has these files used again instead of asked for.
    pub fn know(&mut self, files: impl IntoIterator<Item = Got>) {
        self.known
            .extend(files.into_iter().map(|got| (got.address.clone(), got)));
    }

    /// What is at this address.
    pub fn get(&mut self, address: &str, kind: Kind) -> Result<Got, Missing> {
        if let Some(got) = self.known.get(address) {
            return Ok(got.clone());
        }
        let got = self.ask(address, kind)?;
        self.know([got.clone()]);
        Ok(got)
    }

    fn ask(&mut self, address: &str, kind: Kind) -> Result<Got, Missing> {
        let mut at = readable(address)?;
        let mut waited = false;
        for _ in 0..=MOST_REDIRECTS {
            let (host, robots) = self.meet(&at)?;
            if !robots.allows(&at.path_and_query()) {
                let why = "its robots.txt does not allow programs";
                return Err(Missing::NotAsked(why.to_owned()));
            }
            let request = request(&host, &at.path_and_query(), kind);
            let (answer, bytes) = self.send(&request, robots.delay)?;
            if matches!(answer.status, 429 | 503) && !waited {
                waited = true;
                let wait = word(&answer, "retry-after").and_then(|value| value.parse().ok());
                let wait = wait.map_or(BUSY, Duration::from_secs);
                if wait > LONGEST_PAUSE {
                    return Err(format!("busy for {} s", wait.as_secs()).into());
                }
                self.network.pause(wait);
                continue;
            }
            if let Some(to) = leads_to(&at, &answer)? {
                at = to;
                continue;
            }
            if matches!(answer.status, 429 | 500..) {
                return Err(format!("its server answered {}", answer.status).into());
            }
            let moved = at.as_str() != address;
            return Ok(Got {
                address: address.to_owned(),
                moved_to: moved.then(|| at.as_str().to_owned()),
                status: answer.status,
                headers: kept_headers(text_headers(&answer)),
                bytes,
            });
        }
        Err("too many redirects".into())
    }

    /// The server of this address, and its rules, which are read before anything else is
    /// asked there and only once.
    fn meet(&mut self, address: &WebAddress) -> Result<(String, Robots), Missing> {
        let host = address.host().ok_or("no server")?.to_string();
        if !self.rules.contains_key(&host) {
            let robots = self.robots(&host);
            self.rules.insert(host.clone(), robots);
        }
        let robots = self.rules[&host].clone()?;
        Ok((host, robots))
    }

    /// RFC 9309: a file that is not there allows everything, and one that cannot be read
    /// now allows nothing. It may be at another address.
    fn robots(&mut self, host: &str) -> Result<Robots, Missing> {
        let mut at = readable(&format!("https://{host}/robots.txt"))?;
        for _ in 0..=MOST_REDIRECTS {
            let host = at.host().ok_or("no server")?.to_string();
            let request = request(&host, &at.path_and_query(), Kind::Other);
            let (answer, bytes) = self.send(&request, None)?;
            let got = Got {
                address: at.as_str().to_owned(),
                moved_to: None,
                status: answer.status,
                headers: text_headers(&answer),
                bytes,
            };
            let robots = match answer.status {
                200..=299 => Robots::read(&String::from_utf8_lossy(&got.unpacked()?)),
                400..=499 if answer.status != 429 => Robots::default(),
                status => match leads_to(&at, &answer)? {
                    Some(to) => {
                        at = to;
                        continue;
                    }
                    None => return Err(format!("its robots.txt answered {status}").into()),
                },
            };
            let delay = robots.delay.unwrap_or_default();
            if delay > LONGEST_PAUSE {
                let why = format!("it wants {} s between requests", delay.as_secs());
                return Err(Missing::NotAsked(why));
            }
            return Ok(robots);
        }
        Err("its robots.txt moves in circles".into())
    }

    fn send(
        &mut self,
        request: &Request,
        delay: Option<Duration>,
    ) -> Result<(Answer, Vec<u8>), String> {
        if let Some(last) = self.last.get(&request.host) {
            let pause = delay.unwrap_or_default().max(PAUSE);
            self.network.pause(pause.saturating_sub(last.elapsed()));
        }
        eprintln!("    {}{}", request.host, request.target);
        let answered = self.network.fetch(request);
        self.last.insert(request.host.clone(), Instant::now());
        answered
    }
}

/// Where a redirect leads.
fn leads_to(from: &WebAddress, answer: &Answer) -> Result<Option<WebAddress>, Missing> {
    let to = word(answer, "location").filter(|_| matches!(answer.status, 301..=303 | 307 | 308));
    let Some(to) = to else { return Ok(None) };
    let to = from
        .resolve(to)
        .map_err(|e| format!("moved to {to:?}: {e:?}"))?;
    readable(to.as_str()).map(Some)
}

/// An address that may be asked, over HTTPS and without its fragment.
fn readable(address: &str) -> Result<WebAddress, Missing> {
    let not_asked = |why: &str| Missing::NotAsked(why.to_owned());
    let read = WebAddress::parse(address).map_err(|e| not_asked(&format!("{e:?}")))?;
    if people_only(&read) {
        return Err(not_asked("this site wants no programs"));
    }
    if !matches!(read.scheme(), "https" | "http") || read.has_login() {
        return Err(not_asked("not a website's address"));
    }
    let read = read.over_https().ok_or_else(|| not_asked("too long"))?;
    if read.port() != Some(443) {
        return Err(not_asked("not at the usual port"));
    }
    Ok(read.without_fragment())
}

fn request(host: &str, target: &str, kind: Kind) -> Request {
    let (accept, packing) = match kind {
        Kind::Page => ("text/html", "gzip"),
        Kind::Picture => ("*/*", "identity"),
        Kind::Other => ("*/*", "gzip"),
    };
    let headers = [
        ("Host", host),
        ("User-Agent", name_for(host)),
        ("Accept", accept),
        ("Accept-Language", "en-US,en;q=0.9"),
        ("Accept-Encoding", packing),
    ];
    let headers = headers.into_iter();
    Request {
        host: host.to_owned(),
        target: target.to_owned(),
        headers: headers
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect(),
        // Pauses are longer than most servers keep one.
        new_connection: true,
    }
}

fn name_for(host: &str) -> &'static str {
    let theirs = |site: &str| {
        let below = host.strip_suffix(site);
        below.is_some_and(|below| below.is_empty() || below.ends_with('.'))
    };
    if ["wikipedia.org", "wikimedia.org"].into_iter().any(theirs) {
        NAME_FOR_WIKIMEDIA
    } else {
        NAME
    }
}

fn text_headers(answer: &Answer) -> Vec<(String, String)> {
    let headers = answer.headers.iter();
    let text = |value: &[u8]| String::from_utf8_lossy(value).into_owned();
    headers
        .map(|(name, value)| (name.clone(), text(value)))
        .collect()
}

fn word<'a>(answer: &'a Answer, name: &'a str) -> Option<&'a str> {
    let value = answer.values(name).next()?;
    std::str::from_utf8(value).ok().map(str::trim)
}

#[cfg(test)]
mod tests;
