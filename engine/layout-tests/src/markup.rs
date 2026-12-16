//! A simple reader of tags, attributes and text, for finding out which features
//! a test page uses. It is kept apart from the engine's own HTML reader, so that
//! what counts as a test never depends on the engine under test.

/// One piece of a page, in order. Names are in lower case.
#[derive(Debug, PartialEq, Eq)]
pub enum Piece {
    Start {
        name: String,
        attributes: Vec<(String, String)>,
        self_closing: bool,
    },
    End(String),
    Text(String),
    /// What is between `<![CDATA[` and `]]>` outside a style or script.
    CData(String),
    Doctype,
}

impl Piece {
    /// An attribute of a start tag. As in the HTML standard's source order,
    /// but a later duplicate wins, which no test relies on.
    pub fn attribute(&self, wanted: &str) -> Option<&str> {
        let Piece::Start { attributes, .. } = self else {
            return None;
        };
        let found = attributes.iter().rev().find(|(name, _)| name == wanted);
        found.map(|(_, value)| value.as_str())
    }
}

/// Splits a page into its pieces. Comments and processing instructions are left
/// out; a `<style>` or `<script>` that is not closed at once holds only text.
pub fn pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut rest = text;
    let mut raw: Option<&'static str> = None;
    while !rest.is_empty() {
        if let Some(name) = raw.take() {
            let end = end_tag(rest, name).unwrap_or(rest.len());
            push_text(&mut pieces, &rest[..end], false);
            rest = &rest[end..];
            continue;
        }
        let Some(open) = rest.find('<') else {
            push_text(&mut pieces, rest, true);
            break;
        };
        push_text(&mut pieces, &rest[..open], true);
        let tag = &rest[open..];
        let after = |end: &str, from: usize| {
            let end_at = tag.get(from..).and_then(|t| t.find(end));
            end_at.map_or(tag.len(), |at| from + at + end.len())
        };
        let used = if tag.starts_with("<!--") {
            // The second is a mistake that readers forgive.
            after("-->", 4).min(after("--!>", 4))
        } else if let Some(section) = tag.strip_prefix("<![") {
            let used = after("]]>", 3);
            let inside = &section[..used.saturating_sub(6).min(section.len())];
            if let Some(text) = inside.strip_prefix("CDATA[") {
                pieces.push(Piece::CData(text.to_owned()));
            }
            used
        } else if tag.starts_with("<!") {
            let used = after(">", 2);
            if tag
                .get(2..9)
                .is_some_and(|w| w.eq_ignore_ascii_case("doctype"))
            {
                pieces.push(Piece::Doctype);
                // An internal subset holds declarations of its own.
                match (tag[..used].contains('['), tag.find("]>")) {
                    (true, Some(end)) => end + 2,
                    _ => used,
                }
            } else {
                used
            }
        } else if tag.starts_with("<?") {
            after(">", 2)
        } else if tag.starts_with("</") && starts_name(&tag[2..]) {
            let used = after(">", 2);
            let name = tag[2..used].trim_end_matches('>');
            let name = name.split(|c: char| c.is_ascii_whitespace() || c == '/');
            pieces.push(Piece::End(name.take(1).collect::<String>().to_lowercase()));
            used
        } else if starts_name(&tag[1..]) {
            let (piece, used) = start_tag(tag);
            if let Piece::Start {
                name,
                self_closing: false,
                ..
            } = &piece
            {
                raw = ["style", "script"].into_iter().find(|r| r == name);
            }
            pieces.push(piece);
            used
        } else {
            push_text(&mut pieces, "<", false);
            1
        };
        rest = &tag[used..];
    }
    pieces
}

fn starts_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
}

/// Where `</name>` starts, in any case.
fn end_tag(text: &str, name: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find("</") {
        let start = from + at;
        let after = &text[start + 2..];
        if after
            .get(..name.len())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
            && after[name.len()..].trim_start().starts_with('>')
        {
            return Some(start);
        }
        from = start + 2;
    }
    None
}

