//! What one tab loads: its page, and the style sheets and pictures of that page.

use crate::first_bytes::is_picture;
use crate::kept::{KeptFile, KeptFiles};
use crate::question::{Next, Purpose, Question};
use crate::redirect;
use crate::{Answer, Failure, FileKind, Load, Refusal, Request, Rules, Text};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use web_address::{Site, WebAddress};

/// The most requests at once, in all and to one server.
const MOST_AT_ONCE: usize = 8;
const MOST_AT_ONCE_PER_SERVER: usize = 2;

// The most contents of one page, one style sheet and one picture, in bytes as they
// were sent. The page process counts them again while it unpacks them.
const MOST_PAGE: usize = 16 * MIB;
const MOST_STYLE_SHEET: usize = 4 * MIB;
const MOST_PICTURE: usize = 16 * MIB;
/// The most of all contents together, and of those of pictures.
const MOST_BYTES: usize = 64 * MIB;
const MOST_PICTURE_BYTES: usize = 56 * MIB;
/// The most requests for one page, and those for its pictures. Each redirect and each
/// repetition is one more.
const MOST_REQUESTS: usize = 1000;
const MOST_PICTURE_REQUESTS: usize = 900;
/// The most style sheets of one page.
const MOST_STYLE_SHEETS: usize = 256;

const MIB: usize = 1024 * 1024;

/// One request. None ever has the number of another in the same tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestId(u64);

/// A style sheet or picture that a page process wants. None ever has the number of
/// another in the same tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileId(u64);

/// Requests with the same one may use each other's connections, and what TLS
/// remembers of them. No two tabs ever have the same. Once there is another one, nothing of the one before may be
/// used again: the tab has moved to another site.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Connections(u64);

impl Connections {
    fn new() -> Connections {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Connections(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// Which these are, for telling another process.
    pub fn number(self) -> u64 {
        self.0
    }
}

/// What no process of ours could say, so that the one that did should end. A page process
/// wants a file before its page is there, or with any scheme but `https`; it has to change
/// `http` to that itself. One that fetches answers a request twice, or has contents of an
/// answer that it never gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Impossible;

/// What the browser has to do next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Send this request, once the wait is over.
    Ask {
        id: RequestId,
        connections: Connections,
        request: Request,
        wait: Duration,
    },
    /// End this request, whatever it is doing. What is still said about it counts for
    /// nothing.
    End(RequestId),
    /// The page is there: it needs a page process, which may want files from now on.
    Page {
        text: Text,
        /// For the browser alone. An error page of the site is a page too.
        status: u16,
        /// Where the server's `Refresh` header would forward the page to. For the browser
        /// alone, too: nobody is forwarded without asking.
        forwards_to: Option<WebAddress>,
    },
    PageContents(Vec<u8>),
    PageEnd(End),
    /// There is nothing to show.
    NoPage {
        reason: Reason,
        /// Where it was looked for last, or would have been: as it was typed, or as the
        /// server that sent us there named it. An `http` address was tried over HTTPS.
        at: WebAddress,
    },
    File(FileId, Part),
}

/// What the page process gets of a file, in this order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// Comes first of a style sheet. A picture starts with its contents.
    StyleSheet(Text),
    Contents(Vec<u8>),
    /// That was all of it.
    Whole,
    /// It could not be loaded, and what came of it already is of no use. The reason is
    /// for the browser alone.
    Missing(Reason),
}

/// Why there is no page, or a file is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Refused(Refusal),
    Failed(Failure),
    /// The style sheet or picture is larger than one may be.
    TooLarge,
    /// The page has loaded as much, or made as many requests, as one may.
    TooMuch,
}

/// How the contents of a page ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Everything was passed on.
    Whole,
    /// The page is longer than may be passed on. Its beginning was, and the rest is not
    /// fetched.
    TooLong,
    /// Something was passed on before this happened.
    Incomplete(Failure),
}

