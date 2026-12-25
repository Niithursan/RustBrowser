//! A page's style rules: collected from its `<style>` and `<link>` elements
//! and the sheets they import, kept with their declarations read, and indexed
//! by what their subject needs so that each element tries only rules that
//! could match it.
//!
//! Style sheets are handed in by whoever loads the page; the engine fetches
//! nothing. Pictures they name are only numbered here ([`Images::written`]).
//! `@import` is followed without recursion and `@media` is read for the media
//! types `screen` (the engine's), `print` and `all`: a media query with features
//! never matches, and goes on the page's ignored list.

use super::Ignored;
use super::values::{self, Declared, Dropped, Property};
use super::variables::{self, Custom, CustomList, Pending};
use crate::address::Base;
use crate::css::parser::{self, BlockKind, Item, Next, Value, siblings, to_text};
use crate::css::selector::{self, Combinator, Selector, Simple, Unsupported};
use crate::css::tokenizer::Token;
use crate::dom::{Document, Element, Namespace, NodeData, NodeId};
use crate::encoding;
use crate::gzip;
use crate::image::Images;
use crate::pace::{Pace, Progress};
use crate::{Sent, SheetProblem};
use encoding_rs::Encoding;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

/// A file handed to the page, by its address as `Page::missing_files` gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageFile {
    pub address: String,
    pub bytes: Vec<u8>,
}

/// The style sheets a page names, by their addresses there.
#[derive(Clone, Debug)]
pub struct Sheets {
    files: HashMap<String, SheetFile>,
    /// Those named since [`Sheets::take_wanted`] was last called.
    wanted: Vec<String>,
    /// Those that the page uses, in the order in which it does.
    used: Vec<String>,
    /// The page's encoding, which counts for sheets that nothing else says one for.
    pub page_encoding: Option<&'static Encoding>,
    /// How many bytes of style sheets the page may read, unpacked, and how many more.
    most: usize,
    left: usize,
    /// These are for a draft of the page, which does not wait for those that are not
    /// here yet.
    is_draft: bool,
    /// Whether one named at the top is at an address that is never asked for.
    pub refused_at_top: bool,
}

impl Default for Sheets {
    fn default() -> Sheets {
        Sheets {
            files: HashMap::new(),
            wanted: Vec::new(),
            used: Vec::new(),
            page_encoding: None,
            most: MOST_UNPACKED,
            left: MOST_UNPACKED,
            is_draft: false,
            refused_at_top: false,
        }
    }
}

/// A style sheet that arrived.
pub struct Arrived {
    /// The address it came from in the end.
    pub address: String,
    pub sent: Sent,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
struct SheetFile {
    /// Imports between it and the page, where it was named first.
    depth: usize,
    /// The page turned out to use it.
    is_used: bool,
    /// One named in `<head>` or imported by one, so it holds the first show. What is named
    /// while files arrive depends on their order, so this decides nothing else.
    top: bool,
    /// The page turned out to use it there.
    used_at_top: bool,
    contents: Contents,
}

#[derive(Clone, Debug)]
enum Contents {
    /// Not here yet.
    Wanted,
    Here(Here),
    Missing(Why),
}

/// Why a style sheet is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    Problem(SheetProblem),
    /// The page has as many, or as much of them, as it may.
    LeftOut,
}

/// A style sheet that is here, as its server sent it: its text depends on what uses it.
#[derive(Clone, Debug)]
struct Here {
    /// Still packed, if it was, until the page uses it: which style sheets fit within
    /// the page's limits must not depend on which arrived first, and unpacking all of
    /// them to find out could take any amount of memory.
    bytes: Arc<Vec<u8>>,
    /// Whether that was done, also for one that was not packed.
    is_unpacked: bool,
    /// What addresses in it are resolved against.
    base: Base,
    sent: Sent,
}

/// Its text for one use.
struct Text {
    text: String,
    base: Base,
    encoding: Option<&'static Encoding>,
}

