//! Which text encoding a page or a style sheet is in, and reading it. The decoders are
//! `encoding_rs`'s, which follow the Encoding standard; every encoding there is one a
//! page may use.

use crate::html::declaration::{self, Found, Search};
use encoding_rs::{CoderResult, Decoder, Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

/// The encoding with this name, in any of the ways to write it.
pub fn named(label: &str) -> Option<&'static Encoding> {
    Encoding::for_label(label.as_bytes())
}

/// The same for a name in the text itself. It was found by reading ASCII, so the text is
/// not in UTF-16 whatever it says; the standard has a meaning for that.
pub fn named_inside(label: &str) -> Option<&'static Encoding> {
    let encoding = named(label)?;
    let is_utf_16 = encoding == UTF_16BE || encoding == UTF_16LE;
    Some(if is_utf_16 { UTF_8 } else { encoding })
}

/// Adds the text of the next bytes to `out`. A character cut off at their end waits for
/// the rest, and what cannot be read becomes U+FFFD.
fn decode(decoder: &mut Decoder, mut bytes: &[u8], last: bool, out: &mut String) {
    /// More than any one step of a decoder writes.
    const SOME_ROOM: usize = 1024;
    loop {
        out.reserve(bytes.len().max(SOME_ROOM));
        let (result, read, _) = decoder.decode_to_string(bytes, out, last);
        if result == CoderResult::InputEmpty {
            return;
        }
        bytes = bytes.get(read..).unwrap_or_default();
    }
}

/// Reads a style sheet's text, and says which encoding that was in if anything declared
/// it: a byte order mark, its server, the sheet itself, or what uses it (`fallback`).
pub fn style_sheet(
    bytes: &[u8],
    declared: Option<&str>,
    fallback: Option<&'static Encoding>,
) -> (String, Option<&'static Encoding>) {
    let mark = Encoding::for_bom(bytes);
    let bytes = bytes.get(mark.map_or(0, |(_, length)| length)..);
    let bytes = bytes.unwrap_or_default();
    let encoding = mark
        .map(|(encoding, _)| encoding)
        .or_else(|| declared.and_then(named))
        .or_else(|| named_in_style_sheet(bytes))
        .or(fallback);
    let mut text = String::new();
    match encoding {
        Some(encoding) => {
            let mut decoder = encoding.new_decoder_without_bom_handling();
            decode(&mut decoder, bytes, true, &mut text);
        }
        None => {
            Guess::default().add(bytes, true, &mut text);
        }
    }
    (text, encoding)
}

/// The encoding in an `@charset` rule at the very start, which has to be written exactly
/// like this.
fn named_in_style_sheet(bytes: &[u8]) -> Option<&'static Encoding> {
    const LOOKED_AT: usize = 1024;
    let start = bytes.get(..LOOKED_AT).unwrap_or(bytes);
    let label = start.strip_prefix(b"@charset \"")?;
    let end = label.iter().position(|&byte| byte == b'"')?;
    let (label, rest) = label.split_at(end);
    let label = std::str::from_utf8(label).ok()?;
    named_inside(label).filter(|_| rest.starts_with(b"\";"))
}

/// Text whose encoding nobody declared: UTF-8 if the first character that is not ASCII
/// is right in it, or else windows-1252. Up to there both say the same.
#[derive(Debug, Default)]
struct Guess {
    /// What came of that character.
    held: Vec<u8>,
}

impl Guess {
    /// Adds the text of the next bytes to `out`, and gives the decoder for those after
    /// them once it is known.
    fn add(&mut self, bytes: &[u8], last: bool, out: &mut String) -> Option<Decoder> {
        let mut bytes = bytes;
        if self.held.is_empty() {
            let ascii = Encoding::ascii_valid_up_to(bytes);
            let (before, rest) = bytes.split_at(ascii);
            out.push_str(&String::from_utf8_lossy(before));
            bytes = rest;
        }
        self.held.extend(bytes);
        let encoding = match std::str::from_utf8(&self.held) {
            Ok("") => return None,
            Ok(_) => UTF_8,
            Err(error) if error.valid_up_to() > 0 => UTF_8,
            // The rest of the character has not come.
            Err(error) if error.error_len().is_none() && !last => return None,
            Err(_) => WINDOWS_1252,
        };
        let mut decoder = encoding.new_decoder_without_bom_handling();
        decode(&mut decoder, &std::mem::take(&mut self.held), last, out);
        Some(decoder)
    }
}

