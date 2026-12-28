//! Loading a page piece by piece: its contents and files arrive whenever they do, and
//! the work is cut into pieces of limited time ([`Page::work`]).
//!
//! A page goes through these stages, one after the other: its contents are read into a
//! tree, the rules of its style sheets are collected, its styles computed, the headers of
//! its pictures read, its text shaped, its pictures checked for damage as far as there is
//! memory left for them, and it is laid out. Which pictures are decoded then goes by what is
//! on the screen ([`Decoded`]). A stage waits for the files it needs, so what it makes
//! depends only on what the page and its files say, never on when they arrived or how the
//! work was cut: a page ends the same however it was loaded.
//!
//! That takes until the last file is there. What a page shows before then are its drafts
//! ([`Drafts`]): the same stages, gone through beside it with what has arrived and without
//! waiting for the rest. The page itself takes nothing over from them but the pixels of
//! pictures, so they change nothing about how it ends.
//!
//! Styles can go by the size of the page area. Then what they are computed from is kept
//! ([`Kept`]), and a page whose area gets a size that makes a difference goes through the
//! stages again from its styles on, as if it loaded for that size. What it showed stays
//! until that is done.

use crate::address::Base;
use crate::bars::Bars;
use crate::dom::{self, Document};
use crate::flow::{self, FlowTree};
use crate::html::{self, Parsed, tree_builder::Copy};
use crate::image::{CheckedFor, File, Images, Missing, Seen, decoded::Decoded};
use crate::layout::beside_bars::{BesideBars, Sources};
use crate::layout::{LayoutCache, LayoutTree};
use crate::pace::{Pace, Progress};
use crate::style::sheets::{Arrived, Collector, MOST_WANTED, RuleSet, Sheets};
use crate::style::{self, Computing, Ignored, ShownPicture, Size, Styles};
use crate::{Before, Drawing, Event, Fonts, Notice, Page, Resources, Sent, SheetProblem, Viewport};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The most files one page asks for. Any others are missing without asking. The rules
/// for real sites allow fewer.
pub const MOST_FILES: usize = 4096;
/// The most pictures that only a draft of the page needed so far. Which these are can
/// depend on what arrives first, so they take nothing from what the page itself may have.
const MOST_EARLY_PICTURES: usize = 512;
/// The most pictures a page has, the first ones it shows, however many style sheets there
/// are.
const MOST_PICTURES: usize = MOST_FILES - MOST_WANTED - MOST_EARLY_PICTURES;

/// How long a page's first show waits for the style sheets named in its `<head>`.
const LONGEST_WAIT: Duration = Duration::from_secs(3);
/// How much time there is between two drafts at the least, once the page shows. It is
/// also as long as the last one took, so that they take half of the time at most.
const BETWEEN_DRAFTS: Duration = Duration::from_millis(if cfg!(fuzzing) { 0 } else { 250 });
/// How long after the site's answer the first draft may start. A page that is all there by
/// then shows only once, not first in part. Fuzzing does not wait for either.
const BEFORE_DRAFTS: Duration = Duration::from_millis(if cfg!(fuzzing) { 0 } else { 100 });
/// How long a page that is all read waits for a file before a draft shows it without. Files
/// that are nearly there are not worth one: it would only hold up the page itself.
const BEFORE_GOING_WITHOUT: Duration = Duration::from_millis(if cfg!(fuzzing) { 0 } else { 30 });
/// About the most memory a draft takes, its pictures included. The page itself is made
/// while the last one shows, and both have to fit.
const DRAFT_MEMORY: usize = 200 << 20;
/// A page that is still being read is copied for a draft, up to this many nodes,
/// its attributes counted as more of them.
const MOST_COPIED: usize = 400_000;
/// A page of more nodes, counted in the same way, needs the memory of whatever else is there.
const MANY_NODES: usize = 200_000;

/// How long the first picture of a page at a new size may wait for its styles for that size,
/// so that most pages show both at once. Larger ones show their old styles meanwhile.
const RESTYLED_AT_ONCE: Duration = Duration::from_millis(100);
/// Of a page longer than this, unpacked, the start shows as soon as the style sheets at its
/// top are there, however quickly the rest came: making all of it takes longer than a person
/// should see nothing.
const LONG_PAGE: usize = if cfg!(fuzzing) { 64 } else { 768 << 10 };
/// How many nodes that start has, which fill a screen.
const START_NODES: usize = if cfg!(fuzzing) { 8 } else { 1500 };

/// A file that a page asked for. A page numbers them from 1 on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u32);

/// What a page needs a file for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
    StyleSheet,
    Picture,
}

/// A page's request for a file. It asks for each only once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub file: FileId,
    pub kind: FileKind,
    /// Written as the URL standard says, without a fragment.
    pub address: String,
}

/// What came of a file that a page asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    StyleSheet {
        /// The one it came from in the end, which what it names is resolved against.
        address: String,
        sent: Sent,
        bytes: Vec<u8>,
    },
    Picture(Vec<u8>),
    Missing,
    /// It was asked for and did not come, whatever its name says of its kind. Only the check
    /// of the saved pages knows that: the browser never says why a file is missing.
    #[cfg(feature = "layout-tests")]
    Failed,
}

/// The files a page asked for.
#[derive(Default)]
struct Files {
    /// [`FileId`] is the place here, counted from 1.
    asked: Vec<Asked>,
    /// The places of the pictures, by their addresses.
    pictures: HashMap<String, usize>,
    /// How many of all have not come to anything yet.
    open: usize,
    /// The pictures that the page itself needs, in its order. The others were asked for by
    /// drafts.
    used: Vec<usize>,
    /// How many of those asked for only drafts needed, when they were.
    early: usize,
    /// The addresses of the pictures past [`MOST_PICTURES`] or [`MOST_FILES`].
    left_out: Vec<String>,
}

struct Asked {
    address: String,
    kind: FileKind,
    state: State,
}

enum State {
    Open,
    /// It was handed on, and is kept here if it is a picture, for the next draft.
    Here(Option<Arc<File>>),
    Missing,
}

/// What a page or draft that needs a picture gets of it.
enum Got {
    Picture(Arc<File>),
    Missing,
    /// It comes later, if at all.
    Later,
}

impl Files {
    fn ask(&mut self, address: String, kind: FileKind) -> Wanted {
        self.open += 1;
        self.asked.push(Asked {
            address: address.clone(),
            kind,
            state: State::Open,
        });
        Wanted {
            // At most `MOST_FILES`.
            file: FileId(self.asked.len() as u32),
            kind,
            address,
        }
    }

    /// Gets a picture for the page itself or a draft, and asks for it if nothing did.
    fn picture(&mut self, address: String, for_draft: bool) -> (Got, Option<Wanted>) {
        let known = self.pictures.get(&address).copied();
        // Only a page that was many sizes gets as far as the most files.
        let is_full = known.is_none() && self.asked.len() >= MOST_FILES;
        if is_full && for_draft {
            return (Got::Later, None);
        }
        if is_full || (!for_draft && self.used.len() >= MOST_PICTURES) {
            self.left_out.push(address);
            return (Got::Missing, None);
        }
        if !for_draft {
            self.used.push(known.unwrap_or(self.asked.len()));
        }
        if let Some(at) = known {
            let got = match self.asked.get(at).map(|asked| &asked.state) {
                Some(State::Here(Some(file))) => Got::Picture(Arc::clone(file)),
                Some(State::Open) => Got::Later,
                _ => Got::Missing,
            };
            return (got, None);
        }
        if for_draft {
            if self.early >= MOST_EARLY_PICTURES {
                return (Got::Later, None);
            }
            self.early += 1;
        }
        self.pictures.insert(address.clone(), self.asked.len());
        (Got::Later, Some(self.ask(address, FileKind::Picture)))
    }

