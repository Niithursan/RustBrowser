//! Loading a page piece by piece: its contents and files arrive whenever they do, and
//! the work is cut into pieces of limited time ([`Page::work`]).
//!
//! A page goes through these stages, one after the other: its contents are read into a
//! tree, the rules of its style sheets are collected, its styles computed, the headers of
//! its pictures read, its text shaped, its pictures decoded as far as there is memory left
//! for them, and it is laid out. What a stage makes depends only on
//! what the page and its files say, never on when they arrived or how the work was
//! cut, so that a page ends the same however it was loaded.

use crate::address::Base;
use crate::dom::{self, Document};
use crate::flow;
use crate::html::{self, Parsed};
use crate::image::ImageId;
use crate::layout::{Layout, LayoutCache};
use crate::pace::{Pace, Progress};
use crate::style::sheets::{Arrived, Collector, MOST_WANTED, RuleSet, Sheets};
use crate::style::{self, Computing, ShownPicture};
use crate::{Event, Notice, Page, Resources, Sent, Viewport};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The most files one page asks for. Any others are missing without asking. The rules
/// for real sites allow fewer.
pub const MOST_FILES: usize = 4096;
/// Those that can be pictures, however many style sheets there are.
const MOST_PICTURES: usize = MOST_FILES - MOST_WANTED;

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
}

/// The files a page asked for.
#[derive(Default)]
struct Files {
    /// [`FileId`] is the place here, counted from 1.
    asked: Vec<Asked>,
    /// How many of them have not come to anything yet.
    open: usize,
    pictures: usize,
    /// The addresses of the pictures past [`MOST_PICTURES`].
    left_out: Vec<String>,
}

struct Asked {
    address: String,
    purpose: Purpose,
    state: State,
}

/// What a file was asked for, and where it goes.
#[derive(Clone, Copy)]
enum Purpose {
    StyleSheet,
    Picture(ImageId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    Here,
    Missing,
}

impl Files {
    /// Asks for a file. `None` for a picture if the page may not ask for more.
    fn ask(&mut self, address: String, purpose: Purpose) -> Option<Wanted> {
        if let Purpose::Picture(_) = purpose {
            if self.pictures >= MOST_PICTURES {
                self.left_out.push(address);
                return None;
            }
            self.pictures += 1;
        }
        let wanted = Wanted {
            // At most `MOST_FILES`.
            file: FileId(self.asked.len() as u32 + 1),
            kind: match purpose {
                Purpose::StyleSheet => FileKind::StyleSheet,
                Purpose::Picture(_) => FileKind::Picture,
            },
            address: address.clone(),
        };
        self.open += 1;
        self.asked.push(Asked {
            address,
            purpose,
            state: State::Open,
        });
        Some(wanted)
    }

    /// The addresses of the pictures that are missing, in the order of the page.
    fn into_missing_pictures(self) -> impl Iterator<Item = String> {
        let missing = |file: Asked| {
            let picture = matches!(file.purpose, Purpose::Picture(_));
            (picture && file.state == State::Missing).then_some(file.address)
        };
        let missing = self.asked.into_iter().filter_map(missing);
        missing.chain(self.left_out)
    }
}

/// How far the page is, with what the stage has so far.
enum Stage {
    Reading(Box<Reading>),
    Read(Box<Parsed>),
    /// The tree is there; what the page says of itself is not taken from it yet.
    Tree,
    /// Its style sheets that were not found while it was read are not named yet.
    Links,
    Rules(Box<Collector>),
    /// The rules are there, and no style is computed yet.
    Unstyled(Box<RuleSet>),
    Styles(Box<RuleSet>, Box<Computing>),
    /// Waiting for the pictures, then reading their headers.
    Pictures(Box<Computing>),
    Flow(Box<flow::Building>),
    /// Decoding the pictures.
    Decoding,
    /// Laying out for this viewport, once that has started.
    Layout(Option<Box<(Viewport, Layout)>>),
    Done,
}

struct Reading {
    reader: html::Reader,
    /// What addresses are resolved against so far.
    base: Base,
    /// There was a `<base>` already.
    has_base: bool,
}

/// What is left of loading a page.
pub struct Loading {
    address: String,
    stage: Stage,
    sheets: Sheets,
    files: Files,
    /// One Ready event, kept apart from Complete.
    ready: bool,
    /// The page answer started here, for the three-second first-show bound.
    started: Instant,
    /// The pictures that are not hidden, once the styles are there.
    pictures: Vec<ShownPicture>,
}

impl std::fmt::Debug for Loading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loading")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Loading {
    pub fn new(address: &str, sent: &Sent) -> Loading {
        let reading = Reading {
            reader: html::Reader::new(sent),
            base: Base::at(address),
            has_base: false,
        };
        Loading::at(address, Stage::Reading(Box::new(reading)))
    }