impl Here {
    /// Makes it ready for one more use, which takes its size from what is `left` for the
    /// page. It cannot be used if it is damaged or over a limit; once the page's limit is
    /// reached, nothing fits any more. Every use counts, as each reads all of it again.
    fn prepare(&mut self, left: &mut usize) -> Result<(), Why> {
        if !std::mem::replace(&mut self.is_unpacked, true) && self.sent.gzip {
            let bytes = gzip::whole(&self.bytes, LARGEST).map_err(Why::Problem)?;
            self.bytes = Arc::new(bytes);
        }
        if self.bytes.len() > LARGEST {
            return Err(Why::Problem(SheetProblem::TooLarge));
        }
        let rest = left.checked_sub(self.bytes.len());
        *left = rest.unwrap_or(0);
        rest.map(|_| ()).ok_or(Why::LeftOut)
    }

    /// `fallback` is the encoding that what uses it gives it.
    fn read(&self, fallback: Option<&'static Encoding>, ignored: &mut Ignored) -> Text {
        let declared = self.sent.encoding.as_deref();
        ignored.note_encoding(declared);
        let (text, encoding) = encoding::style_sheet(&self.bytes, declared, fallback);
        Text {
            text,
            base: self.base.clone(),
            encoding,
        }
    }

    /// Its first text, for a look ahead before it is unpacked.
    fn start(&self, fallback: Option<&'static Encoding>) -> String {
        let unpacked;
        let all: &[u8] = if self.sent.gzip {
            unpacked = gzip::start(&self.bytes, LOOKED_AHEAD);
            &unpacked
        } else {
            &self.bytes
        };
        let start = all.get(..LOOKED_AHEAD);
        let declared = self.sent.encoding.as_deref();
        let bytes = start.unwrap_or(all);
        let (mut text, _) = encoding::style_sheet(bytes, declared, fallback);
        if start.is_some() {
            // Not half an address.
            text.truncate(text.rfind(';').map_or(0, |at| at + 1));
        }
        text
    }
}

impl SheetFile {
    fn wanted(depth: usize, top: bool) -> SheetFile {
        SheetFile {
            depth,
            is_used: false,
            top,
            used_at_top: false,
            contents: Contents::Wanted,
        }
    }
}

impl Sheets {
    /// Counts the page itself, unpacked, toward what it and its style sheets may have.
    pub fn count_page(&mut self, size: usize) {
        self.most = self.most.saturating_sub(size);
        self.left = self.most;
    }

    /// The same style sheets for a draft of the page. It counts what it uses for itself,
    /// asks for nothing and goes on without those that are not here yet.
    pub fn for_draft(&self) -> Sheets {
        let mut draft = Sheets {
            left: self.most,
            is_draft: true,
            used: Vec::new(),
            ..self.clone()
        };
        for sheet in draft.files.values_mut() {
            sheet.is_used = false;
            sheet.used_at_top = false;
        }
        draft
    }

    /// How many more are asked for before it is known whether the page uses them.
    fn room_for_early(&self) -> usize {
        MOST_EARLY.saturating_sub(self.files.len())
    }

    /// Names a style sheet that the page probably uses, so that it is there by then.
    /// Which these are can depend on what arrives first, so they decide nothing.
    fn want_early(&mut self, address: String, depth: usize, top: bool) {
        let has_room = self.room_for_early() > 0;
        match self.files.entry(address) {
            Entry::Vacant(place) if has_room => {
                self.wanted.push(place.key().clone());
                place.insert(SheetFile::wanted(depth, top));
            }
            Entry::Occupied(mut place) if top => {
                place.get_mut().top = true;
            }
            Entry::Vacant(_) | Entry::Occupied(_) => {}
        }
    }

    /// Names a style sheet that the page uses, and gives what there is of it. Past
    /// [`MOST_USED`] it is missing, even if it was asked for early. Asked once for each
    /// use, and again when it is here. `top` is whether the use is in the page's `<head>`.
    fn using(&mut self, address: &str, depth: usize, top: bool) -> &Contents {
        let may = self.used.len() < MOST_USED;
        let file = match self.files.entry(address.to_owned()) {
            Entry::Occupied(file) => file.into_mut(),
            Entry::Vacant(place) => {
                if may {
                    self.wanted.push(address.to_owned());
                }
                place.insert(SheetFile::wanted(depth, false))
            }
        };
        file.used_at_top |= top;
        if !std::mem::replace(&mut file.is_used, true) {
            self.used.push(address.to_owned());
            if !may {
                file.contents = Contents::Missing(Why::LeftOut);
            }
        }
        if let Contents::Here(here) = &mut file.contents
            && let Err(why) = here.prepare(&mut self.left)
        {
            file.contents = Contents::Missing(why);
        }
        &file.contents
    }