    /// Gets the pictures that the page itself or a draft of it turned out to need, and
    /// asks for those that nothing asked for so far.
    fn get_for(&mut self, images: &mut Images, for_draft: bool, events: &mut VecDeque<Event>) {
        for (id, address) in images.take_wanted() {
            let (got, wanted) = self.picture(address, for_draft);
            events.extend(wanted.map(Event::Wanted));
            match got {
                Got::Picture(file) => images.deliver(id, Some(file)),
                Got::Missing => images.deliver(id, None),
                Got::Later => {}
            }
        }
    }

    /// The style sheets that were asked for, by their addresses.
    fn style_sheets(&self) -> HashMap<&str, FileId> {
        // At most `MOST_FILES`.
        let numbered = (1..).map(FileId).zip(&self.asked);
        let sheets = numbered.filter(|(_, asked)| asked.kind == FileKind::StyleSheet);
        let by_address = sheets.map(|(file, asked)| (asked.address.as_str(), file));
        by_address.collect()
    }

    /// The addresses of the pictures that are missing, in the order of the page.
    fn missing_pictures(&self) -> impl Iterator<Item = String> {
        let used = self.used.iter().filter_map(|&at| self.asked.get(at));
        let missing = used.filter(|asked| matches!(asked.state, State::Missing));
        let missing = missing.map(|asked| &asked.address);
        missing.chain(&self.left_out).cloned()
    }

    /// How many bytes the pictures take that are here, for any size of the page area.
    fn size(&self) -> usize {
        let sizes = self.asked.iter().map(|asked| match &asked.state {
            State::Here(Some(file)) => file.size(),
            _ => 0,
        });
        sizes.sum()
    }

    /// Begins to count again what the page needs, for another size of the page area.
    fn start_over(&mut self) {
        self.used.clear();
        self.left_out.clear();
    }

    /// Lets go of the pictures, once there is no further draft to need them.
    fn let_go(&mut self) {
        for asked in &mut self.asked {
            if let State::Here(file) = &mut asked.state {
                *file = None;
            }
        }
    }
}

/// How far the page or a draft of it is, with what the stage has so far.
enum Stage {
    Reading(Box<Reading>),
    Read(Box<Parsed>),
    /// A draft of a page that is still being read starts with a copy of it.
    Copying(Box<Copy>),
    /// The tree is there; what the page says of itself is not taken from it yet.
    Tree(Box<Document>),
    /// Its style sheets that were not found while it was read are not named yet.
    Links,
    Rules(Box<Collector>),
    /// The rules are there, and no style is computed yet.
    Unstyled,
    Styles(Box<Computing>),
    /// Waiting for the pictures, then reading their headers.
    Pictures,
    Flow(Box<flow::Building>),
    /// Finding out which pictures can be had.
    Checking,
    /// Laying out for this viewport, once that has started.
    Layout(Option<Box<BesideBars>>),
    /// Laid out, and what is drawn is not listed yet.
    Listing(Box<(Viewport, LayoutTree, LayoutCache, Bars)>),
    Done,
}

struct Reading {
    reader: html::Reader,
    /// What addresses are resolved against so far.
    base: Base,
    /// There was a `<base>` already.
    has_base: bool,
    /// It said where it forwards to.
    forwards: bool,
    /// The last look at it ended before all that is there was read.
    goes_on: bool,
}

/// A page being made, or a draft of it.
struct Making {
    stage: Stage,
    is_draft: bool,
    made: Made,
    /// From when they are collected until the styles are there, and longer for a page whose
    /// styles go by the page area.
    rules: Option<Box<Rules>>,
    /// The style sheets, as a draft has them.
    draft_sheets: Sheets,
    /// The pictures that are not hidden, once the styles are there.
    pictures: Vec<ShownPicture>,
}

/// What the styles of a page are computed from besides its tree.
#[derive(Default)]
struct Rules {
    set: RuleSet,
    /// How many pictures they and the page had named when they were collected.
    images: usize,
    /// What was ignored until then.
    ignored: Ignored,
}

/// What a loaded page keeps to compute its styles again for a page area of another size.
pub struct Kept {
    rules: Box<Rules>,
    files: Files,
    /// The addresses of the style sheets that are missing.
    missing: Vec<String>,
}

/// What a complete page keeps until all its pictures were tried: those that are not hidden.
#[derive(Debug)]
pub struct Untried(Vec<ShownPicture>);

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kept").finish_non_exhaustive()
    }
}

/// What there is of it so far, and in the end all that a page shows.
#[derive(Default)]
pub struct Made {
    pub document: Arc<Document>,
    pub base: Base,
    pub styles: Arc<Styles>,
    pub flow: Arc<FlowTree>,
    pub images: Images,
    pub ignored: Ignored,
    /// `None` if there was no viewport.
    pub drawing: Option<(Drawing, LayoutCache)>,
}

/// What a page shows while it loads.
struct Drafts {
    /// When the site's answer came.
    answered: Instant,
    making: Option<Box<Making>>,
    /// How long the one being made took so far.
    took: Duration,
    /// When the next may start.
    next: Instant,
    /// Something arrived since the last one started.
    is_new: bool,
    /// The first, of nothing but the page's start.
    start: Start,
}

/// The draft of the start of a page, in case that turns out to be long.
enum Start {
    /// The page has not come so far.
    ToCome,
    /// It is copied, and waits until the page is known to be long and its style sheets came.
    Copied(Box<Making>),
    /// It was made, or is not needed.
    Over,
}

/// What is left of loading a page.
pub struct Loading {
    address: String,
    page: Making,
    /// `None` for a page that shows nothing before it is complete.
    drafts: Option<Drafts>,
    sheets: Sheets,
    files: Files,
    /// More was read of it than [`LONG_PAGE`].
    is_long: bool,
    /// The addresses of the style sheets that are missing.
    missing: Vec<String>,
    /// The last title that was reported.
    title: Option<String>,
    /// Since when the stage the page is in has waited for files.
    waits_since: Option<Instant>,
    /// What the page showed before the last draft or before all of it, not dropped yet.
    before: Option<Before>,
    /// The page itself is shown, and only its end is not reported yet.
    is_shown_whole: bool,
    /// About the most memory that what shows meanwhile takes.
    shown_memory: usize,
    /// It was loaded before, and is made again for another size of the page area.
    again: Option<Again>,
    /// The page area that everything here was last looked at for.
    area: Option<Viewport>,
}

/// How a page is getting on that is made again.
#[derive(Default)]
struct Again {
    took: Duration,
    /// A picture of the page at its new size was asked for already.
    is_drawn: bool,
}

impl std::fmt::Debug for Loading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loading")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

/// What the stages of a page or a draft need besides what they made.
struct Around<'a> {
    fonts: &'a Fonts,
    viewport: Option<Viewport>,
    /// All files that anything asked for have come, or are missing.
    all_here: bool,
    /// How many bytes the files take that stay for as long as the page does.
    kept_files: usize,
    /// The pixels of what the page shows, which those of pictures being looked at join.
    decoded: &'a mut Decoded,
    /// Nobody sees the page.
    hidden: bool,
    checked_for: CheckedFor,
}

