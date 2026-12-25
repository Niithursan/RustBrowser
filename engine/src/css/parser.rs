//! The CSS Syntax standard's parser (section 5): component values, rules and
//! declarations.
//!
//! Component values are kept flat: a block or function is one entry followed
//! by its contents, and records how many entries those are. Nesting a style
//! sheet controls therefore never becomes nesting of Rust values, so nothing
//! here (building, walking or dropping) recurses.

use super::tokenizer::{self, Token, Tokenizer};
use crate::pace::Pace;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    /// `{}`
    Curly,
    /// `[]`
    Square,
    /// `()`
    Paren,
}

/// One component value. A block or function is followed in its list by its
/// `len` entries.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Token(Token),
    Block { kind: BlockKind, len: usize },
    Function { name: String, len: usize },
}

impl Value {
    /// How many entries this value takes in its list, its own included.
    pub fn span(&self) -> usize {
        match self {
            Value::Token(_) => 1,
            Value::Block { len, .. } | Value::Function { len, .. } => len + 1,
        }
    }

    pub fn is_whitespace(&self) -> bool {
        matches!(self, Value::Token(Token::Whitespace))
    }

    fn is_token(&self, token: &Token) -> bool {
        matches!(self, Value::Token(t) if t == token)
    }
}

/// A value and, if it is a block or a function, what is in it.
pub type Sibling<'v> = (&'v Value, &'v [Value]);

/// The values of a list at its own level: each block or function once, with
/// its contents as a slice.
pub fn siblings(values: &[Value]) -> impl Iterator<Item = Sibling<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let value = values.get(at)?;
        let end = (at + value.span()).min(values.len());
        let contents = &values[at + 1..end];
        at = end;
        Some((value, contents))
    })
}

/// Component values being put together from tokens.
#[derive(Debug, Default)]
struct Builder {
    out: Vec<Value>,
    /// Open blocks and functions: where each starts in `out`, and the token that
    /// closes it.
    open: Vec<(usize, Token)>,
}

impl Builder {
    /// Adds the next token. Returns the value that it ends, unless that is inside
    /// another one.
    fn push(&mut self, token: Token) -> Option<&Value> {
        let mut start = self.out.len();
        if self
            .open
            .last()
            .is_some_and(|(_, closing)| *closing == token)
        {
            start = self.close()?;
        } else {
            let block = |kind| Value::Block { kind, len: 0 };
            let (value, closing) = match token {
                Token::OpenCurly => (block(BlockKind::Curly), Some(Token::CloseCurly)),
                Token::OpenSquare => (block(BlockKind::Square), Some(Token::CloseSquare)),
                Token::OpenParen => (block(BlockKind::Paren), Some(Token::CloseParen)),
                Token::Function(name) => {
                    (Value::Function { name, len: 0 }, Some(Token::CloseParen))
                }
                token => (Value::Token(token), None),
            };
            self.open.extend(closing.map(|closing| (start, closing)));
            self.out.push(value);
        }
        self.out.get(start).filter(|_| self.open.is_empty())
    }

    /// Ends the innermost block or function, and returns where it starts.
    fn close(&mut self) -> Option<usize> {
        let (start, _) = self.open.pop()?;
        let contents = self.out.len() - start - 1;
        if let Some(Value::Block { len, .. } | Value::Function { len, .. }) =
            self.out.get_mut(start)
        {
            *len = contents;
        }
        Some(start)
    }

    /// The values so far; the text ended.
    fn finish(&mut self) -> Vec<Value> {
        while self.close().is_some() {}
        std::mem::take(&mut self.out)
    }
}

/// Reads text, as the standard's "parse a list of component values". The
/// text is preprocessed here.
pub fn component_values(text: &str) -> Vec<Value> {
    let text = tokenizer::preprocess(text);
    let mut tokenizer = Tokenizer::new(&text);
    let mut values = Builder::default();
    while let Some(token) = tokenizer.next_token() {
        values.push(token);
    }
    values.finish()
}

/// A rule or declaration, or why one could not be read.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    QualifiedRule {
        prelude: Vec<Value>,
        block: Vec<Value>,
    },
    AtRule {
        name: String,
        prelude: Vec<Value>,
        block: Option<Vec<Value>>,
    },
    Declaration(Declaration),
    /// Something that is not a rule or declaration, skipped.
    Invalid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub name: String,
    pub value: Vec<Value>,
    pub important: bool,
}