/// Decides what is asked for one tab, in which order, and what of the answers is passed
/// on. It is told what happens and says what to do; all steps have to be taken, in
/// order, after everything it is told.
#[derive(Debug)]
pub struct Loader {
    rules: Rules,
    /// The site whose connections these are.
    site: Option<Site>,
    connections: Connections,
    /// Files that pages of this site have loaded.
    kept: KeptFiles,
    requests: u64,
    files: u64,
    page: Option<PageLoad>,
    steps: VecDeque<Step>,
}

/// One page while the tab shows it, or tries to.
#[derive(Debug)]
struct PageLoad {
    load: Load,
    /// When it was asked for.
    opened: Instant,
    /// The status it was answered with; zero until then, when nobody is told.
    status: u16,
    /// Where that answer forwards it to.
    forwards_to: Option<WebAddress>,
    /// Its site, once it is there and may want files.
    site: Option<Site>,
    running: BTreeMap<RequestId, Running>,
    /// In the order in which they are asked for.
    waiting: BTreeMap<(FileKind, FileId), Question>,
    spent: Spent,
    /// Why nothing more is loaded for it.
    cut_off: Option<Failure>,
}

/// What was done for a page so far.
#[derive(Debug, Default)]
struct Spent {
    requests: usize,
    picture_requests: usize,
    /// Those that arrived, wanted or not.
    bytes: usize,
    picture_bytes: usize,
    style_sheets: usize,
}

impl PageLoad {
    fn new(load: Load, opened: Instant) -> PageLoad {
        PageLoad {
            load,
            opened,
            status: 0,
            forwards_to: None,
            site: None,
            running: BTreeMap::new(),
            waiting: BTreeMap::new(),
            spent: Spent::default(),
            cut_off: None,
        }
    }

    /// Whether one more of these may become part of the page. Each that waits needs a
    /// request at least, so one for which none would be left never has to wait. That
    /// also limits how many wait.
    fn has_room_for(&self, kind: FileKind) -> bool {
        let spent = &self.spent;
        let waiting = |kind| {
            let waiting = self.waiting.keys();
            waiting.filter(|(other, _)| *other == kind).count()
        };
        let before_it = waiting(FileKind::StyleSheet);
        let fits = match kind {
            FileKind::StyleSheet => {
                spent.style_sheets < MOST_STYLE_SHEETS && spent.requests + before_it < MOST_REQUESTS
            }
            FileKind::Picture => {
                let pictures = waiting(kind);
                spent.requests + before_it + pictures < MOST_REQUESTS
                    && spent.picture_requests + pictures < MOST_PICTURE_REQUESTS
            }
        };
        fits && spent.leaves_request_for(kind)
    }

    /// The next file to ask for, if there may be another request now.
    fn next_waiting(&mut self) -> Option<(FileKind, FileId, Question)> {
        if self.running.len() >= MOST_AT_ONCE {
            return None;
        }
        let busy = |question: &Question| {
            let running = self.running.values();
            let there = running.filter(|running| running.question.server() == question.server());
            there.count() >= MOST_AT_ONCE_PER_SERVER
        };
        let mut waiting = self.waiting.iter();
        let (&next, _) = waiting.find(|(_, question)| !busy(question))?;
        let question = self.waiting.remove(&next)?;
        Some((next.0, next.1, question))
    }

    /// Takes out what the page may not have any more because it has had too much.
    fn too_much(&mut self) -> (Vec<RequestId>, Vec<FileId>) {
        let spent = &self.spent;
        let running = self.running.extract_if(.., |_, running| {
            matches!(running.whose, Whose::File(kind, _) if !spent.leaves_bytes_for(kind))
        });
        let (requests, mut files): (Vec<_>, Vec<_>) = running
            .filter_map(|(id, running)| match running.whose {
                Whose::File(_, file) => Some((id, file)),
                Whose::Page => None,
            })
            .unzip();
        let waiting = self
            .waiting
            .extract_if(.., |(kind, _), _| !spent.leaves_request_for(*kind));
        files.extend(waiting.map(|((_, file), _)| file));
        (requests, files)
    }
}

