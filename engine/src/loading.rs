//! Loading a page piece by piece: its contents and files arrive whenever they do, and
//! the work is cut into pieces of limited time ([`Page::work`]).
//!
//! A page goes through these stages, one after the other: its contents are read into a
//! tree, the rules of its style sheets are collected, its styles computed, its pictures
//! decoded, its text shaped, and it is laid out. What a stage makes depends only on
//! what the page and its files say, never on when they arrived or how the work was
//! cut, so that a page ends the same however it was loaded.

use crate::address::Base;
use crate::dom::{self, Document};
use crate::flow;
use crate::html::{self, Parsed};
use crate::image::ImageId;
use crate::layout::{Layout, LayoutCache};
use crate::pace::{Pace, Progress};
use crate::style::sheets::{Collector, RuleSet, Sheets};
use crate::style::{self, Computing};
use crate::{Event, Notice, Page, Resources, Viewport};
use std::sync::Arc;
use std::time::Duration;

/// The most files one page asks for. Any others are missing without asking. The rules
/// for real sites allow fewer.
pub const MOST_FILES: usize = 4096;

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
        /// The one its server declared, as in [`Page::open`].
        encoding: Option<String>,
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
    /// The addresses of the pictures past [`MOST_FILES`].
    left_out: Vec<String>,
}

struct Asked {
    address: String,
    what: What,
    state: State,
}

#[derive(Clone, Copy)]
enum What {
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
    /// Asks for a file. `None` if the page may not ask for more.
    fn ask(&mut self, address: String, what: What) -> Option<Wanted> {
        let number = u32::try_from(self.asked.len() + 1).ok();
        let Some(number) = number.filter(|_| self.asked.len() < MOST_FILES) else {
            if let What::Picture(_) = what {
                self.left_out.push(address);
            }
            return None;
        };
        let wanted = Wanted {
            file: FileId(number),
            kind: match what {
                What::StyleSheet => FileKind::StyleSheet,
                What::Picture(_) => FileKind::Picture,
            },
            address: address.clone(),
        };
        self.open += 1;
        self.asked.push(Asked {
            address,
            what,
            state: State::Open,
        });
        Some(wanted)
    }

