//! Which features a page uses, and which milestone supports them all.
//!
//! The rules and milestone 1's groups below are those of the research that
//! counted 4,526 runnable layout tests (docs/research/engine-public-tests.md on
//! the branch `research/engine-public-tests`), so the counts stay comparable.
//! They read CSS simply, not as the engine does: a property no standard knows is
//! left out, and anything unfamiliar makes a test not count. Milestone 2's
//! groups are what #187 chose for it. The groups are never widened to reach a
//! number; supporting more is a decision of its own.

use crate::markup::Piece;
use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

/// Each kind of feature with its names. `-%` stands for each of the four sides.
type Groups = &'static [(&'static str, &'static str)];

/// What milestone 1 supports, by the research's groups 1 to 7.
const MILESTONE_1: Groups = &[
    // Core.
    (
        "",
        "quirks font:ahem kw:inherit kw:initial sel:attr sel:+ sel:~",
    ),
    ("at:", "page font-face import charset"),
    ("fn:", "rgb rgba format local"),
    (
        "el:",
        "html head body title meta link style base div p span strong em b i u s br h1 h2 h3 h4 h5 \
         h6 a section article header footer main nav aside small code address hr pre font center \
         big tt cite dfn var samp kbd abbr acronym sub sup del ins strike blockquote dl dt dd \
         noscript figure figcaption wbr",
    ),
    ("unit:", "px em % in cm mm pt pc ex rem q ch"),
    (
        "prop:",
        "display width height min-width max-width min-height max-height margin padding border \
         background background-color color font font-family font-size font-weight font-style \
         line-height text-align src cursor page size orphans widows page-break-before \
         page-break-after page-break-inside margin-% padding-% border-% border-%-width \
         border-%-style border-%-color border-width border-style border-color",
    ),
    ("display:", "block inline none"),
    ("width:", "auto"),
    ("height:", "auto"),
    ("text-align:", "left right center start end"),
    (
        "pseudo:",
        "root first-child last-child link nth-child not first-of-type last-of-type nth-of-type \
         only-child empty",
    ),
    // XHTML files.
    ("xml:", "prefix"),
    // Positioning.
    ("prop:", "position top right bottom left z-index inset"),
    ("position:", "absolute relative static fixed"),
    // Floats.
    ("prop:", "float clear"),
    ("float:", "left right none"),
    ("clear:", "left right both none"),
    // Inline details.
    (
        "prop:",
        "vertical-align white-space text-indent letter-spacing word-spacing text-transform \
         text-decoration visibility overflow box-sizing opacity",
    ),
    ("display:", "inline-block flow-root"),
    ("overflow:", "hidden visible"),
    ("visibility:", "hidden visible collapse"),
    ("box-sizing:", "border-box content-box"),
    ("white-space:", "pre nowrap normal pre-wrap pre-line"),
    ("text-align:", "justify"),
    ("text-decoration:", "none underline overline line-through"),
    ("text-transform:", "uppercase lowercase capitalize none"),
    (
        "vertical-align:",
        "top bottom middle baseline sub super text-top text-bottom",
    ),
    // Images and background images.
    ("el:", "img"),
    ("fn:", "url"),
    (
        "prop:",
        "background-image background-repeat background-position background-attachment",
    ),
    ("background-repeat:", "no-repeat repeat repeat-x repeat-y"),
    ("background-attachment:", "fixed scroll"),
    // Lists and generated content.
    (
        "prop:",
        "content quotes counter-reset counter-increment list-style list-style-type \
         list-style-position list-style-image",
    ),
    ("pseudo:", "before after"),
    ("fn:", "counter counters attr"),
    ("display:", "list-item"),
    ("el:", "ul ol li q menu dir"),
    (
        "list-style:",
        "none square disc circle decimal inside outside",
    ),
    ("list-style-type:", "none square disc circle decimal"),
];