    /// A page that was read already.
    #[cfg(any(test, feature = "layout-tests"))]
    pub fn of(parsed: Parsed, address: &str) -> Loading {
        Loading::at(address, Stage::Read(Box::new(parsed)))
    }

    fn at(address: &str, stage: Stage) -> Loading {
        Loading {
            address: address.to_owned(),
            stage,
            sheets: Sheets::default(),
            files: Files::default(),
            ready: false,
            started: Instant::now(),
            pictures: Vec::new(),
        }
    }

    /// Goes on as far as the pace allows and things have arrived.
    fn go_on(&mut self, page: &mut Page, pace: &mut Pace) -> Progress {
        loop {
            let stage = std::mem::replace(&mut self.stage, Stage::Done);
            let (stage, progress) = self.step(stage, page, pace);
            self.stage = stage;
            self.ask(page);
            match progress {
                Progress::More | Progress::Waiting => return progress,
                Progress::Done if matches!(self.stage, Stage::Done) => return Progress::Done,
                Progress::Done => {}
            }
        }
    }

    /// Sends Ready once the first-show gate is open. `complete` is also a force:
    /// with no text, loading ends only at the first picture or at Complete.
    fn maybe_ready(&mut self, page: &mut Page, first_picture: bool, complete: bool) {
        if self.ready {
            return;
        }
        if matches!(
            self.stage,
            Stage::Reading(_) | Stage::Read(_) | Stage::Tree | Stage::Links
        ) {
            return;
        }
        let text = has_text(&page.document);
        let timed_out = self.started.elapsed() >= Duration::from_secs(3);
        let ready = if text {
            !self.sheets.top_waiting() || timed_out
        } else {
            first_picture || complete
        };
        if ready {
            self.ready = true;
            page.events.push_back(Event::Ready);
        }
    }