fn push_text(pieces: &mut Vec<Piece>, text: &str, references: bool) {
    if !text.is_empty() {
        let text = if references {
            unescape(text)
        } else {
            text.to_owned()
        };
        pieces.push(Piece::Text(text));
    }
}

/// The start tag at the start of `tag`, and how long it is.
fn start_tag(tag: &str) -> (Piece, usize) {
    let name_end = tag
        .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
        .unwrap_or(tag.len());
    let name = tag[1..name_end].to_lowercase();
    let mut attributes = Vec::new();
    let mut at = name_end;
    let mut self_closing = false;
    loop {
        let rest = &tag[at..];
        let Some(next) = rest.find(|c: char| !c.is_ascii_whitespace()) else {
            at = tag.len();
            break;
        };
        at += next;
        let rest = &tag[at..];
        if rest.starts_with('>') {
            at += 1;
            break;
        }
        if rest.starts_with('/') {
            self_closing = rest.starts_with("/>");
            at += 1;
            continue;
        }
        let end = rest
            .char_indices()
            .skip(1)
            .find(|&(_, c)| c.is_ascii_whitespace() || matches!(c, '/' | '>' | '='))
            .map_or(rest.len(), |(at, _)| at);
        let attribute = rest[..end].to_lowercase();
        at += end;
        let after = tag[at..].trim_start();
        let mut value = "";
        if let Some(after) = after.strip_prefix('=') {
            let after = after.trim_start();
            at = tag.len() - after.len();
            if let Some(quote) = after.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                let end = after[1..].find(quote).map_or(after.len(), |e| e + 1);
                value = &after[1..end];
                at = (at + end + 1).min(tag.len());
            } else {
                let end = after
                    .find(|c: char| c.is_ascii_whitespace() || c == '>')
                    .unwrap_or(after.len());
                value = &after[..end];
                at += end;
            }
        }
        attributes.push((attribute, unescape(value)));
    }
    let piece = Piece::Start {
        name,
        attributes,
        self_closing,
    };
    (piece, at)
}

/// Replaces numeric references and XML's five named ones, which are all that
/// matter for addresses, styles and which scripts a text is in.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.char_indices().take(12).find(|&(_, c)| c == ';');
        let character = end.and_then(|(end, _)| Some((end, named(&rest[1..end])?)));
        match character {
            Some((end, c)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn named(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(name: &str, attributes: &[(&str, &str)], self_closing: bool) -> Piece {
        Piece::Start {
            name: name.into(),
            attributes: attributes
                .iter()
                .map(|(n, v)| ((*n).into(), (*v).into()))
                .collect(),
            self_closing,
        }
    }

    #[test]
    fn tags_attributes_and_text_are_found() {
        assert_eq!(
            pieces("<!DOCTYPE html><P class=a ID='b&#x21;' hidden>x &lt; y<br/></p >"),
            [
                Piece::Doctype,
                start("p", &[("class", "a"), ("id", "b!"), ("hidden", "")], false),
                Piece::Text("x < y".into()),
                start("br", &[], true),
                Piece::End("p".into()),
            ]
        );
    }

    #[test]
    fn styles_hold_text_and_comments_hold_nothing() {
        assert_eq!(
            pieces("<style>a > b { }<b></style><!-- <i> --><!-- <i> --!><u"),
            [
                start("style", &[], false),
                Piece::Text("a > b { }<b>".into()),
                Piece::End("style".into()),
                start("u", &[], false),
            ]
        );
        assert_eq!(pieces("<![CDATA[a<b]]>"), [Piece::CData("a<b".into())]);
    }

    #[test]
    fn every_prefix_of_a_page_ends() {
        let page = "<!DOCTYPE a [<!ENTITY b 'c'>]><?p q?><a b = \"c\" d=e/><![CDATA[x]]></a>\
            <style>\u{e9}</style\u{e9}></style><!-- \u{e9} -->&#233;\u{e9}<\u{e9}</\u{e9}>";
        for (end, _) in page.char_indices() {
            pieces(&page[..end]);
        }
    }
}