/// What milestone 2 adds, from #187 and the tickets made of it. Some of it is
/// chosen only in part, and then only the part that names tell apart is here:
/// `position: sticky` (acts as `static`), form controls and `<details>` are
/// left out, as their tests expect more than was chosen, and so is
/// `fit-content()`, which is chosen for grid tracks but not for widths.
const MILESTONE_2: Groups = &[
    // Tables.
    (
        "prop:",
        "border-collapse border-spacing table-layout caption-side empty-cells",
    ),
    (
        "display:",
        "table inline-table table-cell table-row table-row-group table-header-group \
         table-footer-group table-column table-column-group table-caption",
    ),
    (
        "el:",
        "table tr td th tbody thead tfoot col colgroup caption",
    ),
    ("border-collapse:", "collapse separate"),
    // The old HTML layout attributes, with `<nobr>`.
    (
        "attr:",
        "width height align valign bgcolor border cellspacing cellpadding color size background",
    ),
    ("el:", "nobr"),
    // Flexbox.
    (
        "prop:",
        "flex flex-direction flex-wrap flex-flow flex-grow flex-shrink flex-basis order",
    ),
    ("display:", "flex inline-flex"),
    // Alignment and gaps, for flexbox and grid.
    (
        "prop:",
        "align-items align-self align-content justify-content justify-items justify-self \
         place-items place-content place-self gap row-gap column-gap grid-gap grid-row-gap \
         grid-column-gap",
    ),
    // Grid.
    (
        "prop:",
        "grid grid-area grid-row grid-column grid-row-start grid-row-end grid-column-start \
         grid-column-end grid-template grid-template-rows grid-template-columns \
         grid-template-areas grid-auto-flow grid-auto-rows grid-auto-columns",
    ),
    ("display:", "grid inline-grid"),
    ("fn:", "repeat minmax"),
    ("unit:", "fr"),
    // Rules that apply by the window or by what is supported, and viewport units.
    ("at:", "media supports"),
    (
        "unit:",
        "vw vh vi vb vmin vmax svw svh svi svb svmin svmax lvw lvh lvi lvb lvmin lvmax dvw dvh \
         dvi dvb dvmin dvmax",
    ),
    (
        "pseudo:",
        "hover focus active visited target checked disabled",
    ),
    // Variables and calculations.
    ("prop:", "--*"),
    ("fn:", "var calc min max clamp"),
    // Logical properties.
    (
        "prop:",
        "inline-size block-size min-inline-size min-block-size max-inline-size max-block-size \
         inset-inline inset-inline-start inset-inline-end inset-block inset-block-start \
         inset-block-end margin-inline margin-inline-start margin-inline-end margin-block \
         margin-block-start margin-block-end padding-inline padding-inline-start \
         padding-inline-end padding-block padding-block-start padding-block-end",
    ),
    (
        "prop:",
        "border-inline border-inline-width border-inline-style border-inline-color \
         border-inline-start border-inline-start-width border-inline-start-style \
         border-inline-start-color border-inline-end border-inline-end-width \
         border-inline-end-style border-inline-end-color border-block border-block-width \
         border-block-style border-block-color border-block-start border-block-start-width \
         border-block-start-style border-block-start-color border-block-end \
         border-block-end-width border-block-end-style border-block-end-color",
    ),
    // Breaking inside words, and rounded corners.
    ("prop:", "overflow-wrap word-wrap word-break"),
    (
        "prop:",
        "border-radius border-top-left-radius border-top-right-radius \
         border-bottom-left-radius border-bottom-right-radius",
    ),
    // Boxes that scroll.
    ("prop:", "overflow-x overflow-y"),
    ("overflow:", "auto scroll"),
    ("overflow-x:", "auto scroll hidden visible"),
    ("overflow-y:", "auto scroll hidden visible"),
];