/// Why "parse a rule", "a declaration" or "a component value" read nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the CSS parsing tests use it")
)]
pub enum Failure {
    Empty,
    Invalid,
    ExtraInput,
}

/// A position in a list of component values.
struct Cursor<'v> {
    values: &'v [Value],
    at: usize,
}

impl<'v> Cursor<'v> {
    fn new(values: &'v [Value]) -> Self {
        Self { values, at: 0 }
    }

    fn peek(&self) -> Option<&'v Value> {
        self.values.get(self.at)
    }

    /// The next value with its contents.
    fn next(&mut self) -> Option<&'v [Value]> {
        let value = self.values.get(self.at)?;
        let end = (self.at + value.span()).min(self.values.len());
        let whole = &self.values[self.at..end];
        self.at = end;
        Some(whole)
    }

    fn skip_whitespace(&mut self) {
        while self.peek().is_some_and(Value::is_whitespace) {
            self.at += 1;
        }
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "only the CSS parsing tests use it")
    )]
    fn at_end(&self) -> bool {
        self.at >= self.values.len()
    }
}

fn contents(whole: &[Value]) -> Vec<Value> {
    whole.get(1..).unwrap_or_default().to_vec()
}

fn is_curly(value: &Value) -> bool {
    matches!(
        value,
        Value::Block {
            kind: BlockKind::Curly,
            ..
        }
    )
}

fn at_rule(cursor: &mut Cursor, name: &str) -> Item {
    let mut prelude = Vec::new();
    while let Some(whole) = cursor.next() {
        match &whole[0] {
            Value::Token(Token::Semicolon) => break,
            value if is_curly(value) => {
                return Item::AtRule {
                    name: name.to_owned(),
                    prelude,
                    block: Some(contents(whole)),
                };
            }
            _ => prelude.extend_from_slice(whole),
        }
    }
    Item::AtRule {
        name: name.to_owned(),
        prelude,
        block: None,
    }
}

fn qualified_rule(cursor: &mut Cursor) -> Item {
    let mut prelude = Vec::new();
    while let Some(whole) = cursor.next() {
        if is_curly(&whole[0]) {
            return Item::QualifiedRule {
                prelude,
                block: contents(whole),
            };
        }
        prelude.extend_from_slice(whole);
    }
    Item::Invalid
}

/// The next of "consume a list of rules". At the top level of a style sheet,
/// `<!--` and `-->` between rules are skipped.
fn next_rule(cursor: &mut Cursor, top_level: bool) -> Option<Item> {
    loop {
        match cursor.peek()? {
            Value::Token(Token::Whitespace) => cursor.at += 1,
            Value::Token(Token::Cdo | Token::Cdc) if top_level => cursor.at += 1,
            Value::Token(Token::AtKeyword(name)) => {
                cursor.at += 1;
                return Some(at_rule(cursor, name));
            }
            _ => return Some(qualified_rule(cursor)),
        }
    }
}

#[cfg(test)]
fn rules(values: &[Value], top_level: bool) -> Vec<Item> {
    let mut cursor = Cursor::new(values);
    std::iter::from_fn(|| next_rule(&mut cursor, top_level)).collect()
}

/// "Parse a stylesheet", a rule at a time.
#[derive(Debug)]
pub struct Sheet {
    /// Preprocessed.
    text: String,
    /// How far it is read.
    at: usize,
    /// The rule being read.
    rule: Builder,
}

/// What [`Sheet::next`] came to.
#[derive(Debug)]
pub enum Next {
    Item(Item),
    /// The pace is over; the rule goes on.
    More,
    End,
}

impl Sheet {
    pub fn new(text: &str) -> Sheet {
        Sheet {
            text: tokenizer::preprocess(text),
            at: 0,
            rule: Builder::default(),
        }
    }

    /// Reads the next rule, as far as the pace allows.
    pub fn next(&mut self, pace: &mut Pace) -> Next {
        let mut tokenizer = Tokenizer::starting_at(&self.text, self.at);
        loop {
            if pace.ends_before_step() {
                self.at = tokenizer.position();
                return Next::More;
            }
            let Some(token) = tokenizer.next_token() else {
                self.at = tokenizer.position();
                let last = self.rule.finish();
                let last = next_rule(&mut Cursor::new(&last), true);
                return last.map_or(Next::End, Next::Item);
            };
            if self.rule.out.is_empty()
                && matches!(token, Token::Whitespace | Token::Cdo | Token::Cdc)
            {
                continue;
            }
            // A block in curly brackets ends any rule, a semicolon one with an `@`.
            let ends = match self.rule.push(token) {
                Some(Value::Token(Token::Semicolon)) => {
                    matches!(self.rule.out[..], [Value::Token(Token::AtKeyword(_)), ..])
                }
                value => value.is_some_and(is_curly),
            };
            if ends {
                self.at = tokenizer.position();
                let rule = self.rule.finish();
                if let Some(item) = next_rule(&mut Cursor::new(&rule), true) {
                    return Next::Item(item);
                }
            }
        }
    }