impl Spent {
    /// So much of a page, or of a file of this kind, has arrived.
    fn received(&mut self, kind: Option<FileKind>, bytes: usize) {
        self.bytes += bytes;
        if kind == Some(FileKind::Picture) {
            self.picture_bytes += bytes;
        }
    }

    fn leaves_bytes_for(&self, kind: FileKind) -> bool {
        self.bytes <= MOST_BYTES
            && (kind == FileKind::StyleSheet || self.picture_bytes <= MOST_PICTURE_BYTES)
    }

    fn leaves_request_for(&self, kind: FileKind) -> bool {
        self.leaves_bytes_for(kind)
            && self.requests < MOST_REQUESTS
            && (kind == FileKind::StyleSheet || self.picture_requests < MOST_PICTURE_REQUESTS)
    }
}

#[derive(Debug)]
struct Running {
    whose: Whose,
    question: Question,
    /// Once there is an answer whose contents are wanted.
    arriving: Option<Arriving>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    Page,
    File(FileKind, FileId),
}

impl Whose {
    fn kind(self) -> Option<FileKind> {
        match self {
            Whose::Page => None,
            Whose::File(kind, _) => Some(kind),
        }
    }
}

#[derive(Debug)]
struct Arriving {
    /// Not said yet. It is only said together with what comes first.
    text: Option<Text>,
    received: usize,
    /// The start of a picture until there is enough to know it by. `None` once it is
    /// known, and for anything else.
    unknown: Option<Vec<u8>>,
    /// What was passed on of a file that may be kept.
    keep: Option<KeptFile>,
}

impl Loader {
    pub fn new(rules: Rules) -> Loader {
        Loader {
            rules,
            site: None,
            connections: Connections::new(),
            kept: KeptFiles::default(),
            requests: 0,
            files: 0,
            page: None,
            steps: VecDeque::new(),
        }
    }

    /// Opens a page in place of the one before, whose requests end now. `now` is what the
    /// time is, by which files of the pages before are still good enough for it. Reload
    /// uses none of them.
    pub fn open(&mut self, address: &WebAddress, load: Load, now: Instant) {
        self.leave();
        if load == Load::Reload {
            self.kept = KeptFiles::default();
        }
        match Question::new(&self.rules, address, Purpose::Page, load) {
            Ok(question) => {
                self.page = Some(PageLoad::new(load, now));
                self.ask(Whose::Page, question, Duration::ZERO);
            }
            Err(refusal) => self.steps.push_back(Step::NoPage {
                reason: Reason::Refused(refusal),
                at: address.clone(),
            }),
        }
    }

    /// Ends all requests of the page. Nothing more is loaded for it.
    pub fn leave(&mut self) {
        let unsent = self.take_back_unsent();
        self.steps.retain(|step| matches!(step, Step::End(_)));
        if let Some(page) = self.page.take() {
            let running = page.running.into_keys();
            let running = running.filter(|id| !unsent.contains(id));
            self.steps.extend(running.map(Step::End));
        }
    }

    /// Loads nothing more for the page, because the process that fetches has ended or the
    /// person stopped it. What has arrived stays; everything else fails for this reason,
    /// also what the page wants from now on.
    pub fn cut_off(&mut self, why: Failure) {
        let unsent = self.take_back_unsent();
        let Some(page) = &mut self.page else {
            return;
        };
        page.cut_off = Some(why);
        let running = std::mem::take(&mut page.running);
        let waiting = std::mem::take(&mut page.waiting);
        for (id, running) in running {
            if !unsent.contains(&id) {
                self.steps.push_back(Step::End(id));
            }
            self.failed(&running, why);
        }
        for (_, file) in waiting.into_keys() {
            self.missing(file, Reason::Failed(why));
        }
    }

    /// Takes the requests out of the steps that nobody has heard of yet, so that they do
    /// not have to end either.
    fn take_back_unsent(&mut self) -> Vec<RequestId> {
        let mut unsent = Vec::new();
        for step in &self.steps {
            if let Step::Ask { id, .. } = step {
                unsent.push(*id);
            }
        }
        self.steps.retain(|step| match step {
            Step::Ask { .. } => false,
            Step::End(id) => !unsent.contains(id),
            _ => true,
        });
        unsent
    }