/// CSS columns, which were built for a few saved pages (#330) and are no part of what was
/// chosen for milestone 2. The tests that need them too are counted apart, `column-span`
/// included, which the engine does not have.
const COLUMNS: Groups = &[(
    "prop:",
    "columns column-count column-width column-fill column-rule column-rule-width \
     column-rule-style column-rule-color column-span break-before break-after break-inside \
     page-break-before page-break-after page-break-inside orphans widows",
)];

/// A milestone of the own engine, whose tests count for its share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Milestone {
    One,
    /// With all of milestone 1.
    Two,
}

static FIRST: LazyLock<HashSet<String>> = LazyLock::new(|| names_of(MILESTONE_1));
static SECOND: LazyLock<HashSet<String>> = LazyLock::new(|| names_of(MILESTONE_2));
static OF_COLUMNS: LazyLock<HashSet<String>> = LazyLock::new(|| names_of(COLUMNS));

fn names_of(groups: Groups) -> HashSet<String> {
    let mut all = HashSet::new();
    for (kind, names) in groups {
        for name in names.split_whitespace() {
            if name.contains("-%") {
                for side in ["top", "right", "bottom", "left"] {
                    all.insert(format!("{kind}{}", name.replace('%', side)));
                }
            } else {
                all.insert(format!("{kind}{name}"));
            }
        }
    }
    all
}

/// The property names of the CSS standards (W3C's list, 2026-12-16), which tell
/// a property from a misspelt or made-up one.
static PROPERTIES: LazyLock<HashSet<&str>> =
    LazyLock::new(|| include_str!("css-properties.txt").lines().collect());

/// Properties whose keywords count as features of their own.
const BY_KEYWORD: &[&str] = &[
    "display",
    "position",
    "float",
    "clear",
    "overflow",
    "overflow-x",
    "overflow-y",
    "white-space",
    "box-sizing",
    "visibility",
    "direction",
    "unicode-bidi",
    "writing-mode",
    "text-align",
    "vertical-align",
    "list-style-type",
    "list-style",
    "border-collapse",
    "background-repeat",
    "background-attachment",
    "font-variant",
    "text-transform",
    "text-decoration",
    "width",
    "height",
];

/// Attributes that change how an element looks, and so need support.
const PRESENTATIONAL: &[&str] = &[
    "width",
    "height",
    "align",
    "valign",
    "bgcolor",
    "border",
    "cellspacing",
    "cellpadding",
    "color",
    "size",
    "background",
];

/// Whether a milestone supports a feature that [`of_page`] found.
pub fn is_supported(feature: &str, by: Milestone) -> bool {
    FIRST.contains(feature) || (by == Milestone::Two && SECOND.contains(feature))
}

/// Whether a feature that [`of_page`] found is one of CSS columns.
pub fn is_of_columns(feature: &str) -> bool {
    OF_COLUMNS.contains(feature)
}

/// What one page uses and leads to.
#[derive(Clone, Debug, Default)]
pub struct Features {
    pub used: BTreeSet<String>,
    /// It runs a script, or waits for one.
    pub script: bool,
    /// The pages embedded in it, by their paths.
    pub embeds: Vec<String>,
}

/// The files around a page, as far as its features need them.
pub trait Files {
    /// A file of the checkout as text.
    fn read(&self, path: &str) -> Option<String>;
    /// The path that `address` leads to from the page or sheet at `base`.
    fn local(&self, base: &str, address: &str) -> Option<String>;
}