    /// The preludes of the first `@import` rules at its start, where they count. A quick
    /// look ahead, which gives up at one that is unusually long.
    pub fn imports(text: &str, most: usize) -> Vec<Vec<Value>> {
        const LONGEST_PRELUDE: usize = 1000;
        let text = tokenizer::preprocess(text);
        let mut tokenizer = Tokenizer::new(&text);
        let mut found = Vec::new();
        while found.len() < most
            && let Some(token) = tokenizer.next_token()
        {
            let name = match token {
                Token::Whitespace | Token::Cdo | Token::Cdc => continue,
                Token::AtKeyword(name) => name,
                _ => break,
            };
            let imports = name.eq_ignore_ascii_case("import");
            if !imports && !name.eq_ignore_ascii_case("charset") {
                break;
            }
            let mut prelude = Builder::default();
            loop {
                if prelude.out.len() > LONGEST_PRELUDE {
                    return found;
                }
                match tokenizer.next_token().map(|token| prelude.push(token)) {
                    Some(Some(Value::Token(Token::Semicolon))) => {
                        prelude.out.pop();
                        break;
                    }
                    // Not an import after all, and none counts after it.
                    Some(Some(value)) if is_curly(value) => return found,
                    Some(_) => {}
                    None => break,
                }
            }
            if imports {
                found.push(prelude.finish());
            }
        }
        found
    }
}

/// "Consume a list of rules" from values already read, such as the block of
/// an `@media` rule, a rule at a time.
#[derive(Debug)]
pub struct Rules {
    values: Vec<Value>,
    at: usize,
}

impl Rules {
    pub fn new(values: Vec<Value>) -> Rules {
        Rules { values, at: 0 }
    }
}

impl Iterator for Rules {
    type Item = Item;

    fn next(&mut self) -> Option<Item> {
        let mut cursor = Cursor {
            values: &self.values,
            at: self.at,
        };
        let item = next_rule(&mut cursor, false);
        self.at = cursor.at;
        item
    }
}

/// Values written back as text, shortened to about `limit` characters, for
/// telling a developer what a page wrote. Not the standard's serialization.
pub fn to_text(values: &[Value], limit: usize) -> String {
    let mut out = String::new();
    // Closing brackets still owed: (where they are due, the bracket).
    let mut closers: Vec<(usize, char)> = Vec::new();
    let mut at = 0;
    while at < values.len() && out.len() < limit {
        while let Some(&(due, close)) = closers.last() {
            if due > at {
                break;
            }
            out.push(close);
            closers.pop();
        }
        match &values[at] {
            Value::Token(token) => out.push_str(&token_text(token)),
            Value::Block { kind, len } => {
                let (open, close) = match kind {
                    BlockKind::Curly => ('{', '}'),
                    BlockKind::Square => ('[', ']'),
                    BlockKind::Paren => ('(', ')'),
                };
                out.push(open);
                closers.push((at + 1 + len, close));
            }
            Value::Function { name, len } => {
                out.push_str(name);
                out.push('(');
                closers.push((at + 1 + len, ')'));
            }
        }
        at += 1;
    }
    if at < values.len() {
        out.push_str("...");
    } else {
        while let Some((_, close)) = closers.pop() {
            out.push(close);
        }
    }
    out.trim().to_owned()
}

