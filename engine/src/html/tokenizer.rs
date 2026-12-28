//! The HTML standard's tokenizer (section 13.2.5): turns a page's text into
//! doctypes, tags, comments and text, exactly as the standard says, including
//! for broken HTML.
//!
//! The tokenizer is a loop over one state at a time; nothing in it recurses, so
//! a page cannot make it go deeper than it is. Its input has already been
//! decoded (`encoding.rs`); [`preprocess`] then does what the standard's
//! "preprocessing the input stream" asks.
//!
//! The tree builder steers it through [`Tokenizer::set_state`] (for `<title>`,
//! `<script>` and the like) and [`Tokenizer::set_cdata_allowed`] (for SVG and
//! MathML). Parse errors are recorded with their position but change nothing:
//! the standard says how to go on after each one.

use std::collections::{HashSet, VecDeque};
use std::ops::Range;

use super::entities::NAMED;

/// The text in a token: a tag's name, an attribute or a comment.
pub type Text = String;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attribute {
    pub name: Text,
    pub value: Text,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tag {
    pub name: Text,
    pub self_closing: bool,
    pub attributes: Vec<Attribute>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Doctype {
    pub name: Option<Text>,
    pub public_id: Option<Text>,
    pub system_id: Option<Text>,
    pub force_quirks: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    Doctype(Doctype),
    StartTag(Tag),
    EndTag(Tag),
    Comment(Text),
    /// `<?target data>`.
    ProcessingInstruction {
        target: Text,
        data: Text,
    },
    /// A run of text. Runs next to each other may come as separate tokens.
    Characters(Text),
    EndOfFile,
}

/// The states a tree builder may put the tokenizer in, besides the one it
/// starts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    // Only the html5lib tests start the tokenizer in these.
    #[cfg(test)]
    Data,
    Rcdata,
    Rawtext,
    ScriptData,
    Plaintext,
    #[cfg(test)]
    CdataSection,
}

macro_rules! errors {
    ($($variant:ident => $code:literal,)*) => {
        /// The standard's parse errors, by their codes.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum ErrorKind { $($variant,)* }

        impl ErrorKind {
            /// The code the standard gives the error.
            #[cfg(test)]
            pub fn code(self) -> &'static str {
                match self { $(Self::$variant => $code,)* }
            }
        }
    };
}

// `invalid-character-in-processing-instruction-target` and
// `reserved-processing-instruction-target` are the engine's own names: the
// html5lib tests give no code for these cases.
errors! {
    AbruptClosingOfEmptyComment => "abrupt-closing-of-empty-comment",
    AbruptDoctypePublicIdentifier => "abrupt-doctype-public-identifier",
    AbruptDoctypeSystemIdentifier => "abrupt-doctype-system-identifier",
    AbsenceOfDigitsInNumericCharacterReference => "absence-of-digits-in-numeric-character-reference",
    CdataInHtmlContent => "cdata-in-html-content",
    CharacterReferenceOutsideUnicodeRange => "character-reference-outside-unicode-range",
    ControlCharacterInInputStream => "control-character-in-input-stream",
    ControlCharacterReference => "control-character-reference",
    DuplicateAttribute => "duplicate-attribute",
    EndTagWithAttributes => "end-tag-with-attributes",
    EndTagWithTrailingSolidus => "end-tag-with-trailing-solidus",
    EofBeforeTagName => "eof-before-tag-name",
    EofInCdata => "eof-in-cdata",
    EofInComment => "eof-in-comment",
    EofInDoctype => "eof-in-doctype",
    EofInProcessingInstruction => "eof-in-processing-instruction",
    EofInScriptHtmlCommentLikeText => "eof-in-script-html-comment-like-text",
    EofInTag => "eof-in-tag",
    IncorrectlyClosedComment => "incorrectly-closed-comment",
    IncorrectlyOpenedComment => "incorrectly-opened-comment",
    InvalidCharacterInProcessingInstructionTarget => "invalid-character-in-processing-instruction-target",
    InvalidFirstCharacterOfProcessingInstructionTarget => "invalid-first-character-of-processing-instruction-target",
    ReservedProcessingInstructionTarget => "reserved-processing-instruction-target",
    InvalidCharacterSequenceAfterDoctypeName => "invalid-character-sequence-after-doctype-name",
    InvalidFirstCharacterOfTagName => "invalid-first-character-of-tag-name",
    MissingAttributeValue => "missing-attribute-value",
    MissingDoctypeName => "missing-doctype-name",
    MissingDoctypePublicIdentifier => "missing-doctype-public-identifier",
    MissingDoctypeSystemIdentifier => "missing-doctype-system-identifier",
    MissingEndTagName => "missing-end-tag-name",
    MissingQuoteBeforeDoctypePublicIdentifier => "missing-quote-before-doctype-public-identifier",
    MissingQuoteBeforeDoctypeSystemIdentifier => "missing-quote-before-doctype-system-identifier",
    MissingSemicolonAfterCharacterReference => "missing-semicolon-after-character-reference",
    MissingWhitespaceAfterDoctypePublicKeyword => "missing-whitespace-after-doctype-public-keyword",
    MissingWhitespaceAfterDoctypeSystemKeyword => "missing-whitespace-after-doctype-system-keyword",
    MissingWhitespaceBeforeDoctypeName => "missing-whitespace-before-doctype-name",
    MissingWhitespaceBetweenAttributes => "missing-whitespace-between-attributes",
    MissingWhitespaceBetweenDoctypePublicAndSystemIdentifiers => "missing-whitespace-between-doctype-public-and-system-identifiers",
    NestedComment => "nested-comment",
    NoncharacterCharacterReference => "noncharacter-character-reference",
    NoncharacterInInputStream => "noncharacter-in-input-stream",
    NullCharacterReference => "null-character-reference",
    SurrogateCharacterReference => "surrogate-character-reference",
    UnexpectedCharacterAfterDoctypeSystemIdentifier => "unexpected-character-after-doctype-system-identifier",
    UnexpectedCharacterInAttributeName => "unexpected-character-in-attribute-name",
    UnexpectedCharacterInUnquotedAttributeValue => "unexpected-character-in-unquoted-attribute-value",
    UnexpectedEqualsSignBeforeAttributeName => "unexpected-equals-sign-before-attribute-name",
    UnexpectedNullCharacter => "unexpected-null-character",
    UnexpectedSolidusInTag => "unexpected-solidus-in-tag",
    UnknownNamedCharacterReference => "unknown-named-character-reference",
}

/// A parse error and the byte position in the preprocessed text of the
/// character it was found at (the text's length for the end of the file).
/// Only the html5lib tests read them: pages do not report errors, so a page
/// full of them costs no memory.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ErrorKind,
    pub offset: usize,
}

/// The standard's "preprocessing the input stream", for text that comes in pieces:
/// every CR LF pair and every lone CR becomes LF. (What is decoded has no
/// surrogates, so the standard's surrogate errors cannot happen.)
#[derive(Debug, Default)]
pub struct LineEnds {
    /// The text so far ended with a CR, for which there is a LF already.
    after_cr: bool,
}

impl LineEnds {
    /// Adds the next piece of text to `out`.
    pub fn add(&mut self, text: &str, out: &mut String) {
        out.reserve(text.len());
        for part in text.split_inclusive('\r') {
            let part = if std::mem::take(&mut self.after_cr) {
                part.strip_prefix('\n').unwrap_or(part)
            } else {
                part
            };
            match part.strip_suffix('\r') {
                Some(line) => {
                    out.push_str(line);
                    out.push('\n');
                    self.after_cr = true;
                }
                None => out.push_str(part),
            }
        }
    }
}

/// The same for a whole text.
#[cfg(test)]
pub fn preprocess(text: &str) -> String {
    let mut out = String::new();
    LineEnds::default().add(text, &mut out);
    out
}