    /// A page process wants this file for the page that is shown. Only for the process
    /// that shows it: what one before it still wants may not come here.
    pub fn want(&mut self, address: &WebAddress, kind: FileKind) -> Result<FileId, Impossible> {
        let page = self.page.as_mut().filter(|page| page.site.is_some());
        let page = page.ok_or(Impossible)?;
        if address.scheme() != "https" {
            return Err(Impossible);
        }
        self.files += 1;
        let file = FileId(self.files);
        let purpose = Purpose::File(kind, page.site.clone());
        if let Some(why) = page.cut_off {
            self.missing(file, Reason::Failed(why));
            return Ok(file);
        }
        match Question::new(&self.rules, address, purpose, page.load) {
            Err(refusal) => self.missing(file, Reason::Refused(refusal)),
            Ok(_) if !page.has_room_for(kind) => self.missing(file, Reason::TooMuch),
            Ok(question) => {
                page.spent.style_sheets += usize::from(kind == FileKind::StyleSheet);
                match self.kept.get(kind, question.address(), page.opened) {
                    Some(kept) => {
                        page.spent.received(Some(kind), kept.contents.len());
                        let fits = page.spent.leaves_bytes_for(kind);
                        let kept = fits.then(|| kept.clone());
                        self.pass_on_kept(file, kept);
                    }
                    None => drop(page.waiting.insert((kind, file), question)),
                }
                self.fill();
            }
        }
        Ok(file)
    }

    /// Passes on a file without a request; `None` is one the page has no room for.
    fn pass_on_kept(&mut self, file: FileId, kept: Option<KeptFile>) {
        let Some(kept) = kept else {
            return self.missing(file, Reason::TooMuch);
        };
        let text = kept.text.map(Part::StyleSheet);
        let contents = Some(kept.contents).filter(|contents| !contents.is_empty());
        let parts = [text, contents.map(Part::Contents), Some(Part::Whole)];
        let parts = parts.into_iter().flatten();
        self.steps.extend(parts.map(|part| Step::File(file, part)));
    }

    /// A request was answered, or was not. Of one that is over this may just be late.
    pub fn answered(
        &mut self,
        id: RequestId,
        answer: Result<&Answer, Failure>,
    ) -> Result<(), Impossible> {
        let Some(page) = &mut self.page else {
            return Ok(());
        };
        let Some(running) = page.running.get_mut(&id) else {
            return Ok(());
        };
        if running.arriving.is_some() {
            return Err(Impossible);
        }
        let next = match answer {
            Ok(answer) => running.question.judge(answer).map_err(Reason::Refused),
            Err(failure) => {
                let question = running.question.after(failure).map_err(Reason::Failed);
                question.map(|question| Next::Ask {
                    question: Box::new(question),
                    wait: Duration::ZERO,
                })
            }
        };
        if let Ok(Next::PassOn(text)) = next {
            if let (Whose::Page, Ok(answer)) = (running.whose, answer) {
                page.status = answer.status;
                page.forwards_to = redirect::forwards_to(running.question.address(), answer);
            }
            let keep = match (running.whose, answer) {
                (Whose::File(kind, _), Ok(answer)) => {
                    let question = &running.question;
                    KeptFile::begin(kind, question, text.clone(), answer, page.opened)
                }
                _ => None,
            };
            running.arriving = Some(Arriving {
                keep,
                unknown: text.is_none().then(Vec::new),
                text,
                received: 0,
            });
            return Ok(());
        }
        let Some(running) = page.running.remove(&id) else {
            return Ok(());
        };
        let whose = running.whose;
        if answer.is_ok() {
            // Nobody wants the contents.
            self.steps.push_back(Step::End(id));
        }
        match next {
            Ok(Next::Ask { question, wait }) => match (whose, &mut self.page) {
                (Whose::File(kind, _), Some(page)) if !page.spent.leaves_request_for(kind) => {
                    self.nothing(whose, running.question.named(), Reason::TooMuch);
                }
                // Another server may be busy already. On the same one it keeps its place.
                (Whose::File(kind, file), Some(page))
                    if question.server() != running.question.server() =>
                {
                    page.waiting.insert((kind, file), *question);
                }
                _ => self.ask(whose, *question, wait),
            },
            Ok(Next::PassOn(_)) => {}
            Err(reason) => {
                let led = answer.ok().and_then(|a| running.question.leads_to(a));
                self.nothing(
                    whose,
                    led.as_ref().unwrap_or(running.question.named()),
                    reason,
                );
            }
        }
        self.fill();
        Ok(())
    }