/// Decodes a page's first picture, which is often large, before the page has any boxes: there
/// is the most room for it then. Not for a page that already takes much, or that nobody sees.
fn check_early(first: &ShownPicture, made: &mut Made, around: &mut Around<'_>) {
    let takes = flow::memory_before(&made.document, made.styles.memory());
    let area = around.viewport.filter(|_| !around.hidden);
    if let Some(area) = area.filter(|_| takes < flow::MOST_MEMORY / 2)
        && let Some(style) = made.styles.of(first.node)
    {
        let sides = [&style.width, &style.height].map(|size| match size {
            Size::Px(length) => Some(length * area.scale),
            _ => None,
        });
        let images = &made.images;
        images.check_early(first.node, around.decoded, sides, area.width);
    }
}

impl Making {
    fn new(stage: Stage, is_draft: bool) -> Making {
        Making {
            stage,
            is_draft,
            made: Made::default(),
            rules: None,
            draft_sheets: Sheets::default(),
            pictures: Vec::new(),
        }
    }

    /// Whether what there is of it is right for this page area. A draft whose styles go by
    /// the area is made anew for each.
    fn is_for(&mut self, viewport: Viewport) -> bool {
        match (&mut self.stage, &self.rules) {
            (Stage::Styles(computing), Some(rules)) => computing.go_on_for(&rules.set, viewport),
            (
                Stage::Pictures
                | Stage::Flow(_)
                | Stage::Checking
                | Stage::Layout(_)
                | Stage::Listing(_)
                | Stage::Done,
                rules,
            ) => {
                let styles = &self.made.styles;
                let suit = |rules: &Rules| styles.suit(&rules.set, viewport);
                styles.are_for(viewport) || rules.as_deref().is_some_and(suit)
            }
            _ => true,
        }
    }

    /// Goes back to where the rules were just collected.
    fn start_over(&mut self) {
        if let Some(rules) = &self.rules {
            self.made = Made {
                document: Arc::clone(&self.made.document),
                base: self.made.base.clone(),
                images: self.made.images.first_again(rules.images),
                ignored: rules.ignored.clone(),
                ..Made::default()
            };
            self.pictures = Vec::new();
            self.stage = Stage::Unstyled;
        }
    }

    /// Works on `stage`, one from collecting the rules on, and gives the one it is in then.
    /// What is done is a step, not the page. `sheets` are the page's, which a draft does
    /// not use.
    fn after(
        &mut self,
        stage: Stage,
        sheets: &mut Sheets,
        around: &mut Around<'_>,
        pace: &mut Pace,
    ) -> (Stage, Progress) {
        let made = &mut self.made;
        match stage {
            Stage::Unstyled if pace.ends_before_long_step() => (stage, Progress::More),
            Stage::Unstyled => {
                let viewport = around.viewport.unwrap_or(Viewport::ASSUMED);
                let rules = &self.rules.get_or_insert_default().set;
                let computing = Box::new(Computing::new(&made.document, rules, viewport));
                (Stage::Styles(computing), Progress::Done)
            }
            Stage::Rules(mut collector) => {
                let sheets = if self.is_draft {
                    &mut self.draft_sheets
                } else {
                    sheets
                };
                let (images, ignored) = (&mut made.images, &mut made.ignored);
                let (document, base) = (&made.document, &made.base);
                match collector.collect(document, base, sheets, images, ignored, pace) {
                    Progress::Done => {
                        self.draft_sheets = Sheets::default();
                        self.rules = Some(Box::new(Rules {
                            set: collector.rules,
                            images: made.images.count(),
                            ignored: made.ignored.clone(),
                        }));
                        (Stage::Unstyled, Progress::Done)
                    }
                    progress => (Stage::Rules(collector), progress),
                }
            }
            Stage::Styles(mut computing) => {
                let sources = style::Sources {
                    document: &made.document,
                    page_rules: &self.rules.get_or_insert_default().set,
                    base: &made.base,
                    fonts: around.fonts,
                };
                match computing.compute(sources, &mut made.images, &mut made.ignored, pace) {
                    Progress::Done => {
                        let (styles, pictures) = computing.finish();
                        if self.is_draft || !styles.go_by_area() {
                            self.rules = None;
                        }
                        made.styles = Arc::new(styles);
                        self.pictures = pictures;
                        (Stage::Pictures, Progress::Done)
                    }
                    progress => (Stage::Styles(computing), progress),
                }
            }
            Stage::Pictures => {
                if self.is_draft {
                    made.images.go_without_the_rest();
                } else if !around.all_here {
                    // Those too that turned out not to count: loading ends when all came.
                    return (stage, Progress::Waiting);
                }
                loop {
                    if pace.ends_before_long_step() {
                        return (stage, Progress::More);
                    }
                    if !made.images.read_next() {
                        break;
                    }
                }
                let styles = Arc::make_mut(&mut made.styles);
                for picture in &self.pictures {
                    styles.set_picture(picture, &made.document, &made.images, false);
                }
                if !self.is_draft
                    && let [first, ..] = &self.pictures[..]
                {
                    check_early(first, made, around);
                }
                (self.start_flow(), Progress::Done)
            }
            Stage::Flow(mut building) => {
                let sources = flow::Sources {
                    document: &made.document,
                    base: &made.base,
                    styles: &made.styles,
                    fonts: around.fonts,
                    images: &made.images,
                };
                let progress = building.build(sources, pace);
                if !self.is_draft {
                    // The boxes may need the room that decoding takes.
                    let must = building.memory_left() < flow::MOST_MEMORY / 2;
                    around.decoded.take_early(must);
                }
                if progress != Progress::Done {
                    return (Stage::Flow(building), progress);
                }
                made.flow = Arc::new(building.finish());
                (Stage::Checking, Progress::Done)
            }
            Stage::Checking => {
                if pace.ends_before_long_step() {
                    return (stage, Progress::More);
                }
                // The files of the pictures that show count among those.
                let kept = around.kept_files.saturating_sub(made.images.held());
                let memory = made.flow.memory_left.saturating_sub(kept);
                // Pixels are kept only for a page that is about to be drawn.
                let area = around.viewport.filter(|_| !around.hidden);
                let width = area.map(|area| area.width);
                if made
                    .images
                    .check_next(memory, around.decoded, width, around.checked_for)
                {
                    return (stage, Progress::Done);
                }
                let lost = made.images.take_lost();
                if lost.is_empty() {
                    let left = memory.saturating_sub(made.images.held());
                    made.images.set_memory(left);
                    if !self.is_draft {
                        around.decoded.drop_early();
                    }
                    return (Stage::Layout(None), Progress::Done);
                }
                // What stands for those is not in the flow yet. This happens once: there
                // is nothing left to look at after it. The page's own text is there already,
                // so an icon and words only get what it and the pictures leave.
                let pictures = made.images.held() + made.images.working();
                let mut left = memory.saturating_sub(pictures);
                let styles = Arc::make_mut(&mut made.styles);
                for picture in self.pictures.iter().filter(|p| lost.contains(&p.node)) {
                    let element = made.document.element(picture.node);
                    let after = left.checked_sub(element.map_or(0, flow::stand_in_memory));
                    left = after.unwrap_or(left);
                    // One that only a draft has no memory for is not missing.
                    let seen = made.images.of_element(picture.node);
                    let has_no_room = matches!(seen, Seen::Missing(Missing::Space(_)));
                    let stands_empty = after.is_none() || (self.is_draft && has_no_room);
                    styles.set_picture(picture, &made.document, &made.images, stands_empty);
                }
                made.flow = Arc::default();
                (self.start_flow(), Progress::Done)
            }
            Stage::Layout(under_way) => {
                // Without a page area there is nothing to lay it out in yet.
                let Some(viewport) = around.viewport else {
                    return (Stage::Done, Progress::Done);
                };
                let under_way = under_way.filter(|under_way| under_way.viewport == viewport);
                let sources = Sources {
                    document: &made.document,
                    styles: &made.styles,
                    flow: &made.flow,
                    fonts: around.fonts,
                };
                let under_way = under_way.unwrap_or_else(|| {
                    let cache = LayoutCache::default();
                    Box::new(BesideBars::new(sources, viewport, cache))
                });
                match under_way.run(sources, pace) {
                    Ok((tree, cache, bars)) => {
                        let laid_out = Box::new((viewport, tree, cache, bars));
                        (Stage::Listing(laid_out), Progress::Done)
                    }
                    Err((under_way, progress)) => (Stage::Layout(Some(under_way)), progress),
                }
            }
            // The page area has another size by now.
            Stage::Listing(of) if around.viewport != Some(of.0) => {
                (Stage::Layout(None), Progress::Done)
            }
            Stage::Listing(_) if pace.ends_before_long_step() => (stage, Progress::More),
            Stage::Listing(of) => {
                let (_, tree, cache, bars) = *of;
                made.drawing = Some((Drawing::new(tree, bars, &made.images), cache));
                (Stage::Done, Progress::Done)
            }
            stage => (stage, Progress::Done),
        }
    }