/// The 1-based line and column of a byte position in `text`. Columns count
/// UTF-16 code units, as html5lib (and JavaScript) do.
#[cfg(test)]
pub fn line_and_column(text: &str, offset: usize) -> (usize, usize) {
    let before = text.get(..offset).unwrap_or(text);
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = before.matches('\n').count() + 1;
    (line, before[line_start..].encode_utf16().count() + 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Data,
    Rcdata,
    Rawtext,
    ScriptData,
    Plaintext,
    TagOpen,
    EndTagOpen,
    TagName,
    RcdataLessThanSign,
    RcdataEndTagOpen,
    RcdataEndTagName,
    RawtextLessThanSign,
    RawtextEndTagOpen,
    RawtextEndTagName,
    ScriptDataLessThanSign,
    ScriptDataEndTagOpen,
    ScriptDataEndTagName,
    ScriptDataEscapeStart,
    ScriptDataEscapeStartDash,
    ScriptDataEscaped,
    ScriptDataEscapedDash,
    ScriptDataEscapedDashDash,
    ScriptDataEscapedLessThanSign,
    ScriptDataEscapedEndTagOpen,
    ScriptDataEscapedEndTagName,
    ScriptDataDoubleEscapeStart,
    ScriptDataDoubleEscaped,
    ScriptDataDoubleEscapedDash,
    ScriptDataDoubleEscapedDashDash,
    ScriptDataDoubleEscapedLessThanSign,
    ScriptDataDoubleEscapeEnd,
    BeforeAttributeName,
    AttributeName,
    AfterAttributeName,
    BeforeAttributeValue,
    AttributeValueDoubleQuoted,
    AttributeValueSingleQuoted,
    AttributeValueUnquoted,
    AfterAttributeValueQuoted,
    SelfClosingStartTag,
    BogusComment,
    MarkupDeclarationOpen,
    CommentStart,
    CommentStartDash,
    Comment,
    CommentLessThanSign,
    CommentLessThanSignBang,
    CommentLessThanSignBangDash,
    CommentLessThanSignBangDashDash,
    CommentEndDash,
    CommentEnd,
    CommentEndBang,
    Doctype,
    BeforeDoctypeName,
    DoctypeName,
    AfterDoctypeName,
    AfterDoctypePublicKeyword,
    BeforeDoctypePublicIdentifier,
    DoctypePublicIdentifierDoubleQuoted,
    DoctypePublicIdentifierSingleQuoted,
    AfterDoctypePublicIdentifier,
    BetweenDoctypePublicAndSystemIdentifiers,
    AfterDoctypeSystemKeyword,
    BeforeDoctypeSystemIdentifier,
    DoctypeSystemIdentifierDoubleQuoted,
    DoctypeSystemIdentifierSingleQuoted,
    AfterDoctypeSystemIdentifier,
    BogusDoctype,
    ProcessingInstructionTargetStart,
    ProcessingInstructionTarget,
    BeforeProcessingInstructionData,
    ProcessingInstructionData,
    CdataSection,
    CdataSectionBracket,
    CdataSectionEnd,
    CharacterReference,
    NamedCharacterReference,
    AmbiguousAmpersand,
    NumericCharacterReference,
    HexadecimalCharacterReferenceStart,
    DecimalCharacterReferenceStart,
    HexadecimalCharacterReference,
    DecimalCharacterReference,
    NumericCharacterReferenceEnd,
}

/// Which kind of tag is being read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TagKind {
    Start,
    End,
}

/// A tag with more attributes than this checks for duplicates with a set.
const ATTRIBUTES_CHECKED_BY_SCAN: usize = 16;

/// The largest numeric character reference value kept exactly; anything above
/// is outside Unicode either way.
const NUMERIC_CEILING: u32 = 0x11_0000;

/// While more text may come, this many bytes are kept back, so that no step runs
/// into the end of what is there: more than any step looks at, which is a named
/// character reference and the character after it.
const KEPT_BACK: usize = 64;

/// Text that was read is dropped once there is this much of it, in bytes.
const DROPPED_AT: usize = 64 * 1024;

#[derive(Debug)]
pub struct Tokenizer {
    /// What was not dropped yet of the text so far.
    input: String,
    /// How many bytes were dropped before it.
    dropped: usize,
    /// No more text comes.
    ended: bool,
    /// The byte position of the next character to read.
    pos: usize,
    /// The character read last and where it starts; `None` is the end of file.
    current: Option<char>,
    current_at: usize,
    reconsume: bool,
    /// Input errors are reported once per position, however often a character
    /// is read again.
    checked_up_to: usize,
    state: State,
    return_state: State,
    done: bool,
    cdata_allowed: bool,

    tag_kind: TagKind,
    tag: Tag,
    /// Where the tag read last starts, counted from the start of the text.
    tag_at: usize,
    /// The current attribute is a duplicate and is dropped when it ends.
    drop_attribute: bool,
    attribute_names: HashSet<Text>,
    last_start_tag: Option<Text>,
    comment: Text,
    doctype: Doctype,
    /// The processing instruction being read: its target and data, and where
    /// its target ended (an end of file inside it is reported there).
    instruction_target: Text,
    instruction_data: Text,
    instruction_target_end: usize,
    buffer: Text,
    reference: u32,

    text: Text,
    queue: VecDeque<Token>,
    #[cfg(test)]
    errors: Vec<ParseError>,
}

impl Tokenizer {
    /// A tokenizer without any text yet.
    pub fn new() -> Self {
        Self {
            input: String::new(),
            dropped: 0,
            ended: false,
            pos: 0,
            current: None,
            current_at: 0,
            reconsume: false,
            checked_up_to: 0,
            state: State::Data,
            return_state: State::Data,
            done: false,
            cdata_allowed: false,
            tag_kind: TagKind::Start,
            tag: Tag::default(),
            tag_at: 0,
            drop_attribute: false,
            attribute_names: HashSet::new(),
            last_start_tag: None,
            comment: Text::new(),
            doctype: Doctype::default(),
            instruction_target: Text::new(),
            instruction_data: Text::new(),
            instruction_target_end: 0,
            buffer: Text::new(),
            reference: 0,
            text: Text::new(),
            queue: VecDeque::new(),
            #[cfg(test)]
            errors: Vec::new(),
        }
    }

    /// Adds text that has been through [`LineEnds`].
    pub fn add(&mut self, text: &str) {
        // Positions are only needed from the current character on.
        if self.current_at >= DROPPED_AT {
            let read = self.current_at;
            self.input.drain(..read);
            self.dropped += read;
            self.current_at = 0;
            self.pos -= read;
            self.checked_up_to = self.checked_up_to.saturating_sub(read);
            self.instruction_target_end = self.instruction_target_end.saturating_sub(read);
        }
        self.input.push_str(text);
    }

    /// Says that there is no more text.
    pub fn end(&mut self) {
        self.ended = true;
    }

    pub fn set_state(&mut self, start: Start) {
        self.state = match start {
            #[cfg(test)]
            Start::Data => State::Data,
            Start::Rcdata => State::Rcdata,
            Start::Rawtext => State::Rawtext,
            Start::ScriptData => State::ScriptData,
            Start::Plaintext => State::Plaintext,
            #[cfg(test)]
            Start::CdataSection => State::CdataSection,
        };
    }

    /// Sets the name of the last start tag, for the standard's "appropriate end
    /// tag token" (used by the tests; fragments, which are not read, would
    /// need it too).
    #[cfg(test)]
    pub fn set_last_start_tag(&mut self, name: Option<&str>) {
        self.last_start_tag = name.map(str::to_owned);
    }

    /// Whether `<![CDATA[` starts a CDATA section: the tree builder allows it
    /// while the adjusted current node is not an HTML element.
    pub fn set_cdata_allowed(&mut self, allowed: bool) {
        self.cdata_allowed = allowed;
    }

    /// Where the tag that was just returned starts, in bytes from the start of the text.
    pub fn tag_position(&self) -> usize {
        self.tag_at
    }

    /// How far the text is read when no tag, comment or the like is being read.
    pub fn text_position(&self) -> Option<usize> {
        (self.state == State::Data).then_some(self.dropped + self.pos)
    }

    #[cfg(test)]
    pub fn errors(&self) -> &[ParseError] {
        &self.errors
    }

    /// The next token; [`Token::EndOfFile`] once the input is used up, and on
    /// every call after that. `None` before the end when more text has to be
    /// added first. Which tokens there are does not depend on how the text was
    /// cut when it was added.
    pub fn next_token(&mut self) -> Option<Token> {
        loop {
            if let Some(token) = self.queue.pop_front() {
                return Some(token);
            }
            if self.done {
                return Some(Token::EndOfFile);
            }
            if !self.ended && self.input.len() - self.current_at < KEPT_BACK {
                return None;
            }
            self.step();
        }
    }

    // Reading the input.

    fn consume(&mut self) -> Option<char> {
        if self.reconsume {
            self.reconsume = false;
            return self.current;
        }
        self.current_at = self.pos;
        let next = self.input[self.pos..].chars().next();
        if let Some(c) = next {
            self.pos += c.len_utf8();
            if self.current_at >= self.checked_up_to {
                self.checked_up_to = self.pos;
                self.check_input_character(c);
            }
        }
        self.current = next;
        next
    }