/// Finds what the page at `path` uses.
pub fn of_page(path: &str, pieces: &[Piece], files: &dyn Files) -> Features {
    let lower = path.to_lowercase();
    let xml = [".xht", ".xhtml", ".xml", ".svg"]
        .iter()
        .any(|e| lower.ends_with(e));
    let mut page = Features::default();
    let mut css = Css {
        used: BTreeSet::new(),
        seen: HashSet::new(),
        files,
    };
    let mut doctype = false;
    let mut in_title = false;
    // The text of the style element being read.
    let mut style: Option<String> = None;
    let mut last = "";
    for piece in pieces {
        match piece {
            Piece::Doctype => doctype = true,
            Piece::Start {
                name,
                attributes,
                self_closing,
            } => {
                last = name;
                let name = match name.rsplit_once(':') {
                    Some((_, local)) => {
                        css.add("xml:", "prefix");
                        local
                    }
                    None => name,
                };
                let attribute = |wanted: &str| piece.attribute(wanted);
                let mut names = attributes.iter().map(|(name, _)| name);
                page.script |= names.any(|n| n.starts_with("on") && n.len() > 3);
                if name == "script" {
                    page.script |= is_javascript(attribute("type").unwrap_or_default());
                    continue;
                }
                css.add("el:", name);
                page.script |= attribute("class").is_some_and(|c| c.contains("reftest-wait"));
                if let Some(text) = attribute("style") {
                    css.declarations(&without_comments(text));
                }
                if attribute("dir").is_some() {
                    css.add("attr:", "dir");
                }
                if !matches!(name, "svg" | "canvas" | "rect" | "image" | "img") {
                    let found = PRESENTATIONAL.iter().filter(|p| attribute(p).is_some());
                    found.for_each(|p| css.add("attr:", p));
                }
                match name {
                    "title" => in_title = !self_closing,
                    "style" => style = (!(xml && *self_closing)).then(String::new),
                    "link" => {
                        let rel = attribute("rel").unwrap_or_default().to_lowercase();
                        if rel.split_whitespace().any(|w| w == "stylesheet")
                            && let Some(href) = attribute("href")
                        {
                            css.sheet(path, href);
                        }
                    }
                    "iframe" | "embed" | "frame" | "object" => {
                        let address = if name == "object" { "data" } else { "src" };
                        let embedded = attribute(address)
                            .filter(|a| !a.is_empty())
                            .and_then(|a| files.local(path, a));
                        page.embeds.extend(embedded.filter(|e| is_embedded_page(e)));
                        let inside = attribute("srcdoc").unwrap_or_default().to_lowercase();
                        page.script |= name == "iframe" && inside.contains("<script");
                    }
                    _ => {}
                }
            }
            Piece::End(name) => match name.rsplit(':').next() {
                Some("title") => in_title = false,
                Some("style") => {
                    if let Some(text) = style.take() {
                        css.rules(&text, path);
                    }
                }
                _ => {}
            },
            Piece::CData(text) => {
                if let Some(style) = &mut style {
                    style.push_str(text);
                }
            }
            Piece::Text(text) => {
                if let Some(style) = &mut style {
                    style.push_str(text);
                } else if !in_title && !matches!(last, "script" | "style") {
                    css.writing(text);
                }
            }
        }
    }
    if let Some(text) = style {
        css.rules(&text, path);
    }
    if path.ends_with(".svg") {
        css.add("svg-doc", "");
    }
    if !xml && !doctype {
        css.add("quirks", "");
    }
    if path.contains(".sub.") || path.ends_with(".py") {
        css.add("x:server", "");
    }
    page.used = css.used;
    page
}

fn is_embedded_page(path: &str) -> bool {
    let lower = path.to_lowercase();
    [".html", ".htm", ".xht", ".xhtml", ".svg"]
        .iter()
        .any(|e| lower.ends_with(e))
}

fn is_javascript(kind: &str) -> bool {
    matches!(
        kind.trim().to_lowercase().as_str(),
        "" | "text/javascript"
            | "application/javascript"
            | "module"
            | "text/ecmascript"
            | "application/ecmascript"
    )
}

/// The features a page's styles and text use.
struct Css<'a> {
    used: BTreeSet<String>,
    /// The sheets read so far.
    seen: HashSet<String>,
    files: &'a dyn Files,
}

