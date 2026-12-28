//! Where an answer says that a page has moved to, or forwards to by itself.

use crate::{Answer, Refusal};
use std::fmt::Write;
use web_address::{Refused, WebAddress, refresh};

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

/// Where the page of this answer forwards to by its `Refresh` header. That is never followed,
/// only told. `None` if it only loads itself again, or names no address that can be read.
pub fn forwards_to(from: &WebAddress, answer: &Answer) -> Option<WebAddress> {
    let header = written(answer.values("refresh").next()?);
    let address = from.resolve(refresh::address_in(&header)?).ok()?;
    (!address.is_same_page(from)).then_some(address)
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
