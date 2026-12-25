//! Values written back as text that reads as the same values again, for the variables,
//! which are kept as text: a value takes many times the memory of what it was written as.

use super::parser::{BlockKind, Value};
use super::tokenizer::Token;

/// Text that is put together from pieces, none of which becomes one token with the piece
/// before it.
#[derive(Debug, Default)]
pub struct Text(String);

impl Text {
    pub fn push(&mut self, piece: &str) {
        self.0.push_str(self.between(piece));
        self.0.push_str(piece);
    }

    /// How many bytes longer it gets with this piece.
    pub fn grows_by(&self, piece: &str) -> usize {
        self.between(piece).len() + piece.len()
    }

    /// What keeps this piece from becoming one token with what is there.
    fn between(&self, piece: &str) -> &'static str {
        let (last, first) = (self.0.chars().next_back(), piece.chars().next());
        match (last, first) {
            (Some(last), Some(first)) if may_join(last, first) => "/**/",
            _ => "",
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Writes a value, but for what is in it and the end of it if it is a block or a
    /// function. `None` for a token that is the rest of something broken.
    pub fn push_value(&mut self, value: &Value) -> Option<()> {
        match value {
            Value::Token(token) => self.push(&token_text(token)?),
            Value::Block { kind, .. } => self.push(match kind {
                BlockKind::Curly => "{",
                BlockKind::Square => "[",
                BlockKind::Paren => "(",
            }),
            Value::Function { name, .. } => {
                let mut name = ident(name);
                // The end of an escape at the end is not needed before a bracket, but
                // harms neither: `\31 (` is a function too.
                if let Some(escaped) = name.strip_suffix("/**/") {
                    name.truncate(escaped.len());
                }
                name.push('(');
                self.push(&name);
            }
        }
        Some(())
    }
}

/// The bracket that ends a block or a function.
pub fn closing(value: &Value) -> Option<&'static str> {
    match value {
        Value::Token(_) => None,
        Value::Block { kind, .. } => Some(match kind {
            BlockKind::Curly => "}",
            BlockKind::Square => "]",
            BlockKind::Paren => ")",
        }),
        Value::Function { .. } => Some(")"),
    }
}

/// Whether text that ends like this and text that starts like that could read as
/// something else when nothing is between them.
fn may_join(last: char, first: char) -> bool {
    let first_goes_on = is_name(first) || matches!(first, '.' | '\\');
    match last {
        '-' if first == '>' => true,
        last if is_name(last) => first_goes_on || matches!(first, '(' | '%' | '+'),
        '#' | '@' | '+' | '.' | '\\' => first_goes_on,
        '/' => first == '*',
        '<' => first == '!',
        '|' => matches!(first, '|' | '='),
        '~' | '^' | '$' | '*' => first == '=',
        _ => false,
    }
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii()
}

/// The rest of something that is broken off, or a bracket that ends nothing.
pub fn is_broken(value: &Value) -> bool {
    matches!(
        value,
        Value::Token(
            Token::BadString
                | Token::BadUrl
                | Token::CloseSquare
                | Token::CloseParen
                | Token::CloseCurly
        )
    )
}

fn token_text(token: &Token) -> Option<String> {
    let plain = |text: &str| Some(text.to_owned());
    match token {
        Token::Ident(name) => Some(ident(name)),
        Token::AtKeyword(name) => Some(format!("@{}", ident(name))),
        Token::Hash { value, id: true } => Some(format!("#{}", ident(value))),
        Token::Hash { value, id: false } => {
            let mut out = "#".to_owned();
            push_name(&mut out, value);
            Some(out)
        }
        Token::String { value, .. } => {
            let mut out = "\"".to_owned();
            for c in value.chars() {
                match c {
                    '\n' | '\r' | '\x0C' => push_escaped(&mut out, c),
                    '"' | '\\' => out.extend(['\\', c]),
                    c => out.push(c),
                }
            }
            out.push('"');
            Some(out)
        }
        Token::Url { value, .. } => {
            let mut out = "url(".to_owned();
            for c in value.chars() {
                match c {
                    '"' | '\'' | '(' | ')' | '\\' => out.extend(['\\', c]),
                    c if c <= ' ' || c == '\x7F' => push_escaped(&mut out, c),
                    c => out.push(c),
                }
            }
            out.push(')');
            Some(out)
        }
        // It is one only before the end of a line, which reads as white space.
        Token::Delim('\\') => plain("\\\n"),
        Token::Delim(c) => Some(c.to_string()),
        Token::Number(n) => plain(&n.written),
        Token::Percentage(n) => Some(format!("{}%", n.written)),
        Token::Dimension { number, unit } => {
            let mut rest = unit.chars();
            let is_e = matches!(rest.next(), Some('e' | 'E'));
            let digits = rest.as_str().trim_start_matches(['+', '-']);
            let mut out = number.written.clone();
            if is_e && digits.starts_with(|c: char| c.is_ascii_digit()) {
                // `1e3` would be a number.
                let (first, rest) = unit.split_at(1);
                first.chars().for_each(|c| push_escaped(&mut out, c));
                push_name(&mut out, rest);
            } else {
                out.push_str(&ident(unit));
            }
            Some(out)
        }
        Token::UnicodeRange { start, end } => Some(format!("U+{start:X}-{end:X}")),
        Token::IncludeMatch => plain("~="),
        Token::DashMatch => plain("|="),
        Token::PrefixMatch => plain("^="),
        Token::SuffixMatch => plain("$="),
        Token::SubstringMatch => plain("*="),
        Token::Column => plain("||"),
        Token::Whitespace => plain(" "),
        Token::Cdo => plain("<!--"),
        Token::Cdc => plain("-->"),
        Token::Colon => plain(":"),
        Token::Semicolon => plain(";"),
        Token::Comma => plain(","),
        // Those that open are blocks and functions, not tokens.
        Token::BadString
        | Token::BadUrl
        | Token::Function(_)
        | Token::OpenSquare
        | Token::CloseSquare
        | Token::OpenParen
        | Token::CloseParen
        | Token::OpenCurly
        | Token::CloseCurly => None,
    }
}