    /// The stage in which the boxes are made.
    fn start_flow(&self) -> Stage {
        let made = &self.made;
        let building = flow::Building::new(
            &made.document,
            &made.styles,
            self.most_memory(),
            self.is_draft,
        );
        Stage::Flow(Box::new(building))
    }

    fn most_memory(&self) -> usize {
        if self.is_draft {
            DRAFT_MEMORY
        } else {
            // The rules stay beside what is made from them, if they are still here.
            let rules = self.rules.as_ref().map_or(0, |rules| rules.set.memory());
            flow::MOST_MEMORY.saturating_sub(rules)
        }
    }

    /// What is left of the memory for the page, as far as that is known.
    fn memory_left(&self) -> usize {
        match &self.stage {
            Stage::Styles(computing) => {
                let takes = flow::memory_before(&self.made.document, computing.memory());
                self.most_memory().saturating_sub(takes)
            }
            Stage::Rules(collector) => {
                let takes = flow::memory_before(&self.made.document, collector.rules.memory());
                self.most_memory().saturating_sub(takes)
            }
            Stage::Flow(building) => building.memory_left(),
            Stage::Checking | Stage::Layout(_) | Stage::Listing(_) => {
                let takes = self.made.images.takes();
                self.made.flow.memory_left.saturating_sub(takes)
            }
            Stage::Pictures => {
                let styles = self.made.styles.memory();
                let takes = flow::memory_before(&self.made.document, styles);
                self.most_memory().saturating_sub(takes)
            }
            _ => usize::MAX,
        }
    }

    /// Whether there is any text or picture of the page's own to see in it.
    fn has_something(&self) -> bool {
        self.made.drawing.is_some()
            && (self.made.images.held() > 0 || self.made.flow.has_text(&self.made.styles))
    }
}

impl Loading {
    pub fn new(address: &str, sent: &Sent) -> Loading {
        let mut reading = Reading {
            reader: html::Reader::new(sent),
            base: Base::at(address),
            has_base: false,
            forwards: false,
            goes_on: false,
        };
        reading.reader.stop_at(START_NODES);
        let mut loading = Loading::at(address, Stage::Reading(Box::new(reading)));
        let ignored = &mut loading.page.made.ignored;
        ignored.note_encoding(sent.encoding.as_deref());
        let now = Instant::now();
        loading.drafts = Some(Drafts {
            answered: now,
            making: None,
            took: Duration::ZERO,
            next: now + BEFORE_DRAFTS,
            is_new: false,
            start: Start::ToCome,
        });
        loading
    }

    /// A page that was read already.
    #[cfg(any(test, feature = "layout-tests"))]
    pub fn of(parsed: Parsed, address: &str) -> Loading {
        Loading::at(address, Stage::Read(Box::new(parsed)))
    }

    fn at(address: &str, stage: Stage) -> Loading {
        Loading {
            address: address.to_owned(),
            page: Making::new(stage, false),
            drafts: None,
            sheets: Sheets::default(),
            files: Files::default(),
            is_long: false,
            missing: Vec::new(),
            title: None,
            waits_since: None,
            before: None,
            is_shown_whole: false,
            shown_memory: DRAFT_MEMORY,
            again: None,
            area: None,
        }
    }

    /// Makes a page again that was loaded, for a page area in which its styles differ.
    fn again(page: &Page, kept: Kept) -> Loading {
        let Kept {
            rules,
            mut files,
            missing,
        } = kept;
        files.start_over();
        let mut making = Making::new(Stage::Unstyled, false);
        making.made.document = Arc::clone(&page.document);
        making.made.base = page.base.clone();
        // Those that the rules name are the first of them.
        making.made.images = page.images.first_again(rules.images);
        making.made.ignored = rules.ignored.clone();
        making.rules = Some(rules);
        let now = Instant::now();
        Loading {
            page: making,
            drafts: Some(Drafts {
                answered: now,
                making: None,
                took: Duration::ZERO,
                next: now,
                is_new: true,
                start: Start::Over,
            }),
            files,
            missing,
            shown_memory: page.takes().max(DRAFT_MEMORY),
            again: Some(Again::default()),
            ..Loading::at("", Stage::Unstyled)
        }
    }

    /// Makes a complete page again from its boxes on, some of whose pictures turned out to be
    /// damaged.
    fn without_damaged(page: &mut Page, untried: Untried) -> Loading {
        let mut making = Making::new(Stage::Checking, false);
        making.made = Made {
            document: Arc::clone(&page.document),
            base: page.base.clone(),
            styles: Arc::clone(&page.styles),
            flow: Arc::clone(&page.flow),
            images: page.images.clone(),
            ignored: page.ignored.clone(),
            drawing: None,
        };
        making.pictures = untried.0;
        let (mut files, mut missing) = (Files::default(), page.missing.clone());
        if let Some(kept) = page.kept.take() {
            making.rules = Some(kept.rules);
            (files, missing) = (kept.files, kept.missing);
        }
        Loading {
            page: making,
            files,
            missing,
            shown_memory: page.takes().max(DRAFT_MEMORY),
            // A drawing does not wait for it.
            again: Some(Again {
                is_drawn: true,
                ..Again::default()
            }),
            area: page.viewport,
            ..Loading::at("", Stage::Checking)
        }
    }

    /// Starts over with what was made for a page area of another size than it is now.
    fn follow_area(&mut self, page: &Page) {
        let Some(viewport) = page.viewport.filter(|_| !self.is_shown_whole) else {
            return;
        };
        // Whatever is begun later begins with this one.
        if self.area.replace(viewport) == Some(viewport) {
            return;
        }
        if !self.page.is_for(viewport) {
            self.page.start_over();
            self.files.start_over();
            self.arrived();
            if let Some(again) = &mut self.again {
                *again = Again::default();
            }
        }
        let making = self.drafts.as_mut().map(|drafts| &mut drafts.making);
        if let Some(making) = making
            && making.as_mut().is_some_and(|draft| !draft.is_for(viewport))
        {
            *making = None;
            self.arrived();
        }
    }