    /// The addresses of the pictures that are missing, in the order of the page.
    fn into_missing_pictures(self) -> impl Iterator<Item = String> {
        let missing = |file: Asked| {
            let picture = matches!(file.what, What::Picture(_));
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
    Rules(Box<Collector>),
    Styles(Box<RuleSet>, Box<Computing>),
    /// Waiting for the pictures, then decoding them.
    Pictures(Box<Computing>),
    Flow(Box<flow::Building>),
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
}

impl std::fmt::Debug for Loading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loading")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Loading {
    pub fn new(address: &str) -> Loading {
        let reading = Reading {
            reader: html::Reader::new(),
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
        }
    }

    /// Goes on as far as the pace allows and things have arrived.
    fn go_on(&mut self, page: &mut Page, pace: &mut Pace) -> Progress {
        loop {
            let stage = std::mem::replace(&mut self.stage, Stage::Done);
            let (stage, progress) = self.step(stage, page, pace);
            self.stage = stage;
            let left_out = self.ask(page);
            match progress {
                Progress::More => return Progress::More,
                // What it waits for may just have turned out to be missing.
                Progress::Waiting if !left_out => return Progress::Waiting,
                _ if matches!(self.stage, Stage::Done) => return Progress::Done,
                _ => {}
            }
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
                if progress != Progress::Done {
                    return (Stage::Reading(reading), progress);
                }
                let parsed = Box::new(reading.reader.finish());
                (Stage::Read(parsed), Progress::Done)
            }
            Stage::Read(parsed) => {
                if pace.is_over_now() {
                    return (Stage::Read(parsed), Progress::More);
                }
                (self.take_document(*parsed, page), Progress::Done)
            }
            Stage::Rules(mut collector) => {
                let (images, ignored) = (&mut page.images, &mut page.ignored);
                let sheets = &mut self.sheets;
                let (document, base) = (&page.document, &page.base);
                match collector.collect(document, base, sheets, images, ignored, pace) {
                    Progress::Done => {
                        page.missing = std::mem::take(&mut self.sheets).into_missing();
                        let computing = Box::new(Computing::new(document));
                        let rules = Box::new(collector.rules);
                        (Stage::Styles(rules, computing), Progress::Done)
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
                    if pace.is_over_now() {
                        return (Stage::Pictures(computing), Progress::More);
                    }
                    if !page.images.decode_next() {
                        break;
                    }
                }
                page.styles = Arc::new(computing.finish(&page.document, &page.images));
                let building = flow::Building::new(&page.document, &page.styles);
                (Stage::Flow(Box::new(building)), Progress::Done)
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
                (Stage::Layout(None), Progress::Done)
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

    /// Takes the tree of a page that was read.
    fn take_document(&mut self, parsed: Parsed, page: &mut Page) -> Stage {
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
        open_details(&mut page.document);
        page.base = Base::of_page(&page.document, &self.address);
        let title = title(&page.document);
        page.events.extend(title.map(Event::Title));
        self.sheets.want_all(&page.document, &page.base);
        Stage::Rules(Box::new(Collector::new(&page.document)))
    }

    /// Asks for the files that the page turned out to need. Returns whether one it may
    /// not ask for is missing now.
    fn ask(&mut self, page: &mut Page) -> bool {
        let mut left_out = false;
        for address in self.sheets.take_wanted() {
            match self.files.ask(address.clone(), What::StyleSheet) {
                Some(wanted) => page.events.push_back(Event::Wanted(wanted)),
                None => {
                    self.sheets.deliver(&address, None);
                    left_out = true;
                }
            }
        }
        for (id, address) in page.images.take_wanted() {
            match self.files.ask(address, What::Picture(id)) {
                Some(wanted) => page.events.push_back(Event::Wanted(wanted)),
                None => {
                    page.images.deliver(id, None);
                    left_out = true;
                }
            }
        }
        left_out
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
        match (asked.what, delivery) {
            (what, Delivery::Missing) => {
                asked.state = State::Missing;
                match what {
                    What::StyleSheet => self.sheets.deliver(&asked.address, None),
                    What::Picture(id) => page.images.deliver(id, None),
                }
            }
            (
                What::StyleSheet,
                Delivery::StyleSheet {
                    address,
                    encoding,
                    bytes,
                },
            ) => {
                page.note_encoding(encoding.as_deref());
                self.sheets
                    .deliver(&asked.address, Some((&address, &bytes)));
            }
            (What::Picture(id), Delivery::Picture(bytes)) => page.images.deliver(id, Some(bytes)),
            (What::StyleSheet, Delivery::Picture(_))
            | (What::Picture(_), Delivery::StyleSheet { .. }) => {
                asked.state = State::Open;
                return false;
            }
        }
        self.files.open -= 1;
        self.ask(page);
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
    /// paragraph, reading one style rule, decoding one picture, and making the list of
    /// what is drawn. `Duration::ZERO` does the least there is to do at once.
    pub fn work(&mut self, at_most: Duration) -> bool {
        self.go_on(&mut Pace::within(at_most)) == Progress::More
    }

    fn go_on(&mut self, pace: &mut Pace) -> Progress {
        let Some(mut loading) = self.loading.take() else {
            return Progress::Done;
        };
        let progress = loading.go_on(self, pace);
        if progress != Progress::Done {
            self.loading = Some(loading);
        } else if !self.stopped {
            self.missing.extend(loading.files.into_missing_pictures());
            self.events.extend([Event::Ready, Event::Complete]);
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
        let notice = Event::Notice(Notice::TooLarge);
        if !self.events.contains(&notice) {
            self.events.push_back(notice);
        }
    }

    pub(crate) fn note_encoding(&mut self, encoding: Option<&str>) {
        if let Some(encoding) = encoding
            && !["utf-8", "utf8"].contains(&&*encoding.to_ascii_lowercase())
        {
            self.ignored.note(format!("encoding {encoding}"));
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
                encoding: None,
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