    /// Some of an answer's contents have arrived: a piece, `None` once that was all, or
    /// a failure.
    pub fn arrived(
        &mut self,
        id: RequestId,
        piece: Result<Option<&[u8]>, Failure>,
    ) -> Result<(), Impossible> {
        let answered = |running: &mut Running| running.arriving.is_some();
        if !self.running(id).is_none_or(answered) {
            return Err(Impossible);
        }
        match piece {
            Ok(Some(piece)) => self.piece(id, piece),
            Ok(None) => self.all_arrived(id),
            Err(failure) => self.broke_off(id, failure),
        }
        self.fill();
        Ok(())
    }

    fn piece(&mut self, id: RequestId, piece: &[u8]) {
        let Some(page) = &mut self.page else {
            return;
        };
        let Some(running) = page.running.get_mut(&id) else {
            return;
        };
        let whose = running.whose;
        let Some(arriving) = &mut running.arriving else {
            return;
        };
        let left = MOST_BYTES.saturating_sub(page.spent.bytes);
        let left = left.min(MOST_PAGE.saturating_sub(arriving.received));
        arriving.received += piece.len();
        page.spent.received(whose.kind(), piece.len());
        let (kind, file) = match whose {
            Whose::Page => {
                let text = arriving.text.take();
                self.begin(whose, text);
                return self.page_contents(id, piece, left);
            }
            Whose::File(kind, file) => (kind, file),
        };
        let most = match kind {
            FileKind::StyleSheet => MOST_STYLE_SHEET,
            FileKind::Picture => MOST_PICTURE,
        };
        if arriving.received > most {
            return self.give_up(id, file, Reason::TooLarge);
        }
        if !page.spent.leaves_bytes_for(kind) {
            // This one too, as soon as the next is chosen.
            return;
        }
        let piece = match &mut arriving.unknown {
            None => piece.to_vec(),
            Some(start) => {
                start.extend(piece);
                match is_picture(start) {
                    Some(true) => arriving.unknown.take().unwrap_or_default(),
                    Some(false) => {
                        return self.give_up(id, file, Reason::Refused(Refusal::NotPicture));
                    }
                    None => return,
                }
            }
        };
        arriving.keep.take_if(|keep| !keep.add(&piece));
        let text = arriving.text.take();
        self.begin(whose, text);
        self.steps
            .push_back(Step::File(file, Part::Contents(piece)));
    }

    fn all_arrived(&mut self, id: RequestId) {
        let Some(running) = self.arrival(id) else {
            return;
        };
        let (whose, question) = (running.whose, running.question);
        let Some(arriving) = running.arriving else {
            return;
        };
        // It ended before it could be known.
        if arriving.unknown.is_some() {
            return self.nothing(
                whose,
                question.named(),
                Reason::Refused(Refusal::NotPicture),
            );
        }
        if let Some(whole) = arriving.keep {
            self.kept.keep(whole);
        }
        self.begin(whose, arriving.text);
        self.steps.push_back(match whose {
            Whose::Page => Step::PageEnd(End::Whole),
            Whose::File(_, file) => Step::File(file, Part::Whole),
        });
    }

    fn broke_off(&mut self, id: RequestId, failure: Failure) {
        if let Some(running) = self.arrival(id) {
            self.failed(&running, failure);
        }
    }