impl Css<'_> {
    fn add(&mut self, kind: &str, what: &str) {
        self.used.insert(format!("{kind}{what}"));
    }

    /// Writing systems other than Latin, Greek and Cyrillic, and those written
    /// from right to left.
    fn writing(&mut self, text: &str) {
        // White space of any writing system says nothing.
        if text.trim().is_empty() {
            return;
        }
        for c in text.chars() {
            match c {
                '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}' => {
                    self.add("txt:", "rtl");
                }
                '\u{900}'..='\u{1dff}'
                | '\u{2c00}'..='\u{d7ff}'
                | '\u{f900}'..='\u{fb1c}'
                | '\u{10000}'..='\u{3ffff}' => self.add("txt:", "script"),
                _ => {}
            }
        }
    }

    fn sheet(&mut self, base: &str, href: &str) {
        let Some(path) = self.files.local(base, href) else {
            return;
        };
        if !self.seen.insert(path.clone()) {
            return;
        }
        if path.ends_with(".py")
            || path.ends_with(".asis")
            || path.contains(".sub.")
            || href.contains("pipe=")
        {
            self.add("x:", "server");
        }
        match self.files.read(&path) {
            Some(text) => self.rules(&text, &path),
            None => self.add("x:", "missing-css"),
        }
    }

    /// A style sheet, or what is inside a `<style>`.
    fn rules(&mut self, text: &str, base: &str) {
        let text = without_comments(text)
            .replace("<![CDATA[", " ")
            .replace("]]>", " ")
            .replace("<!--", " ")
            .replace("-->", " ");
        for href in imports(&text) {
            self.sheet(base, href);
        }
        // What is open around the reader: a rule, a group of rules such as
        // `@media`, or another at-rule by its name.
        let mut open: Vec<String> = Vec::new();
        let mut buffer = String::new();
        let mut quote = None;
        for c in text.chars() {
            if let Some(q) = quote {
                buffer.push(c);
                if c == q || c == '\n' {
                    quote = None;
                }
                continue;
            }
            match c {
                '"' | '\'' => {
                    quote = Some(c);
                    buffer.push(c);
                }
                '{' => {
                    let whole = std::mem::take(&mut buffer);
                    let mut head = whole.trim();
                    if open.last().is_some_and(|o| o != "group")
                        && let Some((before, after)) = head.rsplit_once(';')
                    {
                        self.declarations(before);
                        head = after.trim();
                    }
                    if let Some(name) = at_rule(head) {
                        self.add("at:", &name);
                        let group = matches!(
                            name.as_str(),
                            "media"
                                | "supports"
                                | "layer"
                                | "container"
                                | "scope"
                                | "starting-style"
                        );
                        open.push(if group { "group".into() } else { name });
                    } else {
                        if open.last().is_some_and(|o| o == "rule") {
                            self.add("css:", "nesting");
                        }
                        self.selector(head);
                        open.push("rule".into());
                    }
                }
                '}' => {
                    self.flush(&std::mem::take(&mut buffer), open.last());
                    open.pop();
                }
                ';' if open.is_empty() || buffer.trim_start().starts_with('@') => {
                    self.flush(&std::mem::take(&mut buffer), open.last());
                }
                _ => buffer.push(c),
            }
        }
        self.flush(&buffer, open.last());
    }

    fn flush(&mut self, text: &str, inside: Option<&String>) {
        let text = text.trim();
        if let Some(name) = at_rule(text) {
            self.add("at:", &name);
        } else if inside.is_some_and(|i| i != "group") {
            self.declarations(text);
        }
    }

    fn selector(&mut self, text: &str) {
        let text = without_strings(text, "");
        for (at, _) in text.match_indices(':') {
            let name = &text[at + 1..];
            let end = name.find(|c: char| !(c.is_ascii_alphabetic() || c == '-'));
            let name = &name[..end.unwrap_or(name.len())];
            if !name.is_empty() {
                self.add("pseudo:", &name.to_lowercase());
            }
        }
        if text.contains('[') {
            self.add("sel:", "attr");
        }
        if without_pairs(&text, '[', ']').contains('~') {
            self.add("sel:", "~");
        }
        if without_pairs(&text, '(', ')').contains('+') {
            self.add("sel:", "+");
        }
    }

    fn declarations(&mut self, text: &str) {
        for declaration in split_declarations(text) {
            let Some((name, value)) = declaration.split_once(':') else {
                continue;
            };
            let name = name.trim();
            if name.starts_with("--") {
                self.add("prop:", "--*");
                self.value(name, value);
                continue;
            }
            let name = name.to_lowercase();
            if PROPERTIES.contains(name.as_str()) || name.starts_with("-webkit-") {
                self.add("prop:", &name);
                self.value(&name, value);
            }
        }
    }

    fn value(&mut self, name: &str, value: &str) {
        let value = value.to_lowercase();
        if matches!(name, "font" | "font-family") && value.contains("ahem") {
            self.add("font:", "ahem");
        }
        let (text, addresses) = without_addresses(&without_strings(&value, " "));
        if name == "src" {
            // Ahem is loaded by the runner; any other font file is a web font.
            for address in value.split("url(").skip(1) {
                let address = address.trim_start().trim_start_matches(['"', '\'']);
                let end = address.find(['"', '\'', ')']).unwrap_or(address.len());
                if end > 0 && !address[..end].contains("ahem") {
                    self.add("font:", "web");
                }
            }
        } else if addresses {
            self.add("fn:", "url");
        }
        if name.starts_with("--") {
            return;
        }
        for word in words(&text) {
            match word {
                Word::Function(function) => self.add("fn:", function),
                Word::Unit(unit) => self.add("unit:", unit),
                Word::Keyword(keyword) => {
                    if matches!(keyword, "initial" | "inherit" | "unset" | "revert") {
                        self.add("kw:", keyword);
                    }
                    if BY_KEYWORD.contains(&name)
                        && !matches!(keyword, "important" | "initial" | "inherit" | "unset")
                    {
                        self.add(&format!("{name}:"), keyword);
                    }
                }
            }
        }
    }
}