    /// Reads on over printable ASCII up to a reference or `end`, as far as it is there, and
    /// says where in the input that was. Nothing in it is an error, so the states that keep
    /// what they read need not look at each character.
    fn plain(&mut self, end: u8) -> Range<usize> {
        let rest = self.input.as_bytes().get(self.pos..).unwrap_or_default();
        let is_plain = |b: &&u8| matches!(b, b' '..=b'~') && **b != b'&' && **b != end;
        let length = rest.iter().take_while(is_plain).count();
        let from = self.pos;
        if let Some(last) = length.checked_sub(1).and_then(|at| rest.get(at)) {
            self.current = Some(char::from(*last));
            self.pos += length;
            self.current_at = self.pos - 1;
            self.checked_up_to = self.checked_up_to.max(self.pos);
        }
        from..self.pos
    }

    fn check_input_character(&mut self, c: char) {
        let code = u32::from(c);
        if is_noncharacter(code) {
            self.error(ErrorKind::NoncharacterInInputStream);
        } else if is_control(code) && !is_ascii_whitespace(code) && code != 0 {
            self.error(ErrorKind::ControlCharacterInInputStream);
        }
    }

    /// The current character is read again by the next state.
    fn reconsume_in(&mut self, state: State) {
        self.reconsume = true;
        self.state = state;
    }

    /// Whether the text after the current character starts with `word`
    /// (`ignore_case` for ASCII letters); if so, it is read.
    fn next_is(&mut self, word: &str, ignore_case: bool) -> bool {
        // When the current character is to be read again, it is the first
        // character of what follows.
        let from = if self.reconsume {
            self.current_at
        } else {
            self.pos
        };
        let Some(rest) = self.input.get(from..from + word.len()) else {
            return false;
        };
        let matches = if ignore_case {
            rest.eq_ignore_ascii_case(word)
        } else {
            rest == word
        };
        if matches {
            self.reconsume = false;
            // The characters are read one by one so that input errors are
            // found in them.
            self.pos = from;
            for _ in 0..word.len() {
                self.consume();
            }
        }
        matches
    }

    fn error(&mut self, kind: ErrorKind) {
        self.record(kind, self.current_at);
    }

    /// Keeps a parse error for the tests; outside them errors are dropped.
    #[cfg(test)]
    fn record(&mut self, kind: ErrorKind, offset: usize) {
        let offset = self.dropped + offset;
        self.errors.push(ParseError { kind, offset });
    }

    #[cfg(not(test))]
    fn record(&mut self, _kind: ErrorKind, _offset: usize) {}

    /// An error found by looking ahead, without reading: it is at the next
    /// character to be read.
    fn error_ahead(&mut self, kind: ErrorKind) {
        let offset = if self.reconsume {
            self.current_at
        } else {
            self.pos
        };
        // The character there has been looked at, so its own input error, if
        // any, comes first.
        if offset >= self.checked_up_to
            && let Some(c) = self.input[offset..].chars().next()
        {
            let current_at = std::mem::replace(&mut self.current_at, offset);
            self.check_input_character(c);
            self.current_at = current_at;
            self.checked_up_to = offset + c.len_utf8();
        }
        self.record(kind, offset);
    }

    // Making tokens.

    fn emit_char(&mut self, c: char) {
        self.text.push(c);
    }

    fn emit_str(&mut self, s: &str) {
        self.text.push_str(s);
    }

    /// The text read since the last token, although nothing that ends it has come yet.
    pub fn text_so_far(&mut self) -> Option<Token> {
        self.flush_text();
        self.queue.pop_front()
    }

    fn flush_text(&mut self) {
        if !self.text.is_empty() {
            let text = std::mem::take(&mut self.text);
            self.queue.push_back(Token::Characters(text));
        }
    }

    fn emit(&mut self, token: Token) {
        self.flush_text();
        self.queue.push_back(token);
    }

    fn emit_eof(&mut self) {
        self.flush_text();
        self.queue.push_back(Token::EndOfFile);
        self.done = true;
    }

    fn new_tag(&mut self, kind: TagKind) {
        // The current character is the first of its name, after `<` or `</`.
        let before = match kind {
            TagKind::Start => 1,
            TagKind::End => 2,
        };
        self.tag_at = (self.dropped + self.current_at).saturating_sub(before);
        self.tag_kind = kind;
        self.tag = Tag::default();
        self.drop_attribute = false;
        self.attribute_names.clear();
    }

    fn emit_tag(&mut self) {
        self.finish_attribute_name();
        let tag = std::mem::take(&mut self.tag);
        match self.tag_kind {
            TagKind::Start => {
                self.last_start_tag = Some(tag.name.clone());
                self.emit(Token::StartTag(tag));
            }
            TagKind::End => {
                if !tag.attributes.is_empty() {
                    self.error(ErrorKind::EndTagWithAttributes);
                }
                if tag.self_closing {
                    self.error(ErrorKind::EndTagWithTrailingSolidus);
                }
                self.emit(Token::EndTag(tag));
            }
        }
    }

    fn appropriate_end_tag(&self) -> bool {
        self.last_start_tag.as_deref() == Some(self.tag.name.as_str())
    }

    fn start_attribute(&mut self) {
        self.finish_attribute_name();
        self.drop_attribute = false;
        self.tag.attributes.push(Attribute::default());
    }

    fn attribute_name(&mut self) -> &mut Text {
        &mut self.last_attribute().name
    }

    fn attribute_value(&mut self) -> &mut Text {
        &mut self.last_attribute().value
    }

    /// The attribute being read: the tag's last, made if there is none yet.
    /// Taken off and put back so that no index is needed.
    fn last_attribute(&mut self) -> &mut Attribute {
        let last = self.tag.attributes.pop().unwrap_or_default();
        self.tag.attributes.push_mut(last)
    }

    /// Checks the attribute whose name just ended for a duplicate. The
    /// standard drops a duplicate when the tag is emitted; keeping only a
    /// marker until then gives the same tag.
    fn leave_attribute_name(&mut self) {
        let Some(last) = self.tag.attributes.last() else {
            return;
        };
        let earlier = &self.tag.attributes[..self.tag.attributes.len() - 1];
        let duplicate = if earlier.len() < ATTRIBUTES_CHECKED_BY_SCAN {
            earlier.iter().any(|a| a.name == last.name)
        } else {
            if self.attribute_names.is_empty() {
                self.attribute_names = earlier.iter().map(|a| a.name.clone()).collect();
            }
            self.attribute_names.contains(&last.name)
        };
        if duplicate {
            self.error(ErrorKind::DuplicateAttribute);
            self.drop_attribute = true;
        } else if !self.attribute_names.is_empty() {
            self.attribute_names.insert(last.name.clone());
        }
    }

    /// Drops the attribute just read if it was a duplicate.
    fn finish_attribute_name(&mut self) {
        if self.drop_attribute {
            self.tag.attributes.pop();
            self.drop_attribute = false;
        }
    }

    fn emit_comment(&mut self) {
        let comment = std::mem::take(&mut self.comment);
        self.emit(Token::Comment(comment));
    }

    fn emit_doctype(&mut self) {
        let doctype = std::mem::take(&mut self.doctype);
        self.emit(Token::Doctype(doctype));
    }

    fn eof_in_doctype(&mut self) {
        self.error(ErrorKind::EofInDoctype);
        self.doctype.force_quirks = true;
        self.emit_doctype();
        self.emit_eof();
    }

    fn in_attribute(&self) -> bool {
        matches!(
            self.return_state,
            State::AttributeValueDoubleQuoted
                | State::AttributeValueSingleQuoted
                | State::AttributeValueUnquoted
        )
    }

    /// The standard's "flush code points consumed as a character reference".
    fn flush_reference(&mut self) {
        let buffer = std::mem::take(&mut self.buffer);
        if self.in_attribute() {
            self.attribute_value().push_str(&buffer);
        } else {
            self.emit_str(&buffer);
        }
        self.buffer = buffer;
        self.buffer.clear();
    }

    /// The end of an end tag name in RCDATA, RAWTEXT or script data: the
    /// characters read so far go out as text unless the tag is appropriate.
    fn text_end_tag_name(&mut self, c: Option<char>, back_to: State) {
        match c {
            Some('\t' | '\n' | '\x0C' | ' ') if self.appropriate_end_tag() => {
                self.state = State::BeforeAttributeName;
            }
            Some('/') if self.appropriate_end_tag() => self.state = State::SelfClosingStartTag,
            Some('>') if self.appropriate_end_tag() => {
                self.state = State::Data;
                self.emit_tag();
            }
            Some(c) if c.is_ascii_alphabetic() => {
                self.tag.name.push(c.to_ascii_lowercase());
                self.buffer.push(c);
            }
            _ => {
                self.emit_str("</");
                let buffer = std::mem::take(&mut self.buffer);
                self.emit_str(&buffer);
                self.reconsume_in(back_to);
            }
        }
    }