    /// The addresses of those that the page uses and that are missing, once its rules
    /// are collected. One that is named too early, such as by a `<link>` before the
    /// page's `<base>`, can turn out not to be used.
    pub fn missing(&self) -> Vec<String> {
        let missing = |address: &String| {
            let file = self.files.get(address);
            file.is_some_and(|file| matches!(file.contents, Contents::Missing(_)))
        };
        self.used.iter().filter(|a| missing(a)).cloned().collect()
    }

    /// Those of them that the page uses in its `<head>`, or that one there imports, and
    /// that are missing for a reason of their own.
    pub fn problems_at_top(&self) -> impl Iterator<Item = (&str, SheetProblem)> {
        self.used.iter().filter_map(|address| {
            let file = self.files.get(address)?;
            match file.contents {
                Contents::Missing(Why::Problem(problem)) if file.used_at_top => {
                    Some((address.as_str(), problem))
                }
                _ => None,
            }
        })
    }

    /// Whether the page uses one that it has no room for. Known as [`Sheets::missing`] is.
    pub fn left_some_out(&self) -> bool {
        let mut files = self.files.values();
        files.any(|file| file.is_used && matches!(file.contents, Contents::Missing(Why::LeftOut)))
    }

    /// What was named since this was last called, in order.
    pub fn take_wanted(&mut self) -> Vec<String> {
        std::mem::take(&mut self.wanted)
    }

    /// Whether a style sheet that holds the first show has yet to come. They are known
    /// once [`Sheets::want_all`] has seen the page's `<head>`.
    pub fn top_waiting(&self) -> bool {
        let mut files = self.files.values();
        files.any(|sheet| sheet.top && matches!(sheet.contents, Contents::Wanted))
    }

    /// Takes a wanted style sheet, `None` for one that cannot be had. What it imports
    /// is wanted at once.
    pub fn deliver(&mut self, address: &str, file: Option<Arrived>) {
        let Some(sheet) = self.files.get_mut(address) else {
            return;
        };
        // One asked for early can be missing by now.
        if !matches!(sheet.contents, Contents::Wanted) {
            return;
        }
        let Some(file) = file else {
            sheet.contents = Contents::Missing(Why::Problem(SheetProblem::Missing));
            return;
        };
        let here = Here {
            bytes: Arc::new(file.bytes),
            is_unpacked: false,
            base: Base::at(&file.address),
            sent: file.sent,
        };
        let (start, base) = (here.start(self.page_encoding), here.base.clone());
        let depth = sheet.depth;
        let top = sheet.top;
        sheet.contents = Contents::Here(here);
        self.want_imports(&start, &base, depth, top);
    }

    /// Names what a style sheet imports, before it is read. Reading it decides what
    /// counts, and names what this left out.
    fn want_imports(&mut self, text: &str, base: &Base, depth: usize, top: bool) {
        if depth >= MAX_IMPORT_DEPTH {
            return;
        }
        for prelude in parser::Sheet::imports(text, self.room_for_early()) {
            if let Some((href, media)) = import_prelude(&prelude)
                && media_list_matches(media, &mut Ignored::default())
                && let Some(address) = base.file(&href)
            {
                self.want_early(address, depth + 1, top);
            }
        }
    }

    /// Names the style sheets of a page that was read, and what its `<style>`
    /// elements import.
    pub fn want_all(&mut self, document: &Document, base: &Base) {
        for (id, _) in document.in_order() {
            match source(document, id, &mut Ignored::default()) {
                Some(Source::Text(text)) => {
                    self.want_imports(&text, base, 0, document.nodes.is_within(id, "head"));
                }
                Some(Source::File { href, .. }) => {
                    self.want_link(href, base, document.nodes.is_within(id, "head"));
                }
                None => {}
            }
        }
    }

