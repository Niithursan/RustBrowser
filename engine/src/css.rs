//! Reading CSS: the CSS Syntax standard's tokenizer and parser, selectors,
//! and the colour values the engine supports. Parts of the standard that
//! pages need only through other entry points (one rule, one component value)
//! are kept for the CSS parsing tests.

pub mod color;
pub mod parser;
pub mod selector;
pub mod tokenizer;

/// A style sheet's text from its bytes. The engine reads only UTF-8: a UTF-8
/// byte order mark is dropped, and bytes that are not UTF-8 become U+FFFD.
pub fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod css_parsing_tests;