fn token_text(token: &Token) -> String {
    match token {
        Token::Ident(name) => name.clone(),
        Token::Function(name) => format!("{name}("),
        Token::AtKeyword(name) => format!("@{name}"),
        Token::Hash { value, .. } => format!("#{value}"),
        Token::String { value, .. } => format!("{value:?}"),
        Token::Url { value, .. } => format!("url({value})"),
        Token::BadString | Token::BadUrl => "?".to_owned(),
        Token::Delim(c) => c.to_string(),
        Token::Number(n) => n.written.clone(),
        Token::Percentage(n) => format!("{}%", n.written),
        Token::Dimension { number, unit } => format!("{}{unit}", number.written),
        Token::UnicodeRange { start, end } => format!("U+{start:X}-{end:X}"),
        Token::IncludeMatch => "~=".to_owned(),
        Token::DashMatch => "|=".to_owned(),
        Token::PrefixMatch => "^=".to_owned(),
        Token::SuffixMatch => "$=".to_owned(),
        Token::SubstringMatch => "*=".to_owned(),
        Token::Column => "||".to_owned(),
        Token::Whitespace => " ".to_owned(),
        Token::Cdo => "<!--".to_owned(),
        Token::Cdc => "-->".to_owned(),
        Token::Colon => ":".to_owned(),
        Token::Semicolon => ";".to_owned(),
        Token::Comma => ",".to_owned(),
        Token::OpenSquare => "[".to_owned(),
        Token::CloseSquare => "]".to_owned(),
        Token::OpenParen => "(".to_owned(),
        Token::CloseParen => ")".to_owned(),
        Token::OpenCurly => "{".to_owned(),
        Token::CloseCurly => "}".to_owned(),
    }
}

/// "Parse a stylesheet", all at once.
#[cfg(test)]
pub fn stylesheet(text: &str) -> Vec<Item> {
    let mut sheet = Sheet::new(text);
    let mut items = Vec::new();
    loop {
        // The shortest pieces there are, which have to give what one does.
        match sheet.next(&mut Pace::within(std::time::Duration::ZERO)) {
            Next::Item(item) => items.push(item),
            Next::More => {}
            Next::End => break,
        }
    }
    assert_eq!(items, rules(&component_values(text), true));
    items
}

/// "Parse a list of rules".
#[cfg(test)]
pub fn rule_list(text: &str) -> Vec<Item> {
    rules(&component_values(text), false)
}

/// "Parse a rule".
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the CSS parsing tests use it")
)]
pub fn one_rule(text: &str) -> Result<Item, Failure> {
    let values = component_values(text);
    let mut cursor = Cursor::new(&values);
    cursor.skip_whitespace();
    let item = match cursor.peek() {
        None => return Err(Failure::Empty),
        Some(Value::Token(Token::AtKeyword(name))) => {
            cursor.at += 1;
            at_rule(&mut cursor, name)
        }
        Some(_) => qualified_rule(&mut cursor),
    };
    if item == Item::Invalid {
        return Err(Failure::Invalid);
    }
    cursor.skip_whitespace();
    if cursor.at_end() {
        Ok(item)
    } else {
        Err(Failure::ExtraInput)
    }
}

/// "Consume a declaration" from the values of one declaration (up to its
/// `;`). Reads nothing unless they start with a name and a colon.
pub fn declaration(values: &[Value]) -> Option<Declaration> {
    let mut cursor = Cursor::new(values);
    cursor.skip_whitespace();
    let Some(Value::Token(Token::Ident(name))) = cursor.peek() else {
        return None;
    };
    cursor.at += 1;
    cursor.skip_whitespace();
    if !cursor.peek()?.is_token(&Token::Colon) {
        return None;
    }
    cursor.at += 1;
    let mut value = values[cursor.at..].to_vec();
    // `!important` at the end, in any case and with whitespace around.
    let mut important = false;
    let mut end = value.len();
    while end > 0 && value[end - 1].is_whitespace() {
        end -= 1;
    }
    if end > 0
        && matches!(&value[end - 1], Value::Token(Token::Ident(word)) if word.eq_ignore_ascii_case("important"))
    {
        let mut bang = end - 1;
        while bang > 0 && value[bang - 1].is_whitespace() {
            bang -= 1;
        }
        if bang > 0 && value[bang - 1].is_token(&Token::Delim('!')) && top_level(&value, bang - 1) {
            value.truncate(bang - 1);
            important = true;
        }
    }
    Some(Declaration {
        name: name.clone(),
        value,
        important,
    })
}

/// Whether the entry at `index` is at the list's own level, not inside a
/// block or function.
fn top_level(values: &[Value], index: usize) -> bool {
    let mut at = 0;
    while at < index {
        at += values[at].span();
    }
    at == index
}

