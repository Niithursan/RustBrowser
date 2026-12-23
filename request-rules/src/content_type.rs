//! Reading `Content-Type`.

use crate::OtherKind;

/// What the headers say about contents of the type that was asked for.
#[derive(Debug, PartialEq, Eq)]
pub struct Declared {
    /// The text encoding, as declared by the last type that names one.
    pub charset: Option<String>,
}

/// `None` unless every type these headers name is this one, and at least one is.
///
/// A server that names several types is not asked which one it meant: that would
/// leave room for the browser and the page process to understand it differently.
pub fn only<'a>(name: &str, values: impl Iterator<Item = &'a [u8]>) -> Option<Declared> {
    let mut is_named = false;
    let mut charset = None;
    for value in values {
        for declared in split(value, b',') {
            let mut parts = split(declared, b';').into_iter();
            if !parts.next()?.eq_ignore_ascii_case(name.as_bytes()) {
                return None;
            }
            is_named = true;
            charset = parts.find_map(charset_of).or(charset);
        }
    }
    is_named.then_some(Declared { charset })
}

/// What contents are that are not HTML, or not only.
pub fn other_kind<'a>(values: impl Iterator<Item = &'a [u8]>) -> OtherKind {
    let declared = values.flat_map(|value| split(value, b','));
    let mut types = declared.filter_map(|declared| {
        let name = split(declared, b';').into_iter().next()?;
        Some(name.to_ascii_lowercase())
    });
    let Some(name) = types.next() else {
        return OtherKind::Unclear;
    };
    let Some(slash) = name.iter().position(|&byte| byte == b'/') else {
        return OtherKind::Unclear;
    };
    if types.any(|other| other != name) {
        return OtherKind::Unclear;
    }
    let (family, format) = (&name[..slash], &name[slash + 1..]);
    let is_written = |end: &[u8]| family == b"application" && format.ends_with(end);
    if family == b"text" || is_written(b"xml") || is_written(b"json") {
        OtherKind::Text
    } else {
        OtherKind::File
    }
}

/// The value of a `charset` parameter. One with anything but visible ASCII letters
/// names no encoding.
fn charset_of(parameter: &[u8]) -> Option<String> {
    let equals = parameter.iter().position(|&byte| byte == b'=')?;
    let (name, value) = (&parameter[..equals], &parameter[equals + 1..]);
    if !name.eq_ignore_ascii_case(b"charset") {
        return None;
    }
    let mut label = String::new();
    match value.strip_prefix(b"\"") {
        // Up to the closing quote; a backslash stands before a letter meant as it is.
        Some(quoted) => {
            let mut letters = quoted.iter();
            while let Some(&letter) = letters.next().filter(|&&letter| letter != b'"') {
                let letter = if letter == b'\\' {
                    letters.next().copied()
                } else {
                    Some(letter)
                };
                label.extend(letter.map(char::from));
            }
        }
        None => label.extend(value.iter().copied().map(char::from)),
    }
    let is_label = !label.is_empty() && label.chars().all(|letter| letter.is_ascii_graphic());
    is_label.then_some(label)
}

/// The parts between separators outside quotes, without the spaces around them.
fn split(text: &[u8], separator: u8) -> Vec<&[u8]> {
    let (mut quoted, mut escaped) = (false, false);
    let parts = text.split(|&byte| {
        let separates = byte == separator && !quoted;
        quoted ^= byte == b'"' && !escaped;
        escaped = quoted && byte == b'\\' && !escaped;
        separates
    });
    parts.map(<[u8]>::trim_ascii).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(values: &[&str]) -> Option<Declared> {
        only("text/html", values.iter().map(|value| value.as_bytes()))
    }

    fn declared(charset: Option<&str>) -> Option<Declared> {
        let charset = charset.map(str::to_owned);
        Some(Declared { charset })
    }

    #[test]
    fn only_html_is_html() {
        for value in [
            "text/html",
            "TEXT/HTML",
            " text/html ",
            "text/html;",
            "text/html; version=2",
            "text/html;charset=",
            "text/html; charset",
            "text/html; charset=\"a b\"",
            "text/html; charset=\u{e9}",
        ] {
            assert_eq!(read(&[value]), declared(None), "{value:?}");
        }
        for value in [
            "",
            ";",
            ",",
            "text/plain",
            "text/htmlx",
            "text/html x",
            "text/",
            "html",
            "application/xhtml+xml",
            "application/octet-stream; x=text/html",
            "x=\"text/html\"",
            "text/html, text/plain",
            "text/plain, text/html",
            "text/html, */*",
            "text/html,",
        ] {
            assert_eq!(read(&[value]), None, "{value:?}");
        }
        assert_eq!(read(&[]), None);
        assert_eq!(read(&["text/html", "text/html"]), declared(None));
        assert_eq!(read(&["text/html", "application/json"]), None);
        assert_eq!(read(&["application/json", "text/html"]), None);
        assert_eq!(only("text/html", [&b"text/html\xff"[..]].into_iter()), None);
    }

    #[test]
    fn the_declared_encoding_is_kept_as_written() {
        for (value, charset) in [
            ("text/html;charset=utf-8", "utf-8"),
            ("text/html; Charset = x; CHARSET=UTF-8", "UTF-8"),
            ("text/html; charset=\"windows-1251\"", "windows-1251"),
            ("text/html; charset=\"utf-8", "utf-8"),
            ("text/html; charset=\"u\\tf-8\"; x", "utf-8"),
            ("text/html; a=\"; charset=x\"; charset=y", "y"),
            ("text/html; a=\"\\\"; charset=x\"; charset=y", "y"),
            ("text/html; a=\",text/plain\"; charset=y", "y"),
            // The first one of a type, and the last type.
            ("text/html; charset=a; charset=b", "a"),
            ("text/html; charset=a, text/html; charset=b", "b"),
            ("text/html; charset=a, text/html", "a"),
        ] {
            assert_eq!(read(&[value]), declared(Some(charset)), "{value:?}");
        }
    }
}