    /// Names the style sheet of a `<link>`, if it is for one that counts. `top` is whether
    /// it is in the page's `<head>`.
    pub fn want_linked(&mut self, link: &Element, base: &Base, top: bool) {
        if let Some(href) = linked(link, &mut Ignored::default()) {
            self.want_link(href, base, top);
        }
    }

    fn want_link(&mut self, href: &str, base: &Base, top: bool) {
        if let Some(address) = base.file(href) {
            self.want_early(address, 0, top);
        }
    }
}

/// The largest style sheet, unpacked, in bytes. Larger ones are missing.
const LARGEST: usize = 4 << 20;
/// What a page and the style sheets it uses may have together, unpacked, with each as
/// often as it is used. The first that goes over it is missing, and all after it.
const MOST_UNPACKED: usize = 32 << 20;
/// How much of a style sheet is looked at for what it imports before it is read, in
/// bytes.
const LOOKED_AHEAD: usize = 64 * 1024;
/// Imports nest at most this deep; deeper ones are ignored.
const MAX_IMPORT_DEPTH: usize = 16;
/// An element reads at most this many style sheets, imports included.
const MAX_SHEETS: usize = 256;
/// A page has at most this many different style sheets, the first ones it uses.
const MOST_USED: usize = 1024;
/// A page asks for at most this many before it is known whether it uses them.
const MOST_EARLY: usize = 256;
/// What a page asks for at most, so that pictures always have the same room left.
pub const MOST_WANTED: usize = MOST_USED + MOST_EARLY;
/// `@media` rules nest at most this deep.
const MAX_MEDIA_DEPTH: usize = 32;
/// The longest prelude text kept for the ignored list.
const PRELUDE_TEXT: usize = 60;

/// Declarations, read, in the order they were written.
pub type Declarations = Vec<(Property, Declared)>;

/// Declarations of one importance.
#[derive(Debug, Default)]
pub struct Written {
    pub properties: Declarations,
    pub variables: Option<Arc<CustomList>>,
}

impl Written {
    fn is_empty(&self) -> bool {
        self.properties.is_empty() && self.variables.is_none()
    }
}

/// One rule's declarations.
#[derive(Debug, Default)]
pub struct Block {
    pub normal: Written,
    pub important: Written,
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