/// "Parse a list of declarations": declarations and at-rules, separated by
/// semicolons.
pub fn declaration_list(text: &str) -> Vec<Item> {
    let values = component_values(text);
    let mut cursor = Cursor::new(&values);
    let mut out = Vec::new();
    while let Some(value) = cursor.peek() {
        match value {
            Value::Token(Token::Whitespace | Token::Semicolon) => cursor.at += 1,
            Value::Token(Token::AtKeyword(name)) => {
                cursor.at += 1;
                out.push(at_rule(&mut cursor, name));
            }
            Value::Token(Token::Ident(_)) => {
                let start = cursor.at;
                skip_to_semicolon(&mut cursor);
                out.push(
                    declaration(&values[start..cursor.at]).map_or(Item::Invalid, Item::Declaration),
                );
            }
            _ => {
                skip_to_semicolon(&mut cursor);
                out.push(Item::Invalid);
            }
        }
    }
    out
}

fn skip_to_semicolon(cursor: &mut Cursor) {
    while let Some(value) = cursor.peek() {
        if value.is_token(&Token::Semicolon) {
            return;
        }
        cursor.next();
    }
}

/// "Parse a block's contents", with nested rules: declarations, at-rules
/// and qualified rules.
pub fn block_contents(values: &[Value]) -> Vec<Item> {
    let mut cursor = Cursor::new(values);
    let mut out = Vec::new();
    while let Some(value) = cursor.peek() {
        match value {
            Value::Token(Token::Whitespace | Token::Semicolon) => cursor.at += 1,
            Value::Token(Token::AtKeyword(name)) => {
                cursor.at += 1;
                out.push(at_rule(&mut cursor, name));
            }
            _ => {
                let start = cursor.at;
                let found = nested_declaration_end(values, start)
                    .and_then(|end| declaration(&values[start..end]).map(|d| (d, end)));
                match found {
                    Some((found, end)) => {
                        cursor.at = end;
                        out.push(Item::Declaration(found));
                    }
                    None => out.push(nested_qualified_rule(&mut cursor)),
                }
            }
        }
    }
    out
}

/// Where a declaration starting at `start` in a nested block ends (its `;` or
/// the end), or `None` when it is not one: no name and colon, or a value
/// holding a `{}` block and anything else but whitespace, which makes it a
/// rule unless the name is a variable's. It stops as soon as it knows, so a block of rules without
/// semicolons is read in linear time.
fn nested_declaration_end(values: &[Value], start: usize) -> Option<usize> {
    let mut at = start;
    let skip = |at: &mut usize| {
        while values.get(*at).is_some_and(Value::is_whitespace) {
            *at += 1;
        }
    };
    let Some(Value::Token(Token::Ident(name))) = values.get(at) else {
        return None;
    };
    let is_variable = name.starts_with("--");
    at += 1;
    skip(&mut at);
    if !values.get(at)?.is_token(&Token::Colon) {
        return None;
    }
    at += 1;
    let (mut block, mut other) = (false, false);
    while let Some(value) = values.get(at) {
        if value.is_token(&Token::Semicolon) {
            break;
        }
        if is_curly(value) {
            block = true;
        } else if !value.is_whitespace() {
            other = true;
        }
        if block && other && !is_variable {
            return None;
        }
        at += value.span();
    }
    Some(at.min(values.len()))
}

/// A nested qualified rule ends at its block; without one, at a semicolon.
fn nested_qualified_rule(cursor: &mut Cursor) -> Item {
    let mut prelude = Vec::new();
    while let Some(whole) = cursor.next() {
        match &whole[0] {
            value if is_curly(value) => {
                return Item::QualifiedRule {
                    prelude,
                    block: contents(whole),
                };
            }
            Value::Token(Token::Semicolon) => return Item::Invalid,
            _ => prelude.extend_from_slice(whole),
        }
    }
    Item::Invalid
}

/// "Parse a declaration".
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the CSS parsing tests use it")
)]
pub fn one_declaration(text: &str) -> Result<Declaration, Failure> {
    let values = component_values(text);
    let mut cursor = Cursor::new(&values);
    cursor.skip_whitespace();
    match cursor.peek() {
        None => Err(Failure::Empty),
        Some(Value::Token(Token::Ident(_))) => {
            declaration(&values[cursor.at..]).ok_or(Failure::Invalid)
        }
        Some(_) => Err(Failure::Invalid),
    }
}

/// "Parse a component value": exactly one, with whitespace around.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the CSS parsing tests use it")
)]
pub fn one_component_value(text: &str) -> Result<Vec<Value>, Failure> {
    let values = component_values(text);
    let mut cursor = Cursor::new(&values);
    cursor.skip_whitespace();
    let whole = cursor.next().ok_or(Failure::Empty)?;
    cursor.skip_whitespace();
    if cursor.at_end() {
        Ok(whole.to_vec())
    } else {
        Err(Failure::ExtraInput)
    }
}