    /// Goes on as far as the pace allows and things have arrived.
    fn go_on(&mut self, page: &mut Page, pace: &mut Pace) -> Progress {
        self.follow_area(page);
        loop {
            if self.before.is_some() {
                if pace.ends_before_long_step() {
                    return Progress::More;
                }
                self.before = None;
            }
            if self.is_shown_whole {
                return Progress::Done;
            }
            if self.drafts.as_ref().is_some_and(|d| d.making.is_some()) {
                if self.work_on_draft(page, pace) == Progress::More {
                    return Progress::More;
                }
                continue;
            }
            let is_read = !matches!(self.page.stage, Stage::Reading(_));
            if self.show_start(page) || (!is_read && self.start_draft(page)) {
                continue;
            }
            match self.step(page, pace) {
                Progress::More => return Progress::More,
                Progress::Waiting => {
                    self.waits_since.get_or_insert_with(Instant::now);
                    if !self.start_draft(page) {
                        return Progress::Waiting;
                    }
                }
                Progress::Done if matches!(self.page.stage, Stage::Done) => {
                    if page.stopped {
                        page.ignored = std::mem::take(&mut self.page.made.ignored);
                        return Progress::Done;
                    }
                    let made = std::mem::take(&mut self.page.made);
                    self.before = Some(page.show_made(made, true));
                    self.is_shown_whole = true;
                }
                Progress::Done => self.waits_since = None,
            }
        }
    }

    /// Whether the page shows all of itself and not a draft.
    pub fn is_shown_whole(&self) -> bool {
        self.is_shown_whole
    }

    /// See [`Page::needs_room`].
    pub fn needs_room(&self) -> bool {
        let nodes = match &self.page.stage {
            Stage::Reading(reading) => reading.reader.weight(),
            _ => self.page.made.document.nodes.weight(),
        };
        nodes > MANY_NODES || self.page.memory_left() < flow::MOST_MEMORY - DRAFT_MEMORY
    }

    /// Works on the page itself.
    fn step(&mut self, page: &mut Page, pace: &mut Pace) -> Progress {
        let mut around = Around {
            fonts: &page.fonts,
            viewport: page.viewport,
            decoded: &mut page.decoded,
            hidden: page.hidden,
            all_here: self.files.open == 0,
            kept_files: self.page.rules.as_ref().map_or(0, |_| self.files.size()),
            checked_for: if page.is_whole {
                CheckedFor::LastPage
            } else {
                CheckedFor::Page
            },
        };
        let stage = std::mem::replace(&mut self.page.stage, Stage::Done);
        let (stage, progress) = match stage {
            Stage::Reading(reading) => self.read(reading, page, pace),
            // The walks over the whole tree are done in one go, but not all in the same.
            Stage::Read(_) | Stage::Tree(_) | Stage::Links if pace.ends_before_long_step() => {
                (stage, Progress::More)
            }
            Stage::Read(parsed) => (take_tree(*parsed, page), Progress::Done),
            Stage::Tree(mut document) => {
                open_details(&mut document);
                self.page.made.base = Base::of_page(&document, &self.address);
                self.say_title(title(&document), page);
                self.page.made.document = Arc::new(*document);
                (Stage::Links, Progress::Done)
            }
            Stage::Links => {
                let made = &self.page.made;
                self.sheets.want_all(&made.document, &made.base);
                let collector = Collector::new(&made.document);
                (Stage::Rules(Box::new(collector)), Progress::Done)
            }
            stage => self.page.after(stage, &mut self.sheets, &mut around, pace),
        };
        self.page.stage = stage;
        self.ask(page);
        match self.page.stage {
            // Drafts start with the styles from here on.
            Stage::Unstyled if progress == Progress::Done => {
                self.say_missing_sheets(page);
                let rules = self.page.rules.as_ref();
                if rules.is_some_and(|rules| rules.set.is_full()) {
                    page.too_large();
                }
                self.missing = std::mem::take(&mut self.sheets).missing();
            }
            Stage::Flow(_) | Stage::Checking => {
                if progress == Progress::Done && self.page.rules.is_none() {
                    // All files are here, so there are no more drafts, and the page is not
                    // made again.
                    self.files.let_go();
                }
                if self.page.made.flow.too_large {
                    page.too_large();
                }
            }
            // The next step says what is drawn.
            Stage::Listing(ref laid_out) if laid_out.1.is_cut => page.too_large(),
            _ => {}
        }
        // Beside the page itself and what it shows now, without its pictures.
        let left = self.page.memory_left();
        page.decoded
            .set_room(Some(left.saturating_sub(self.shown_memory)));
        if left < self.shown_memory {
            page.give_up_draft();
            if let Some(drafts) = &mut self.drafts {
                drafts.making = None;
            }
        }
        progress
    }

    fn read(
        &mut self,
        mut reading: Box<Reading>,
        page: &mut Page,
        pace: &mut Pace,
    ) -> (Stage, Progress) {
        let before = reading.reader.size();
        let progress = reading.reader.read(pace);
        if progress == Progress::Done || reading.goes_on || reading.reader.size() != before {
            self.arrived();
        }
        reading.goes_on = progress == Progress::More;
        self.is_long = reading.reader.size() > LONG_PAGE;
        let Reading {
            reader,
            base,
            has_base,
            forwards,
            ..
        } = &mut *reading;
        reader.found(|element, in_head| match element.name.as_str() {
            "base" => {
                if let Some(written) = element.attribute("href")
                    && !std::mem::replace(has_base, true)
                {
                    *base = base.with(written);
                }
            }
            "meta" if *forwards => {}
            "meta" => {
                if let Some(to) = base.forward(element, &self.address) {
                    *forwards = true;
                    page.events.push_back(Event::Forwards(to));
                }
            }
            _ => self.sheets.want_linked(element, base, in_head),
        });
        self.sheets.page_encoding = reading.reader.encoding();
        if progress != Progress::Done {
            return (Stage::Reading(reading), progress);
        }
        self.sheets.count_page(reading.reader.size());
        if reading.reader.is_damaged() {
            page.events.push_back(Event::Notice(Notice::Incomplete));
        }
        let parsed = Box::new(reading.reader.finish());
        (Stage::Read(parsed), Progress::Done)
    }

    /// Reports what is missing of the page's style sheets, once its rules are collected.
    fn say_missing_sheets(&self, page: &mut Page) {
        let asked = self.files.style_sheets();
        for (address, problem) in self.sheets.problems_at_top() {
            if let Some(&file) = asked.get(address) {
                let missing = Event::StyleSheetMissing {
                    file: Some(file),
                    problem,
                };
                page.events.push_back(missing);
            }
        }
        if self.sheets.refused_at_top {
            page.events.push_back(Event::StyleSheetMissing {
                file: None,
                problem: SheetProblem::Missing,
            });
        }
        if self.sheets.left_some_out() {
            page.files_left_out();
        }
    }

    /// Reports a title, unless that is the one reported last.
    fn say_title(&mut self, title: Option<String>, page: &mut Page) {
        if title.is_some() && title != self.title {
            page.events.extend(title.clone().map(Event::Title));
            self.title = title;
        }
    }