    /// Works on a stage. Returns the one to go on with; done is a stage, not the page.
    fn step(&mut self, stage: Stage, page: &mut Page, pace: &mut Pace) -> (Stage, Progress) {
        match stage {
            Stage::Reading(mut reading) => {
                let progress = reading.reader.read(pace);
                let Reading {
                    reader,
                    base,
                    has_base,
                } = &mut *reading;
                reader.found(|element| match element.attribute("href") {
                    Some(written) if element.name == "base" => {
                        if !std::mem::replace(has_base, true) {
                            *base = base.with(written);
                        }
                    }
                    _ => self.sheets.want_linked(element, base),
                });
                self.sheets.page_encoding = reading.reader.encoding();
                if progress != Progress::Done {
                    return (Stage::Reading(reading), progress);
                }
                self.sheets.count_page(reading.reader.size());
                let parsed = Box::new(reading.reader.finish());
                (Stage::Read(parsed), Progress::Done)
            }
            // The walks over the whole tree are done in one go, but not all in the same.
            Stage::Read(_) | Stage::Tree | Stage::Links | Stage::Unstyled(_)
                if pace.ends_before_long_step() =>
            {
                (stage, Progress::More)
            }
            Stage::Read(parsed) => (take_tree(*parsed, page), Progress::Done),
            Stage::Tree => {
                open_details(&mut page.document);
                page.base = Base::of_page(&page.document, &self.address);
                let title = title(&page.document);
                page.events.extend(title.map(Event::Title));
                (Stage::Links, Progress::Done)
            }
            Stage::Links => {
                self.sheets.want_all(&page.document, &page.base);
                let collector = Collector::new(&page.document);
                (Stage::Rules(Box::new(collector)), Progress::Done)
            }
            Stage::Unstyled(rules) => {
                let computing = Box::new(Computing::new(&page.document));
                (Stage::Styles(rules, computing), Progress::Done)
            }
            Stage::Rules(mut collector) => {
                let (images, ignored) = (&mut page.images, &mut page.ignored);
                let sheets = &mut self.sheets;
                let (document, base) = (&page.document, &page.base);
                match collector.collect(document, base, sheets, images, ignored, pace) {
                    Progress::Done => {
                        page.missing = std::mem::take(&mut self.sheets).into_missing();
                        (Stage::Unstyled(Box::new(collector.rules)), Progress::Done)
                    }
                    progress => (Stage::Rules(collector), progress),
                }
            }
            Stage::Styles(rules, mut computing) => {
                let sources = style::Sources {
                    document: &page.document,
                    page_rules: &rules,
                    base: &page.base,
                    fonts: &page.fonts,
                };
                match computing.compute(sources, &mut page.images, &mut page.ignored, pace) {
                    Progress::Done => (Stage::Pictures(computing), Progress::Done),
                    progress => (Stage::Styles(rules, computing), progress),
                }
            }
            Stage::Pictures(computing) => {
                // A style sheet that turned out not to count can still be on its way.
                if self.files.open > 0 {
                    return (Stage::Pictures(computing), Progress::Waiting);
                }
                loop {
                    if pace.ends_before_long_step() {
                        return (Stage::Pictures(computing), Progress::More);
                    }
                    if !page.images.read_next() {
                        break;
                    }
                }
                let (mut styles, pictures) = computing.finish();
                for picture in &pictures {
                    styles.set_picture(picture, &page.document, &page.images, false);
                }
                self.pictures = pictures;
                page.styles = Arc::new(styles);
                (start_flow(page), Progress::Done)
            }
            Stage::Flow(mut building) => {
                let sources = flow::Sources {
                    document: &page.document,
                    base: &page.base,
                    styles: &page.styles,
                    fonts: &page.fonts,
                    images: &page.images,
                };
                let progress = building.build(sources, pace);
                if progress != Progress::Done {
                    return (Stage::Flow(building), progress);
                }
                page.flow = Arc::new(building.finish());
                if page.flow.too_large {
                    page.too_large();
                }
                (Stage::Decoding, Progress::Done)
            }
            Stage::Decoding => {
                loop {
                    if pace.ends_before_long_step() {
                        return (Stage::Decoding, Progress::More);
                    }
                    if !page.images.decode_next(page.flow.memory_left) {
                        break;
                    }
                }
                let lost = page.images.take_lost();
                if lost.is_empty() {
                    return (Stage::Layout(None), Progress::Done);
                }
                // What stands for those is not in the flow yet. This happens once: there
                // is nothing left to decode after it. The page's own text is there already,
                // so an icon and words only get what it and the pictures leave.
                let mut left = page.flow.memory_left.saturating_sub(page.images.decoded());
                let styles = Arc::make_mut(&mut page.styles);
                for picture in self.pictures.iter().filter(|p| lost.contains(&p.node)) {
                    let element = page.document.element(picture.node);
                    let after = left.checked_sub(element.map_or(0, flow::stand_in_memory));
                    left = after.unwrap_or(left);
                    let stands_empty = after.is_none();
                    styles.set_picture(picture, &page.document, &page.images, stands_empty);
                }
                page.flow = Arc::default();
                (start_flow(page), Progress::Done)
            }
            Stage::Layout(under_way) => {
                // Without a page area there is nothing to lay it out in yet.
                let Some(viewport) = page.viewport else {
                    return (Stage::Done, Progress::Done);
                };
                let under_way = under_way.filter(|under_way| under_way.0 == viewport);
                let mut under_way = under_way.unwrap_or_else(|| {
                    let layout = Layout::new(
                        &page.document,
                        Arc::clone(&page.styles),
                        Arc::clone(&page.flow),
                        &page.fonts,
                        viewport.area(),
                        LayoutCache::default(),
                    );
                    Box::new((viewport, layout))
                });
                let progress = under_way.1.run(pace);
                if progress != Progress::Done {
                    return (Stage::Layout(Some(under_way)), progress);
                }
                let (tree, cache) = under_way.1.into_tree();
                page.layout_cache = cache;
                page.show(tree, viewport);
                (Stage::Done, Progress::Done)
            }
            Stage::Done => (Stage::Done, Progress::Done),
        }
    }

    /// Asks for the files that the page turned out to need.
    fn ask(&mut self, page: &mut Page) {
        for address in self.sheets.take_wanted() {
            let wanted = self.files.ask(address, Purpose::StyleSheet);
            page.events.extend(wanted.map(Event::Wanted));
        }
        for (id, address) in page.images.take_wanted() {
            match self.files.ask(address, Purpose::Picture(id)) {
                Some(wanted) => page.events.push_back(Event::Wanted(wanted)),
                None => page.images.deliver(id, None),
            }
        }
    }

