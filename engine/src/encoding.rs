//! Which text encoding a page or a style sheet is in, and reading it. The decoders are
//! `encoding_rs`'s, which follow the Encoding standard; every encoding there is one a
//! page may use.

use crate::html::declaration::{self, Found, Search};
use encoding_rs::{
    CoderResult, Decoder, Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252, X_USER_DEFINED,
};

/// The encoding with this name, in any of the ways to write it.
pub fn named(label: &str) -> Option<&'static Encoding> {
    Encoding::for_label(label.as_bytes())
}

/// The same for a name in the text itself. It was found by reading ASCII, so the text is
/// not in UTF-16 whatever it says; the standard has a meaning for that.
pub fn named_inside(label: &str) -> Option<&'static Encoding> {
    let encoding = named(label)?;
    Some(if encoding == UTF_16BE || encoding == UTF_16LE {
        UTF_8
    } else if encoding == X_USER_DEFINED {
        WINDOWS_1252
    } else {
        encoding
    })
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

/// Reads a page's text from its bytes, which come in pieces.
#[derive(Debug)]
pub struct PageText {
    state: State,
    declared: Option<&'static Encoding>,
}

#[derive(Debug)]
enum State {
    /// Finding out its encoding.
    Looking(Box<Looking>),
    Guessing(Guess),
    Reading(Decoder),
    Ended,
}

#[derive(Debug)]
struct Looking {
    /// What the server said.
    declared: Option<&'static Encoding>,
    /// All that came so far, and how much of it the search has.
    held: Vec<u8>,
    searched: usize,
    search: Search,
}

/// What there is to know of a page's encoding.
enum Known {
    /// And how long its byte order mark is.
    This(&'static Encoding, usize),
    Nothing,
}

impl Looking {
    /// `None` when that takes more bytes.
    fn look(&mut self, last: bool) -> Option<Known> {
        const LONGEST_MARK: usize = 3;
        const LITTLE: &[u8] = b"<\0?\0x\0";
        const BIG: &[u8] = b"\0<\0?\0x";
        let there = |length| last || self.held.len() >= length;
        if !there(LONGEST_MARK) {
            return None;
        }
        if let Some((encoding, length)) = Encoding::for_bom(&self.held) {
            return Some(Known::This(encoding, length));
        }
        if let Some(encoding) = self.declared {
            return Some(Known::This(encoding, 0));
        }
        // An XML declaration in UTF-16.
        if !there(LITTLE.len()) {
            return None;
        }
        if self.held.starts_with(LITTLE) {
            return Some(Known::This(UTF_16LE, 0));
        }
        if self.held.starts_with(BIG) {
            return Some(Known::This(UTF_16BE, 0));
        }
        self.search.add(&self.held[self.searched..]);
        self.searched = self.held.len();
        if last {
            self.search.end();
        }
        let encoding = match self.search.go_on() {
            Found::NotYet => return None,
            Found::This(encoding) => Some(encoding),
            Found::Nothing => declaration::in_xml_declaration(&self.held),
        };
        Some(encoding.map_or(Known::Nothing, |encoding| Known::This(encoding, 0)))
    }
}

impl PageText {
    pub fn new(declared: Option<&str>) -> PageText {
        let looking = Looking {
            declared: declared.and_then(named),
            held: Vec::new(),
            searched: 0,
            search: Search::new(),
        };
        PageText {
            state: State::Looking(Box::new(looking)),
            declared: None,
        }
    }

    /// The page's encoding, once it is known and if anything declared it.
    pub fn encoding(&self) -> Option<&'static Encoding> {
        self.declared
    }

    pub fn add(&mut self, bytes: &[u8], out: &mut String) {
        self.read(bytes, false, out);
    }

    /// What is left at the end stands for one character that cannot be read.
    pub fn end(&mut self, out: &mut String) {
        self.read(b"", true, out);
        self.state = State::Ended;
    }

    fn read(&mut self, bytes: &[u8], last: bool, out: &mut String) {
        match &mut self.state {
            State::Looking(looking) => {
                looking.held.extend(bytes);
                let Some(known) = looking.look(last) else {
                    return;
                };
                let held = std::mem::take(&mut looking.held);
                let (state, mark) = match known {
                    Known::This(encoding, mark) => {
                        self.declared = Some(encoding);
                        let decoder = encoding.new_decoder_without_bom_handling();
                        (State::Reading(decoder), mark)
                    }
                    Known::Nothing => (State::Guessing(Guess::default()), 0),
                };
                self.state = state;
                self.read(&held[mark..], last, out);
            }
            State::Guessing(guess) => {
                if let Some(decoder) = guess.add(bytes, last, out) {
                    self.state = State::Reading(decoder);
                }
            }
            State::Reading(decoder) => decode(decoder, bytes, last, out),
            State::Ended => {}
        }
    }
}