    /// How long until there is a draft to start, if nothing else arrives before.
    fn draft_due(&self, page: &Page) -> Option<Duration> {
        let drafts = self.drafts.as_ref()?;
        let too_long = match &self.page.stage {
            Stage::Reading(reading) => reading.reader.weight() > MOST_COPIED,
            _ => false,
        };
        let unseen = page.viewport.is_none() || (page.shown && page.hidden);
        // Three of a large page do not fit.
        let too_large = self.shown_memory > DRAFT_MEMORY;
        if !drafts.is_new || drafts.making.is_some() || too_long || unseen || too_large {
            return None;
        }
        let mut at = drafts.next;
        if let (Some(since), false) = (
            self.waits_since,
            matches!(self.page.stage, Stage::Reading(_)),
        ) {
            at = at.max(since + BEFORE_GOING_WITHOUT);
        }
        if !page.shown && self.sheets.top_waiting() {
            at = at.max(drafts.answered + LONGEST_WAIT);
        }
        Some(at.saturating_duration_since(Instant::now()))
    }

    /// Counts the time that drawing the page took: with the draft it showed, that takes
    /// half of the time at most.
    pub fn drew(&mut self, took: Duration) {
        if let Some(drafts) = &mut self.drafts {
            let so_far = std::mem::take(&mut drafts.took);
            if !so_far.is_zero() && drafts.making.is_none() {
                drafts.next = drafts.next.max(Instant::now() + so_far + took);
            }
        }
    }

    /// Starts a draft if one is due. The page itself waits for something or is still
    /// being read.
    fn start_draft(&mut self, page: &Page) -> bool {
        // This is asked before every step, so the time goes first.
        let is_time = |drafts: &Drafts| Instant::now() >= drafts.next;
        let is_time = self.drafts.as_ref().is_some_and(is_time);
        if !is_time || self.draft_due(page) != Some(Duration::ZERO) {
            return false;
        }
        let whole = &self.page;
        let stage = match &whole.stage {
            Stage::Reading(_) => Stage::Copying(Box::default()),
            Stage::Rules(_) => Stage::Rules(Box::new(Collector::new(&whole.made.document))),
            Stage::Pictures => Stage::Pictures,
            _ => return false,
        };
        let mut draft = Making::new(stage, true);
        if !matches!(whole.stage, Stage::Reading(_)) {
            draft.made.document = Arc::clone(&whole.made.document);
            draft.made.base = whole.made.base.clone();
        }
        if matches!(whole.stage, Stage::Rules(_)) {
            draft.draft_sheets = self.sheets.for_draft();
        }
        if matches!(whole.stage, Stage::Pictures) {
            draft.made.styles = Arc::clone(&whole.made.styles);
            draft.made.images = whole.made.images.clone();
            draft.pictures = whole.pictures.clone();
        }
        if let Some(drafts) = &mut self.drafts {
            drafts.making = Some(Box::new(draft));
            drafts.is_new = false;
            drafts.took = Duration::ZERO;
        }
        true
    }

    /// Copies the start of the page once that is there, and starts to make a draft of it
    /// once it is known that the page needs one. Says whether there is such a draft now.
    fn show_start(&mut self, page: &Page) -> bool {
        let Some(drafts) = &mut self.drafts else {
            return false;
        };
        if matches!(drafts.start, Start::Over) {
            return false;
        }
        let reading = match &self.page.stage {
            Stage::Reading(reading) => Some(&reading.reader),
            _ => None,
        };
        // Another draft was first, or the page itself soon is. Without a page area until now,
        // much more may have been read: that is for the other drafts, which have limits.
        let is_past = reading.is_some_and(|reader| reader.nodes() > START_NODES * 2);
        let is_copied = matches!(drafts.start, Start::Copied(_));
        if page.shown || (reading.is_none() && !self.is_long) || (is_past && !is_copied) {
            drafts.start = Start::Over;
            return false;
        }
        if page.viewport.is_none() || page.hidden {
            return false;
        }
        match &drafts.start {
            Start::ToCome => {
                let Some(reader) = reading.filter(|reader| reader.nodes() >= START_NODES) else {
                    return false;
                };
                let mut copy = Copy::default();
                // So few that it needs no breaks.
                if reader.copy(&mut copy, &mut Pace::unlimited()) != Progress::Done {
                    return false;
                }
                drafts.start = Start::Over;
                if let Some(mut document) = copy.finish() {
                    open_details(&mut document);
                    let mut draft = Box::new(Making::new(Stage::Links, true));
                    draft.made.base = Base::of_page(&document, &self.address);
                    draft.made.document = Arc::new(document);
                    self.sheets.want_all(&draft.made.document, &draft.made.base);
                    drafts.start = Start::Copied(draft);
                }
                false
            }
            Start::Copied(_) if self.is_long && !self.sheets.top_waiting() => {
                if let Start::Copied(draft) = std::mem::replace(&mut drafts.start, Start::Over) {
                    drafts.making = Some(draft);
                    drafts.took = Duration::ZERO;
                }
                true
            }
            _ => false,
        }
    }

    /// Works on the draft being made, and shows it when it is done.
    fn work_on_draft(&mut self, page: &mut Page, pace: &mut Pace) -> Progress {
        let started = Instant::now();
        let Some(mut draft) = self.drafts.as_mut().and_then(|d| d.making.take()) else {
            return Progress::Done;
        };
        // The finished page comes at once.
        let was_read = !matches!(self.page.stage, Stage::Reading(_));
        if page.shown && was_read && self.files.open == 0 {
            return Progress::Done;
        }
        let progress = self.step_draft(&mut draft, page, pace);
        let is_done = matches!(draft.stage, Stage::Done);
        let unfinished = if !is_done {
            Some(draft)
        } else {
            let is_laid_out = draft.made.drawing.is_some();
            if is_laid_out && (page.shown || draft.has_something()) {
                self.before = Some(page.show_made(draft.made, false));
                self.shown_memory = DRAFT_MEMORY;
            }
            None
        };
        if let Some(drafts) = &mut self.drafts {
            drafts.took += started.elapsed();
            drafts.making = unfinished;
            if is_done {
                let least = if page.shown {
                    BETWEEN_DRAFTS
                } else {
                    Duration::ZERO
                };
                drafts.next = Instant::now() + drafts.took.max(least);
            }
        }
        progress
    }