/// The `<an+b>` microsyntax of `:nth-child()` and its family, from the values
/// inside the parentheses: `(a, b)`, or `None` when it is not one.
pub fn an_plus_b(values: &[Value]) -> Option<(i32, i32)> {
    let tokens: Vec<&Token> = siblings(values)
        .map(|(value, _)| match value {
            Value::Token(token) => Some(token),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let mut at = 0;
    let skip = |at: &mut usize| {
        while matches!(tokens.get(*at), Some(Token::Whitespace)) {
            *at += 1;
        }
    };
    skip(&mut at);
    let integer = |token: &Token| match token {
        Token::Number(n) if n.integer => to_i32(n.value),
        _ => None,
    };
    let signless_integer = |token: &Token| match token {
        Token::Number(n) if n.integer && !n.written.starts_with(['+', '-']) => to_i32(n.value),
        _ => None,
    };
    // After `an` (or its forms): nothing, `<signed-integer>`, `+ <n>` or `- <n>`.
    let rest = |a: i32, at: &mut usize| -> Option<(i32, i32)> {
        skip(at);
        let Some(token) = tokens.get(*at) else {
            return Some((a, 0));
        };
        *at += 1;
        let b = match token {
            Token::Number(n) if n.integer && n.written.starts_with(['+', '-']) => to_i32(n.value)?,
            Token::Delim(sign @ ('+' | '-')) => {
                skip(at);
                let n = signless_integer(tokens.get(*at)?)?;
                *at += 1;
                if *sign == '-' { -n } else { n }
            }
            _ => return None,
        };
        Some((a, b))
    };
    let first = *tokens.get(at)?;
    at += 1;
    let result = match first {
        Token::Ident(name) if name.eq_ignore_ascii_case("odd") => (2, 1),
        Token::Ident(name) if name.eq_ignore_ascii_case("even") => (2, 0),
        Token::Number(_) => (0, integer(first)?),
        Token::Dimension { number, unit } if number.integer => {
            let a = to_i32(number.value)?;
            match n_form(unit)? {
                NForm::N => rest(a, &mut at)?,
                NForm::NDash => {
                    skip(&mut at);
                    let b = signless_integer(tokens.get(at)?)?;
                    at += 1;
                    (a, -b)
                }
                NForm::NDashDigits(b) => (a, b),
            }
        }
        Token::Ident(name) => {
            let (a, form) = match name.strip_prefix('-') {
                Some(rest) => (-1, n_form(rest)?),
                None => (1, n_form(name)?),
            };
            match form {
                NForm::N => rest(a, &mut at)?,
                NForm::NDash => {
                    skip(&mut at);
                    let b = signless_integer(tokens.get(at)?)?;
                    at += 1;
                    (a, -b)
                }
                NForm::NDashDigits(b) => (a, b),
            }
        }
        Token::Delim('+') => {
            // `+n…`, with nothing between the sign and the identifier.
            let Some(Token::Ident(name)) = tokens.get(at) else {
                return None;
            };
            at += 1;
            if name.starts_with('-') {
                return None;
            }
            match n_form(name)? {
                NForm::N => rest(1, &mut at)?,
                NForm::NDash => {
                    skip(&mut at);
                    let b = signless_integer(tokens.get(at)?)?;
                    at += 1;
                    (1, -b)
                }
                NForm::NDashDigits(b) => (1, b),
            }
        }
        _ => return None,
    };
    skip(&mut at);
    (at == tokens.len()).then_some(result)
}

enum NForm {
    /// `n`
    N,
    /// `n-`
    NDash,
    /// `n-` and digits
    NDashDigits(i32),
}

fn n_form(unit: &str) -> Option<NForm> {
    let mut chars = unit.chars();
    if !chars.next()?.eq_ignore_ascii_case(&'n') {
        return None;
    }
    let rest = chars.as_str();
    if rest.is_empty() {
        return Some(NForm::N);
    }
    let digits = rest.strip_prefix('-')?;
    if digits.is_empty() {
        return Some(NForm::NDash);
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let b: i64 = digits.parse().ok()?;
    Some(NForm::NDashDigits(i32::try_from(-b).ok()?))
}

fn to_i32(value: f64) -> Option<i32> {
    (value.fract() == 0.0 && value >= f64::from(i32::MIN) && value <= f64::from(i32::MAX))
        .then_some(value as i32)
}
