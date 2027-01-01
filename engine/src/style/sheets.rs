//! A page's style rules: collected from its `<style>` and `<link>` elements
//! and the sheets they import, kept with their declarations read, and indexed
//! by what their subject needs so that each element tries only rules that
//! could match it.
//!
//! Style sheets are handed in by whoever loads the page; the engine fetches
//! nothing. Pictures they name are only numbered here ([`Images::written`]).
//! `@import` is followed without recursion. A file is read once (or once for each encoding
//! that its uses give it), however often the page uses it: only the last of its uses that
//! count in a page area says where its rules stand among the others there
//! ([`RuleSet::in_area`]), as the same rules further back change nothing. Rules that hold
//! only for some sizes of the page area are kept with what they ask for
//! ([`RuleSet::media`]), so that another size needs no style sheet read again, and which
//! style sheets a page asks for never goes by the size.

use super::Ignored;
use super::media::{MediaList, Sides};
use super::supports;
use super::values::{self, Declared, Dropped, Property};
use super::variables::{self, Custom, CustomList, Pending};
use crate::address::Base;
use crate::css::parser::{self, Item, Next, Value, to_text};
use crate::css::selector::{self, Combinator, Selector, Simple, Unsupported};
use crate::css::tokenizer::Token;
use crate::dom::{Document, Element, Namespace, NodeData, NodeId};
use crate::encoding;
use crate::gzip;
use crate::image::Images;
use crate::pace::{Pace, Progress};
use crate::shapes::Quick;
use crate::{Sent, SheetProblem, Viewport};
use encoding_rs::Encoding;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::Hasher;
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

/// Its text in the encoding that one use of it leads to.
struct Text {
    text: String,
    base: Base,
    encoding: Option<&'static Encoding>,
}