/// A name that starts an identifier.
fn ident(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    if let Some(after) = name.strip_prefix('-') {
        // Only a hyphen of its own is no identifier.
        if after.is_empty() {
            return "\\-".to_owned();
        }
        out.push('-');
        rest = after;
    }
    if rest.starts_with(|c: char| c.is_ascii_digit()) {
        let (first, after) = rest.split_at(1);
        first.chars().for_each(|c| push_escaped(&mut out, c));
        rest = after;
    }
    push_name(&mut out, rest);
    // The space that ends an escape would also end a name that is put after it.
    if out.ends_with(' ') {
        out.push_str("/**/");
    }
    out
}

fn push_name(out: &mut String, name: &str) {
    for c in name.chars() {
        match c {
            c if is_name(c) => out.push(c),
            c if c.is_ascii_graphic() => out.extend(['\\', c]),
            c => push_escaped(out, c),
        }
    }
}

/// By its number, with the space that ends it.
fn push_escaped(out: &mut String, c: char) {
    out.push_str(&format!("\\{:x} ", u32::from(c)));
}

/// All of a list, or `None` if something in it is broken.
#[cfg(test)]
pub fn of_values(values: &[Value]) -> Option<String> {
    let mut out = Text::default();
    let mut open: Vec<(usize, &str)> = Vec::new();
    for (at, value) in values.iter().enumerate() {
        while let Some((_, close)) = open.pop_if(|(end, _)| *end <= at) {
            out.push(close);
        }
        out.push_value(value)?;
        open.extend(closing(value).map(|close| (at + value.span(), close)));
    }
    open.iter().rev().for_each(|(_, close)| out.push(close));
    Some(out.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::parser::component_values;

    /// Values as they read once more, but for what cannot be told from the text: how
    /// a number was cut from what follows, and where a string or an address broke off.
    fn again(values: &[Value]) -> Option<Vec<Value>> {
        of_values(values).map(|text| component_values(&text))
    }

    fn whole(mut values: Vec<Value>) -> Vec<Value> {
        for value in &mut values {
            if let Value::Token(Token::String { cut_off, .. } | Token::Url { cut_off, .. }) = value
            {
                *cut_off = false;
            }
        }
        values
    }

    #[test]
    fn values_read_the_same_again() {
        for text in [
            "a/**/b a/**/( a/**/(b) 1/**/px 1/**/2 1/**/.5 1/**/% 1px/**/+2 1e/**/+3 1/**/e3",
            "#/**/a @/**/a #a/**/b -/**/a -/**/-a -/**/1 +/**/1 ./**/1 -/**/->",
            "//**/* </**/!-- |/**/| |/**/= ~/**/= ^/**/= $/**/= */**/= u/**/+1 --/**/>",
            "1\\65 3 1\\65 -3 1\\45+3 1e 1-- 1\\2d 1 \\31 2 \\31 /**/2 -\\31 2 - \\- -- --1",
            "\\31 (a) a\\ b a\\20 /**/b a\\20  b a\\(b \\66 oo #\\31 2 #12 #1\\ 2 @\\31 a",
            "'a\"b' 'a\\d b\\c c' 'a\\a b' 'a\\\\' '\\0' url(a\\)b) url(a\\ b) url(a\\a b) url('a b') url()",
            "[a (b {c} d) e] f(g h(i) j)k U+1-2 U+4?? U+1/**/a é\\e9 \u{1F600}",
            "\\\n a \\",
            "(a [b",
            "'a",
            "url(a",
        ] {
            let values = component_values(text);
            assert_eq!(again(&values), Some(whole(values)), "{text}");
        }
    }

    #[test]
    fn what_is_broken_has_no_text() {
        for text in [")", "a ]", "}", "'a\nb", "url(a b)", "(a ])"] {
            assert_eq!(of_values(&component_values(text)), None, "{text}");
        }
    }

    /// Every pair and triple of short pieces, each read alone, reads the same when they
    /// are put together.
    #[test]
    fn pieces_do_not_become_one_token() {
        let pieces = [
            "a", "-", "--", "1", ".", "+", "1e", "e3", "#", "@", "/", "*", "<", "!", "|", "=", "~",
            "^", "$", "%", "(b)", "f(b)", "url(b)", "url", "u", "U+1", "?", ">", "'b'", "\\66 ",
            "\\31 ", "[b]", ",", ":", ";", " ", "-->", "<!--", "é", "1%", "1px", ".5", "+5", "&",
        ];
        let read = pieces.map(component_values);
        for (a, first) in read.iter().enumerate() {
            for (b, second) in read.iter().enumerate() {
                for third in &read {
                    let values = [first.as_slice(), second, third].concat();
                    let mut spaces = values.clone();
                    // White space in a row reads as one.
                    spaces.dedup_by(|a, b| a.is_whitespace() && b.is_whitespace());
                    let context = (pieces[a], pieces[b]);
                    assert_eq!(again(&values), Some(spaces), "{context:?} {third:?}");
                }
            }
        }
    }
}
