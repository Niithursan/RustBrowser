//! The CSS Syntax standard's tokenizer (section 4): turns a style sheet into
//! tokens. It reads text that has been through [`preprocess`], keeps the
//! written form of every number, and never fails: anything it cannot read
//! becomes a `bad-string`, `bad-url` or delimiter token.

/// A token. Strings and URLs cut off by the end of the input say so, because
/// the CSS parsing tests list that as an error at that place.
#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Ident(String),
    Function(String),
    AtKeyword(String),
    Hash {
        value: String,
        /// The value would start an identifier (type "id").
        id: bool,
    },
    String {
        value: String,
        cut_off: bool,
    },
    BadString,
    Url {
        value: String,
        cut_off: bool,
    },
    BadUrl,
    Delim(char),
    Number(Number),
    Percentage(Number),
    Dimension {
        number: Number,
        unit: String,
    },
    UnicodeRange {
        start: u32,
        end: u32,
    },
    IncludeMatch,
    DashMatch,
    PrefixMatch,
    SuffixMatch,
    SubstringMatch,
    Column,
    Whitespace,
    Cdo,
    Cdc,
    Colon,
    Semicolon,
    Comma,
    OpenSquare,
    CloseSquare,
    OpenParen,
    CloseParen,
    OpenCurly,
    CloseCurly,
}

/// A number as written and as read.
#[derive(Clone, Debug, PartialEq)]
pub struct Number {
    /// The number's own characters, sign and exponent included.
    pub written: String,
    pub value: f64,
    /// Written without a fraction or exponent.
    pub integer: bool,
}

/// The standard's input preprocessing: CR LF, CR and form feed become LF, and
/// NUL becomes U+FFFD.
pub fn preprocess(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\x0C' => out.push('\n'),
            '\0' => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
    out
}

/// Tokens of preprocessed text, one at a time.
pub struct Tokenizer<'a> {
    text: &'a str,
    position: usize,
}

