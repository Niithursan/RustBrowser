//! Finding the encoding that a page declares in itself, before it can be read.
//!
//! The standard leaves open how far to look and offers a quick look at the bytes, which
//! takes a `<meta>` inside a script for a real one. This looks with the tokenizer, as
//! other browsers do and the public tests expect: anywhere in the head, and within the
//! first [`LOOKED_AT_LEAST`] bytes also after it.

use super::tokenizer::{Start, Tag, Token, Tokenizer};
use crate::encoding;
use encoding_rs::{Encoding, WINDOWS_1252, X_USER_DEFINED};

/// How much of a page is looked at even when its head is over, in bytes.
pub const LOOKED_AT_LEAST: usize = 1024;

/// Looks through a page as its bytes arrive.
#[derive(Debug)]
pub struct Search {
    tokenizer: Tokenizer,
    in_head: bool,
}

/// How far a search came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// It needs more of the page.
    NotYet,
    This(&'static Encoding),
    Nothing,
}

impl Search {
    pub fn new() -> Search {
        Search {
            tokenizer: Tokenizer::new(),
            in_head: true,
        }
    }

    pub fn add(&mut self, bytes: &[u8]) {
        // Every encoding a declaration can be read in has the ASCII characters at the
        // same bytes. Each byte stays one, so that places in the text are places in the
        // page.
        let character = |&byte: &u8| match byte {
            b'\r' => '\n',
            byte if byte.is_ascii() => char::from(byte),
            _ => '\x7F',
        };
        let text: String = bytes.iter().map(character).collect();
        self.tokenizer.add(&text);
    }

    pub fn end(&mut self) {
        self.tokenizer.end();
    }

    pub fn go_on(&mut self) -> Found {
        loop {
            let (tag, starts) = match self.tokenizer.next_token() {
                None if self.is_over(self.tokenizer.text_position()) => return Found::Nothing,
                None => return Found::NotYet,
                Some(Token::EndOfFile) => return Found::Nothing,
                Some(Token::StartTag(tag)) => (tag, true),
                Some(Token::EndTag(tag)) => (tag, false),
                Some(_) => continue,
            };
            if self.is_over(Some(self.tokenizer.tag_position())) {
                return Found::Nothing;
            }
            if starts {
                if tag.name == "meta"
                    && let Some(encoding) = declared_by(&tag)
                {
                    return Found::This(encoding);
                }
                if let Some(state) = state_after(&tag.name) {
                    self.tokenizer.set_state(state);
                }
            }
            self.in_head &= match tag.name.as_str() {
                "html" | "head" => starts,
                "base" | "link" | "meta" | "noscript" | "object" | "script" | "style" | "title" => {
                    true
                }
                _ => false,
            };
        }
    }

    /// Whether nothing counts any more that starts at this place.
    fn is_over(&self, place: Option<usize>) -> bool {
        !self.in_head && place.is_some_and(|place| place >= LOOKED_AT_LEAST)
    }
}

/// How the contents of an element are read, for those that hold only text.
fn state_after(name: &str) -> Option<Start> {
    match name {
        "title" | "textarea" => Some(Start::Rcdata),
        "style" | "xmp" | "iframe" | "noembed" | "noframes" => Some(Start::Rawtext),
        "script" => Some(Start::ScriptData),
        "plaintext" => Some(Start::Plaintext),
        _ => None,
    }
}

/// The encoding that a `<meta>` declares, by the standard's rules.
fn declared_by(meta: &Tag) -> Option<&'static Encoding> {
    let value = |name: &str| {
        let attribute = meta.attributes.iter().find(|a| a.name == name);
        attribute.map(|attribute| attribute.value.as_str())
    };
    let in_pragma = || {
        let is_pragma = value("http-equiv")?.eq_ignore_ascii_case("content-type");
        in_content(value("content")?).filter(|_| is_pragma)
    };
    let encoding = encoding::named_inside(value("charset").or_else(in_pragma)?)?;
    // The standard's meaning of this name, only here.
    Some(if encoding == X_USER_DEFINED {
        WINDOWS_1252
    } else {
        encoding
    })
}

/// The name of the encoding in a `content` attribute such as `text/html; charset=x`.
fn in_content(content: &str) -> Option<&str> {
    const WORD: &str = "charset";
    let space = |c: char| c.is_ascii_whitespace();
    // The same places as in `content`, as only ASCII letters change.
    let lower = content.to_ascii_lowercase();
    let mut at = 0;
    let value = loop {
        at += lower.get(at..)?.find(WORD)? + WORD.len();
        let rest = content.get(at..)?.trim_start_matches(space);
        if let Some(value) = rest.strip_prefix('=') {
            break value.trim_start_matches(space);
        }
    };
    match value.chars().next()? {
        quote @ ('"' | '\'') => value[1..].split_once(quote).map(|(label, _)| label),
        _ => value.split(|c| space(c) || c == ';').next(),
    }
}

/// The encoding in an XML declaration at the very start of a page, which other browsers
/// follow in HTML too when nothing else declares one.
pub fn in_xml_declaration(page: &[u8]) -> Option<&'static Encoding> {
    const WORD: &[u8] = b"encoding";
    let page = page.get(..LOOKED_AT_LEAST).unwrap_or(page);
    if !page.starts_with(b"<?xml") {
        return None;
    }
    let declaration = page.split(|&byte| byte == b'>').next()?;
    if declaration.len() == page.len() {
        return None;
    }
    let at = declaration.windows(WORD.len()).position(|w| w == WORD)?;
    let rest = declaration.get(at + WORD.len()..)?;
    let rest = after_space(rest).strip_prefix(b"=")?;
    let (quote, rest) = after_space(rest).split_first()?;
    if !matches!(quote, b'"' | b'\'') {
        return None;
    }
    let end = rest.iter().position(|byte| byte == quote)?;
    let label = std::str::from_utf8(rest.get(..end)?).ok()?;
    let is_one_word = label.bytes().all(|byte| byte > b' ');
    encoding::named_inside(label).filter(|_| is_one_word)
}

fn after_space(bytes: &[u8]) -> &[u8] {
    let first = bytes.iter().position(|&byte| byte > b' ');
    first.and_then(|at| bytes.get(at..)).unwrap_or_default()
}