    fn add_style_rule(
        &mut self,
        prelude: &[Value],
        contents: &[Value],
        base: &Base,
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
        let block = read_items(parser::block_contents(contents), base, images, ignored);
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

/// Reads a `style` attribute.
pub fn read_style_attribute(
    text: &str,
    base: &Base,
    images: &mut Images,
    ignored: &mut Ignored,
) -> Block {
    read_items(parser::declaration_list(text), base, images, ignored)
}

/// Reads declarations, each property read.
fn read_items(items: Vec<Item>, base: &Base, images: &mut Images, ignored: &mut Ignored) -> Block {
    let mut image = |href: &str| images.written(base, href);
    let mut block = Block::default();
    let (mut normal, mut important) = (Vec::new(), Vec::new());
    for item in items {
        match item {
            Item::Declaration(declaration) => {
                let (into, variables) = if declaration.important {
                    (&mut block.important, &mut important)
                } else {
                    (&mut block.normal, &mut normal)
                };
                if variables::is_name(&declaration.name) {
                    match Custom::read(&declaration) {
                        Some(custom) => variables.push(custom),
                        None => {
                            ignored.note_dropped(Dropped::of_value(&declaration.name, &declaration))
                        }
                    }
                    continue;
                }
                let pending = Pending::read(&declaration, base);
                match pending.unwrap_or_else(|| values::read(&declaration, &mut image)) {
                    Ok(read) => into.properties.extend(read),
                    Err(dropped) => ignored.note_dropped(dropped),
                }
            }
            Item::QualifiedRule { .. } => ignored.note("nested style rules".to_owned()),
            Item::AtRule { name, .. } => ignored.note(format!(
                "@{} inside a style rule",
                name.to_ascii_lowercase()
            )),
            Item::Invalid => {}
        }
    }
    block.normal.variables = CustomList::of(normal);
    block.important.variables = CustomList::of(important);
    block
}

/// The browser's default style sheet, from the HTML standard's rendering
/// section, for the properties the engine supports.
pub fn default_rules() -> RuleSet {
    own_rules(include_str!("default.css"))
}

/// The part of it that is only for pages in quirks mode.
pub fn quirks_rules() -> RuleSet {
    own_rules(include_str!("quirks.css"))
}

fn own_rules(sheet: &str) -> RuleSet {
    let mut ignored = Ignored::default();
    let mut collector = Collector::default();
    let sheet = parser::Sheet::new(sheet);
    collector.open(sheet, Base::default(), None, None);
    let read = collector.read_sheet(
        &mut Sheets::default(),
        &mut Images::default(),
        &mut ignored,
        &mut Pace::unlimited(),
    );
    debug_assert!(read == Progress::Done && ignored.is_empty(), "{ignored:?}");
    collector.rules
}

/// Where an element's style sheet is.
enum Source<'a> {
    Text(String),
    /// At this address, as it is written, and in this encoding if nothing else says one.
    File {
        href: &'a str,
        encoding: Option<&'static Encoding>,
    },
}

/// The style sheet of a `<style>` or `<link>` element, if it counts.
fn source<'a>(document: &'a Document, id: NodeId, ignored: &mut Ignored) -> Option<Source<'a>> {
    let element = document.element(id)?;
    if !element.is(Namespace::Html, "style") {
        let encoding = element.attribute("charset").and_then(encoding::named);
        let source = |href| Source::File { href, encoding };
        return linked(element, ignored).map(source);
    }
    let matches = media_matches(element, ignored);
    let css = element
        .attribute("type")
        .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"));
    if !css || !matches {
        return None;
    }
    let texts = document.nodes.children(id);
    let texts = texts.filter_map(|child| match &document.nodes.get(child)?.data {
        NodeData::Text(text) => Some(text.as_str()),
        _ => None,
    });
    Some(Source::Text(texts.collect()))
}

/// What a `<link>` leads to, if that is a style sheet that counts.
fn linked<'a>(element: &'a Element, ignored: &mut Ignored) -> Option<&'a str> {
    if !element.is(Namespace::Html, "link") {
        return None;
    }
    let matches = media_matches(element, ignored);
    let rel = element.attribute("rel").unwrap_or_default();
    let has = |word: &str| {
        let mut words = rel.split_ascii_whitespace();
        words.any(|w| w.eq_ignore_ascii_case(word))
    };
    if !has("stylesheet") || has("alternate") || !matches {
        return None;
    }
    element.attribute("href").filter(|h| !h.trim().is_empty())
}

fn media_matches(element: &Element, ignored: &mut Ignored) -> bool {
    let media = element.attribute("media");
    media.is_none_or(|media| media_list_matches(&parser::component_values(media), ignored))
}

/// A sheet being read: its rules, how far, and what it may still contain.
#[derive(Debug)]
struct Reading {
    items: Items,
    /// What addresses in it are resolved against.
    base: Base,
    /// Its encoding, which counts for what it imports.
    encoding: Option<&'static Encoding>,
    /// Imports between this sheet and the page.
    depth: usize,
    /// `@media` rules around these items.
    media_depth: usize,
    /// `@import` is allowed only before other rules.
    imports_allowed: bool,
    /// The address of the file that this is all of, to find import cycles.
    file: Option<String>,
    /// The import that comes next, once it is there.
    import: Option<String>,
}

#[derive(Debug)]
enum Items {
    Sheet(Box<parser::Sheet>),
    /// Of an `@media` rule.
    Block(parser::Rules),
}