impl Here {
    /// Makes it ready to be read, which takes its size from what is `left` for the
    /// page. It cannot be used if it is damaged or over a limit; once the page's limit is
    /// reached, nothing fits any more. It is read once, or once for each encoding.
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
    fn wanted(top: bool) -> SheetFile {
        SheetFile {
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
    fn want_early(&mut self, address: String, top: bool) {
        let has_room = self.room_for_early() > 0;
        match self.files.entry(address) {
            Entry::Vacant(place) if has_room => {
                self.wanted.push(place.key().clone());
                place.insert(SheetFile::wanted(top));
            }
            Entry::Occupied(mut place) if top => {
                place.get_mut().top = true;
            }
            Entry::Vacant(_) | Entry::Occupied(_) => {}
        }
    }

    /// Names a style sheet that the page uses, and gives what there is of it. Past
    /// [`MOST_USED`] it is missing, even if it was asked for early. Asked until it was
    /// read, once for each encoding. `top` is whether the use is in the page's `<head>`.
    fn using(&mut self, address: &str, top: bool) -> &Contents {
        let may = self.used.len() < MOST_USED;
        let file = match self.files.entry(address.to_owned()) {
            Entry::Occupied(file) => file.into_mut(),
            Entry::Vacant(place) => {
                if may {
                    self.wanted.push(address.to_owned());
                }
                place.insert(SheetFile::wanted(false))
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
        let top = sheet.top;
        sheet.contents = Contents::Here(here);
        self.want_imports(&start, &base, top);
    }

    /// Names what a style sheet imports, before it is read. Reading it decides what
    /// counts, and names what this left out.
    fn want_imports(&mut self, text: &str, base: &Base, top: bool) {
        for prelude in parser::Sheet::imports(text, self.room_for_early()) {
            if let Some(import) = Import::read(&prelude, &mut Ignored::default())
                && import.counts()
                && let Some(address) = base.file(&import.href)
            {
                self.want_early(address, top);
            }
        }
    }

    /// Names the style sheets of a page that was read, and what its `<style>`
    /// elements import.
    pub fn want_all(&mut self, document: &Document, base: &Base) {
        for (id, _) in document.in_order() {
            match source(document, id, &mut Ignored::default()) {
                Some((Source::Text(text), _)) => {
                    self.want_imports(&text, base, document.nodes.is_within(id, "head"));
                }
                Some((Source::File { href, .. }, _)) => {
                    self.want_link(href, base, document.nodes.is_within(id, "head"));
                }
                None => {}
            }
        }
    }

    /// Names the style sheet of a `<link>`, if it is for one that counts. `top` is whether
    /// it is in the page's `<head>`.
    pub fn want_linked(&mut self, link: &Element, base: &Base, top: bool) {
        if let Some((href, _)) = linked(link, &mut Ignored::default()) {
            self.want_link(href, base, top);
        }
    }

    fn want_link(&mut self, href: &str, base: &Base, top: bool) {
        if let Some(address) = base.file(href) {
            self.want_early(address, top);
        }
    }
}

/// The largest style sheet, unpacked, in bytes. Larger ones are missing.
const LARGEST: usize = 4 << 20;
/// What a page and the style sheets it uses may have together, unpacked, with each as
/// often as it is read. The first that goes over it is missing, and all after it.
const MOST_UNPACKED: usize = 32 << 20;
/// How much of a style sheet is looked at for what it imports before it is read, in
/// bytes.
const LOOKED_AHEAD: usize = 64 * 1024;
/// A page has at most this many different style sheets, the first ones it uses.
const MOST_USED: usize = 1024;
/// A page asks for at most this many before it is known whether it uses them.
const MOST_EARLY: usize = 256;
/// What a page asks for at most, so that pictures always have the same room left.
pub const MOST_WANTED: usize = MOST_USED + MOST_EARLY;
/// `@media` and `@supports` rules nest at most this deep.
const MAX_CONDITION_DEPTH: usize = 32;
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
    pub fn is_empty(&self) -> bool {
        self.properties.is_empty() && self.variables.is_none()
    }

    /// How many variables it sets.
    fn variables(&self) -> usize {
        self.variables.as_ref().map_or(0, |list| list.len())
    }
}

/// One rule's declarations.
#[derive(Debug, Default)]
pub struct Block {
    pub normal: Written,
    pub important: Written,
    /// The sides of the page area that units in it go by.
    pub sides: Sides,
}

/// One selector of a style rule.
#[derive(Debug)]
pub struct Rule {
    pub selector: Selector,
    pub block: u32,
    /// Its place in [`RuleSet::media`], if it does not always count.
    pub media: Option<u32>,
    /// The style sheet it is in, by its place in [`RuleSet::sheets`].
    pub sheet: u32,
    /// IDs, classes and types some ancestor must have for the rule to match
    /// (see [`hint`]); a rule whose hints are not all among an element's
    /// ancestors is not tried.
    pub ancestor_hints: Vec<u64>,
}

/// A number standing for an ID, class or type, in ASCII lower case so that
/// quirks mode needs no other: equal names give equal numbers, so a hint can
/// only rule a rule out wrongly if no ancestor has the name in any case.
pub fn hint(kind: u8, name: &str) -> u64 {
    // Everybody can work these out. Names chosen to have equal numbers only make rules be
    // looked at that do not match, as one name for all of them does.
    let mut hasher = Quick::known();
    hasher.write_u8(kind);
    for byte in name.bytes() {
        hasher.write_u8(byte.to_ascii_lowercase());
    }
    hasher.finish()
}

/// The hints of an element's own ID, classes and type, each once.
pub fn hints_of(element: &Element) -> Vec<u64> {
    let mut hints = vec![hint(HINT_TYPE, &element.name)];
    hints.extend(element.attribute("id").map(|id| hint(HINT_ID, id)));
    if let Some(classes) = element.attribute("class") {
        let classes = classes.split(['\t', '\n', '\x0C', '\r', ' ']);
        let named = classes.filter(|class| !class.is_empty());
        hints.extend(named.map(|class| hint(HINT_CLASS, class)));
    }
    hints.sort_unstable();
    hints.dedup();
    hints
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
    /// What rules and uses of style sheets ask of the page area.
    media: Vec<Media>,
    /// Where the page uses style sheets itself, in its order.
    uses: Vec<Use>,
    sheets: Vec<ReadSheet>,
    // Rules by their subject's ID, class or type, in ASCII lower case; the
    // rest try every element.
    /// By the hint of the most selective thing that their subject needs.
    by_hint: HashMap<u64, Vec<u32>, Quick>,
    other: Vec<u32>,
    memory: usize,
    is_full: bool,
}

/// About the most memory that the rules of a page may take. Those past it are left out: a
/// style sheet of the largest size has room for more than a page process does.
const MOST_RULES: usize = 300 << 20;

/// About how much memory a selector takes with its place among the rules, and each thing
/// that it needs of an element.
const SELECTOR_MEMORY: usize = size_of::<Rule>() + 100;
const SIMPLE_MEMORY: usize = size_of::<Simple>() + 60;
/// The same for each variable that a rule sets, besides what is written.
const VARIABLE_MEMORY: usize = 250;

/// What a selector takes, with those inside its `:not()`, which go only a few levels deep.
fn selector_memory(selector: &Selector) -> usize {
    let simple = |simple: &Simple| match simple {
        Simple::Not(list) => list.iter().map(selector_memory).sum(),
        _ => 0,
    };
    let compounds = selector.compounds.iter().map(|compound| {
        let inside = compound.0.iter().map(simple).sum::<usize>();
        (compound.0.len() + 1) * SIMPLE_MEMORY + inside
    });
    SELECTOR_MEMORY + compounds.sum::<usize>()
}

/// A style sheet that was read.
#[derive(Debug, Default)]
struct ReadSheet {
    /// The number of its file ([`Collector::files`]), if it is one.
    file: Option<u32>,
    /// What it imports, in its order. That stands before its own rules.
    imports: Vec<Use>,
}

/// One use of a style sheet, by its place in [`RuleSet::sheets`].
#[derive(Clone, Copy, Debug)]
struct Use {
    sheet: u32,
    /// What the use asks of the page area, by its place in [`RuleSet::media`].
    media: Option<u32>,
}

/// Which rules count in a page area, and in which order.
#[derive(Clone, Debug, Default)]
pub struct InArea {
    /// Which of the media that the rules and uses name hold.
    media: Vec<bool>,
    /// Where the rules of each style sheet stand among those of the others, from 1. 0 for
    /// one whose rules do not count.
    ranks: Vec<u32>,
}

impl InArea {
    fn holds(&self, media: Option<u32>) -> bool {
        media.is_none_or(|at| self.media.get(at as usize) == Some(&true))
    }

    /// Where the rule at `index` stands, or `None` if it does not count.
    pub fn order_of(&self, rule: &Rule, index: u32) -> Option<(u32, u32)> {
        let rank = self.ranks.get(rule.sheet as usize).copied()?;
        (rank > 0 && self.holds(rule.media)).then_some((rank, index))
    }

    /// Whether it depends on the page area at all.
    pub fn goes_by_area(&self) -> bool {
        !self.media.is_empty()
    }

    /// Whether the same rules count in another page area, given what holds there.
    pub fn is_same_with(&self, media: &[bool]) -> bool {
        self.media == media
    }
}

/// What an `@media` rule, or a style sheet with a `media`, asks for.
#[derive(Debug)]
struct Media {
    list: MediaList,
    /// The place of the one around it, which comes before it.
    inside: Option<u32>,
}

impl RuleSet {
    /// About how much memory they take.
    pub fn memory(&self) -> usize {
        self.memory
    }

    /// Whether rules were left out because there was no room for them.
    pub fn is_full(&self) -> bool {
        self.is_full
    }

    /// Which of the media that rules and uses name hold in a page area.
    pub fn media_in(&self, viewport: Viewport) -> Vec<bool> {
        let mut holds = Vec::with_capacity(self.media.len());
        for media in &self.media {
            let around = media.inside.and_then(|at| holds.get(at as usize));
            holds.push(around.is_none_or(|holds| *holds) && media.list.holds(viewport));
        }
        holds
    }

    /// Which rules count in a page area. Of the uses of a style sheet that count there only
    /// the last matters, so this goes backwards and takes each once, with what it imports
    /// before it. A file does not count again inside itself.
    pub fn in_area(&self, viewport: Viewport) -> InArea {
        enum Step {
            Use(Use),
            /// Everything inside this file was looked at.
            Leave(usize),
        }
        let mut area = InArea {
            media: self.media_in(viewport),
            ranks: vec![0; self.sheets.len()],
        };
        let mut rank = u32::try_from(self.sheets.len()).unwrap_or(u32::MAX);
        // By the numbers of files, of which there are no more than style sheets.
        let mut is_inside = vec![false; self.sheets.len()];
        let mut to_do: Vec<Step> = self.uses.iter().copied().map(Step::Use).collect();
        while let Some(step) = to_do.pop() {
            let used = match step {
                Step::Use(used) => used,
                Step::Leave(file) => {
                    is_inside[file] = false;
                    continue;
                }
            };
            let at = used.sheet as usize;
            let file = self.sheets[at].file.map(|file| file as usize);
            if area.ranks[at] > 0
                || !area.holds(used.media)
                || file.is_some_and(|file| is_inside[file])
            {
                continue;
            }
            area.ranks[at] = rank;
            rank -= 1;
            if let Some(file) = file {
                is_inside[file] = true;
                to_do.push(Step::Leave(file));
            }
            to_do.extend(self.sheets[at].imports.iter().copied().map(Step::Use));
        }
        area
    }

    /// Adds a style sheet without rules yet, from the file with this number if it is one.
    fn add_sheet(&mut self, file: Option<u32>) -> u32 {
        // Far fewer than that fit into a page.
        let sheet = u32::try_from(self.sheets.len()).unwrap_or(u32::MAX);
        self.memory += size_of::<ReadSheet>();
        self.sheets.push(ReadSheet {
            file,
            imports: Vec::new(),
        });
        sheet
    }

    /// The page, or the style sheet `by`, uses a style sheet for these media.
    fn add_use(&mut self, by: Option<u32>, sheet: u32, media: MediaList) {
        if self.memory >= MOST_RULES {
            self.is_full = true;
            return;
        }
        let Ok(media) = self.add_media(media, None) else {
            return;
        };
        let uses = match by {
            Some(by) => &mut self.sheets[by as usize].imports,
            None => &mut self.uses,
        };
        uses.push(Use { sheet, media });
        self.memory += size_of::<Use>();
    }

    /// Adds media inside others. Gives where that is, `None` if it always holds, or an
    /// error if it never does.
    fn add_media(&mut self, list: MediaList, inside: Option<u32>) -> Result<Option<u32>, Never> {
        match list {
            MediaList::Always => Ok(inside),
            MediaList::Never => Err(Never),
            MediaList::GoesByArea(_) if self.memory >= MOST_RULES => {
                self.is_full = true;
                Err(Never)
            }
            MediaList::GoesByArea(_) => {
                let at = u32::try_from(self.media.len()).map_err(|_| Never)?;
                self.memory += size_of::<Media>() + list.memory();
                self.media.push(Media { list, inside });
                Ok(Some(at))
            }
        }
    }

    /// Every rule that could match `element`, in no set order, each once.
    /// `hints` are the element's own ([`hints_of`]).
    pub fn candidates(&self, hints: &[u64]) -> Vec<u32> {
        let mut found = self.other.clone();
        for hint in hints {
            if let Some(rules) = self.by_hint.get(hint) {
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
        reading: &Reading,
        images: &mut Images,
        ignored: &mut Ignored,
    ) {
        if self.memory >= MOST_RULES {
            self.is_full = true;
            return;
        }
        let selectors = match selector::parse_list(prelude) {
            Ok(list) => list,
            Err(Unsupported::Feature(feature)) => {
                self.is_full |= feature == selector::TOO_MANY;
                ignored.note(format!("selector {feature}"));
                return;
            }
            Err(Unsupported::Invalid) => return,
        };
        // What its values take goes by how much is written.
        let written = size_of_val(contents);
        let contents = parser::block_contents(contents);
        let block = read_items(contents, &reading.base, images, ignored);
        if block.normal.is_empty() && block.important.is_empty() {
            return;
        }
        let Ok(block_index) = u32::try_from(self.blocks.len()) else {
            return;
        };
        // One for a state that nothing is ever in would only take memory.
        let mut selectors = selectors.into_iter().filter(|s| !s.never_matches());
        let Some(first) = selectors.next() else {
            return;
        };
        let sets = block.normal.properties.len() + block.important.properties.len();
        let variables = [&block.normal, &block.important].map(Written::variables);
        let variables = variables.into_iter().sum::<usize>() * VARIABLE_MEMORY;
        self.memory += size_of::<Block>() + sets * size_of::<(Property, Declared)>();
        self.memory += written + variables;
        self.blocks.push(block);
        for selector in std::iter::once(first).chain(selectors) {
            if self.memory >= MOST_RULES {
                self.is_full = true;
                return;
            }
            let Ok(index) = u32::try_from(self.rules.len()) else {
                return;
            };
            match filed_under(&selector) {
                Some(hint) => self.by_hint.entry(hint).or_default().push(index),
                None => self.other.push(index),
            }
            self.memory += selector_memory(&selector);
            let ancestor_hints = ancestor_hints(&selector);
            self.rules.push(Rule {
                selector,
                block: block_index,
                media: reading.media,
                sheet: reading.sheet,
                ancestor_hints,
            });
        }
    }
}
/// Something that holds in no page area at all.
struct Never;

/// The hint to file a rule under: of the most selective thing its subject needs.
fn filed_under(selector: &Selector) -> Option<u64> {
    let simple = &selector.subject().0;
    let id = simple.iter().find_map(|s| match s {
        Simple::Id(id) => Some(hint(HINT_ID, id)),
        _ => None,
    });
    let class = || {
        simple.iter().find_map(|s| match s {
            Simple::Class(class) => Some(hint(HINT_CLASS, class)),
            _ => None,
        })
    };
    let kind = || {
        simple.iter().find_map(|s| match s {
            Simple::Type(name) => Some(hint(HINT_TYPE, &name.lower)),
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
                block.sides = block.sides.with(Sides::in_values(&declaration.value));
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
    collector.open(
        (None, MediaList::Always),
        sheet,
        Base::default(),
        None,
        None,
    );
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

/// The style sheet of a `<style>` or `<link>` element, if it counts, and for which media.
fn source<'a>(
    document: &'a Document,
    id: NodeId,
    ignored: &mut Ignored,
) -> Option<(Source<'a>, MediaList)> {
    let element = document.element(id)?;
    if !element.is(Namespace::Html, "style") {
        let encoding = element.attribute("charset").and_then(encoding::named);
        let (href, media) = linked(element, ignored)?;
        return Some((Source::File { href, encoding }, media));
    }
    let media = media_of(element, ignored);
    let css = element
        .attribute("type")
        .is_none_or(|t| t.is_empty() || t.eq_ignore_ascii_case("text/css"));
    if !css || media == MediaList::Never {
        return None;
    }
    let texts = document.nodes.children(id);
    let texts = texts.filter_map(|child| match &document.nodes.get(child)?.data {
        NodeData::Text(text) => Some(text.as_str()),
        _ => None,
    });
    Some((Source::Text(texts.collect()), media))
}

/// What a `<link>` leads to, if that is a style sheet that counts, and for which media.
fn linked<'a>(element: &'a Element, ignored: &mut Ignored) -> Option<(&'a str, MediaList)> {
    if !element.is(Namespace::Html, "link") {
        return None;
    }
    let media = media_of(element, ignored);
    let rel = element.attribute("rel").unwrap_or_default();
    let has = |word: &str| {
        let mut words = rel.split_ascii_whitespace();
        words.any(|w| w.eq_ignore_ascii_case(word))
    };
    if !has("stylesheet") || has("alternate") || media == MediaList::Never {
        return None;
    }
    let href = element.attribute("href").filter(|h| !h.trim().is_empty());
    href.map(|href| (href, media))
}

fn media_of(element: &Element, ignored: &mut Ignored) -> MediaList {
    let written = element.attribute("media").unwrap_or_default();
    MediaList::read(&parser::component_values(written), ignored)
}

/// A sheet being read: its rules, how far, and what it may still contain.
#[derive(Debug)]
struct Reading {
    /// Its place in [`RuleSet::sheets`].
    sheet: u32,
    items: Items,
    /// What addresses in it are resolved against.
    base: Base,
    /// Its encoding, which counts for what it imports.
    encoding: Option<&'static Encoding>,
    /// `@media` and `@supports` rules around these items.
    condition_depth: usize,
    /// What they ask of the page area, by its place in the rules.
    media: Option<u32>,
    /// `@import` is allowed only before other rules.
    imports_allowed: bool,
    /// The import that comes next, once it is there, with the media it is for.
    import: Option<(String, MediaList)>,
}

#[derive(Debug)]
enum Items {
    Sheet(Box<parser::Sheet>),
    /// Of an `@media` or `@supports` rule.
    Block(parser::Rules),
}

/// A file's address, and the encoding that what uses it gives it.
type FileRead = (String, Option<&'static Encoding>);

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
    /// The files that were read or are being read, each with the encoding that counts if
    /// nothing else says one, by their place in [`RuleSet::sheets`].
    read: HashMap<FileRead, u32>,
    /// The numbers of the files, by their addresses.
    files: HashMap<String, u32>,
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
                Some((Source::File { .. }, _)) => pace.ends_before_long_step(),
                _ => pace.ends_before_step(),
            };
            if ends {
                return Progress::More;
            }
            match source {
                Some((Source::Text(text), media)) => {
                    self.at_top = document.nodes.is_within(id, "head");
                    let sheet = parser::Sheet::new(&text);
                    let encoding = sheets.page_encoding;
                    self.open((None, media), sheet, base.clone(), encoding, None);
                }
                Some((Source::File { href, encoding }, media)) => {
                    let fallback = encoding.or(sheets.page_encoding);
                    self.at_top = document.nodes.is_within(id, "head");
                    let address = base.file(href);
                    sheets.refused_at_top |= self.at_top && is_refused(address.as_ref(), href);
                    let file = address.map(|address| (address, fallback));
                    let known = file.as_ref().and_then(|file| self.read.get(file).copied());
                    if let Some(sheet) = known {
                        self.rules.add_use(None, sheet, media);
                    } else if let Some(file) = file {
                        let skips = sheets.is_draft;
                        match sheets.using(&file.0, self.at_top) {
                            Contents::Wanted if skips => {}
                            Contents::Wanted => return Progress::Waiting,
                            Contents::Here(here) => {
                                let text = here.read(fallback, ignored);
                                let sheet = parser::Sheet::new(&text.text);
                                let encoding = text.encoding;
                                self.open((None, media), sheet, text.base, encoding, Some(file));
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

    /// Starts reading a sheet at its first use: by the page, or by another sheet at this
    /// place, and for these media. `file` is what it was read from, if it is a file.
    fn open(
        &mut self,
        (by, media): (Option<u32>, MediaList),
        items: parser::Sheet,
        base: Base,
        encoding: Option<&'static Encoding>,
        file: Option<FileRead>,
    ) {
        let number = file.as_ref().map(|(address, _)| {
            let next = u32::try_from(self.files.len()).unwrap_or(u32::MAX);
            self.rules.memory += 2 * address.len();
            *self.files.entry(address.clone()).or_insert(next)
        });
        let sheet = self.rules.add_sheet(number);
        self.rules.add_use(by, sheet, media);
        self.read.extend(file.map(|file| (file, sheet)));
        self.stack.push(Reading {
            sheet,
            items: Items::Sheet(Box::new(items)),
            base,
            encoding,
            condition_depth: 0,
            media: None,
            imports_allowed: true,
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
            if let Some((target, media)) = reading.import.take() {
                let skips = sheets.is_draft;
                match sheets.using(&target, self.at_top) {
                    Contents::Wanted if skips => {}
                    Contents::Wanted => {
                        reading.import = Some((target, media));
                        return Progress::Waiting;
                    }
                    Contents::Here(here) => {
                        let text = here.read(reading.encoding, ignored);
                        let sheet = parser::Sheet::new(&text.text);
                        let file = Some((target, reading.encoding));
                        let used = (Some(reading.sheet), media);
                        self.open(used, sheet, text.base, text.encoding, file);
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
                    .add_style_rule(&prelude, &block, reading, images, ignored);
            }
            Item::AtRule {
                name,
                prelude,
                block,
            } => match (name.to_ascii_lowercase().as_str(), block) {
                ("charset", None) => {}
                ("import", None) if reading.imports_allowed => {
                    let Some(import) = Import::read(&prelude, ignored) else {
                        ignored.note(format!("@import {}", to_text(&prelude, PRELUDE_TEXT)));
                        return;
                    };
                    if !import.counts() {
                        return;
                    }
                    let target = reading.base.file(&import.href);
                    self.refused_at_top |= self.at_top && is_refused(target.as_ref(), &import.href);
                    let Some(target) = target else {
                        return;
                    };
                    let file = (target, reading.encoding);
                    match self.read.get(&file) {
                        Some(&sheet) => {
                            let by = Some(reading.sheet);
                            self.rules.add_use(by, sheet, import.media);
                        }
                        None => reading.import = Some((file.0, import.media)),
                    }
                }
                ("import", None) => ignored.note("@import after other rules".to_owned()),
                (kind @ ("media" | "supports"), Some(block)) => {
                    reading.imports_allowed = false;
                    let condition_depth = reading.condition_depth + 1;
                    if condition_depth > MAX_CONDITION_DEPTH {
                        ignored.note(format!(
                            "@{kind} nested more than {MAX_CONDITION_DEPTH} deep"
                        ));
                        return;
                    }
                    let list = if kind == "media" {
                        MediaList::read(&prelude, ignored)
                    } else if supports::holds(&prelude) == Some(true) {
                        MediaList::Always
                    } else {
                        MediaList::Never
                    };
                    if let Ok(media) = self.rules.add_media(list, reading.media) {
                        let inside = Reading {
                            sheet: reading.sheet,
                            items: Items::Block(parser::Rules::new(block)),
                            base: reading.base.clone(),
                            encoding: reading.encoding,
                            condition_depth,
                            media,
                            imports_allowed: false,
                            import: None,
                        };
                        self.stack.push(inside);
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

/// What an `@import` says.
struct Import {
    href: String,
    /// Whether what it wants the browser to support is supported.
    is_supported: bool,
    media: MediaList,
}

impl Import {
    /// Reads its prelude: the address, then `supports()`, then a media query list. `None`
    /// for one that is not valid or names a layer, which is not supported.
    fn read(prelude: &[Value], ignored: &mut Ignored) -> Option<Import> {
        let skip_blanks = |values: &[Value]| {
            let blank = values.iter().take_while(|value| value.is_whitespace());
            blank.count()
        };
        let prelude = &prelude[skip_blanks(prelude)..];
        let first = prelude.first()?;
        let href = match first {
            Value::Token(Token::String { value, .. }) => value.clone(),
            _ => values::url(first, prelude.get(1..first.span())?)?.to_owned(),
        };
        let mut rest = prelude.get(first.span()..)?;
        rest = &rest[skip_blanks(rest)..];
        let mut is_supported = true;
        match rest.first() {
            Some(Value::Function { name, .. }) if name.eq_ignore_ascii_case("supports") => {
                let end = rest[0].span();
                is_supported = supports::import_holds(rest.get(1..end)?)?;
                rest = rest.get(end..)?;
            }
            Some(Value::Function { name, .. }) if name.eq_ignore_ascii_case("layer") => {
                return None;
            }
            Some(Value::Token(Token::Ident(word))) if word.eq_ignore_ascii_case("layer") => {
                return None;
            }
            _ => {}
        }
        Some(Import {
            href,
            is_supported,
            media: MediaList::read(rest, ignored),
        })
    }

    /// Whether the style sheet can ever count.
    fn counts(&self) -> bool {
        self.is_supported && self.media != MediaList::Never
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        // In the order in which they are read, which is also the one in which they count here:
        // inside a, b's import of a does not.
        assert_eq!(classes, ["b", "a", "c", "s", "z"]);
        assert!(ignored.is_empty(), "{:?}", ignored.list());
    }

    /// The numbers of the classes of the rules that count, in the order in which they do.
    fn counting(set: &RuleSet, width: u32) -> Vec<usize> {
        let area = set.in_area(Viewport {
            width,
            ..Viewport::ASSUMED
        });
        let mut found = Vec::new();
        for (index, rule) in set.rules.iter().enumerate() {
            let Simple::Class(class) = &rule.selector.subject().0[0] else {
                panic!("{rule:?}");
            };
            let order = area.order_of(rule, u32::try_from(index).unwrap());
            found.extend(order.map(|order| (order, class[1..].parse::<usize>().unwrap())));
        }
        found.sort_unstable();
        last_of_each(found.into_iter().map(|(_, class)| class).collect())
    }

    /// Without those that come again further on.
    fn last_of_each(all: Vec<usize>) -> Vec<usize> {
        let places = 0..all.len();
        let last = places.filter(|&at| !all[at + 1..].contains(&all[at]));
        last.map(|at| all[at]).collect()
    }

    /// What a page is made of in the test below: what the page or a file uses, and for which
    /// widths.
    type Uses = Vec<(usize, Option<u32>)>;

    /// Reads a file each time it is used, as the standard says it.
    fn read_every_time(at: usize, files: &[Uses], open: &mut Vec<usize>, width: u32) -> Vec<usize> {
        open.push(at);
        let mut order = Vec::new();
        for &(file, least) in &files[at] {
            if !open.contains(&file) && least.is_none_or(|least| width >= least) {
                order.extend(read_every_time(file, files, open, width));
            }
        }
        open.pop();
        order.push(at);
        order
    }

    #[test]
    fn a_style_sheet_read_once_stands_where_its_last_use_puts_it() {
        let mut state = 1_u32;
        let mut random = |below: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) % below
        };
        let mut repeated = 0;
        for _ in 0..3000 {
            // The last one is the page, which nothing uses.
            let mut uses = |most: u32| -> Uses {
                let count = random(most + 1);
                let one = |_| {
                    let file = random(5) as usize;
                    let goes_by_area = random(3) == 0;
                    (file, goes_by_area.then(|| 700 + random(3) * 100))
                };
                (0..count).map(one).collect()
            };
            let mut pages: Vec<Uses> = (0..5).map(|_| uses(3)).collect();
            pages.push(uses(6));
            let media = |least: Option<u32>| {
                least.map_or(String::new(), |least| format!("(min-width: {least}px)"))
            };
            // Some say their encoding, some take that of what uses them.
            let declared: Vec<&str> = (0..5)
                .map(|_| {
                    ["", "", "@charset \"utf-8\";", "@charset \"koi8-r\";"][random(4) as usize]
                })
                .collect();
            let charsets: Vec<&str> = (0..6)
                .map(|_| ["", "", "charset=utf-8", "charset=big5"][random(4) as usize])
                .collect();
            let files: Vec<PageFile> = (0..5)
                .map(|at| {
                    let import = |(file, least): &(usize, _)| {
                        format!("@import 'f{file}.css' {};", media(*least))
                    };
                    let imports: String = pages[at].iter().map(import).collect();
                    let text = format!("{}{imports} .c{at} {{ color: red }}", declared[at]);
                    file(&format!("rust-browser:test/f{at}.css"), &text)
                })
                .collect();
            let link = |((file, least), charset): (&(usize, _), _)| {
                let media = media(*least);
                format!("<link rel=stylesheet href=f{file}.css {charset} media='{media}'>")
            };
            let page: String = pages[5].iter().zip(&charsets).map(link).collect();
            let (set, _) = rules(&page, &files);
            let encodings = 1 + ["utf-8", "big5", "koi8-r"].len();
            assert!(set.rules.len() <= 5 * encodings, "{}", set.rules.len());
            if charsets
                .iter()
                .chain(&declared)
                .all(|charset| charset.is_empty())
            {
                assert!(set.rules.len() <= 5, "{}", set.rules.len());
            }
            for width in [650, 750, 850, 950] {
                let mut all = read_every_time(5, &pages, &mut Vec::new(), width);
                all.pop();
                let length = all.len();
                let expected = last_of_each(all);
                repeated += length - expected.len();
                assert_eq!(counting(&set, width), expected, "{width}: {page} {files:?}");
            }
        }
        assert!(repeated > 1000, "{repeated}");
    }

    #[test]
    fn a_style_sheet_is_read_once_for_each_encoding_that_its_uses_give_it() {
        let files = [PageFile {
            address: "rust-browser:test/a.css".into(),
            bytes: b".\xE9 { color: red }".to_vec(),
        }];
        let link = |charset| format!("<link rel=stylesheet href=a.css charset={charset}>");
        let page = ["koi8-r", "windows-1252", "koi8-r", "windows-1252"].map(link);
        let (set, _) = rules(&page.concat(), &files);
        let selectors: Vec<_> = set
            .rules
            .iter()
            .map(|r| &r.selector.subject().0[0])
            .collect();
        let class = |name: &str| Simple::Class(name.into());
        assert_eq!(selectors, [&class("\u{418}"), &class("\u{e9}")]);
        // They are different rules then, so both count.
        let area = set.in_area(Viewport::ASSUMED);
        let mut rules = (0..).zip(&set.rules);
        assert!(rules.all(|(index, rule)| area.order_of(rule, index).is_some()));
    }

    #[test]
    fn what_a_page_needed_goes_on_the_ignored_list() {
        let page = "<style>.a { colour: red; display: ruby } a:future { color: red }\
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
                "selector :future",
                "value display: ruby",
            ]
        );
    }

    #[test]
    fn imports_nest_to_any_depth_and_media_to_a_limit() {
        let files: Vec<PageFile> = (0..1000)
            .map(|n| {
                file(
                    &format!("rust-browser:test/{n}.css"),
                    &format!("@import '{}.css'; .x{n} {{ color: red }}", n + 1),
                )
            })
            .collect();
        let (set, ignored) = rules("<link rel=stylesheet href=0.css>", &files);
        assert_eq!(set.rules.len(), 1000);
        assert!(ignored.is_empty(), "{:?}", ignored.list());
        // The last one imported comes first.
        assert_eq!(counting(&set, 800), (0..1000).rev().collect::<Vec<_>>());
        for (outer, inner) in [
            ("media all", "supports (top: 0)"),
            ("supports (top: 0)", "media all"),
        ] {
            for (deep, rules_read) in [(MAX_CONDITION_DEPTH, 1), (MAX_CONDITION_DEPTH + 1, 0)] {
                let open: String = (0..deep)
                    .map(|n| format!("@{} {{", if n % 2 == 0 { outer } else { inner }))
                    .collect();
                let page = format!("<style>{open}.a{{color:red}}{}</style>", "}".repeat(deep));
                assert_eq!(
                    rules(&page, &[]).0.rules.len(),
                    rules_read,
                    "{deep} {outer}"
                );
            }
        }
        let deep = "@media all {".repeat(10_000) + ".a{color:red}" + &"}".repeat(10_000);
        let (set, ignored) = rules(&format!("<style>{deep}</style>"), &[]);
        assert!(set.rules.is_empty());
        assert_eq!(
            ignored.list(),
            [format!(
                "@media nested more than {MAX_CONDITION_DEPTH} deep"
            )]
        );
    }

    #[test]
    fn the_default_style_sheet_reads_without_anything_ignored() {
        let rules = default_rules();
        assert!(rules.rules.len() > 50, "{}", rules.rules.len());
    }
}