    fn step(&mut self) {
        // These states look ahead instead of reading one character first.
        match self.state {
            State::MarkupDeclarationOpen => return self.markup_declaration_open(),
            State::NumericCharacterReferenceEnd => return self.numeric_reference_end(),
            _ => {}
        }
        let c = self.consume();
        match self.state {
            State::Data => match c {
                Some('&') => {
                    self.return_state = State::Data;
                    self.state = State::CharacterReference;
                }
                Some('<') => self.state = State::TagOpen,
                Some('\0') => {
                    self.error(ErrorKind::UnexpectedNullCharacter);
                    self.emit_char('\0');
                }
                Some(c) => {
                    self.emit_char(c);
                    let plain = self.plain(b'<');
                    self.text
                        .push_str(self.input.get(plain).unwrap_or_default());
                }
                None => self.emit_eof(),
            },
            State::Rcdata => match c {
                Some('&') => {
                    self.return_state = State::Rcdata;
                    self.state = State::CharacterReference;
                }
                Some('<') => self.state = State::RcdataLessThanSign,
                Some('\0') => self.null_as_replacement(),
                Some(c) => self.emit_char(c),
                None => self.emit_eof(),
            },
            State::Rawtext => match c {
                Some('<') => self.state = State::RawtextLessThanSign,
                Some('\0') => self.null_as_replacement(),
                Some(c) => self.emit_char(c),
                None => self.emit_eof(),
            },
            State::ScriptData => match c {
                Some('<') => self.state = State::ScriptDataLessThanSign,
                Some('\0') => self.null_as_replacement(),
                Some(c) => self.emit_char(c),
                None => self.emit_eof(),
            },
            State::Plaintext => match c {
                Some('\0') => self.null_as_replacement(),
                Some(c) => self.emit_char(c),
                None => self.emit_eof(),
            },
            State::TagOpen => match c {
                Some('!') => self.state = State::MarkupDeclarationOpen,
                Some('/') => self.state = State::EndTagOpen,
                Some(c) if c.is_ascii_alphabetic() => {
                    self.new_tag(TagKind::Start);
                    self.reconsume_in(State::TagName);
                }
                Some('?') => self.state = State::ProcessingInstructionTargetStart,
                None => {
                    self.error(ErrorKind::EofBeforeTagName);
                    self.emit_char('<');
                    self.emit_eof();
                }
                Some(_) => {
                    self.error(ErrorKind::InvalidFirstCharacterOfTagName);
                    self.emit_char('<');
                    self.reconsume_in(State::Data);
                }
            },
            State::EndTagOpen => match c {
                Some(c) if c.is_ascii_alphabetic() => {
                    self.new_tag(TagKind::End);
                    self.reconsume_in(State::TagName);
                }
                Some('>') => {
                    self.error(ErrorKind::MissingEndTagName);
                    self.state = State::Data;
                }
                None => {
                    self.error(ErrorKind::EofBeforeTagName);
                    self.emit_str("</");
                    self.emit_eof();
                }
                Some(_) => {
                    self.error(ErrorKind::InvalidFirstCharacterOfTagName);
                    self.comment.clear();
                    self.reconsume_in(State::BogusComment);
                }
            },
            State::TagName => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => self.state = State::BeforeAttributeName,
                Some('/') => self.state = State::SelfClosingStartTag,
                Some('>') => {
                    self.state = State::Data;
                    self.emit_tag();
                }
                Some('\0') => {
                    self.error(ErrorKind::UnexpectedNullCharacter);
                    self.tag.name.push('\u{FFFD}');
                }
                Some(c) => self.tag.name.push(c.to_ascii_lowercase()),
                None => self.eof_in_tag(),
            },
            State::RcdataLessThanSign => {
                self.text_less_than_sign(c, State::RcdataEndTagOpen, State::Rcdata)
            }
            State::RcdataEndTagOpen => {
                self.text_end_tag_open(c, State::RcdataEndTagName, State::Rcdata);
            }
            State::RcdataEndTagName => self.text_end_tag_name(c, State::Rcdata),
            State::RawtextLessThanSign => {
                self.text_less_than_sign(c, State::RawtextEndTagOpen, State::Rawtext)
            }
            State::RawtextEndTagOpen => {
                self.text_end_tag_open(c, State::RawtextEndTagName, State::Rawtext);
            }
            State::RawtextEndTagName => self.text_end_tag_name(c, State::Rawtext),
            State::ScriptDataLessThanSign => match c {
                Some('/') => {
                    self.buffer.clear();
                    self.state = State::ScriptDataEndTagOpen;
                }
                Some('!') => {
                    self.state = State::ScriptDataEscapeStart;
                    self.emit_str("<!");
                }
                _ => {
                    self.emit_char('<');
                    self.reconsume_in(State::ScriptData);
                }
            },
            State::ScriptDataEndTagOpen => {
                self.text_end_tag_open(c, State::ScriptDataEndTagName, State::ScriptData);
            }
            State::ScriptDataEndTagName => self.text_end_tag_name(c, State::ScriptData),
            State::ScriptDataEscapeStart => match c {
                Some('-') => {
                    self.state = State::ScriptDataEscapeStartDash;
                    self.emit_char('-');
                }
                _ => self.reconsume_in(State::ScriptData),
            },
            State::ScriptDataEscapeStartDash => match c {
                Some('-') => {
                    self.state = State::ScriptDataEscapedDashDash;
                    self.emit_char('-');
                }
                _ => self.reconsume_in(State::ScriptData),
            },
            State::ScriptDataEscaped => match c {
                Some('-') => {
                    self.state = State::ScriptDataEscapedDash;
                    self.emit_char('-');
                }
                Some('<') => self.state = State::ScriptDataEscapedLessThanSign,
                Some('\0') => self.null_as_replacement(),
                Some(c) => self.emit_char(c),
                None => self.eof_in_script_comment(),
            },
            State::ScriptDataEscapedDash => match c {
                Some('-') => {
                    self.state = State::ScriptDataEscapedDashDash;
                    self.emit_char('-');
                }
                Some('<') => self.state = State::ScriptDataEscapedLessThanSign,
                Some('\0') => {
                    self.state = State::ScriptDataEscaped;
                    self.null_as_replacement();
                }
                Some(c) => {
                    self.state = State::ScriptDataEscaped;
                    self.emit_char(c);
                }
                None => self.eof_in_script_comment(),
            },
            State::ScriptDataEscapedDashDash => match c {
                Some('-') => self.emit_char('-'),
                Some('<') => self.state = State::ScriptDataEscapedLessThanSign,
                Some('>') => {
                    self.state = State::ScriptData;
                    self.emit_char('>');
                }
                Some('\0') => {
                    self.state = State::ScriptDataEscaped;
                    self.null_as_replacement();
                }
                Some(c) => {
                    self.state = State::ScriptDataEscaped;
                    self.emit_char(c);
                }
                None => self.eof_in_script_comment(),
            },
            State::ScriptDataEscapedLessThanSign => match c {
                Some('/') => {
                    self.buffer.clear();
                    self.state = State::ScriptDataEscapedEndTagOpen;
                }
                Some(c) if c.is_ascii_alphabetic() => {
                    self.buffer.clear();
                    self.emit_char('<');
                    self.reconsume_in(State::ScriptDataDoubleEscapeStart);
                }
                _ => {
                    self.emit_char('<');
                    self.reconsume_in(State::ScriptDataEscaped);
                }
            },
            State::ScriptDataEscapedEndTagOpen => self.text_end_tag_open(
                c,
                State::ScriptDataEscapedEndTagName,
                State::ScriptDataEscaped,
            ),
            State::ScriptDataEscapedEndTagName => {
                self.text_end_tag_name(c, State::ScriptDataEscaped);
            }
            State::ScriptDataDoubleEscapeStart => {
                self.double_escape_edge(c, State::ScriptDataDoubleEscaped, State::ScriptDataEscaped)
            }
            State::ScriptDataDoubleEscaped => match c {
                Some('-') => {
                    self.state = State::ScriptDataDoubleEscapedDash;
                    self.emit_char('-');
                }
                Some('<') => {
                    self.state = State::ScriptDataDoubleEscapedLessThanSign;
                    self.emit_char('<');
                }
                Some('\0') => self.null_as_replacement(),
                Some(c) => self.emit_char(c),
                None => self.eof_in_script_comment(),
            },
            State::ScriptDataDoubleEscapedDash => match c {
                Some('-') => {
                    self.state = State::ScriptDataDoubleEscapedDashDash;
                    self.emit_char('-');
                }
                Some('<') => {
                    self.state = State::ScriptDataDoubleEscapedLessThanSign;
                    self.emit_char('<');
                }
                Some('\0') => {
                    self.state = State::ScriptDataDoubleEscaped;
                    self.null_as_replacement();
                }
                Some(c) => {
                    self.state = State::ScriptDataDoubleEscaped;
                    self.emit_char(c);
                }
                None => self.eof_in_script_comment(),
            },
            State::ScriptDataDoubleEscapedDashDash => match c {
                Some('-') => self.emit_char('-'),
                Some('<') => {
                    self.state = State::ScriptDataDoubleEscapedLessThanSign;
                    self.emit_char('<');
                }
                Some('>') => {
                    self.state = State::ScriptData;
                    self.emit_char('>');
                }
                Some('\0') => {
                    self.state = State::ScriptDataDoubleEscaped;
                    self.null_as_replacement();
                }
                Some(c) => {
                    self.state = State::ScriptDataDoubleEscaped;
                    self.emit_char(c);
                }
                None => self.eof_in_script_comment(),
            },
            State::ScriptDataDoubleEscapedLessThanSign => match c {
                Some('/') => {
                    self.buffer.clear();
                    self.state = State::ScriptDataDoubleEscapeEnd;
                    self.emit_char('/');
                }
                _ => self.reconsume_in(State::ScriptDataDoubleEscaped),
            },
            State::ScriptDataDoubleEscapeEnd => {
                self.double_escape_edge(c, State::ScriptDataEscaped, State::ScriptDataDoubleEscaped)
            }
            State::BeforeAttributeName => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {}
                Some('/' | '>') | None => self.reconsume_in(State::AfterAttributeName),
                Some('=') => {
                    self.error(ErrorKind::UnexpectedEqualsSignBeforeAttributeName);
                    self.start_attribute();
                    self.attribute_name().push('=');
                    self.state = State::AttributeName;
                }
                Some(_) => {
                    self.start_attribute();
                    self.reconsume_in(State::AttributeName);
                }
            },
            State::AttributeName => match c {
                Some('\t' | '\n' | '\x0C' | ' ' | '/' | '>') | None => {
                    self.leave_attribute_name();
                    self.reconsume_in(State::AfterAttributeName);
                }
                Some('=') => {
                    self.leave_attribute_name();
                    self.state = State::BeforeAttributeValue;
                }
                Some('\0') => {
                    self.error(ErrorKind::UnexpectedNullCharacter);
                    self.attribute_name().push('\u{FFFD}');
                }
                Some(c) => {
                    if matches!(c, '"' | '\'' | '<') {
                        self.error(ErrorKind::UnexpectedCharacterInAttributeName);
                    }
                    self.attribute_name().push(c.to_ascii_lowercase());
                }
            },
            State::AfterAttributeName => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {}
                Some('/') => self.state = State::SelfClosingStartTag,
                Some('=') => self.state = State::BeforeAttributeValue,
                Some('>') => {
                    self.state = State::Data;
                    self.emit_tag();
                }
                None => self.eof_in_tag(),
                Some(_) => {
                    self.start_attribute();
                    self.reconsume_in(State::AttributeName);
                }
            },
            State::BeforeAttributeValue => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {}
                Some('"') => self.state = State::AttributeValueDoubleQuoted,
                Some('\'') => self.state = State::AttributeValueSingleQuoted,
                Some('>') => {
                    self.error(ErrorKind::MissingAttributeValue);
                    self.state = State::Data;
                    self.emit_tag();
                }
                _ => self.reconsume_in(State::AttributeValueUnquoted),
            },
            State::AttributeValueDoubleQuoted => self.quoted_value(c, '"'),
            State::AttributeValueSingleQuoted => self.quoted_value(c, '\''),
            State::AttributeValueUnquoted => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => self.state = State::BeforeAttributeName,
                Some('&') => {
                    self.return_state = State::AttributeValueUnquoted;
                    self.state = State::CharacterReference;
                }
                Some('>') => {
                    self.state = State::Data;
                    self.emit_tag();
                }
                Some('\0') => {
                    self.error(ErrorKind::UnexpectedNullCharacter);
                    self.attribute_value().push('\u{FFFD}');
                }
                Some(c) => {
                    if matches!(c, '"' | '\'' | '<' | '=' | '`') {
                        self.error(ErrorKind::UnexpectedCharacterInUnquotedAttributeValue);
                    }
                    self.attribute_value().push(c);
                }
                None => self.eof_in_tag(),
            },
            State::AfterAttributeValueQuoted => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => self.state = State::BeforeAttributeName,
                Some('/') => self.state = State::SelfClosingStartTag,
                Some('>') => {
                    self.state = State::Data;
                    self.emit_tag();
                }
                None => self.eof_in_tag(),
                Some(_) => {
                    self.error(ErrorKind::MissingWhitespaceBetweenAttributes);
                    self.reconsume_in(State::BeforeAttributeName);
                }
            },
            State::SelfClosingStartTag => match c {
                Some('>') => {
                    self.tag.self_closing = true;
                    self.state = State::Data;
                    self.emit_tag();
                }
                None => self.eof_in_tag(),
                Some(_) => {
                    self.error(ErrorKind::UnexpectedSolidusInTag);
                    self.reconsume_in(State::BeforeAttributeName);
                }
            },
            State::BogusComment => match c {
                Some('>') => {
                    self.state = State::Data;
                    self.emit_comment();
                }
                None => {
                    self.emit_comment();
                    self.emit_eof();
                }
                Some('\0') => {
                    self.error(ErrorKind::UnexpectedNullCharacter);
                    self.comment.push('\u{FFFD}');
                }
                Some(c) => self.comment.push(c),
            },
            State::CommentStart => match c {
                Some('-') => self.state = State::CommentStartDash,
                Some('>') => {
                    self.error(ErrorKind::AbruptClosingOfEmptyComment);
                    self.state = State::Data;
                    self.emit_comment();
                }
                _ => self.reconsume_in(State::Comment),
            },
            State::CommentStartDash => match c {
                Some('-') => self.state = State::CommentEnd,
                Some('>') => {
                    self.error(ErrorKind::AbruptClosingOfEmptyComment);
                    self.state = State::Data;
                    self.emit_comment();
                }
                None => self.eof_in_comment(),
                Some(_) => {
                    self.comment.push('-');
                    self.reconsume_in(State::Comment);
                }
            },
            State::Comment => match c {
                Some('<') => {
                    self.comment.push('<');
                    self.state = State::CommentLessThanSign;
                }
                Some('-') => self.state = State::CommentEndDash,
                Some('\0') => {
                    self.error(ErrorKind::UnexpectedNullCharacter);
                    self.comment.push('\u{FFFD}');
                }
                Some(c) => self.comment.push(c),
                None => self.eof_in_comment(),
            },
            State::CommentLessThanSign => match c {
                Some('!') => {
                    self.comment.push('!');
                    self.state = State::CommentLessThanSignBang;
                }
                Some('<') => self.comment.push('<'),
                _ => self.reconsume_in(State::Comment),
            },
            State::CommentLessThanSignBang => match c {
                Some('-') => self.state = State::CommentLessThanSignBangDash,
                _ => self.reconsume_in(State::Comment),
            },
            State::CommentLessThanSignBangDash => match c {
                Some('-') => self.state = State::CommentLessThanSignBangDashDash,
                _ => self.reconsume_in(State::CommentEndDash),
            },
            State::CommentLessThanSignBangDashDash => match c {
                Some('>') | None => self.reconsume_in(State::CommentEnd),
                Some(_) => {
                    self.error(ErrorKind::NestedComment);
                    self.reconsume_in(State::CommentEnd);
                }
            },
            State::CommentEndDash => match c {
                Some('-') => self.state = State::CommentEnd,
                None => self.eof_in_comment(),
                Some(_) => {
                    self.comment.push('-');
                    self.reconsume_in(State::Comment);
                }
            },
            State::CommentEnd => match c {
                Some('>') => {
                    self.state = State::Data;
                    self.emit_comment();
                }
                Some('!') => self.state = State::CommentEndBang,
                Some('-') => self.comment.push('-'),
                None => self.eof_in_comment(),
                Some(_) => {
                    self.comment.push_str("--");
                    self.reconsume_in(State::Comment);
                }
            },
            State::CommentEndBang => match c {
                Some('-') => {
                    self.comment.push_str("--!");
                    self.state = State::CommentEndDash;
                }
                Some('>') => {
                    self.error(ErrorKind::IncorrectlyClosedComment);
                    self.state = State::Data;
                    self.emit_comment();
                }
                None => self.eof_in_comment(),
                Some(_) => {
                    self.comment.push_str("--!");
                    self.reconsume_in(State::Comment);
                }
            },
            State::Doctype => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => self.state = State::BeforeDoctypeName,
                Some('>') => self.reconsume_in(State::BeforeDoctypeName),
                None => {
                    self.doctype = Doctype::default();
                    self.eof_in_doctype();
                }
                Some(_) => {
                    self.error(ErrorKind::MissingWhitespaceBeforeDoctypeName);
                    self.reconsume_in(State::BeforeDoctypeName);
                }
            },
            State::BeforeDoctypeName => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {}
                Some('\0') => {
                    self.error(ErrorKind::UnexpectedNullCharacter);
                    self.doctype = Doctype {
                        name: Some("\u{FFFD}".into()),
                        ..Doctype::default()
                    };
                    self.state = State::DoctypeName;
                }
                Some('>') => {
                    self.error(ErrorKind::MissingDoctypeName);
                    self.doctype = Doctype {
                        force_quirks: true,
                        ..Doctype::default()
                    };
                    self.state = State::Data;
                    self.emit_doctype();
                }
                None => {
                    self.doctype = Doctype::default();
                    self.eof_in_doctype();
                }
                Some(c) => {
                    self.doctype = Doctype {
                        name: Some(c.to_ascii_lowercase().to_string()),
                        ..Doctype::default()
                    };
                    self.state = State::DoctypeName;
                }
            },
            State::DoctypeName => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => self.state = State::AfterDoctypeName,
                Some('>') => {
                    self.state = State::Data;
                    self.emit_doctype();
                }
                Some('\0') => {
                    self.error(ErrorKind::UnexpectedNullCharacter);
                    self.doctype.name.get_or_insert_default().push('\u{FFFD}');
                }
                Some(c) => self
                    .doctype
                    .name
                    .get_or_insert_default()
                    .push(c.to_ascii_lowercase()),
                None => self.eof_in_doctype(),
            },
            State::AfterDoctypeName => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {}
                Some('>') => {
                    self.state = State::Data;
                    self.emit_doctype();
                }
                None => self.eof_in_doctype(),
                Some(_) => {
                    // The current character is the first of the keyword.
                    self.reconsume = true;
                    if self.next_is("PUBLIC", true) {
                        self.state = State::AfterDoctypePublicKeyword;
                    } else if self.next_is("SYSTEM", true) {
                        self.state = State::AfterDoctypeSystemKeyword;
                    } else {
                        self.error(ErrorKind::InvalidCharacterSequenceAfterDoctypeName);
                        self.doctype.force_quirks = true;
                        self.state = State::BogusDoctype;
                    }
                }
            },
            State::AfterDoctypePublicKeyword => self.after_doctype_keyword(
                c,
                Identifier::Public,
                ErrorKind::MissingWhitespaceAfterDoctypePublicKeyword,
            ),
            State::BeforeDoctypePublicIdentifier => {
                self.before_doctype_identifier(c, Identifier::Public);
            }
            State::DoctypePublicIdentifierDoubleQuoted => {
                self.doctype_identifier(c, '"', Identifier::Public);
            }
            State::DoctypePublicIdentifierSingleQuoted => {
                self.doctype_identifier(c, '\'', Identifier::Public);
            }
            State::AfterDoctypePublicIdentifier => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {
                    self.state = State::BetweenDoctypePublicAndSystemIdentifiers;
                }
                Some('>') => {
                    self.state = State::Data;
                    self.emit_doctype();
                }
                Some(quote @ ('"' | '\'')) => {
                    self.error(
                        ErrorKind::MissingWhitespaceBetweenDoctypePublicAndSystemIdentifiers,
                    );
                    self.open_identifier(quote, Identifier::System);
                }
                None => self.eof_in_doctype(),
                Some(_) => self.missing_quote(Identifier::System),
            },
            State::BetweenDoctypePublicAndSystemIdentifiers => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {}
                Some('>') => {
                    self.state = State::Data;
                    self.emit_doctype();
                }
                Some(quote @ ('"' | '\'')) => self.open_identifier(quote, Identifier::System),
                None => self.eof_in_doctype(),
                Some(_) => self.missing_quote(Identifier::System),
            },
            State::AfterDoctypeSystemKeyword => self.after_doctype_keyword(
                c,
                Identifier::System,
                ErrorKind::MissingWhitespaceAfterDoctypeSystemKeyword,
            ),
            State::BeforeDoctypeSystemIdentifier => {
                self.before_doctype_identifier(c, Identifier::System);
            }
            State::DoctypeSystemIdentifierDoubleQuoted => {
                self.doctype_identifier(c, '"', Identifier::System);
            }
            State::DoctypeSystemIdentifierSingleQuoted => {
                self.doctype_identifier(c, '\'', Identifier::System);
            }
            State::AfterDoctypeSystemIdentifier => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {}
                Some('>') => {
                    self.state = State::Data;
                    self.emit_doctype();
                }
                None => self.eof_in_doctype(),
                Some(_) => {
                    self.error(ErrorKind::UnexpectedCharacterAfterDoctypeSystemIdentifier);
                    self.reconsume_in(State::BogusDoctype);
                }
            },
            State::BogusDoctype => match c {
                Some('>') => {
                    self.state = State::Data;
                    self.emit_doctype();
                }
                Some('\0') => self.error(ErrorKind::UnexpectedNullCharacter),
                Some(_) => {}
                None => {
                    self.emit_doctype();
                    self.emit_eof();
                }
            },
            State::ProcessingInstructionTargetStart => match c {
                Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                    self.instruction_target.clear();
                    self.instruction_data.clear();
                    self.reconsume_in(State::ProcessingInstructionTarget);
                }
                None => {
                    self.instruction_target_end = self.current_at;
                    self.eof_in_instruction();
                }
                Some(_) => {
                    self.error(ErrorKind::InvalidFirstCharacterOfProcessingInstructionTarget);
                    self.comment.clear();
                    self.comment.push('?');
                    self.reconsume_in(State::BogusComment);
                }
            },
            State::ProcessingInstructionTarget => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {
                    self.instruction_target_end = self.current_at;
                    if !self.reserved_target() {
                        self.state = State::BeforeProcessingInstructionData;
                    }
                }
                Some('>') => {
                    if !self.reserved_target() {
                        self.state = State::Data;
                        self.emit_instruction();
                    }
                }
                Some('?') => {
                    if !self.reserved_target() {
                        self.reconsume_in(State::ProcessingInstructionData);
                    }
                }
                Some(c) if c.is_ascii_alphanumeric() || c == '-' || c == '_' => {
                    self.instruction_target.push(c);
                }
                Some(_) => {
                    self.error(ErrorKind::InvalidCharacterInProcessingInstructionTarget);
                    self.instruction_as_comment();
                }
                None => {
                    self.instruction_target_end = self.current_at;
                    self.eof_in_instruction();
                }
            },
            State::BeforeProcessingInstructionData => match c {
                Some('\t' | '\n' | '\x0C' | ' ') => {}
                _ => self.reconsume_in(State::ProcessingInstructionData),
            },
            State::ProcessingInstructionData => match c {
                Some('>') => {
                    // A `?` just before the `>` closes the instruction.
                    if self.instruction_data.ends_with('?') {
                        self.instruction_data.pop();
                    }
                    self.state = State::Data;
                    self.emit_instruction();
                }
                Some('\0') => {
                    self.error(ErrorKind::UnexpectedNullCharacter);
                    self.instruction_data.push('\u{FFFD}');
                }
                Some(c) => self.instruction_data.push(c),
                None => self.eof_in_instruction(),
            },
            State::CdataSection => match c {
                Some(']') => self.state = State::CdataSectionBracket,
                Some(c) => self.emit_char(c),
                None => {
                    self.error(ErrorKind::EofInCdata);
                    self.emit_eof();
                }
            },
            State::CdataSectionBracket => match c {
                Some(']') => self.state = State::CdataSectionEnd,
                _ => {
                    self.emit_char(']');
                    self.reconsume_in(State::CdataSection);
                }
            },
            State::CdataSectionEnd => match c {
                Some(']') => self.emit_char(']'),
                Some('>') => self.state = State::Data,
                _ => {
                    self.emit_str("]]");
                    self.reconsume_in(State::CdataSection);
                }
            },
            State::CharacterReference => {
                self.buffer.clear();
                self.buffer.push('&');
                match c {
                    Some(c) if c.is_ascii_alphanumeric() => {
                        self.reconsume_in(State::NamedCharacterReference);
                    }
                    Some('#') => {
                        self.buffer.push('#');
                        self.state = State::NumericCharacterReference;
                    }
                    _ => {
                        self.flush_reference();
                        self.reconsume_in(self.return_state);
                    }
                }
            }
            State::NamedCharacterReference => self.named_reference(),
            State::AmbiguousAmpersand => match c {
                Some(c) if c.is_ascii_alphanumeric() => {
                    if self.in_attribute() {
                        self.attribute_value().push(c);
                    } else {
                        self.emit_char(c);
                    }
                }
                Some(';') => {
                    self.error(ErrorKind::UnknownNamedCharacterReference);
                    self.reconsume_in(self.return_state);
                }
                _ => self.reconsume_in(self.return_state),
            },
            State::NumericCharacterReference => {
                self.reference = 0;
                match c {
                    Some(x @ ('x' | 'X')) => {
                        self.buffer.push(x);
                        self.state = State::HexadecimalCharacterReferenceStart;
                    }
                    _ => self.reconsume_in(State::DecimalCharacterReferenceStart),
                }
            }
            State::HexadecimalCharacterReferenceStart => match c {
                Some(c) if c.is_ascii_hexdigit() => {
                    self.reconsume_in(State::HexadecimalCharacterReference);
                }
                _ => self.no_digits(),
            },
            State::DecimalCharacterReferenceStart => match c {
                Some(c) if c.is_ascii_digit() => {
                    self.reconsume_in(State::DecimalCharacterReference);
                }
                _ => self.no_digits(),
            },
            State::HexadecimalCharacterReference => self.reference_digit(c, 16),
            State::DecimalCharacterReference => self.reference_digit(c, 10),
            State::MarkupDeclarationOpen | State::NumericCharacterReferenceEnd => {}
        }
    }

    fn markup_declaration_open(&mut self) {
        if self.next_is("--", false) {
            self.comment.clear();
            self.state = State::CommentStart;
        } else if self.next_is("DOCTYPE", true) {
            self.state = State::Doctype;
        } else if self.next_is("[CDATA[", false) {
            if self.cdata_allowed {
                self.state = State::CdataSection;
            } else {
                self.error(ErrorKind::CdataInHtmlContent);
                self.comment.clear();
                self.comment.push_str("[CDATA[");
                self.state = State::BogusComment;
            }
        } else {
            self.error_ahead(ErrorKind::IncorrectlyOpenedComment);
            self.comment.clear();
            self.state = State::BogusComment;
        }
    }

    /// A target starting with `xml`, in any case, is reserved: the instruction
    /// is read as a bogus comment instead, from the current character on.
    fn reserved_target(&mut self) -> bool {
        let reserved = self
            .instruction_target
            .get(..3)
            .is_some_and(|start| start.eq_ignore_ascii_case("xml"));
        if reserved {
            self.error(ErrorKind::ReservedProcessingInstructionTarget);
            self.instruction_as_comment();
        }
        reserved
    }

    /// Turns the instruction read so far into a bogus comment, which reads the
    /// current character again.
    fn instruction_as_comment(&mut self) {
        self.comment.clear();
        self.comment.push('?');
        let target = std::mem::take(&mut self.instruction_target);
        self.comment.push_str(&target);
        self.reconsume_in(State::BogusComment);
    }

    fn emit_instruction(&mut self) {
        let target = std::mem::take(&mut self.instruction_target);
        let data = std::mem::take(&mut self.instruction_data);
        self.emit(Token::ProcessingInstruction { target, data });
    }

    /// An unfinished processing instruction is dropped; the error is where its
    /// target ended.
    fn eof_in_instruction(&mut self) {
        self.record(
            ErrorKind::EofInProcessingInstruction,
            self.instruction_target_end,
        );
        self.emit_eof();
    }

    fn null_as_replacement(&mut self) {
        self.error(ErrorKind::UnexpectedNullCharacter);
        self.emit_char('\u{FFFD}');
    }

    fn eof_in_tag(&mut self) {
        self.error(ErrorKind::EofInTag);
        self.emit_eof();
    }

    fn eof_in_comment(&mut self) {
        self.error(ErrorKind::EofInComment);
        self.emit_comment();
        self.emit_eof();
    }

    fn eof_in_script_comment(&mut self) {
        self.error(ErrorKind::EofInScriptHtmlCommentLikeText);
        self.emit_eof();
    }

    fn text_less_than_sign(&mut self, c: Option<char>, end_tag_open: State, back_to: State) {
        if c == Some('/') {
            self.buffer.clear();
            self.state = end_tag_open;
        } else {
            self.emit_char('<');
            self.reconsume_in(back_to);
        }
    }

    fn text_end_tag_open(&mut self, c: Option<char>, end_tag_name: State, back_to: State) {
        match c {
            Some(c) if c.is_ascii_alphabetic() => {
                self.new_tag(TagKind::End);
                self.reconsume_in(end_tag_name);
            }
            _ => {
                self.emit_str("</");
                self.reconsume_in(back_to);
            }
        }
    }

    /// The double escape start and end states: `script` after `<` or `</`
    /// switches between escaped and double escaped script data.
    fn double_escape_edge(&mut self, c: Option<char>, on_script: State, otherwise: State) {
        match c {
            Some(c @ ('\t' | '\n' | '\x0C' | ' ' | '/' | '>')) => {
                self.state = if self.buffer == "script" {
                    on_script
                } else {
                    otherwise
                };
                self.emit_char(c);
            }
            Some(c) if c.is_ascii_alphabetic() => {
                self.buffer.push(c.to_ascii_lowercase());
                self.emit_char(c);
            }
            _ => self.reconsume_in(otherwise),
        }
    }

    fn quoted_value(&mut self, c: Option<char>, quote: char) {
        match c {
            Some(c) if c == quote => self.state = State::AfterAttributeValueQuoted,
            Some('&') => {
                self.return_state = self.state;
                self.state = State::CharacterReference;
            }
            Some('\0') => {
                self.error(ErrorKind::UnexpectedNullCharacter);
                self.attribute_value().push('\u{FFFD}');
            }
            Some(c) => {
                self.attribute_value().push(c);
                let plain = self.plain(if quote == '"' { b'"' } else { b'\'' });
                if let Some(attribute) = self.tag.attributes.last_mut() {
                    let plain = self.input.get(plain).unwrap_or_default();
                    attribute.value.push_str(plain);
                }
            }
            None => self.eof_in_tag(),
        }
    }

    fn named_reference(&mut self) {
        // The current character, an ASCII letter or digit, starts the name.
        let rest = &self.input[self.current_at..];
        let found = longest_reference(rest);
        let Some((name, first, second)) = found else {
            self.flush_reference();
            self.reconsume_in(State::AmbiguousAmpersand);
            return;
        };
        // Read the rest of the name; the first character is already read.
        for _ in 1..name.len() {
            self.consume();
        }
        self.buffer.push_str(name);
        let ends_with_semicolon = name.ends_with(';');
        let next = self.input[self.pos..].chars().next();
        if self.in_attribute()
            && !ends_with_semicolon
            && next.is_some_and(|n| n == '=' || n.is_ascii_alphanumeric())
        {
            self.flush_reference();
            self.state = self.return_state;
            return;
        }
        if !ends_with_semicolon {
            self.error_ahead(ErrorKind::MissingSemicolonAfterCharacterReference);
        }
        self.buffer.clear();
        self.buffer.extend(char::from_u32(first));
        if second != 0 {
            self.buffer.extend(char::from_u32(second));
        }
        self.flush_reference();
        self.state = self.return_state;
    }

    fn no_digits(&mut self) {
        self.error(ErrorKind::AbsenceOfDigitsInNumericCharacterReference);
        self.flush_reference();
        self.reconsume_in(self.return_state);
    }

    fn reference_digit(&mut self, c: Option<char>, radix: u32) {
        match c.and_then(|c| c.to_digit(radix)) {
            Some(digit) => {
                self.reference = self
                    .reference
                    .saturating_mul(radix)
                    .saturating_add(digit)
                    .min(NUMERIC_CEILING);
            }
            None if c == Some(';') => self.state = State::NumericCharacterReferenceEnd,
            None => {
                self.error(ErrorKind::MissingSemicolonAfterCharacterReference);
                self.reconsume_in(State::NumericCharacterReferenceEnd);
            }
        }
    }

    fn numeric_reference_end(&mut self) {
        let mut code = self.reference;
        if code == 0 {
            self.error_ahead(ErrorKind::NullCharacterReference);
            code = 0xFFFD;
        } else if code > 0x10_FFFF {
            self.error_ahead(ErrorKind::CharacterReferenceOutsideUnicodeRange);
            code = 0xFFFD;
        } else if (0xD800..=0xDFFF).contains(&code) {
            self.error_ahead(ErrorKind::SurrogateCharacterReference);
            code = 0xFFFD;
        } else if is_noncharacter(code) {
            self.error_ahead(ErrorKind::NoncharacterCharacterReference);
        } else if code == 0x0D || (is_control(code) && !is_ascii_whitespace(code)) {
            self.error_ahead(ErrorKind::ControlCharacterReference);
            if let Some(&(_, replacement)) = C1_REPLACEMENTS.iter().find(|(c1, _)| *c1 == code) {
                code = replacement;
            }
        }
        self.buffer.clear();
        self.buffer
            .push(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
        self.flush_reference();
        self.state = self.return_state;
    }

    fn eof_or_missing_identifier(&mut self, c: Option<char>, missing: ErrorKind) -> bool {
        match c {
            Some('>') => {
                self.error(missing);
                self.doctype.force_quirks = true;
                self.state = State::Data;
                self.emit_doctype();
                true
            }
            None => {
                self.eof_in_doctype();
                true
            }
            _ => false,
        }
    }

    fn after_doctype_keyword(&mut self, c: Option<char>, which: Identifier, no_space: ErrorKind) {
        match c {
            Some('\t' | '\n' | '\x0C' | ' ') => {
                self.state = match which {
                    Identifier::Public => State::BeforeDoctypePublicIdentifier,
                    Identifier::System => State::BeforeDoctypeSystemIdentifier,
                };
            }
            Some(quote @ ('"' | '\'')) => {
                self.error(no_space);
                self.open_identifier(quote, which);
            }
            _ if self.eof_or_missing_identifier(c, which.missing()) => {}
            _ => self.missing_quote(which),
        }
    }

    fn before_doctype_identifier(&mut self, c: Option<char>, which: Identifier) {
        match c {
            Some('\t' | '\n' | '\x0C' | ' ') => {}
            Some(quote @ ('"' | '\'')) => self.open_identifier(quote, which),
            _ if self.eof_or_missing_identifier(c, which.missing()) => {}
            _ => self.missing_quote(which),
        }
    }

    fn open_identifier(&mut self, quote: char, which: Identifier) {
        let (slot, double, single) = match which {
            Identifier::Public => (
                &mut self.doctype.public_id,
                State::DoctypePublicIdentifierDoubleQuoted,
                State::DoctypePublicIdentifierSingleQuoted,
            ),
            Identifier::System => (
                &mut self.doctype.system_id,
                State::DoctypeSystemIdentifierDoubleQuoted,
                State::DoctypeSystemIdentifierSingleQuoted,
            ),
        };
        *slot = Some(Text::new());
        self.state = if quote == '"' { double } else { single };
    }

    fn missing_quote(&mut self, which: Identifier) {
        self.error(match which {
            Identifier::Public => ErrorKind::MissingQuoteBeforeDoctypePublicIdentifier,
            Identifier::System => ErrorKind::MissingQuoteBeforeDoctypeSystemIdentifier,
        });
        self.doctype.force_quirks = true;
        self.reconsume_in(State::BogusDoctype);
    }

    fn doctype_identifier(&mut self, c: Option<char>, quote: char, which: Identifier) {
        fn slot(doctype: &mut Doctype, which: Identifier) -> &mut Text {
            match which {
                Identifier::Public => doctype.public_id.get_or_insert_default(),
                Identifier::System => doctype.system_id.get_or_insert_default(),
            }
        }
        match c {
            Some(c) if c == quote => {
                self.state = match which {
                    Identifier::Public => State::AfterDoctypePublicIdentifier,
                    Identifier::System => State::AfterDoctypeSystemIdentifier,
                };
            }
            Some('\0') => {
                self.error(ErrorKind::UnexpectedNullCharacter);
                slot(&mut self.doctype, which).push('\u{FFFD}');
            }
            Some('>') => {
                self.error(match which {
                    Identifier::Public => ErrorKind::AbruptDoctypePublicIdentifier,
                    Identifier::System => ErrorKind::AbruptDoctypeSystemIdentifier,
                });
                self.doctype.force_quirks = true;
                self.state = State::Data;
                self.emit_doctype();
            }
            Some(c) => slot(&mut self.doctype, which).push(c),
            None => self.eof_in_doctype(),
        }
    }
}