/// Collects the page's own rules, from its `<style>` and `<link rel=stylesheet>`
/// elements in document order.
#[derive(Debug, Default)]
pub struct Collector {
    pub rules: RuleSet,
    /// The page's nodes, and the next of them.
    order: Vec<(NodeId, usize)>,
    at: usize,
    /// The sheet being read, with the ones that import it before it.
    stack: Vec<Reading>,
    /// How many were read for the element being read.
    sheets_read: usize,
    /// Whether that element is in the page's `<head>`.
    at_top: bool,
    /// One there names a style sheet at an address that is never asked for.
    refused_at_top: bool,
}

/// Whether a style sheet named like this is one that is never asked for. An empty name names
/// none.
fn is_refused(address: Option<&String>, written: &str) -> bool {
    address.is_none() && !written.is_empty()
}

impl Collector {
    pub fn new(document: &Document) -> Collector {
        Collector {
            order: document.in_order(),
            ..Collector::default()
        }
    }

    /// Collects as far as the pace allows and the sheets are there.
    pub fn collect(
        &mut self,
        document: &Document,
        base: &Base,
        sheets: &mut Sheets,
        images: &mut Images,
        ignored: &mut Ignored,
        pace: &mut Pace,
    ) -> Progress {
        loop {
            let read = self.read_sheet(sheets, images, ignored, pace);
            sheets.refused_at_top |= self.refused_at_top;
            if read != Progress::Done {
                return read;
            }
            let Some(&(id, _)) = self.order.get(self.at) else {
                return Progress::Done;
            };
            let source = source(document, id, ignored);
            // Unpacking and decoding one takes much longer than a look at the clock.
            let ends = match source {
                Some(Source::File { .. }) => pace.ends_before_long_step(),
                _ => pace.ends_before_step(),
            };
            if ends {
                return Progress::More;
            }
            match source {
                Some(Source::Text(text)) => {
                    let sheet = parser::Sheet::new(&text);
                    self.at_top = document.nodes.is_within(id, "head");
                    self.open(sheet, base.clone(), sheets.page_encoding, None);
                }
                Some(Source::File { href, encoding }) => {
                    let fallback = encoding.or(sheets.page_encoding);
                    self.at_top = document.nodes.is_within(id, "head");
                    let address = base.file(href);
                    sheets.refused_at_top |= self.at_top && is_refused(address.as_ref(), href);
                    if let Some(address) = address {
                        let skips = sheets.is_draft;
                        match sheets.using(&address, 0, self.at_top) {
                            Contents::Wanted if skips => {}
                            Contents::Wanted => return Progress::Waiting,
                            Contents::Here(here) => {
                                let text = here.read(fallback, ignored);
                                let sheet = parser::Sheet::new(&text.text);
                                self.open(sheet, text.base, text.encoding, Some(address));
                            }
                            Contents::Missing(_) => {}
                        }
                    }
                }
                None => {}
            }
            self.at += 1;
        }
    }

    /// Starts an element's sheet. `file` is its address, if it is a file.
    fn open(
        &mut self,
        sheet: parser::Sheet,
        base: Base,
        encoding: Option<&'static Encoding>,
        file: Option<String>,
    ) {
        self.sheets_read = 1;
        self.stack.push(Reading {
            items: Items::Sheet(Box::new(sheet)),
            base,
            encoding,
            depth: 0,
            media_depth: 0,
            imports_allowed: true,
            file,
            import: None,
        });
    }

    /// Adds the rules of the sheet being read, then its imports' at their places,
    /// without recursion.
    fn read_sheet(
        &mut self,
        sheets: &mut Sheets,
        images: &mut Images,
        ignored: &mut Ignored,
        pace: &mut Pace,
    ) -> Progress {
        while let Some(reading) = self.stack.last_mut() {
            if reading.import.is_some() && pace.ends_before_long_step() {
                return Progress::More;
            }
            if let Some(target) = reading.import.take() {
                let depth = reading.depth + 1;
                let skips = sheets.is_draft;
                match sheets.using(&target, depth, self.at_top) {
                    Contents::Wanted if skips => {}
                    Contents::Wanted => {
                        reading.import = Some(target);
                        return Progress::Waiting;
                    }
                    Contents::Here(here) => {
                        let text = here.read(reading.encoding, ignored);
                        self.sheets_read += 1;
                        self.stack.push(Reading {
                            items: Items::Sheet(Box::new(parser::Sheet::new(&text.text))),
                            base: text.base,
                            encoding: text.encoding,
                            depth,
                            media_depth: 0,
                            imports_allowed: true,
                            file: Some(target),
                            import: None,
                        });
                    }
                    Contents::Missing(_) => {}
                }
                continue;
            }
            let item = match &mut reading.items {
                Items::Sheet(sheet) => match sheet.next(pace) {
                    Next::Item(item) => Some(item),
                    Next::More => return Progress::More,
                    Next::End => None,
                },
                Items::Block(_) if pace.ends_before_step() => return Progress::More,
                Items::Block(rules) => rules.next(),
            };
            let Some(item) = item else {
                self.stack.pop();
                continue;
            };
            self.add(item, images, ignored);
        }
        Progress::Done
    }

