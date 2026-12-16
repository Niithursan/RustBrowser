//! A page's style rules: collected from its `<style>` and `<link>` elements
//! and the sheets they import, kept with their declarations read, and indexed
//! by what their subject needs so that each element tries only rules that
//! could match it.
//!
//! Style sheets are handed in by whoever loads the page; the engine fetches
//! nothing. Pictures they name are only numbered here ([`Images::at`]). `@import` is followed without recursion and `@media` is read for
//! the media types `screen` (the engine's), `print` and `all`: a media query
//! with features never matches, and goes on the page's ignored list.

use super::Ignored;
use super::values::{self, Declared, Dropped, Property};
use crate::css::parser::{self, BlockKind, Item, Value, siblings, to_text};
use crate::css::selector::{self, Combinator, Selector, Simple, Unsupported};
use crate::css::tokenizer::Token;
use crate::dom::{Document, Namespace, NodeData, NodeId};
use crate::image::Images;
use std::collections::HashMap;

/// A file handed to the page, by the address a page would use for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageFile {
    pub address: String,
    pub bytes: Vec<u8>,
}

/// The style sheets handed to a page, and those it named that were not.
#[derive(Debug, Default)]
pub struct Files<'a> {
    handed: &'a [PageFile],
    pub missing: Vec<String>,
}

impl<'a> Files<'a> {
    pub fn new(handed: &'a [PageFile]) -> Files<'a> {
        Files {
            handed,
            missing: Vec::new(),
        }
    }

    fn get(&mut self, address: &str) -> Option<&'a PageFile> {
        let file = self.handed.iter().find(|f| f.address == address);
        if file.is_none() && !self.missing.iter().any(|m| m == address) {
            self.missing.push(address.to_owned());
        }
        file
    }
}

/// Imports nest at most this deep; deeper ones are ignored.
const MAX_IMPORT_DEPTH: usize = 16;
/// A page reads at most this many style sheets, imports included.
const MAX_SHEETS: usize = 256;
/// `@media` rules nest at most this deep.
const MAX_MEDIA_DEPTH: usize = 32;
/// The longest prelude text kept for the ignored list.
const PRELUDE_TEXT: usize = 60;

/// Declarations, read, in the order they were written.
pub type Declarations = Vec<(Property, Declared)>;

/// One rule's declarations.
#[derive(Debug, Default)]
pub struct Block {
    pub normal: Declarations,
    pub important: Declarations,
}

/// One selector of a style rule.
#[derive(Debug)]
pub struct Rule {
    pub selector: Selector,
    pub block: u32,
    /// The rule's place in the order of all rules of its origin.
    pub order: u32,
    /// IDs, classes and types some ancestor must have for the rule to match
    /// (see [`hint`]); a rule whose hints are not all among an element's
    /// ancestors is not tried.
    pub ancestor_hints: Vec<u64>,
}

/// A number standing for an ID, class or type, in ASCII lower case so that
/// quirks mode needs no other: equal names give equal numbers, so a hint can
/// only rule a rule out wrongly if no ancestor has the name in any case.
pub fn hint(kind: u8, name: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    kind.hash(&mut hasher);
    for byte in name.bytes() {
        byte.to_ascii_lowercase().hash(&mut hasher);
    }
    hasher.finish()
}

pub const HINT_ID: u8 = 0;
pub const HINT_CLASS: u8 = 1;
pub const HINT_TYPE: u8 = 2;

/// The hints of the compounds a selector's subject reaches through
/// descendant and child combinators only.
fn ancestor_hints(selector: &Selector) -> Vec<u64> {
    let mut hints = Vec::new();
    for (at, combinator) in selector.combinators.iter().enumerate() {
        if !matches!(combinator, Combinator::Descendant | Combinator::Child) {
            break;
        }
        let Some(compound) = selector.compounds.get(at + 1) else {
            break;
        };
        for simple in &compound.0 {
            match simple {
                Simple::Id(id) => hints.push(hint(HINT_ID, id)),
                Simple::Class(class) => hints.push(hint(HINT_CLASS, class)),
                Simple::Type(name) => hints.push(hint(HINT_TYPE, &name.lower)),
                _ => {}
            }
        }
    }
    hints.sort_unstable();
    hints.dedup();
    hints
}