    /// Nothing more comes of the page or file a request was for: a file is missing, and a
    /// page ends with what there is of it, or was never there.
    fn failed(&mut self, running: &Running, failure: Failure) {
        let arriving = running.arriving.as_ref();
        let some = arriving.is_some_and(|arriving| arriving.received > 0);
        if running.whose == Whose::Page && some {
            let end = End::Incomplete(failure);
            self.steps.push_back(Step::PageEnd(end));
        } else {
            let at = running.question.named();
            self.nothing(running.whose, at, Reason::Failed(failure));
        }
    }

    /// Takes out a request whose contents have ended.
    fn arrival(&mut self, id: RequestId) -> Option<Running> {
        let page = self.page.as_mut()?;
        page.running.get(&id)?.arriving.as_ref()?;
        page.running.remove(&id)
    }

    pub fn next_step(&mut self) -> Option<Step> {
        self.steps.pop_front()
    }

    fn running(&mut self, id: RequestId) -> Option<&mut Running> {
        self.page.as_mut()?.running.get_mut(&id)
    }

    fn finish(&mut self, id: RequestId) {
        if let Some(page) = &mut self.page {
            page.running.remove(&id);
        }
    }

    fn ask(&mut self, whose: Whose, question: Question, wait: Duration) {
        let Some(page) = &mut self.page else {
            return;
        };
        if whose == Whose::Page && self.site != question.address().site() {
            self.site = question.address().site();
            self.connections = Connections::new();
            self.kept = KeptFiles::default();
        }
        page.spent.requests += 1;
        if matches!(whose, Whose::File(FileKind::Picture, _)) {
            page.spent.picture_requests += 1;
        }
        self.requests += 1;
        let id = RequestId(self.requests);
        self.steps.push_back(Step::Ask {
            id,
            connections: self.connections,
            request: question.request().clone(),
            wait,
        });
        let running = Running {
            whose,
            question,
            arriving: None,
        };
        page.running.insert(id, running);
    }

    /// Asks for what waits, as far as there may be requests now.
    fn fill(&mut self) {
        while let Some(page) = &mut self.page {
            let (requests, files) = page.too_much();
            let next = page.next_waiting();
            self.steps.extend(requests.into_iter().map(Step::End));
            for file in files {
                self.missing(file, Reason::TooMuch);
            }
            let Some((kind, file, question)) = next else {
                return;
            };
            self.ask(Whose::File(kind, file), question, Duration::ZERO);
        }
    }

    /// Says what goes before the contents.
    fn begin(&mut self, whose: Whose, text: Option<Text>) {
        let Some(text) = text else {
            return;
        };
        self.steps.push_back(match whose {
            Whose::Page => {
                let Some(page) = &mut self.page else {
                    return;
                };
                page.site = text.address.site();
                Step::Page {
                    text,
                    status: page.status,
                    forwards_to: page.forwards_to.take(),
                }
            }
            Whose::File(_, file) => Step::File(file, Part::StyleSheet(text)),
        });
    }

    /// Passes a piece of the page on, but no more than what is left for it.
    fn page_contents(&mut self, id: RequestId, piece: &[u8], left: usize) {
        let fitting = piece.len().min(left);
        if fitting > 0 {
            let piece = piece[..fitting].to_vec();
            self.steps.push_back(Step::PageContents(piece));
        }
        if fitting < piece.len() {
            self.finish(id);
            self.steps.push_back(Step::End(id));
            self.steps.push_back(Step::PageEnd(End::TooLong));
        }
    }

    /// Ends the request for a file that is not wanted after all.
    fn give_up(&mut self, id: RequestId, file: FileId, reason: Reason) {
        self.finish(id);
        self.steps.push_back(Step::End(id));
        self.missing(file, reason);
    }

    fn nothing(&mut self, whose: Whose, at: &WebAddress, reason: Reason) {
        match whose {
            Whose::Page => self.steps.push_back(Step::NoPage {
                reason,
                at: at.clone(),
            }),
            Whose::File(_, file) => self.missing(file, reason),
        }
    }

    fn missing(&mut self, file: FileId, reason: Reason) {
        self.steps
            .push_back(Step::File(file, Part::Missing(reason)));
    }
}