/// The most bytes of a page that are decoded at once.
const AT_ONCE: usize = 16 * 1024;

/// Reads a page's text from its bytes, which come in pieces.
#[derive(Debug)]
pub struct PageText {
    state: State,
    /// The page's encoding, once it is known and if anything declared it.
    encoding: Option<&'static Encoding>,
    /// What is not read yet, from `at` on: all that came while the encoding is not known.
    held: Vec<u8>,
    at: usize,
    ended: bool,
}

#[derive(Debug)]
enum State {
    Looking(Box<Looking>),
    Guessing(Guess),
    Reading(Decoder),
    Ended,
}

/// How reading a page's text went on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// There can be more to read right away.
    Some,
    /// It needs more bytes.
    Waiting,
    End,
}

/// Finds out a page's encoding.
#[derive(Debug)]
struct Looking {
    /// What the server said.
    declared: Option<&'static Encoding>,
    search: Search,
    /// How much the search has.
    searched: usize,
}

impl Looking {
    /// The encoding, if anything declares one, and how long the byte order mark is.
    /// `None` when that takes more of the page than this.
    fn look(&mut self, page: &[u8], is_all: bool) -> Option<(Option<&'static Encoding>, usize)> {
        const LONGEST_MARK: usize = 3;
        const LITTLE: &[u8] = b"<\0?\0x\0";
        const BIG: &[u8] = b"\0<\0?\0x";
        let there = |length| is_all || page.len() >= length;
        if !there(LONGEST_MARK) {
            return None;
        }
        if let Some((encoding, length)) = Encoding::for_bom(page) {
            return Some((Some(encoding), length));
        }
        if self.declared.is_some() {
            return Some((self.declared, 0));
        }
        // An XML declaration in UTF-16.
        if !there(LITTLE.len()) {
            return None;
        }
        if page.starts_with(LITTLE) {
            return Some((Some(UTF_16LE), 0));
        }
        if page.starts_with(BIG) {
            return Some((Some(UTF_16BE), 0));
        }
        self.search
            .add(page.get(self.searched..).unwrap_or_default());
        self.searched = page.len();
        if is_all {
            self.search.end();
        }
        match self.search.go_on() {
            Found::NotYet => None,
            Found::This(encoding) => Some((Some(encoding), 0)),
            Found::Nothing => Some((declaration::in_xml_declaration(page), 0)),
        }
    }
}

impl PageText {
    pub fn new(declared: Option<&str>) -> PageText {
        PageText {
            state: State::Looking(Box::new(Looking {
                declared: declared.and_then(named),
                search: Search::new(),
                searched: 0,
            })),
            encoding: None,
            held: Vec::new(),
            at: 0,
            ended: false,
        }
    }

    /// The page's encoding, once it is known and if anything declared it.
    pub fn encoding(&self) -> Option<&'static Encoding> {
        self.encoding
    }

    pub fn add(&mut self, bytes: &[u8]) {
        self.held.extend(bytes);
    }

    /// What is left at the end stands for one character that cannot be read.
    pub fn end(&mut self) {
        self.ended = true;
    }

    /// Adds some of the text to `out`.
    pub fn read(&mut self, out: &mut String) -> Read {
        if let State::Looking(looking) = &mut self.state {
            let Some((encoding, mark)) = looking.look(&self.held, self.ended) else {
                return Read::Waiting;
            };
            self.encoding = encoding;
            self.at = mark;
            self.state = match encoding {
                Some(encoding) => State::Reading(encoding.new_decoder_without_bom_handling()),
                None => State::Guessing(Guess::default()),
            };
        }
        let rest = self.held.get(self.at..).unwrap_or_default();
        let bytes = rest.get(..AT_ONCE).unwrap_or(rest);
        let is_all = bytes.len() == rest.len();
        if bytes.is_empty() && !self.ended {
            return Read::Waiting;
        }
        let last = is_all && self.ended;
        match &mut self.state {
            State::Guessing(guess) => {
                if let Some(decoder) = guess.add(bytes, last, out) {
                    self.state = State::Reading(decoder);
                }
            }
            State::Reading(decoder) => decode(decoder, bytes, last, out),
            State::Looking(_) | State::Ended => return Read::End,
        }
        self.at += bytes.len();
        if is_all {
            self.held.clear();
            self.at = 0;
        }
        if last {
            self.state = State::Ended;
        }
        Read::Some
    }
}
