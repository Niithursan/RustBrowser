//! Where an answer says that a page has moved to.

use crate::{Answer, Refusal};
use std::fmt::Write;
use web_address::{Refused, WebAddress};

/// `None` unless this answer sends its visitor elsewhere. One that says a page has
/// moved but not where is shown as it is, as in other browsers.
pub fn new_address(from: &WebAddress, answer: &Answer) -> Result<Option<WebAddress>, Refusal> {
    if !matches!(answer.status, 301 | 302 | 303 | 307 | 308) {
        return Ok(None);
    }
    let named = answer.values("location").map(<[u8]>::trim_ascii);
    let mut named = named.filter(|address| !address.is_empty());
    let Some(address) = named.next() else {
        return Ok(None);
    };
    // Which one was meant is not guessed.
    if named.any(|other| other != address) {
        return Err(Refusal::NoNewAddress);
    }
    let resolved = from.resolve(&written(address));
    let resolved = resolved.and_then(|address| address.or_fragment_of(from));
    resolved.map(Some).map_err(|refused| match refused {
        Refused::Unreadable => Refusal::NoNewAddress,
        Refused::TooLong => Refusal::TooLong,
    })
}

/// A header is bytes, not text. Those outside ASCII are written the way an address
/// writes them, whatever encoding the server meant, as other browsers do.
fn written(address: &[u8]) -> String {
    let mut text = String::with_capacity(address.len());
    for &byte in address {
        if byte.is_ascii() {
            text.push(char::from(byte));
        } else {
            // Writing to a `String` cannot fail.
            let _ = write!(text, "%{byte:02X}");
        }
    }
    text
}