/// The rules of one origin (the browser's defaults, or the page's).
#[derive(Debug, Default)]
pub struct RuleSet {
    pub rules: Vec<Rule>,
    pub blocks: Vec<Block>,
    // Rules by their subject's ID, class or type, in ASCII lower case; the
    // rest try every element.
    by_id: HashMap<String, Vec<u32>>,
    by_class: HashMap<String, Vec<u32>>,
    by_type: HashMap<String, Vec<u32>>,
    other: Vec<u32>,
}

impl RuleSet {
    /// Every rule that could match `element`, in no set order, each once.
    pub fn candidates(&self, document: &Document, element: NodeId) -> Vec<u32> {
        let mut found = self.other.clone();
        if let Some(e) = document.element(element) {
            if let Some(rules) = e
                .attribute("id")
                .and_then(|id| self.by_id.get(&id.to_ascii_lowercase()))
            {
                found.extend_from_slice(rules);
            }
            if let Some(classes) = e.attribute("class") {
                for class in classes.split(['\t', '\n', '\x0C', '\r', ' ']) {
                    if let Some(rules) = self.by_class.get(&class.to_ascii_lowercase()) {
                        found.extend_from_slice(rules);
                    }
                }
            }
            if let Some(rules) = self.by_type.get(&e.name.to_ascii_lowercase()) {
                found.extend_from_slice(rules);
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// `address` is the sheet's, for the addresses in the rule.
    fn add_style_rule(
        &mut self,
        prelude: &[Value],
        contents: &[Value],
        address: &str,
        images: &mut Images,
        ignored: &mut Ignored,
    ) {
        let selectors = match selector::parse_list(prelude) {
            Ok(list) => list,
            Err(Unsupported::Feature(feature)) => {
                ignored.note(format!("selector {feature}"));
                return;
            }
            Err(Unsupported::Invalid) => return,
        };
        let block = read_items(parser::block_contents(contents), address, images, ignored);
        if block.normal.is_empty() && block.important.is_empty() {
            return;
        }
        let Ok(block_index) = u32::try_from(self.blocks.len()) else {
            return;
        };
        self.blocks.push(block);
        for selector in selectors {
            let Ok(index) = u32::try_from(self.rules.len()) else {
                return;
            };
            let bucket = bucket(&selector);
            match bucket {
                Some(Bucket::Id(key)) => self.by_id.entry(key).or_default().push(index),
                Some(Bucket::Class(key)) => self.by_class.entry(key).or_default().push(index),
                Some(Bucket::Type(key)) => self.by_type.entry(key).or_default().push(index),
                None => self.other.push(index),
            }
            let ancestor_hints = ancestor_hints(&selector);
            self.rules.push(Rule {
                selector,
                block: block_index,
                order: index,
                ancestor_hints,
            });
        }
    }
}

enum Bucket {
    Id(String),
    Class(String),
    Type(String),
}

/// Where to file a rule: by the most selective thing its subject needs.
fn bucket(selector: &Selector) -> Option<Bucket> {
    let simple = &selector.subject().0;
    let id = simple.iter().find_map(|s| match s {
        Simple::Id(id) => Some(Bucket::Id(id.to_ascii_lowercase())),
        _ => None,
    });
    let class = || {
        simple.iter().find_map(|s| match s {
            Simple::Class(class) => Some(Bucket::Class(class.to_ascii_lowercase())),
            _ => None,
        })
    };
    let kind = || {
        simple.iter().find_map(|s| match s {
            Simple::Type(name) => Some(Bucket::Type(name.lower.clone())),
            _ => None,
        })
    };
    id.or_else(class).or_else(kind)
}

/// Reads a `style` attribute of the page at `address`.
pub fn read_style_attribute(
    text: &str,
    address: &str,
    images: &mut Images,
    ignored: &mut Ignored,
) -> Block {
    read_items(parser::declaration_list(text), address, images, ignored)
}

/// Reads declarations, each property read. `address` is that of the sheet or
/// page they are in.
fn read_items(
    items: Vec<Item>,
    address: &str,
    images: &mut Images,
    ignored: &mut Ignored,
) -> Block {
    let mut image = |href: &str| images.at(resolve(address, href));
    let mut block = Block::default();
    for item in items {
        match item {
            Item::Declaration(declaration) => match values::read(&declaration, &mut image) {
                Ok(read) => {
                    let into = if declaration.important {
                        &mut block.important
                    } else {
                        &mut block.normal
                    };
                    into.extend(read);
                }
                Err(Dropped::Property(name)) => ignored.note(format!("property {name}")),
                Err(Dropped::Value(text)) => ignored.note(format!("value {text}")),
            },
            Item::QualifiedRule { .. } => ignored.note("nested style rules".to_owned()),
            Item::AtRule { name, .. } => ignored.note(format!(
                "@{} inside a style rule",
                name.to_ascii_lowercase()
            )),
            Item::Invalid => {}
        }
    }
    block
}

/// The browser's default style sheet, from the HTML standard's rendering
/// section, for the properties the engine supports.
pub fn default_rules() -> RuleSet {
    let mut rules = RuleSet::default();
    let mut ignored = Ignored::default();
    add_sheet(
        &mut rules,
        include_str!("default.css"),
        "",
        &mut Files::default(),
        &mut Images::default(),
        &mut ignored,
    );
    debug_assert!(ignored.is_empty(), "{:?}", ignored.list());
    rules
}

/// The page's own rules, from its `<style>` and `<link rel=stylesheet>`
/// elements in document order.
pub fn page_rules(
    document: &Document,
    base: &str,
    files: &mut Files<'_>,
    images: &mut Images,
    ignored: &mut Ignored,
) -> RuleSet {
    let mut rules = RuleSet::default();
    for (id, _) in document.in_order() {
        let Some(element) = document.element(id) else {
            continue;
        };
        if element.namespace != Namespace::Html {
            continue;
        }
        let media_matches = element
            .attribute("media")
            .is_none_or(|media| media_list_matches(&parser::component_values(media), ignored));
        match element.name.as_str() {
            "style" => {
                let css = element
                    .attribute("type")
                    .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"));
                if !css || !media_matches {
                    continue;
                }
                let text: String = document
                    .nodes
                    .children(id)
                    .filter_map(|child| match &document.nodes.get(child)?.data {
                        NodeData::Text(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                add_sheet(&mut rules, &text, base, files, images, ignored);
            }
            "link" => {
                let rel = element
                    .attribute("rel")
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let words: Vec<&str> = rel.split_ascii_whitespace().collect();
                if !words.contains(&"stylesheet") || words.contains(&"alternate") || !media_matches
                {
                    continue;
                }
                let Some(href) = element.attribute("href").filter(|h| !h.trim().is_empty()) else {
                    continue;
                };
                let address = resolve(base, href);
                if let Some(file) = files.get(&address) {
                    add_sheet(
                        &mut rules,
                        &crate::css::decode(&file.bytes),
                        &address,
                        files,
                        images,
                        ignored,
                    );
                }
            }
            _ => {}
        }
    }
    rules
}

/// A sheet being read: its rules, how far, and what it may still contain.
struct Reading {
    items: Vec<Item>,
    at: usize,
    /// The address that those in it are resolved against.
    address: String,
    /// Imports between this sheet and the page.
    depth: usize,
    /// `@media` rules around these items.
    media_depth: usize,
    /// `@import` is allowed only before other rules.
    imports_allowed: bool,
    /// Whether this is a whole sheet (an import cycle check looks at these).
    sheet: bool,
}

/// Adds a sheet's rules, then its imports' at their places, without
/// recursion.
fn add_sheet(
    rules: &mut RuleSet,
    text: &str,
    address: &str,
    files: &mut Files<'_>,
    images: &mut Images,
    ignored: &mut Ignored,
) {
    let mut sheets_read = 1;
    let mut stack = vec![Reading {
        items: parser::stylesheet(text),
        at: 0,
        address: address.to_owned(),
        depth: 0,
        media_depth: 0,
        imports_allowed: true,
        sheet: true,
    }];
    while let Some(reading) = stack.last_mut() {
        let Some(item) = reading.items.get_mut(reading.at) else {
            stack.pop();
            continue;
        };
        reading.at += 1;
        let item = std::mem::replace(item, Item::Invalid);
        match item {
            Item::QualifiedRule { prelude, block } => {
                reading.imports_allowed = false;
                rules.add_style_rule(&prelude, &block, &reading.address, images, ignored);
            }
            Item::AtRule {
                name,
                prelude,
                block,
            } => match (name.to_ascii_lowercase().as_str(), block) {
                ("charset", None) => {}
                ("import", None) if reading.imports_allowed => {
                    let (depth, from) = (reading.depth, reading.address.clone());
                    let Some((href, media)) = import_prelude(&prelude) else {
                        ignored.note(format!("@import {}", to_text(&prelude, PRELUDE_TEXT)));
                        continue;
                    };
                    if !media_list_matches(media, ignored) {
                        continue;
                    }
                    let target = resolve(&from, &href);
                    if depth + 1 > MAX_IMPORT_DEPTH || sheets_read >= MAX_SHEETS {
                        ignored.note("style sheets imported too deep or too often".to_owned());
                        continue;
                    }
                    if stack.iter().any(|r| r.sheet && r.address == target) {
                        continue;
                    }
                    let Some(file) = files.get(&target) else {
                        continue;
                    };
                    sheets_read += 1;
                    stack.push(Reading {
                        items: parser::stylesheet(&crate::css::decode(&file.bytes)),
                        at: 0,
                        address: target,
                        depth: depth + 1,
                        media_depth: 0,
                        imports_allowed: true,
                        sheet: true,
                    });
                }
                ("import", None) => ignored.note("@import after other rules".to_owned()),
                ("media", Some(block)) => {
                    reading.imports_allowed = false;
                    let (address, depth, media_depth) =
                        (reading.address.clone(), reading.depth, reading.media_depth);
                    if media_depth + 1 > MAX_MEDIA_DEPTH {
                        ignored.note(format!("@media nested more than {MAX_MEDIA_DEPTH} deep"));
                        continue;
                    }
                    if media_list_matches(&prelude, ignored) {
                        stack.push(Reading {
                            items: parser::rules_in(&block),
                            at: 0,
                            address,
                            depth,
                            media_depth: media_depth + 1,
                            imports_allowed: false,
                            sheet: false,
                        });
                    }
                }
                (other, _) => {
                    reading.imports_allowed = false;
                    ignored.note(format!("@{other}"));
                }
            },
            Item::Declaration(_) | Item::Invalid => {}
        }
    }
}

/// An `@import` prelude: the address, then its media query list.
fn import_prelude(prelude: &[Value]) -> Option<(String, &[Value])> {
    let mut at = 0;
    while prelude.get(at).is_some_and(Value::is_whitespace) {
        at += 1;
    }
    let first = prelude.get(at)?;
    let href = match first {
        Value::Token(Token::String { value, .. }) => value.clone(),
        _ => values::url(first, prelude.get(at + 1..at + first.span())?)?.to_owned(),
    };
    let rest = &prelude[at + first.span()..];
    // `layer`, `supports()` and the like are not supported.
    let unsupported = siblings(rest).any(|(v, _)| match v {
        Value::Function { name, .. } => {
            name.eq_ignore_ascii_case("layer") || name.eq_ignore_ascii_case("supports")
        }
        Value::Token(Token::Ident(word)) => word.eq_ignore_ascii_case("layer"),
        _ => false,
    });
    (!unsupported).then_some((href, rest))
}

/// Whether a media query list holds for the engine, which shows pages on a
/// screen. An empty list always holds.
pub fn media_list_matches(values: &[Value], ignored: &mut Ignored) -> bool {
    let items: Vec<(&Value, &[Value])> = siblings(values).collect();
    if items.iter().all(|item| item.0.is_whitespace()) {
        return true;
    }
    let mut any = false;
    for query in items.split(|item| matches!(item.0, Value::Token(Token::Comma))) {
        let words: Vec<&Value> = query
            .iter()
            .map(|item| item.0)
            .filter(|v| !v.is_whitespace())
            .collect();
        if words.iter().any(|v| {
            matches!(
                v,
                Value::Block {
                    kind: BlockKind::Paren,
                    ..
                } | Value::Function { .. }
            )
        }) {
            ignored.note("@media features".to_owned());
            continue;
        }
        let words: Option<Vec<String>> = words
            .iter()
            .map(|v| match v {
                Value::Token(Token::Ident(word)) => Some(word.to_ascii_lowercase()),
                _ => None,
            })
            .collect();
        let Some(words) = words else {
            continue;
        };
        let (negate, kind) = match words.as_slice() {
            [kind] => (false, kind),
            [first, kind] if first == "not" => (true, kind),
            [first, kind] if first == "only" => (false, kind),
            _ => continue,
        };
        let known = matches!(
            kind.as_str(),
            "all"
                | "screen"
                | "print"
                | "tty"
                | "tv"
                | "projection"
                | "handheld"
                | "braille"
                | "embossed"
                | "aural"
                | "speech"
        );
        if !known {
            continue;
        }
        let holds = kind == "all" || kind == "screen";
        any |= holds != negate;
    }
    any
}

/// The address `href` leads to from `base`, for links, style sheets and pictures. The
/// engine's own test pages use addresses like `rust-browser:test/rules`, so for now an address with a
/// scheme is used as it is and any other replaces the last part of the base;
/// the URL standard's full resolution comes with real sites.
pub fn resolve(base: &str, href: &str) -> String {
    let href = href.trim_matches(|c: char| c.is_ascii_whitespace());
    let scheme_end = href.find(':');
    let path_start = href.find(['/', '?', '#']);
    if let Some(colon) = scheme_end
        && path_start.is_none_or(|p| colon < p)
        && colon > 0
    {
        return href.to_owned();
    }
    let whole = base.split('#').next().unwrap_or_default();
    let base = whole.split('?').next().unwrap_or_default();
    // Another part, or another query, of the same page.
    if href.is_empty() || href.starts_with('#') {
        return format!("{whole}{href}");
    }
    if href.starts_with('?') {
        return format!("{base}{href}");
    }
    let keep = base
        .rfind('/')
        .or_else(|| base.find(':'))
        .map_or(0, |at| at + 1);
    let href = href.strip_prefix("./").unwrap_or(href);
    format!("{}{href}", &base[..keep])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::parser::component_values;

    fn media(text: &str) -> bool {
        media_list_matches(&component_values(text), &mut Ignored::default())
    }

    #[test]
    fn media_types_hold_for_a_screen() {
        assert!(media(""));
        assert!(media("screen"));
        assert!(media("all"));
        assert!(media("ONLY screen"));
        assert!(media("not print"));
        assert!(media("print, screen"));
        assert!(!media("print"));
        assert!(!media("not screen"));
        assert!(!media("tv"));
        assert!(!media("nonsense"));
        assert!(!media("screen and (min-width: 1px)"));
        assert!(!media("(color)"));
        assert!(media("(color), all"));
        let mut ignored = Ignored::default();
        media_list_matches(&component_values("(color)"), &mut ignored);
        assert_eq!(ignored.list(), ["@media features"]);
    }

    #[test]
    fn addresses_resolve_against_the_page() {
        assert_eq!(
            resolve("rust-browser:test/rules", "rules.css"),
            "rust-browser:test/rules.css"
        );
        assert_eq!(
            resolve("rust-browser:test/rules", "./a.css"),
            "rust-browser:test/a.css"
        );
        assert_eq!(
            resolve("rust-browser:test/x/y?q#f", "z"),
            "rust-browser:test/x/z"
        );
        assert_eq!(resolve("rust-browser:rules", "a.css"), "rust-browser:a.css");
        assert_eq!(resolve("rust-browser:test/a", "other:b"), "other:b");
        assert_eq!(
            resolve("rust-browser:test/a", " b.css "),
            "rust-browser:test/b.css"
        );
    }

    fn file(address: &str, text: &str) -> PageFile {
        PageFile {
            address: address.into(),
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn rules(page: &str, files: &[PageFile]) -> (RuleSet, Ignored) {
        let document = crate::html::read(page.as_bytes()).document;
        let mut ignored = Ignored::default();
        let rules = page_rules(
            &document,
            "rust-browser:test/p",
            &mut Files::new(files),
            &mut Images::default(),
            &mut ignored,
        );
        (rules, ignored)
    }

    #[test]
    fn imports_link_and_media_rules_are_collected_in_order() {
        let files = [
            file(
                "rust-browser:test/a.css",
                "@import 'b.css'; .a { color: red }",
            ),
            file(
                "rust-browser:test/b.css",
                "@import url(a.css); .b { color: red }",
            ),
            file("rust-browser:test/c.css", ".c { color: red }"),
        ];
        let page = "<link rel=stylesheet href=a.css>\
                    <link rel='alternate stylesheet' href=c.css>\
                    <style>@import url('c.css'); @media print { .p { color: red } }\
                    @media screen { @media all { .s { color: red } } } .z { color: red }</style>\
                    <style media=print>.q { color: red }</style>";
        let (set, ignored) = rules(page, &files);
        let classes: Vec<String> = set
            .rules
            .iter()
            .map(|r| match &r.selector.subject().0[0] {
                Simple::Class(c) => c.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        // b's import of a is a cycle and is skipped.
        assert_eq!(classes, ["b", "a", "c", "s", "z"]);
        assert!(ignored.is_empty(), "{:?}", ignored.list());
    }

    #[test]
    fn what_a_page_needed_goes_on_the_ignored_list() {
        let page = "<style>.a { colour: red; display: flex } a:hover { color: red }\
                    @font-face { font-family: x } .b { color: red } @import 'late.css';\
                    .c { & .d { color: red } }</style>";
        let (_, ignored) = rules(page, &[]);
        assert_eq!(
            ignored.list(),
            [
                "@font-face",
                "@import after other rules",
                "nested style rules",
                "property colour",
                "selector :hover",
                "value display: flex",
            ]
        );
    }

    #[test]
    fn deep_imports_and_media_stop_at_their_limits() {
        let files: Vec<PageFile> = (0..40)
            .map(|n| {
                file(
                    &format!("rust-browser:test/{n}.css"),
                    &format!("@import '{}.css'; .x{n} {{ color: red }}", n + 1),
                )
            })
            .collect();
        let (set, ignored) = rules("<link rel=stylesheet href=0.css>", &files);
        assert_eq!(set.rules.len(), MAX_IMPORT_DEPTH + 1);
        assert!(!ignored.is_empty());
        let deep = "@media all {".repeat(10_000) + ".a{color:red}" + &"}".repeat(10_000);
        let (set, ignored) = rules(&format!("<style>{deep}</style>"), &[]);
        assert!(set.rules.is_empty());
        assert_eq!(
            ignored.list(),
            [format!("@media nested more than {MAX_MEDIA_DEPTH} deep")]
        );
    }

    #[test]
    fn the_default_style_sheet_reads_without_anything_ignored() {
        let rules = default_rules();
        assert!(rules.rules.len() > 50, "{}", rules.rules.len());
    }
}