    /// Adds one item of the innermost sheet.
    fn add(&mut self, item: Item, images: &mut Images, ignored: &mut Ignored) {
        let Some(reading) = self.stack.last_mut() else {
            return;
        };
        match item {
            Item::QualifiedRule { prelude, block } => {
                reading.imports_allowed = false;
                self.rules
                    .add_style_rule(&prelude, &block, &reading.base, images, ignored);
            }
            Item::AtRule {
                name,
                prelude,
                block,
            } => match (name.to_ascii_lowercase().as_str(), block) {
                ("charset", None) => {}
                ("import", None) if reading.imports_allowed => {
                    let Some((href, media)) = import_prelude(&prelude) else {
                        ignored.note(format!("@import {}", to_text(&prelude, PRELUDE_TEXT)));
                        return;
                    };
                    if !media_list_matches(media, ignored) {
                        return;
                    }
                    let target = reading.base.file(&href);
                    self.refused_at_top |= self.at_top && is_refused(target.as_ref(), &href);
                    let Some(target) = target else {
                        return;
                    };
                    if reading.depth + 1 > MAX_IMPORT_DEPTH || self.sheets_read >= MAX_SHEETS {
                        ignored.note("style sheets imported too deep or too often".to_owned());
                        return;
                    }
                    let is_open = |r: &Reading| r.file.as_ref() == Some(&target);
                    if !self.stack.iter().any(is_open)
                        && let Some(reading) = self.stack.last_mut()
                    {
                        reading.import = Some(target);
                    }
                }
                ("import", None) => ignored.note("@import after other rules".to_owned()),
                ("media", Some(block)) => {
                    reading.imports_allowed = false;
                    let (depth, media_depth) = (reading.depth, reading.media_depth + 1);
                    if media_depth > MAX_MEDIA_DEPTH {
                        ignored.note(format!("@media nested more than {MAX_MEDIA_DEPTH} deep"));
                        return;
                    }
                    if media_list_matches(&prelude, ignored) {
                        let (base, encoding) = (reading.base.clone(), reading.encoding);
                        self.stack.push(Reading {
                            items: Items::Block(parser::Rules::new(block)),
                            base,
                            encoding,
                            depth,
                            media_depth,
                            imports_allowed: false,
                            file: None,
                            import: None,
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

/// The page's own rules, with these style sheets there and no others.
#[cfg(test)]
pub fn page_rules(
    document: &Document,
    base: &Base,
    files: &[PageFile],
    images: &mut Images,
    ignored: &mut Ignored,
) -> RuleSet {
    let mut sheets = Sheets::default();
    let mut collector = Collector::new(document);
    loop {
        let pace = &mut Pace::unlimited();
        if collector.collect(document, base, &mut sheets, images, ignored, pace) == Progress::Done {
            return collector.rules;
        }
        for address in sheets.take_wanted() {
            let file = files.iter().find(|file| file.address == address);
            let file = file.map(|file| Arrived {
                address: file.address.clone(),
                sent: Sent::default(),
                bytes: file.bytes.clone(),
            });
            sheets.deliver(&address, file);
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
            &Base::at("rust-browser:test/p"),
            files,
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
        let page = "<style>.a { colour: red; display: ruby } a:hover { color: red }\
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
                "value display: ruby",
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