#[derive(Clone, Copy)]
enum Identifier {
    Public,
    System,
}

impl Identifier {
    fn missing(self) -> ErrorKind {
        match self {
            Self::Public => ErrorKind::MissingDoctypePublicIdentifier,
            Self::System => ErrorKind::MissingDoctypeSystemIdentifier,
        }
    }
}

/// The longest named character reference that `text` starts with.
fn longest_reference(text: &str) -> Option<(&'static str, u32, u32)> {
    let mut best = None;
    let ends = text.char_indices().map(|(at, _)| at).skip(1);
    for length in ends.chain([text.len()]) {
        let prefix = &text[..length];
        let at = NAMED.partition_point(|(name, _, _)| *name < prefix);
        let Some(&(name, first, second)) = NAMED.get(at) else {
            break;
        };
        if !name.starts_with(prefix) {
            break;
        }
        if name == prefix {
            best = Some((name, first, second));
        }
    }
    best
}

fn is_ascii_whitespace(code: u32) -> bool {
    matches!(code, 0x09 | 0x0A | 0x0C | 0x0D | 0x20)
}

fn is_control(code: u32) -> bool {
    code <= 0x1F || (0x7F..=0x9F).contains(&code)
}

fn is_noncharacter(code: u32) -> bool {
    (0xFDD0..=0xFDEF).contains(&code) || (code & 0xFFFE == 0xFFFE && code <= 0x10_FFFF)
}