/// The name of the at-rule that `text` starts with, in lower case.
fn at_rule(text: &str) -> Option<String> {
    let name = text.strip_prefix('@')?;
    let end = name.find(|c| !in_word(c)).unwrap_or(name.len());
    Some(name[..end].to_lowercase())
}

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-')
}

/// The addresses of a sheet's `@import` rules.
fn imports(text: &str) -> impl Iterator<Item = &str> {
    let starts = text.match_indices('@').map(|(at, _)| &text[at + 1..]);
    starts.filter_map(|rule| {
        let (name, rest) = rule.split_at_checked("import".len())?;
        if !name.eq_ignore_ascii_case("import") || !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let rest = rest.trim_start();
        let rest = match rest.split_at_checked("url(".len()) {
            Some((url, rest)) if url.eq_ignore_ascii_case("url(") => rest.trim_start(),
            _ => rest,
        };
        let rest = rest.strip_prefix(['"', '\'']).unwrap_or(rest);
        let end = rest.find(|c: char| matches!(c, '"' | '\'' | ')' | ';') || c.is_whitespace());
        Some(&rest[..end.unwrap_or(rest.len())]).filter(|address| !address.is_empty())
    })
}

fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("/*") {
        out.push_str(before);
        out.push(' ');
        rest = after.split_once("*/").map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out
}