    /// One step of a draft. It is done without having anything to show if it turns out
    /// that the page's first show has to wait.
    fn step_draft(&mut self, draft: &mut Making, page: &mut Page, pace: &mut Pace) -> Progress {
        let stage = std::mem::replace(&mut draft.stage, Stage::Done);
        let (stage, progress) = match stage {
            Stage::Copying(mut copy) => {
                let Stage::Reading(reading) = &self.page.stage else {
                    return Progress::Done;
                };
                let progress = reading.reader.copy(&mut copy, pace);
                if progress != Progress::Done {
                    (Stage::Copying(copy), progress)
                } else {
                    let whole_title = !copy.cuts_text;
                    let Some(mut document) = copy.finish() else {
                        return Progress::Done;
                    };
                    open_details(&mut document);
                    if whole_title {
                        self.say_title(title(&document), page);
                    }
                    draft.made.base = Base::of_page(&document, &self.address);
                    draft.made.document = Arc::new(document);
                    (Stage::Links, Progress::Done)
                }
            }
            Stage::Links if pace.ends_before_long_step() => (stage, Progress::More),
            Stage::Links => {
                self.sheets.want_all(&draft.made.document, &draft.made.base);
                let drafts = self.drafts.as_mut();
                if !page.shown
                    && self.sheets.top_waiting()
                    && let Some(drafts) = drafts
                    && drafts.answered.elapsed() < LONGEST_WAIT
                {
                    drafts.is_new = true;
                    self.ask(page);
                    return Progress::Done;
                }
                draft.draft_sheets = self.sheets.for_draft();
                let collector = Collector::new(&draft.made.document);
                (Stage::Rules(Box::new(collector)), Progress::Done)
            }
            stage => {
                let mut around = Around {
                    fonts: &page.fonts,
                    viewport: page.viewport,
                    decoded: &mut page.decoded,
                    hidden: page.hidden,
                    all_here: false,
                    kept_files: 0,
                    checked_for: CheckedFor::Draft,
                };
                draft.after(stage, &mut self.sheets, &mut around, pace)
            }
        };
        draft.stage = stage;
        // Its rules or styles alone can take more than a draft may; then no box would fit.
        if matches!(draft.stage, Stage::Rules(..) | Stage::Styles(..)) && draft.memory_left() == 0 {
            draft.stage = Stage::Done;
            return Progress::Done;
        }
        self.ask(page);
        let images = &mut draft.made.images;
        self.files.get_for(images, true, &mut page.events);
        progress
    }

    /// Asks for the files that the page turned out to need.
    fn ask(&mut self, page: &mut Page) {
        for address in self.sheets.take_wanted() {
            let wanted = self.files.ask(address, FileKind::StyleSheet);
            page.events.push_back(Event::Wanted(wanted));
        }
        let images = &mut self.page.made.images;
        self.files.get_for(images, false, &mut page.events);
    }

    fn deliver(&mut self, page: &mut Page, file: FileId, delivery: Delivery) -> bool {
        let at = (file.0 as usize).checked_sub(1);
        let is_picture = |asked: &Asked| asked.kind == FileKind::Picture;
        let is_first = self.files.asked.iter().position(is_picture) == at;
        let Some(asked) = at.and_then(|at| self.files.asked.get_mut(at)) else {
            return false;
        };
        if !matches!(asked.state, State::Open) {
            return false;
        }
        // Only a picture shows why it is missing.
        #[cfg(feature = "layout-tests")]
        let delivery = match (asked.kind, delivery) {
            (FileKind::StyleSheet, Delivery::Failed) => Delivery::Missing,
            (_, delivery) => delivery,
        };
        match (asked.kind, delivery) {
            (kind, Delivery::Missing) => {
                asked.state = State::Missing;
                match kind {
                    FileKind::StyleSheet => self.sheets.deliver(&asked.address, None),
                    FileKind::Picture => self.page.made.images.deliver_at(&asked.address, None),
                }
            }
            #[cfg(feature = "layout-tests")]
            (FileKind::Picture, Delivery::Failed) => {
                asked.state = State::Missing;
                self.page.made.images.fail(&asked.address);
            }
            (
                FileKind::StyleSheet,
                Delivery::StyleSheet {
                    address,
                    sent,
                    bytes,
                },
            ) => {
                asked.state = State::Here(None);
                let arrived = Arrived {
                    address,
                    sent,
                    bytes,
                };
                self.sheets.deliver(&asked.address, Some(arrived));
            }
            (FileKind::Picture, Delivery::Picture(bytes)) => {
                let file = File::new(bytes);
                asked.state = State::Here(Some(Arc::clone(&file)));
                // Pixels are only kept for a page that is about to be drawn.
                if is_first && page.viewport.is_some() && !page.hidden {
                    Images::start_early(&file, &mut page.decoded);
                }
                let images = &mut self.page.made.images;
                images.deliver_at(&asked.address, Some(file));
            }
            (FileKind::StyleSheet, Delivery::Picture(_))
            | (FileKind::Picture, Delivery::StyleSheet { .. }) => return false,
            #[cfg(feature = "layout-tests")]
            (FileKind::StyleSheet, Delivery::Failed) => return false,
        }
        self.files.open -= 1;
        self.arrived();
        self.ask(page);
        true
    }

    /// There is something new to show.
    fn arrived(&mut self) {
        if let Some(drafts) = &mut self.drafts {
            drafts.is_new = true;
        }
    }
}

impl Page {
    /// Adds the next piece of the page's contents, of any size. After their end
    /// nothing is added any more.
    pub fn add(&mut self, contents: &[u8]) {
        if let Some(Stage::Reading(reading)) = self.loading.as_mut().map(|l| &mut l.page.stage) {
            reading.reader.add(contents);
        }
    }

    /// Says that the page's contents are all there, or that no more will come.
    pub fn end(&mut self) {
        if let Some(Stage::Reading(reading)) = self.loading.as_mut().map(|l| &mut l.page.stage) {
            reading.reader.end();
        }
    }

    /// Takes a file that the page asked for, or that it is missing. Returns false,
    /// changing nothing, for one that it did not ask for, that is there already, or that
    /// is of the other kind.
    pub fn deliver(&mut self, file: FileId, delivery: Delivery) -> bool {
        let Some(mut loading) = self.loading.take() else {
            return false;
        };
        let taken = loading.deliver(self, file, delivery);
        self.loading = Some(loading);
        taken
    }

    /// Works on loading the page for about this long, and on decoding the pictures around
    /// what was drawn last, also when it is complete: [`Event::Changed`] comes when that
    /// shows. Returns whether there is more to do right away; if not, the page is complete,
    /// or waits for something to arrive or for as long as [`Page::resumes_in`] says.
    ///
    /// A few things are done in one go and can take longer: shaping or laying out one
    /// paragraph, unpacking and decoding one style sheet, reading one style rule,
    /// decoding one picture, making the list of what is drawn, sharing out the room in
    /// one flex container or grid, and each walk over the whole tree, of which there are several
    /// between two stages. `Duration::ZERO` does the least there is to do at once.
    pub fn work(&mut self, at_most: Duration) -> bool {
        let pace = &mut Pace::within(at_most);
        self.go_on_in_box();
        // What a person sees comes first, and what they may see soon last.
        self.decode_pictures(true, pace);
        let progress = self.go_on(pace);
        if progress != Progress::More {
            self.decode_pictures(false, pace);
            if self.try_pictures(pace) {
                return true;
            }
        }
        progress == Progress::More || self.has_more_to_decode()
    }

    /// Whether there is something to do right away though the page is complete.
    fn has_more_to_decode(&self) -> bool {
        self.decoded.awaits(false) || (self.untried.is_some() && self.loading.is_none())
    }

    /// Looks for damaged pictures among those that were not tried while the page loaded, once
    /// there is nothing else to do. The page is made again without them: returns whether that
    /// was started.
    fn try_pictures(&mut self, pace: &mut Pace) -> bool {
        if self.loading.is_some() || self.decoded.awaits(false) || self.untried.is_none() {
            return false;
        }
        while self.images.has_untried() {
            if pace.ends_before_long_step() {
                return false;
            }
            self.images.try_next();
        }
        if let Some(untried) = self.untried.take()
            && self.images.has_damaged()
        {
            self.loading = Some(Box::new(Loading::without_damaged(self, untried)));
            return true;
        }
        false
    }

    /// Decodes the pictures that are still to come for what was drawn last, or only those
    /// that are on the screen.
    fn decode_pictures(&mut self, on_screen: bool, pace: &mut Pace) {
        let mut changed = false;
        while self.decoded.awaits(on_screen) && !pace.ends_before_long_step() {
            changed |= self.decoded.go_on(&self.images);
        }
        if changed && !self.events.contains(&Event::Changed) {
            self.events.push_back(Event::Changed);
        }
    }