fn is_whitespace(c: char) -> bool {
    matches!(c, '\n' | '\t' | ' ')
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

fn is_ident(c: char) -> bool {
    is_ident_start(c) || c.is_ascii_digit() || c == '-'
}

fn is_non_printable(c: char) -> bool {
    matches!(c, '\0'..='\x08' | '\x0B' | '\x0E'..='\x1F' | '\x7F')
}

fn valid_escape(first: Option<char>, second: Option<char>) -> bool {
    first == Some('\\') && second != Some('\n')
}

fn starts_ident(first: Option<char>, second: Option<char>, third: Option<char>) -> bool {
    match first {
        Some('-') => {
            second.is_some_and(|c| is_ident_start(c) || c == '-') || valid_escape(second, third)
        }
        Some('\\') => valid_escape(first, second),
        Some(c) => is_ident_start(c),
        None => false,
    }
}

fn starts_number(first: Option<char>, second: Option<char>, third: Option<char>) -> bool {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    match first {
        Some('+' | '-') => digit(second) || (second == Some('.') && digit(third)),
        Some('.') => digit(second),
        c => digit(c),
    }
}

impl<'a> Tokenizer<'a> {
    pub fn new(text: &'a str) -> Self {
        Self::starting_at(text, 0)
    }

    /// One that goes on at the [`Tokenizer::position`] of another.
    pub fn starting_at(text: &'a str, position: usize) -> Self {
        Self { text, position }
    }

    pub fn position(&self) -> usize {
        self.position
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.text[self.position..].chars().nth(ahead)
    }

    fn advance(&mut self) -> Option<char> {
        let c = self.text[self.position..].chars().next()?;
        self.position += c.len_utf8();
        Some(c)
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.text[self.position..].starts_with(prefix)
    }

    fn skip_comments(&mut self) {
        while self.starts_with("/*") {
            match self.text[self.position + 2..].find("*/") {
                Some(end) => self.position += 2 + end + 2,
                None => self.position = self.text.len(),
            }
        }
    }

    /// The next token, or `None` at the end.
    pub fn next_token(&mut self) -> Option<Token> {
        self.skip_comments();
        let c = self.advance()?;
        let token = match c {
            c if is_whitespace(c) => {
                while self.peek(0).is_some_and(is_whitespace) {
                    self.advance();
                }
                Token::Whitespace
            }
            '"' | '\'' => self.string(c),
            '#' => {
                if self.peek(0).is_some_and(is_ident) || valid_escape(self.peek(0), self.peek(1)) {
                    let id = starts_ident(self.peek(0), self.peek(1), self.peek(2));
                    Token::Hash {
                        value: self.ident_sequence(),
                        id,
                    }
                } else {
                    Token::Delim('#')
                }
            }
            '(' => Token::OpenParen,
            ')' => Token::CloseParen,
            '[' => Token::OpenSquare,
            ']' => Token::CloseSquare,
            '{' => Token::OpenCurly,
            '}' => Token::CloseCurly,
            ',' => Token::Comma,
            ':' => Token::Colon,
            ';' => Token::Semicolon,
            '+' | '.' if starts_number(Some(c), self.peek(0), self.peek(1)) => self.numeric(c),
            '-' => {
                if starts_number(Some(c), self.peek(0), self.peek(1)) {
                    self.numeric(c)
                } else if self.starts_with("->") {
                    self.position += 2;
                    Token::Cdc
                } else if starts_ident(Some(c), self.peek(0), self.peek(1)) {
                    self.ident_like(c)
                } else {
                    Token::Delim('-')
                }
            }
            '<' if self.starts_with("!--") => {
                self.position += 3;
                Token::Cdo
            }
            '@' => {
                if starts_ident(self.peek(0), self.peek(1), self.peek(2)) {
                    Token::AtKeyword(self.ident_sequence())
                } else {
                    Token::Delim('@')
                }
            }
            '\\' if valid_escape(Some(c), self.peek(0)) => self.ident_like(c),
            c if c.is_ascii_digit() => self.numeric(c),
            'u' | 'U'
                if self.peek(0) == Some('+')
                    && self
                        .peek(1)
                        .is_some_and(|c| c.is_ascii_hexdigit() || c == '?') =>
            {
                self.advance();
                self.unicode_range()
            }
            c if is_ident_start(c) => self.ident_like(c),
            '|' if self.peek(0) == Some('=') => self.pair(Token::DashMatch),
            '|' if self.peek(0) == Some('|') => self.pair(Token::Column),
            '~' if self.peek(0) == Some('=') => self.pair(Token::IncludeMatch),
            '^' if self.peek(0) == Some('=') => self.pair(Token::PrefixMatch),
            '$' if self.peek(0) == Some('=') => self.pair(Token::SuffixMatch),
            '*' if self.peek(0) == Some('=') => self.pair(Token::SubstringMatch),
            c => Token::Delim(c),
        };
        Some(token)
    }

    fn pair(&mut self, token: Token) -> Token {
        self.advance();
        token
    }

    /// An escape after its backslash.
    fn escape(&mut self) -> char {
        let Some(c) = self.advance() else {
            return '\u{FFFD}';
        };
        if !c.is_ascii_hexdigit() {
            return c;
        }
        let mut value = c.to_digit(16).unwrap_or(0);
        for _ in 0..5 {
            match self.peek(0).and_then(|c| c.to_digit(16)) {
                Some(digit) => {
                    value = value * 16 + digit;
                    self.advance();
                }
                None => break,
            }
        }
        if self.peek(0).is_some_and(is_whitespace) {
            self.advance();
        }
        match char::from_u32(value) {
            Some(c) if value != 0 => c,
            _ => '\u{FFFD}',
        }
    }

    fn ident_sequence(&mut self) -> String {
        let mut out = String::new();
        loop {
            match self.peek(0) {
                Some(c) if is_ident(c) => {
                    out.push(c);
                    self.advance();
                }
                c if valid_escape(c, self.peek(1)) => {
                    self.advance();
                    out.push(self.escape());
                }
                _ => return out,
            }
        }
    }

    /// An identifier, function or URL whose first character, `first`, has
    /// been read.
    fn ident_like(&mut self, first: char) -> Token {
        self.position -= first.len_utf8();
        let name = self.ident_sequence();
        if self.peek(0) != Some('(') {
            return Token::Ident(name);
        }
        self.advance();
        if !name.eq_ignore_ascii_case("url") {
            return Token::Function(name);
        }
        while self.peek(0).is_some_and(is_whitespace) && self.peek(1).is_some_and(is_whitespace) {
            self.advance();
        }
        let quote = |c: Option<char>| matches!(c, Some('"' | '\''));
        if quote(self.peek(0)) || (self.peek(0).is_some_and(is_whitespace) && quote(self.peek(1))) {
            Token::Function(name)
        } else {
            self.url()
        }
    }

    fn url(&mut self) -> Token {
        let mut value = String::new();
        while self.peek(0).is_some_and(is_whitespace) {
            self.advance();
        }
        loop {
            let Some(c) = self.advance() else {
                return Token::Url {
                    value,
                    cut_off: true,
                };
            };
            match c {
                ')' => {
                    return Token::Url {
                        value,
                        cut_off: false,
                    };
                }
                c if is_whitespace(c) => {
                    while self.peek(0).is_some_and(is_whitespace) {
                        self.advance();
                    }
                    match self.peek(0) {
                        Some(')') => {
                            self.advance();
                            return Token::Url {
                                value,
                                cut_off: false,
                            };
                        }
                        None => {
                            return Token::Url {
                                value,
                                cut_off: true,
                            };
                        }
                        Some(_) => return self.bad_url(),
                    }
                }
                '"' | '\'' | '(' => return self.bad_url(),
                c if is_non_printable(c) => return self.bad_url(),
                '\\' => {
                    if valid_escape(Some(c), self.peek(0)) {
                        value.push(self.escape());
                    } else {
                        return self.bad_url();
                    }
                }
                c => value.push(c),
            }
        }
    }

    /// Skips the rest of a broken URL.
    fn bad_url(&mut self) -> Token {
        loop {
            match self.peek(0) {
                None => return Token::BadUrl,
                Some(')') => {
                    self.advance();
                    return Token::BadUrl;
                }
                c if valid_escape(c, self.peek(1)) => {
                    self.advance();
                    self.escape();
                }
                Some(_) => {
                    self.advance();
                }
            }
        }
    }

    fn string(&mut self, ending: char) -> Token {
        let mut value = String::new();
        loop {
            match self.peek(0) {
                None => {
                    return Token::String {
                        value,
                        cut_off: true,
                    };
                }
                Some('\n') => return Token::BadString,
                Some(c) if c == ending => {
                    self.advance();
                    return Token::String {
                        value,
                        cut_off: false,
                    };
                }
                Some('\\') => {
                    self.advance();
                    match self.peek(0) {
                        None => {}
                        Some('\n') => {
                            self.advance();
                        }
                        Some(_) => value.push(self.escape()),
                    }
                }
                Some(c) => {
                    value.push(c);
                    self.advance();
                }
            }
        }
    }

    fn numeric(&mut self, first: char) -> Token {
        self.position -= first.len_utf8();
        let number = self.number();
        if starts_ident(self.peek(0), self.peek(1), self.peek(2)) {
            Token::Dimension {
                number,
                unit: self.ident_sequence(),
            }
        } else if self.peek(0) == Some('%') {
            self.advance();
            Token::Percentage(number)
        } else {
            Token::Number(number)
        }
    }

    fn digits(&mut self) {
        while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
            self.advance();
        }
    }

    fn number(&mut self) -> Number {
        let start = self.position;
        let mut integer = true;
        if matches!(self.peek(0), Some('+' | '-')) {
            self.advance();
        }
        self.digits();
        if self.peek(0) == Some('.') && self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
            integer = false;
            self.advance();
            self.digits();
        }
        let exponent = matches!(self.peek(0), Some('e' | 'E'))
            && match self.peek(1) {
                Some('+' | '-') => self.peek(2).is_some_and(|c| c.is_ascii_digit()),
                c => c.is_some_and(|c| c.is_ascii_digit()),
            };
        if exponent {
            integer = false;
            self.advance();
            if matches!(self.peek(0), Some('+' | '-')) {
                self.advance();
            }
            self.digits();
        }
        let written = &self.text[start..self.position];
        // Every written form is one Rust reads; a very long exponent reads as
        // infinity or zero.
        let value = written.parse::<f64>().unwrap_or(0.0);
        Number {
            written: written.to_owned(),
            value,
            integer,
        }
    }

    fn unicode_range(&mut self) -> Token {
        let mut digits = String::new();
        while digits.len() < 6 {
            match self.peek(0) {
                Some(c) if c.is_ascii_hexdigit() => digits.push(c),
                _ => break,
            }
            self.advance();
        }
        let mut wildcard = false;
        while digits.len() < 6 && self.peek(0) == Some('?') {
            digits.push('?');
            wildcard = true;
            self.advance();
        }
        let hex = |s: &str| u32::from_str_radix(s, 16).unwrap_or(0);
        if wildcard {
            return Token::UnicodeRange {
                start: hex(&digits.replace('?', "0")),
                end: hex(&digits.replace('?', "F")),
            };
        }
        let start = hex(&digits);
        let mut end = start;
        if self.peek(0) == Some('-') && self.peek(1).is_some_and(|c| c.is_ascii_hexdigit()) {
            self.advance();
            let mut digits = String::new();
            while digits.len() < 6 {
                match self.peek(0) {
                    Some(c) if c.is_ascii_hexdigit() => digits.push(c),
                    _ => break,
                }
                self.advance();
            }
            end = hex(&digits);
        }
        Token::UnicodeRange { start, end }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<Token> {
        let text = preprocess(text);
        let mut tokenizer = Tokenizer::new(&text);
        std::iter::from_fn(|| tokenizer.next_token()).collect()
    }

    #[test]
    fn numbers_keep_their_written_form() {
        assert_eq!(
            tokens("+.5e1"),
            [Token::Number(Number {
                written: "+.5e1".into(),
                value: 5.0,
                integer: false
            })]
        );
    }

    #[test]
    fn a_huge_exponent_is_read_without_failing() {
        let read = tokens("1e999999999999");
        assert!(matches!(&read[..], [Token::Number(n)] if n.value.is_infinite()));
    }
}