    fn deliver(&mut self, page: &mut Page, file: FileId, delivery: Delivery) -> bool {
        let at = (file.0 as usize).checked_sub(1);
        let Some(asked) = at.and_then(|at| self.files.asked.get_mut(at)) else {
            return false;
        };
        if asked.state != State::Open {
            return false;
        }
        asked.state = State::Here;
        let first_picture = matches!(asked.purpose, Purpose::Picture(_))
            && matches!(delivery, Delivery::Picture(_));
        match (asked.purpose, delivery) {
            (purpose, Delivery::Missing) => {
                asked.state = State::Missing;
                match purpose {
                    Purpose::StyleSheet => {
                        self.sheets.deliver(&asked.address, None);
                    }
                    Purpose::Picture(id) => page.images.deliver(id, None),
                }
            }
            (
                Purpose::StyleSheet,
                Delivery::StyleSheet {
                    address,
                    sent,
                    bytes,
                },
            ) => {
                let arrived = Arrived {
                    address,
                    sent,
                    bytes,
                };
                self.sheets.deliver(&asked.address, Some(arrived));
            }
            (Purpose::Picture(id), Delivery::Picture(bytes)) => {
                page.images.deliver(id, Some(bytes))
            }
            (Purpose::StyleSheet, Delivery::Picture(_))
            | (Purpose::Picture(_), Delivery::StyleSheet { .. }) => {
                asked.state = State::Open;
                return false;
            }
        }
        self.files.open -= 1;
        self.ask(page);
        self.maybe_ready(page, first_picture, false);
        true
    }
}

impl Page {
    /// Adds the next piece of the page's contents, of any size. After their end
    /// nothing is added any more.
    pub fn add(&mut self, contents: &[u8]) {
        if let Some(Stage::Reading(reading)) = self.loading.as_mut().map(|l| &mut l.stage) {
            reading.reader.add(contents);
        }
    }

    /// Says that the page's contents are all there, or that no more will come.
    pub fn end(&mut self) {
        if let Some(Stage::Reading(reading)) = self.loading.as_mut().map(|l| &mut l.stage) {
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

    /// Works on loading the page for about this long. Returns whether there is more to
    /// do right away; if not, the page is complete or waits for something to arrive.
    ///
    /// A few things are done in one go and can take longer: shaping or laying out one
    /// paragraph, unpacking and decoding one style sheet, reading one style rule,
    /// decoding one picture, making the list of what is drawn, sharing out the room in
    /// one flex container, and each walk over the whole tree, of which there are several
    /// between two stages. `Duration::ZERO` does the least there is to do at once.
    pub fn work(&mut self, at_most: Duration) -> bool {
        self.go_on(&mut Pace::within(at_most)) == Progress::More
    }

    fn go_on(&mut self, pace: &mut Pace) -> Progress {
        let Some(mut loading) = self.loading.take() else {
            return Progress::Done;
        };
        let progress = loading.go_on(self, pace);
        if progress != Progress::Done {
            loading.maybe_ready(self, false, false);
            self.loading = Some(loading);
        } else if !self.stopped {
            loading.maybe_ready(self, false, true);
            self.missing.extend(loading.files.into_missing_pictures());
            self.events.push_back(Event::Complete);
        }
        progress
    }

    /// Loads all the rest with these files and no others.
    pub(crate) fn finish_with(&mut self, resources: &Resources) {
        let mut events = Vec::new();
        loop {
            let progress = self.go_on(&mut Pace::unlimited());
            while let Some(event) = self.next_event() {
                match event {
                    Event::Wanted(wanted) => {
                        self.deliver(wanted.file, resources.delivery(&wanted));
                    }
                    Event::Ready | Event::Complete => {}
                    event => events.push(event),
                }
            }
            if progress == Progress::Done {
                break;
            }
        }
        self.events = events.into();
    }

    fn too_large(&mut self) {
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

/// The stage in which the page's boxes are made.
fn start_flow(page: &Page) -> Stage {
    let building = flow::Building::new(&page.document, &page.styles);
    Stage::Flow(Box::new(building))
}

/// Takes the tree of a page that was read.
fn take_tree(parsed: Parsed, page: &mut Page) -> Stage {
    page.document = parsed.document;
    if page.document.nodes.verify().is_err() {
        page.stopped = true;
        page.events
            .push_back(Event::Notice(Notice::BrokenStructure));
        return Stage::Done;
    }
    if parsed.too_large {
        page.too_large();
    }
    Stage::Tree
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

fn has_text(document: &Document) -> bool {
    for (id, _) in document.in_order() {
        let Some(text) = document.text(id) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        let mut at = document.nodes.get(id).and_then(|node| node.parent);
        let mut hidden = false;
        while let Some(node) = at {
            if matches!(
                document.element_name(node),
                Some("title" | "style" | "script" | "template" | "head")
            ) {
                hidden = true;
                break;
            }
            at = document.nodes.get(node).and_then(|node| node.parent);
        }
        if !hidden {
            return true;
        }
    }
    false
}