    /// How long until there is something to do although nothing arrived: call
    /// [`Page::work`] again after that. `None` if there is nothing before then.
    pub fn resumes_in(&self) -> Option<Duration> {
        if self.has_more_to_decode() {
            return Some(Duration::ZERO);
        }
        let draft = self.loading.as_ref().and_then(|l| l.draft_due(self));
        let in_box = self.box_goes_on_at();
        let in_box = in_box.map(|at| at.saturating_duration_since(Instant::now()));
        draft.into_iter().chain(in_box).min()
    }

    /// Whether there is any text to see in what the page shows, which it does from
    /// [`Event::Ready`] on.
    pub fn has_text(&self) -> bool {
        self.flow.has_text(&self.styles)
    }

    /// Whether the page is so large that no other page should be kept in memory beside it:
    /// it takes more than drafts may. Loaded it may take twice that, as no draft of
    /// it comes any more.
    pub fn needs_room(&self) -> bool {
        match &self.loading {
            Some(loading) if !loading.is_shown_whole => loading.needs_room(),
            // What was made is the page's own by now.
            _ => {
                let pictures = self.images.held() + self.decoded.bytes();
                let left = self.flow.memory_left.saturating_sub(pictures);
                left < flow::MOST_MEMORY - 2 * DRAFT_MEMORY
            }
        }
    }

    fn go_on(&mut self, pace: &mut Pace) -> Progress {
        let Some(mut loading) = self.loading.take() else {
            return Progress::Done;
        };
        let started = Instant::now();
        let progress = loading.go_on(self, pace);
        if let Some(again) = &mut loading.again {
            again.took += started.elapsed();
        }
        if progress != Progress::Done {
            self.loading = Some(loading);
            return progress;
        }
        self.decoded.set_room(None);
        if self.stopped {
            return progress;
        }
        let Loading {
            page,
            files,
            missing,
            again,
            ..
        } = *loading;
        self.missing = missing.clone();
        self.missing.extend(files.missing_pictures());
        if !files.left_out.is_empty() {
            self.files_left_out();
        }
        match again {
            Some(again) => self.restyling_took = again.took,
            None => self.events.push_back(Event::Complete),
        }
        let has_untried = self.images.has_untried();
        self.untried = has_untried.then_some(Untried(page.pictures));
        self.kept = page.rules.map(|rules| {
            Box::new(Kept {
                rules,
                files,
                missing,
            })
        });
        // It may have another size since it was shown.
        if self.follow_area() {
            return Progress::More;
        }
        progress
    }

    /// Starts to make the page again if its styles are different in the page area it has
    /// now. Returns whether they are.
    pub(crate) fn follow_area(&mut self) -> bool {
        let (Some(viewport), None) = (self.viewport, &self.loading) else {
            return false;
        };
        let suit = |kept: &mut Box<Kept>| self.styles.suit(&kept.rules.set, viewport);
        let Some(kept) = self.kept.take_if(|kept| !suit(kept)) else {
            return false;
        };
        self.loading = Some(Box::new(Loading::again(self, *kept)));
        true
    }

    /// Goes on with the styles for a new size of the page area before the page is drawn, if
    /// they will probably be there soon.
    pub(crate) fn restyle_before_drawing(&mut self) {
        let again = self.loading.as_mut().and_then(|l| l.again.as_mut());
        let is_first = again.is_some_and(|again| !std::mem::replace(&mut again.is_drawn, true));
        if is_first && self.restyling_took <= RESTYLED_AT_ONCE {
            if self.go_on(&mut Pace::within(RESTYLED_AT_ONCE)) == Progress::More {
                // The next sizes, as of a window that is dragged, do not wait in vain too.
                self.restyling_took = Duration::MAX;
            }
            // It is about to be drawn.
            self.events.retain(|event| *event != Event::Changed);
        }
    }

    /// About how much memory what it shows takes, without the pixels of its pictures.
    fn takes(&self) -> usize {
        let boxes = flow::MOST_MEMORY.saturating_sub(self.flow.memory_left);
        boxes.saturating_add(self.images.held())
    }

    /// Loads all the rest with these files and no others.
    pub(crate) fn finish_with(&mut self, resources: Resources) {
        self.is_whole = true;
        // Nobody sees it before it is complete.
        if let Some(loading) = &mut self.loading {
            loading.drafts = None;
        }
        let mut events = Vec::new();
        loop {
            let progress = self.go_on(&mut Pace::unlimited());
            while let Some(event) = self.next_event() {
                match event {
                    Event::Wanted(wanted) => {
                        self.deliver(wanted.file, resources.delivery(&wanted));
                    }
                    Event::Ready | Event::Changed | Event::Complete => {}
                    event => events.push(event),
                }
            }
            if progress == Progress::Done {
                break;
            }
        }
        self.events = events.into();
        self.resources = self.kept.is_some().then_some(resources);
    }

    fn files_left_out(&mut self) {
        if !std::mem::replace(&mut self.said_left_out, true) {
            self.events.push_back(Event::Notice(Notice::FilesLeftOut));
        }
    }

    pub(crate) fn too_large(&mut self) {
        if !std::mem::replace(&mut self.said_too_large, true) {
            self.events.push_back(Event::Notice(Notice::TooLarge));
        }
    }
}

impl Resources {
    /// What there is of a file.
    fn delivery(&self, wanted: &Wanted) -> Delivery {
        let of_kind = match wanted.kind {
            FileKind::StyleSheet => &self.style_sheets,
            FileKind::Picture => &self.images,
        };
        let Some(file) = of_kind.iter().find(|file| file.address == wanted.address) else {
            return Delivery::Missing;
        };
        match wanted.kind {
            FileKind::StyleSheet => Delivery::StyleSheet {
                address: file.address.clone(),
                sent: Sent::default(),
                bytes: file.bytes.clone(),
            },
            FileKind::Picture => Delivery::Picture(file.bytes.clone()),
        }
    }
}

/// Opens every `<details>`, for the page's own styles too: nothing could open
/// one later.
fn open_details(document: &mut Document) {
    for (id, _) in document.in_order() {
        if document.element_name(id) == Some("details")
            && let Some(node) = document.nodes.get_mut(id)
            && let dom::NodeData::Element(details) = &mut node.data
            && details.attribute("open").is_none()
        {
            details.attributes.push(dom::Attribute {
                name: "open".to_owned(),
                value: String::new(),
                namespace: None,
            });
        }
    }
}

/// The text of the first `<title>`, with white space collapsed.
fn title(document: &Document) -> Option<String> {
    let (id, _) = document
        .in_order()
        .into_iter()
        .find(|&(id, _)| document.element_name(id) == Some("title"))?;
    let text: String = document
        .nodes
        .children(id)
        .filter_map(|child| document.text(child))
        .collect();
    let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!title.is_empty()).then_some(title)
}

/// Takes the tree of a page that was read.
fn take_tree(parsed: Parsed, page: &mut Page) -> Stage {
    if parsed.document.nodes.verify().is_err() {
        page.stopped = true;
        page.events
            .push_back(Event::Notice(Notice::BrokenStructure));
        return Stage::Done;
    }
    if parsed.too_large {
        page.too_large();
    }
    Stage::Tree(Box::new(parsed.document))
}