/// `filling` takes the place of every quoted string that ends.
fn without_strings(text: &str, filling: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['"', '\'']) {
        out.push_str(&rest[..at]);
        let (quote, inside) = rest[at..].split_at(1);
        match inside.split_once(quote) {
            Some((_, after)) => {
                out.push_str(filling);
                rest = after;
            }
            None => {
                out.push_str(quote);
                rest = inside;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Leaves out everything from each `open` to the `close` after it.
fn without_pairs(text: &str, open: char, close: char) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, inside)) = rest.split_once(open) {
        let Some((_, after)) = inside.split_once(close) else {
            break;
        };
        out.push_str(before);
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Leaves out every `url(...)`, and says whether there was one.
fn without_addresses(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len());
    let mut found = false;
    let mut rest = text;
    while let Some((before, inside)) = rest.split_once("url(") {
        let Some((_, after)) = inside.split_once(')') else {
            break;
        };
        out.push_str(before);
        out.push(' ');
        found = true;
        rest = after;
    }
    out.push_str(rest);
    (out, found)
}

/// Splits at semicolons outside parentheses.
fn split_declarations(text: &str) -> Vec<&str> {
    let mut ends = Vec::new();
    // Whether the next parenthesis to the right is a closing one.
    let mut inside = false;
    for (at, c) in text.char_indices().rev() {
        match c {
            ')' => inside = true,
            '(' => inside = false,
            ';' if !inside => ends.push(at),
            _ => {}
        }
    }
    let mut from = 0;
    let mut parts = Vec::new();
    for end in ends.into_iter().rev() {
        parts.push(&text[from..end]);
        from = end + 1;
    }
    parts.push(&text[from..]);
    parts
}

/// A word of a property's value, in lower case.
#[derive(Debug, PartialEq, Eq)]
enum Word<'a> {
    Function(&'a str),
    /// What follows a number.
    Unit(&'a str),
    Keyword(&'a str),
}

fn words(text: &str) -> Vec<Word<'_>> {
    let mut words = Vec::new();
    let mut at = 0;
    while let Some(first) = text[at..].chars().next() {
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        if before.is_none_or(|b| b != '#' && !in_word(b))
            && let Some((unit, length)) = number(rest)
        {
            if !unit.is_empty() {
                words.push(Word::Unit(unit));
            }
            at += length;
        } else if in_word(first) {
            let end = rest.find(|c| !in_word(c)).unwrap_or(rest.len());
            let word = &rest[..end];
            let letters = word.chars().all(|c| c.is_ascii_lowercase() || c == '-');
            if rest[end..].starts_with('(') {
                let start = word.find(|c: char| c.is_ascii_lowercase() || c == '-');
                words.extend(start.map(|start| Word::Function(&word[start..])));
            } else if letters && first != '-' && !matches!(before, Some('#' | '(' | '.')) {
                words.push(Word::Keyword(word));
            }
            at += end;
        } else {
            at += first.len_utf8();
        }
    }
    words
}

/// The unit of the number that `text` starts with (empty for none), and how
/// long both are.
fn number(text: &str) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let count = |from: usize, wanted: fn(&u8) -> bool| {
        let rest = bytes.get(from..).unwrap_or_default();
        rest.iter().take_while(|b| wanted(b)).count()
    };
    let mut at = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = count(at, u8::is_ascii_digit);
    at += whole;
    let part = match bytes.get(at) {
        Some(b'.') => count(at + 1, u8::is_ascii_digit),
        _ => 0,
    };
    if whole + part == 0 {
        return None;
    }
    if bytes.get(at) == Some(&b'.') {
        at += 1 + part;
    }
    if bytes.get(at) == Some(&b'e') {
        let sign = usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
        let digits = count(at + 1 + sign, u8::is_ascii_digit);
        let after = at + 1 + sign + digits;
        // Without a unit after it, the `e` itself is the unit.
        let unit = bytes.get(after).copied().unwrap_or(b' ');
        if digits > 0 && (unit.is_ascii_lowercase() || unit == b'%') {
            at = after;
        }
    }
    let unit = match bytes.get(at) {
        Some(b'%') => 1,
        _ => count(at, u8::is_ascii_lowercase),
    };
    Some((&text[at..at + unit], at + unit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markup::pieces;

    struct Sheets;

    impl Files for Sheets {
        fn read(&self, path: &str) -> Option<String> {
            match path {
                "a.css" => Some("@import url(b.css); i { float: left }".to_owned()),
                "b.css" => Some("b { display: grid }".to_owned()),
                _ => None,
            }
        }

        fn local(&self, _: &str, address: &str) -> Option<String> {
            Some(address.to_owned())
        }
    }

    fn features(page: &str) -> Features {
        of_page("p.html", &pieces(page), &Sheets)
    }

    fn unsupported_by(by: Milestone, page: &str) -> Vec<String> {
        let page = features(&format!("<!DOCTYPE html>{page}"));
        assert!(!page.script);
        let used = page.used.into_iter();
        used.filter(|f| !is_supported(f, by)).collect()
    }

    fn unsupported(page: &str) -> Vec<String> {
        unsupported_by(Milestone::One, page)
    }

    #[test]
    fn a_page_of_supported_features_counts() {
        assert_eq!(
            unsupported(
                "<style>p:first-child > a[b='~'] + i { margin: -1.5em 0 /* ; */ 10%; \
                 background: url('a;b.png') no-repeat; colour: calc(1px) }</style>\
                 <p style='font: 20px/1 Ahem; content: \"display: flex\"'>\u{e9}<img width=2>"
            ),
            [""; 0]
        );
    }

    #[test]
    fn what_milestone_1_lacks_is_named() {
        assert_eq!(
            unsupported(
                "<style>@media print { p:hover { width: CALC(1px + 2vw); display: flex } }</style>\
                 <table width=3><td dir=ltr>\u{5d0}\u{4e00}</table>"
            ),
            [
                "at:media",
                "attr:dir",
                "attr:width",
                "display:flex",
                "el:table",
                "el:td",
                "fn:calc",
                "pseudo:hover",
                "txt:rtl",
                "txt:script",
                "unit:vw",
            ]
        );
    }

    #[test]
    fn milestone_2_adds_what_was_chosen_and_no_more() {
        let two = |page| unsupported_by(Milestone::Two, page);
        assert_eq!(
            two(
                "<style>@media (width > 9px) { p:hover { width: min(1px, 2dvw); gap: 1fr; \
                 display: grid; overflow-x: auto; border-block-end-width: 1px } }</style>\
                 <table width=3 background=x><td><nobr style='--a: b; margin: var(--a)'>x</table>"
            ),
            [""; 0]
        );
        assert_eq!(
            two(
                "<style>p:first-letter { width: fit-content(1px); height: min-content; \
                 columns: 2; overflow: clip; position: sticky }</style><input><p dir=rtl>\u{5d0}"
            ),
            [
                "attr:dir",
                "el:input",
                "fn:fit-content",
                "height:min-content",
                "overflow:clip",
                "position:sticky",
                "prop:columns",
                "pseudo:first-letter",
                "txt:rtl",
            ]
        );
    }

    #[test]
    fn columns_are_apart_from_the_milestones() {
        let page = "<style>p { columns: 2; column-gap: 1px; column-rule-style: solid; \
                    break-inside: avoid; widows: 1 }</style>";
        let lacking = unsupported_by(Milestone::Two, page);
        assert_eq!(lacking.len(), 4, "{lacking:?}");
        assert!(lacking.iter().all(|feature| is_of_columns(feature)));
        assert!(!is_of_columns("prop:column-gap") && !is_of_columns("pseudo:first-letter"));
    }

    #[test]
    fn linked_and_imported_sheets_count_too() {
        assert_eq!(
            unsupported("<link rel=stylesheet href=a.css>"),
            ["display:grid"]
        );
        assert_eq!(
            unsupported("<link rel=stylesheet href=c.css>"),
            ["x:missing-css"]
        );
    }

    #[test]
    fn scripts_and_embedded_pages_are_found() {
        assert!(features("<script>x</script>").script);
        assert!(features("<p onclick=x>").script);
        assert!(features("<html class='a reftest-wait'>").script);
        assert!(!features("<!-- <script> --><script type=text/plain>x</script>").script);
        assert_eq!(
            features("<iframe src=b.html></iframe><object data=c.png></object>").embeds,
            ["b.html"]
        );
    }
}