/// What numeric references to C1 controls stand for, as the standard says.
const C1_REPLACEMENTS: [(u32, u32); 27] = [
    (0x80, 0x20AC),
    (0x82, 0x201A),
    (0x83, 0x0192),
    (0x84, 0x201E),
    (0x85, 0x2026),
    (0x86, 0x2020),
    (0x87, 0x2021),
    (0x88, 0x02C6),
    (0x89, 0x2030),
    (0x8A, 0x0160),
    (0x8B, 0x2039),
    (0x8C, 0x0152),
    (0x8E, 0x017D),
    (0x91, 0x2018),
    (0x92, 0x2019),
    (0x93, 0x201C),
    (0x94, 0x201D),
    (0x95, 0x2022),
    (0x96, 0x2013),
    (0x97, 0x2014),
    (0x98, 0x02DC),
    (0x99, 0x2122),
    (0x9A, 0x0161),
    (0x9B, 0x203A),
    (0x9C, 0x0153),
    (0x9E, 0x017E),
    (0x9F, 0x0178),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<Token> {
        let mut tokenizer = Tokenizer::new();
        tokenizer.add(text);
        tokenizer.end();
        let mut out = Vec::new();
        loop {
            let token = tokenizer.next_token().unwrap();
            if token == Token::EndOfFile {
                return out;
            }
            out.push(token);
        }
    }

    #[test]
    fn longest_reference_prefers_the_longest_name() {
        assert_eq!(longest_reference("notin;x").map(|r| r.0), Some("notin;"));
        assert_eq!(longest_reference("notit;").map(|r| r.0), Some("not"));
        assert_eq!(longest_reference("zzz"), None);
        assert_eq!(longest_reference("amp"), Some(("amp", 38, 0)));
    }

    #[test]
    fn preprocessing_turns_every_line_break_into_lf() {
        assert_eq!(preprocess("a\r\nb\rc\n"), "a\nb\nc\n");
    }

    #[test]
    fn positions_count_characters_from_one() {
        let text = "ab\nc\u{e9}d";
        assert_eq!(line_and_column(text, 0), (1, 1));
        assert_eq!(line_and_column(text, 3), (2, 1));
        assert_eq!(line_and_column(text, text.len()), (2, 4));
    }

    #[test]
    fn a_huge_reference_number_stays_outside_unicode() {
        let out = tokens("&#99999999999999999999;");
        assert_eq!(out, [Token::Characters("\u{FFFD}".into())]);
    }

    #[test]
    fn many_attributes_drop_duplicates() {
        let mut page = String::from("<a");
        for i in 0..100 {
            page.push_str(&format!(" a{i}=1"));
        }
        page.push_str(" a5=2 a99=3>");
        let [Token::StartTag(tag)] = &tokens(&page)[..] else {
            panic!("one start tag");
        };
        assert_eq!(tag.attributes.len(), 100);
        assert_eq!(tag.attributes[5].value, "1");
    }

    #[test]
    fn the_end_of_file_repeats() {
        let mut tokenizer = Tokenizer::new();
        assert_eq!(tokenizer.next_token(), None);
        tokenizer.end();
        assert_eq!(tokenizer.next_token(), Some(Token::EndOfFile));
        assert_eq!(tokenizer.next_token(), Some(Token::EndOfFile));
    }
}

#[cfg(test)]
#[path = "html5lib_tokenizer.rs"]
mod html5lib;
