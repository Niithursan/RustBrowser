//! `data:` addresses, which hold a file themselves (the Fetch standard's `data:` URL
//! processor). Only pictures may have one.

/// What comes after `data:`, if `written` is such an address. As in any address, spaces
/// around it do not count, and neither do tabs and ends of lines ([`contents`]).
pub fn of(written: &str) -> Option<&str> {
    let written = written.trim_matches(|c: char| c <= ' ');
    let mut rest = written;
    for expected in "data:".chars() {
        rest = rest.trim_start_matches(['\t', '\n', '\r']);
        let mut letters = rest.chars();
        if !letters.next()?.eq_ignore_ascii_case(&expected) {
            return None;
        }
        rest = letters.as_str();
    }
    Some(rest)
}

/// The type that a `data:` address says its file has, in lower case and without
/// parameters. `address` is what [`of`] gave.
pub fn kind(address: &str) -> String {
    let (head, _) = address.split_once(',').unwrap_or_default();
    let kind = head.split(';').next().unwrap_or_default();
    let letters = kind.chars().filter(|c| !c.is_ascii_whitespace());
    letters.map(|c| c.to_ascii_lowercase()).collect()
}

/// The file in a `data:` address. `None` if it is not written as one. `address` is what
/// [`of`] gave.
pub fn contents(address: &str) -> Option<Vec<u8>> {
    // The fragment is not part of it.
    let address = address.split('#').next().unwrap_or_default();
    let (head, body) = address.split_once(',')?;
    let body = body
        .bytes()
        .filter(|byte| !matches!(byte, b'\t' | b'\n' | b'\r'));
    let body = percent_decoded(body);
    if is_base64(head) {
        from_base64(body)
    } else {
        Some(body.collect())
    }
}

/// Whether what is before the comma ends with `;base64`, with spaces before the word.
fn is_base64(head: &str) -> bool {
    let head: String = head.chars().filter(|c| !"\t\n\r".contains(*c)).collect();
    let head = head.trim_end_matches(' ');
    let Some(at) = head.len().checked_sub("base64".len()) else {
        return false;
    };
    let (Some(before), Some(word)) = (head.get(..at), head.get(at..)) else {
        return false;
    };
    word.eq_ignore_ascii_case("base64") && before.trim_end_matches(' ').ends_with(';')
}

/// These bytes with their `%` codes read; a `%` without two digits after it stays.
pub fn percent_decoded(bytes: impl Iterator<Item = u8> + Clone) -> impl Iterator<Item = u8> {
    let mut rest = bytes;
    std::iter::from_fn(move || {
        let byte = rest.next()?;
        if byte == b'%' {
            let mut ahead = rest.clone();
            let mut digit = || char::from(ahead.next()?).to_digit(16);
            if let (Some(high), Some(low)) = (digit(), digit()) {
                rest = ahead;
                return Some((high * 16 + low) as u8);
            }
        }
        Some(byte)
    })
}

/// The Infra standard's forgiving-base64 decode.
fn from_base64(text: impl Iterator<Item = u8>) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    // The bits that are not a whole byte yet.
    let (mut bits, mut held) = (0u32, 0);
    let (mut digits, mut ends) = (0usize, 0usize);
    for byte in text.filter(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)) {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                ends += 1;
                continue;
            }
            _ => return None,
        };
        if ends > 0 {
            return None;
        }
        digits += 1;
        bits = bits << 6 | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
        bits &= (1 << held) - 1;
    }
    let whole = ends == 0 || (ends <= 2 && (digits + ends) % 4 == 0);
    (whole && digits % 4 != 1).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// The public tests: an address and the bytes in it, if it is one.
    fn public(file: &str) -> Vec<(String, Option<Vec<u8>>)> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt-data-urls");
        let text = std::fs::read(folder.join(file)).unwrap();
        let tests: Vec<Vec<serde_json::Value>> = serde_json::from_slice(&text).unwrap();
        let read = |test: Vec<serde_json::Value>| {
            let bytes = test.last().unwrap().as_array().map(|bytes| {
                let byte = |value: &serde_json::Value| value.as_u64().unwrap() as u8;
                bytes.iter().map(byte).collect()
            });
            (test[0].as_str().unwrap().to_owned(), bytes)
        };
        tests.into_iter().map(read).collect()
    }

    #[test]
    fn the_public_tests_of_data_addresses_pass() {
        let tests = public("data-urls.json");
        assert_eq!(tests.len(), 72);
        for (address, expected) in tests {
            let found = of(&address).and_then(contents);
            if address == "data://test:test/,X" {
                // The URL standard refuses this for its port. Nothing is asked for here.
                assert_eq!(found, Some(b"X".to_vec()));
                continue;
            }
            assert_eq!(found, expected, "{address:?}");
        }
    }

    #[test]
    fn the_public_tests_of_base64_pass() {
        let tests = public("base64.json");
        assert_eq!(tests.len(), 80);
        for (text, expected) in tests {
            assert_eq!(from_base64(text.bytes()), expected, "{text:?}");
        }
    }

    #[test]
    fn an_address_is_known_by_its_scheme_alone() {
        assert_eq!(of(" \tDA\nTA:,x "), Some(",x"));
        for other in [
            "",
            "data",
            "data;,x",
            "xdata:,",
            "dat a:,",
            "https://a.example/data:,x",
        ] {
            assert_eq!(of(other), None, "{other:?}");
        }
        assert_eq!(kind("Image/PNG ;a=b;base64,x"), "image/png");
        assert_eq!(kind(",x"), "");
        assert_eq!(kind("image/png"), "");
    }
}
