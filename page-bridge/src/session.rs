//! The browser's rules for what a page process may send, and when.
//!
//! [`Session`] knows nothing about processes or memory: it numbers the sizes
//! the browser sets and decides, for each message that passed the format's
//! checks, what the browser does with it. A message no correct page process
//! could send stops the session for good.

use crate::message::{
    FileKind, FilePart, Found, MAX_COPIED, MAX_FILES, Notice, Opens, SheetProblem, ToBrowser,
    ToPage,
};
use std::{
    cmp::Ordering,
    collections::VecDeque,
    time::{Duration, Instant},
};
use web_address::WebAddress;

/// The Windows error for a refused file open (`ERROR_ACCESS_DENIED`). A locked-down
/// process must get exactly this opening the file it must not open.
pub const ACCESS_DENIED: u32 = 5;

/// How long after a click a page may still follow a link for it: as long as a page process
/// may be busy before it counts as hung. Without an end, one that was taken over could
/// keep a click and move its tab when nobody looks.
const LONGEST_CLICK: Duration = Duration::from_secs(5);
/// How long after the person asked to copy the text may still reach the clipboard.
pub const COPY_WAIT: Duration = Duration::from_secs(2);

/// The browser's "are you still there?". It asks again only once the last one was
/// answered, so at most one is ever unanswered.
#[derive(Debug, Default)]
pub(crate) struct Questions {
    /// The number of the latest one, 0 before the first.
    latest: u32,
    unanswered: bool,
}

impl Questions {
    pub(crate) fn next(&mut self) -> u32 {
        self.latest += 1;
        self.unanswered = true;
        self.latest
    }

    pub(crate) fn waiting(&self) -> bool {
        self.unanswered
    }

    /// Whether this answers the latest one, for the first time.
    pub(crate) fn answered(&mut self, number: u32) -> bool {
        std::mem::take(&mut self.unanswered) && number == self.latest
    }
}

/// The browser's questions for the person: "what is at this point?" for a menu, "what is
/// marked?" for the clipboard. Unlike with [`Questions`] the person may ask again before the
/// last one was answered; only the answer to the latest counts.
#[derive(Debug, Default)]
struct PersonsQuestions {
    /// The numbers of the latest one asked and the latest one answered, 0 before the first.
    asked: u32,
    answered: u32,
    /// The number and time of the latest, while its answer still counts.
    awaited: Option<(u32, Instant)>,
}

impl PersonsQuestions {
    fn ask(&mut self, now: Instant) -> u32 {
        self.asked += 1;
        self.awaited = Some((self.asked, now));
        self.asked
    }

    /// Whether an answer with this number can come now. They come in order, one to each.
    fn is_next(&self, number: u32) -> bool {
        number == self.answered + 1 && number <= self.asked
    }

    fn is_awaited(&self, number: u32) -> bool {
        self.awaited.is_some_and(|(awaited, _)| awaited == number)
    }
}

/// What the person looks for in the page. At most one question about it is unanswered: what
/// they do meanwhile waits, so nothing piles up at a page that is slow to search.
#[derive(Debug, Default)]
struct FindQuestions {
    open: bool,
    /// The numbers of the latest question asked and the latest answered, 0 before the first.
    asked: u32,
    answered: u32,
    /// What waits: the latest words, and then steps to the next match or the one before.
    words: Option<String>,
    steps: VecDeque<bool>,
}

/// How many steps from match to match wait at most; more are dropped.
const MOST_STEPS: usize = 10;

impl FindQuestions {
    fn close(&mut self) -> bool {
        self.words = None;
        self.steps.clear();
        std::mem::replace(&mut self.open, false)
    }
}

/// Text on its way to the clipboard.
#[derive(Debug, Default)]
struct Copying {
    questions: PersonsQuestions,
    /// When the person asked last, until the text came or they waited too long. They may
    /// have asked without a question to a page process that does not answer.
    since: Option<Instant>,
    /// What came of the latest answer so far.
    text: String,
}

/// Why a locked-down process was stopped by its messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// It could open the file it must not open, or reported
    /// something other than a refusal: the lockdown is not confirmed.
    LockdownNotConfirmed { error: u32 },
    /// A message no correct process could send at that point.
    BadMessage(&'static str),
}

/// What the browser does with a message.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The lockdown is confirmed: the page may now be sent.
    Confirmed,
    /// The picture for the current size is ready: copy it, then give the
    /// memory back.
    Copy {
        size: u32,
        complete: bool,
        background: [u8; 3],
    },
    /// A picture for a size that has since changed, or word of a page the
    /// browser has since replaced: ignored.
    Late,
    /// A picture for the current size of a page that is neither the latest nor kept until
    /// that is ready: not shown, but its memory is given back for the next.
    GiveBack {
        size: u32,
    },
    /// The latest page is open; what follows is about it.
    Opened,
    /// The page can be shown: a picture is owed from now on, if there is a page area.
    Ready,
    /// The page has all its contents and files.
    Complete,
    /// The page was stopped or broke off, and has no text. The page process shows the page
    /// before again if it had it, and then owes a picture of it if there is a page area.
    NoText,
    /// The page process has no page any more to show until the latest is ready, or to go
    /// back to.
    BeforeGone,
    /// It gave up the page that the browser had just gone back to, so it has none at all and
    /// is of no use any more.
    PageGone,
    /// The page needs this file: [`Session::may_tell`] what comes of it.
    Wanted(Wanted),
    /// A link to this address was clicked. Only a request.
    LinkFollowed {
        address: String,
        opens: Opens,
    },
    /// The latest menu can open. Only what the page process says of it.
    MenuAt(MenuAbout),
    /// Some of the text to copy came; the rest follows.
    MoreText,
    /// All the text that is marked, or that it is too long.
    Copied(Result<String, TooLong>),
    /// What is marked, to look for it: empty unless that is a short text in one line.
    MarkedLine(String),
    /// How often the words looked for last are in the page. Only what the page process says.
    Found(Found),
    Title(String),
    Notice(Notice),
    /// The page does without this style sheet, named at its top. No file is one that the
    /// browser was not asked for.
    StyleSheetMissing {
        file: Option<FileId>,
        problem: SheetProblem,
    },
    /// The page would go to this address by itself. Only what the page process says.
    Forwards(String),
    /// The answer to the latest "are you still there?".
    StillHere,
    /// The page is scrolled this many CSS pixels to the right and down.
    Scrolled([f32; 2]),
    /// Where the place that was left with a later jump was scrolled to, which the jump with
    /// this number had led to (0: opening the page).
    ScrolledBefore {
        jump: u32,
        to: [f32; 2],
    },
    /// A pointer move or wheel turn was handled; the ones merged since may go.
    MotionHandled,
    /// End the page process.
    Stop(Fault),
}

/// What a menu is about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MenuAbout {
    /// It was opened on marked text.
    pub marked: bool,
    /// Where the link there leads, if there is one.
    pub link: Option<String>,
}

/// The marked text is longer than [`MAX_COPIED`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLong;

/// A file that a page asked for. No two files of one page process have the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId {
    page: u32,
    number: u32,
}

impl FileId {
    /// What the page process calls it.
    pub fn number(self) -> u32 {
        self.number
    }
}

/// A page's request for a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub file: FileId,
    pub kind: FileKind,
    pub address: WebAddress,
}

/// How far the latest page is, as the browser knows it.
#[derive(Debug, Default)]
struct Loading {
    /// It is one of the browser's own, which use files of the browser.
    own: bool,
    /// It was sent the end of its contents.
    ended: bool,
    /// For each file it asked for, whether it was told all that came of it.
    files: Vec<bool>,
    ready: bool,
    /// It was once. It can ask for more files later: its style sheets may name others for
    /// another size of the page area.
    complete: bool,
    /// There is no page.
    none: bool,
    /// It was told that the person stopped it before it was ready.
    stopped: bool,
    /// Its contents were damaged or ended too early: it was told so, or found out itself.
    broke_off: bool,
    /// It said where it forwards to.
    forwards: bool,
    /// Another page was opened after it, so the last files it asked for may have crossed with
    /// that and are not known here.
    was_left: bool,
}

/// The page that a page process shows until the latest is ready.
#[derive(Debug)]
struct Kept {
    /// The latest page's number when it was that.
    page: u32,
    loading: Loading,
}

impl Loading {
    /// No page, of which nothing may come.
    fn none() -> Loading {
        Loading {
            ended: true,
            complete: true,
            none: true,
            forwards: true,
            ..Loading::default()
        }
    }

    /// Whether it has everything that is coming: its contents and what became of its files.
    fn has_all(&self) -> bool {
        self.ended && self.files.iter().all(|over| *over)
    }

    /// Checks a request for a file. A correct page process numbers them one after the
    /// other and asks only for what a page may use.
    fn want(&mut self, number: u32, address: &str) -> Result<WebAddress, &'static str> {
        if self.none || self.was_left {
            return Err("a file wanted by no page, or one that was left");
        }
        if self.files.len() >= MAX_FILES {
            return Err("more files wanted than a page may");
        }
        if number as usize != self.files.len() + 1 {
            return Err("a file wanted out of order");
        }
        let impossible = "a file wanted that no page may ask for";
        let parsed = WebAddress::parse(address).map_err(|_| impossible)?;
        let may = parsed.site().is_some() || self.own && parsed.is_own();
        // It is the page process that reads what a page wrote.
        if !may || parsed.as_str() != address || address.contains('#') {
            return Err(impossible);
        }
        self.files.push(false);
        Ok(parsed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Starting,
    Running,
    Stopped,
}

#[derive(Debug)]
pub struct Session {
    phase: Phase,
    /// The number of the latest size sent, 0 before the first.
    size: u32,
    questions: Questions,
    motion: Motion,
    /// The number of the latest page sent, 0 before the first, and of the latest
    /// one the page process opened.
    page: u32,
    opened: u32,
    loading: Loading,
    /// The page before, until the browser has a picture of the latest.
    before: Option<Kept>,
    /// The latest page is one that the page process was told to go back to.
    went_back: bool,
    /// Clicks sent to the latest page that followed no link so far.
    clicks: u32,
    /// When the latest was made, unless a link was followed with it or the page was hidden
    /// since.
    fresh_click: Option<Instant>,
    /// The same of every click that opens a link behind the page, from the oldest: they
    /// leave the page where it is, so the person can go on to the next link at once.
    fresh_beside: VecDeque<Instant>,
    menus: PersonsQuestions,
    copying: Copying,
    marked_lines: PersonsQuestions,
    finding: FindQuestions,
    /// The number of the latest jump within a page, 0 before the first.
    jump: u32,
}

/// Pointer moves and wheel turns, which can come far faster than a page is
/// drawn. While one sent is unanswered, later ones merge: the moves into the
/// latest, the turns into their sum.
#[derive(Debug, Default)]
struct Motion {
    pointer: Option<(f32, f32, bool)>,
    wheel: Option<[f32; 2]>,
    unanswered: u32,
}

impl Default for Session {
    fn default() -> Self {
        Session::new()
    }
}

impl Session {
    pub fn new() -> Session {
        Session {
            phase: Phase::Starting,
            size: 0,
            questions: Questions::default(),
            motion: Motion::default(),
            page: 0,
            opened: 0,
            loading: Loading::default(),
            before: None,
            went_back: false,
            clicks: 0,
            fresh_click: None,
            fresh_beside: VecDeque::new(),
            menus: PersonsQuestions::default(),
            copying: Copying::default(),
            marked_lines: PersonsQuestions::default(),
            finding: FindQuestions::default(),
            jump: 0,
        }
    }

    /// Numbers a new page to open, which came from this address. Until the page
    /// process opens it, what it sends is about the page before. Moves and turns that
    /// still wait were meant for that page too. The page shown until now is kept until
    /// this one shows ([`Session::keeps_before`]), and nothing more comes of it.
    pub fn next_page(&mut self, address: &str) -> u32 {
        let latest = std::mem::replace(
            &mut self.loading,
            Loading {
                own: WebAddress::parse(address).is_ok_and(|address| address.is_own()),
                ..Loading::default()
            },
        );
        // One that never showed leaves the page before it in place.
        if latest.ready && self.before.is_none() {
            self.before = Some(Kept {
                page: self.page,
                loading: Loading {
                    ended: true,
                    complete: true,
                    was_left: true,
                    ..latest
                },
            });
        }
        self.went_back = false;
        self.number_page()
    }

    fn number_page(&mut self) -> u32 {
        self.page += 1;
        self.clicks = 0;
        self.fresh_click = None;
        self.fresh_beside.clear();
        self.menus.awaited = None;
        self.marked_lines.awaited = None;
        self.finding.close();
        self.forget_copy();
        self.motion.pointer = None;
        self.motion.wheel = None;
        self.page
    }

    /// The page before is the latest again, whatever became of the one that was, and gets
    /// this number. `None` if there is none.
    pub fn go_back(&mut self) -> Option<u32> {
        self.loading = self.before.take()?.loading;
        self.went_back = true;
        Some(self.number_page())
    }

    /// Numbers a jump to another part of the latest page. What the page process said of
    /// its scroll position before it heard of this is about the place that was left.
    pub fn next_jump(&mut self) -> u32 {
        self.forget_menu();
        self.jump += 1;
        self.jump
    }

    /// The number of the latest jump, 0 before the first.
    pub fn jump(&self) -> u32 {
        self.jump
    }

    /// The latest page is shown, so none before it is kept. Whether there was one.
    pub fn drop_before(&mut self) -> bool {
        self.before.take().is_some()
    }

    /// Whether the page process keeps a page to show until the latest does.
    pub fn keeps_before(&self) -> bool {
        self.before.is_some()
    }

    /// The person stopped the latest page. Whether it is told so: only before it is ready,
    /// and once.
    pub fn stop_page(&mut self) -> bool {
        let counts = self.page > 0 && !self.loading.ready;
        counts && !std::mem::replace(&mut self.loading.stopped, true)
    }

    /// The files of the latest page that it was not told the end of.
    pub fn open_files(&self) -> Vec<FileId> {
        let files = (1..).zip(&self.loading.files);
        let open = files.filter(|(_, over)| !**over);
        let id = |(number, _)| FileId {
            page: self.page,
            number,
        };
        open.map(id).collect()
    }

    /// Whether there is a page whose contents have not ended.
    pub fn takes_contents(&self) -> bool {
        self.page > 0 && !self.loading.ended
    }

    /// The latest page is sent the end of its contents. Returns false if it was already,
    /// or if there is none.
    pub fn end(&mut self) -> bool {
        let takes = self.takes_contents();
        self.loading.ended = true;
        takes
    }

    /// The contents of the latest page end too early. Whether it is told so: only before their
    /// end, and once.
    pub fn break_off(&mut self) -> bool {
        self.takes_contents() && !std::mem::replace(&mut self.loading.broke_off, true)
    }

    /// Whether the page process may be told this of a file: only of one that the latest
    /// page asked for, and nothing after its end.
    pub fn may_tell(&mut self, file: FileId, part: &FilePart) -> bool {
        let known = file.page == self.page;
        let at = (file.number as usize).checked_sub(1).filter(|_| known);
        let Some(over) = at.and_then(|at| self.loading.files.get_mut(at)) else {
            return false;
        };
        let ends = matches!(part, FilePart::Whole | FilePart::Missing);
        !std::mem::replace(over, *over || ends)
    }

    /// Whether the latest page can be shown, so that it owes a picture.
    pub fn ready(&self) -> bool {
        self.loading.ready
    }

    /// The pointer's button came up over the page, which may follow one link.
    pub fn clicked(&mut self, now: Instant) {
        self.clicks = self.clicks.saturating_add(1);
        self.fresh_click = Some(now);
    }

    /// Whether a link followed now can come from a click just made, which is good for one.
    /// If not it leads nowhere, but the page process may only have been slow.
    pub fn take_click(&mut self, now: Instant) -> bool {
        self.fresh_click
            .take()
            .is_some_and(|at| now.saturating_duration_since(at) <= LONGEST_CLICK)
    }

    /// As [`Session::clicked`], with a click that opens a link behind the page.
    pub fn clicked_beside(&mut self, now: Instant) {
        self.clicks = self.clicks.saturating_add(1);
        self.drop_old_clicks(now);
        self.fresh_beside.push_back(now);
    }

    /// As [`Session::take_click`], for a link that opens behind the page. Each click is
    /// good for one.
    pub fn take_click_beside(&mut self, now: Instant) -> bool {
        self.drop_old_clicks(now);
        self.fresh_beside.pop_front().is_some()
    }

    fn drop_old_clicks(&mut self, now: Instant) {
        self.fresh_beside
            .retain(|at| now.saturating_duration_since(*at) <= LONGEST_CLICK);
    }

    /// The browser did not look for this long, in which a link may have waited for it.
    pub fn not_looked(&mut self, time: Duration, now: Instant) {
        let menu = self.menus.awaited.as_mut().map(|(_, at)| at);
        let waiting = [self.fresh_click.as_mut(), menu, self.copying.since.as_mut()];
        for at in waiting.into_iter().flatten().chain(&mut self.fresh_beside) {
            // What was asked only now did not wait.
            *at = (*at + time).min(now);
        }
    }

    /// The page is hidden: nobody clicks there any more.
    pub fn hidden(&mut self) {
        self.fresh_click = None;
        self.fresh_beside.clear();
        self.forget_menu();
        self.marked_lines.awaited = None;
        self.forget_copy();
    }

    /// Numbers a new question for what is marked, to look for it.
    pub fn ask_marked_line(&mut self, now: Instant) -> u32 {
        self.marked_lines.ask(now)
    }

    /// The person looks for these words now: [`Session::find_due`] says when to ask.
    pub fn find(&mut self, words: String) {
        self.finding.open = true;
        self.finding.steps.clear();
        self.finding.words = Some(words);
    }

    /// The person wants the next match, or the one before.
    pub fn find_next(&mut self, forward: bool) {
        if self.finding.open && self.finding.steps.len() < MOST_STEPS {
            self.finding.steps.push_back(forward);
        }
    }

    /// The question to ask now, if one waits and all before it are answered.
    pub fn find_due(&mut self) -> Option<ToPage> {
        let finding = &mut self.finding;
        if finding.answered < finding.asked {
            return None;
        }
        let number = finding.asked + 1;
        let question = match finding.words.take() {
            Some(words) => ToPage::Find { number, words },
            None => ToPage::FindNext {
                number,
                forward: finding.steps.pop_front()?,
            },
        };
        finding.asked = number;
        Some(question)
    }

    /// The person looks for nothing any more. Whether they did.
    pub fn close_find(&mut self) -> bool {
        self.finding.close()
    }

    /// Numbers a new question what a menu is about; only the latest one opens a menu.
    pub fn ask_menu(&mut self, now: Instant) -> u32 {
        self.menus.ask(now)
    }

    /// The person did something else: no menu opens for an answer that still comes.
    pub fn forget_menu(&mut self) {
        self.menus.awaited = None;
    }

    /// Whether the answer that came now still opens a menu: as with a link, not when the
    /// person asked too long ago.
    pub fn take_menu(&mut self, now: Instant) -> bool {
        let awaited = self.menus.awaited.take();
        awaited.is_some_and(|(_, at)| now.saturating_duration_since(at) <= LONGEST_CLICK)
    }

    /// Numbers a new question for the marked text; only the answer to the latest one counts.
    pub fn ask_copy(&mut self, now: Instant) -> u32 {
        self.forget_menu();
        self.await_copy(now);
        self.copying.questions.ask(now)
    }

    /// The person asked to copy, but the page process is not asked, as it does not answer.
    /// Answers to what it was asked before are late.
    pub fn await_copy(&mut self, now: Instant) {
        self.forget_copy();
        self.copying.since = Some(now);
    }

    /// No text that still comes reaches the clipboard.
    fn forget_copy(&mut self) {
        self.copying.questions.awaited = None;
        self.copying.since = None;
        self.copying.text = String::new();
    }

    /// Whether the answer that came now still counts.
    pub fn take_copy(&mut self, now: Instant) -> bool {
        let left = self.copy_wait(now);
        self.forget_copy();
        left.is_some_and(|left| !left.is_zero())
    }

    /// How much longer the answer still counts, if one is awaited.
    pub fn copy_wait(&self, now: Instant) -> Option<Duration> {
        let since = self.copying.since?;
        Some(COPY_WAIT.saturating_sub(now.saturating_duration_since(since)))
    }

    /// Whether the person has waited too long for the text by now. Said once; whatever still
    /// comes is late.
    pub fn copy_is_over(&mut self, now: Instant) -> bool {
        let is_over = self.copy_wait(now) == Some(Duration::ZERO);
        if is_over {
            self.forget_copy();
        }
        is_over
    }

    /// Whether a message about the marked text is about the latest question, or late. It is
    /// neither if none like it can come now.
    fn is_copy_awaited(&self, number: u32) -> Result<bool, Fault> {
        let questions = &self.copying.questions;
        if !questions.is_next(number) {
            return Err(Fault::BadMessage("text to copy that was not asked for"));
        }
        Ok(questions.is_awaited(number) && self.opened == self.page)
    }

    /// The pointer moved to this point, with its main button `held` down or not.
    pub fn pointer_moved(&mut self, x: f32, y: f32, held: bool) {
        self.motion.pointer = Some((x, y, held));
    }

    /// The wheel turned, asking to go `x` CSS pixels to the right and `y` down the page.
    pub fn wheel(&mut self, x: f32, y: f32) {
        let sum = self.motion.wheel.get_or_insert_default();
        sum[0] += x;
        sum[1] += y;
    }

    /// The merged pointer move and wheel turn to send now: none while the last
    /// ones are unanswered.
    pub fn motion_due(&mut self) -> Vec<ToPage> {
        if self.motion.unanswered > 0 {
            return Vec::new();
        }
        self.motion_now()
    }

    /// The same without waiting for an answer: a key must not overtake them.
    pub fn motion_now(&mut self) -> Vec<ToPage> {
        let pointer = self.motion.pointer.take();
        let wheel = self.motion.wheel.take();
        let due: Vec<ToPage> = pointer
            .map(|(x, y, held)| ToPage::PointerMoved { x, y, held })
            .into_iter()
            .chain(wheel.map(|[x, y]| ToPage::Wheel { x, y }))
            .collect();
        self.motion.unanswered += due.len() as u32;
        due
    }

    /// Numbers a new size of the page area.
    pub fn next_size(&mut self) -> u32 {
        self.size += 1;
        self.size
    }

    /// Numbers a new "are you still there?", once the last one was answered.
    pub fn next_ping(&mut self) -> u32 {
        self.questions.next()
    }

    /// Whether the latest "are you still there?" is still unanswered.
    pub fn waiting_for_answer(&self) -> bool {
        self.questions.waiting()
    }

    /// The number of the latest size, if one was set.
    pub fn size(&self) -> Option<u32> {
        (self.size > 0).then_some(self.size)
    }

    pub fn confirmed(&self) -> bool {
        self.phase == Phase::Running
    }

    pub fn stopped(&self) -> bool {
        self.phase == Phase::Stopped
    }

    pub fn receive(&mut self, message: ToBrowser) -> Outcome {
        let outcome = self.decide(message);
        if let Outcome::Stop(_) = outcome {
            self.phase = Phase::Stopped;
        }
        outcome
    }

    fn decide(&mut self, message: ToBrowser) -> Outcome {
        match (self.phase, message) {
            (Phase::Stopped, _) => Outcome::Stop(Fault::BadMessage("after the page was stopped")),
            (Phase::Starting, ToBrowser::Started { refused }) => {
                if refused == ACCESS_DENIED {
                    self.phase = Phase::Running;
                    Outcome::Confirmed
                } else {
                    Outcome::Stop(Fault::LockdownNotConfirmed { error: refused })
                }
            }
            (Phase::Starting, _) => Outcome::Stop(Fault::BadMessage("before it started")),
            (Phase::Running, ToBrowser::Started { .. }) => {
                Outcome::Stop(Fault::BadMessage("started twice"))
            }
            (
                Phase::Running,
                ToBrowser::Picture {
                    size,
                    complete,
                    background,
                },
            ) => {
                // Until the latest page is ready, pictures are of the page before.
                let before = self.before.as_ref().map(|before| before.page);
                let is_latest = self.opened == self.page;
                if size == 0 || size > self.size {
                    Outcome::Stop(Fault::BadMessage("a picture for a size never set"))
                } else if is_latest && !self.loading.ready && before.is_none() {
                    Outcome::Stop(Fault::BadMessage("a picture of a page that is not ready"))
                } else if size < self.size {
                    Outcome::Late
                } else if !is_latest && before != Some(self.opened) {
                    Outcome::GiveBack { size }
                } else {
                    Outcome::Copy {
                        size,
                        complete,
                        background,
                    }
                }
            }
            (Phase::Running, ToBrowser::PageOpened { number }) => {
                if number != self.opened + 1 || number > self.page {
                    return Outcome::Stop(Fault::BadMessage("a page never sent was opened"));
                }
                self.opened = number;
                Outcome::Opened
            }
            (Phase::Running, ToBrowser::BeforeGone) => {
                let was_kept = self.drop_before();
                if !was_kept {
                    // It may not have known yet that it has to go back.
                    if !self.went_back || self.opened == self.page {
                        return Outcome::Stop(Fault::BadMessage("no page before to give up"));
                    }
                    return Outcome::PageGone;
                }
                Outcome::BeforeGone
            }
            (Phase::Running, ToBrowser::MarkedLine { number, text }) => {
                if !self.marked_lines.is_next(number) {
                    let what = "a marked line never asked for";
                    return Outcome::Stop(Fault::BadMessage(what));
                }
                self.marked_lines.answered = number;
                if self.opened != self.page || !self.marked_lines.is_awaited(number) {
                    return Outcome::Late;
                }
                self.marked_lines.awaited = None;
                Outcome::MarkedLine(text)
            }
            (Phase::Running, ToBrowser::Found { number, found }) => {
                let finding = &mut self.finding;
                if number == 0 || !(finding.answered..=finding.asked).contains(&number) {
                    let what = "a number of matches never asked for";
                    return Outcome::Stop(Fault::BadMessage(what));
                }
                finding.answered = number;
                let counts = finding.open && number == finding.asked && finding.words.is_none();
                if self.opened != self.page || !counts {
                    return Outcome::Late;
                }
                Outcome::Found(found)
            }
            (
                Phase::Running,
                ToBrowser::MenuAt {
                    number,
                    marked,
                    link,
                },
            ) => {
                if !self.menus.is_next(number) {
                    let what = "an answer about a menu never asked for";
                    return Outcome::Stop(Fault::BadMessage(what));
                }
                self.menus.answered = number;
                if self.opened != self.page {
                    return Outcome::Late;
                }
                if (link.is_some() || marked) && !self.loading.ready {
                    let what = "a menu about something of a page that is not ready";
                    return Outcome::Stop(Fault::BadMessage(what));
                }
                if !self.menus.is_awaited(number) {
                    return Outcome::Late;
                }
                Outcome::MenuAt(MenuAbout { marked, link })
            }
            (Phase::Running, ToBrowser::CopiedText { number, text }) => {
                match self.is_copy_awaited(number) {
                    Err(fault) => Outcome::Stop(fault),
                    Ok(false) => Outcome::Late,
                    Ok(true) if !self.loading.ready => Outcome::Stop(Fault::BadMessage(
                        "text to copy of a page that is not ready",
                    )),
                    Ok(true) if self.copying.text.len() + text.len() > MAX_COPIED => {
                        Outcome::Stop(Fault::BadMessage("more text to copy than there may be"))
                    }
                    Ok(true) => {
                        self.copying.text += &text;
                        Outcome::MoreText
                    }
                }
            }
            (Phase::Running, ToBrowser::CopyEnd { number, whole }) => {
                let is_awaited = match self.is_copy_awaited(number) {
                    Err(fault) => return Outcome::Stop(fault),
                    Ok(is_awaited) => is_awaited,
                };
                self.copying.questions.answered = number;
                let text = std::mem::take(&mut self.copying.text);
                if !is_awaited {
                    return Outcome::Late;
                }
                Outcome::Copied(whole.then_some(text).ok_or(TooLong))
            }
            (
                Phase::Running,
                ToBrowser::Title(_)
                | ToBrowser::Notice(_)
                | ToBrowser::Scrolled { .. }
                | ToBrowser::LinkFollowed { .. }
                | ToBrowser::Wanted { .. }
                | ToBrowser::Ready
                | ToBrowser::Complete
                | ToBrowser::NoText
                | ToBrowser::StyleSheetMissing { .. }
                | ToBrowser::Forwards { .. },
            ) if self.opened != self.page => Outcome::Late,
            (
                Phase::Running,
                ToBrowser::Wanted { .. }
                | ToBrowser::Ready
                | ToBrowser::Complete
                | ToBrowser::NoText
                | ToBrowser::StyleSheetMissing { .. }
                | ToBrowser::Forwards { .. },
            ) if self.page == 0 => Outcome::Stop(Fault::BadMessage("about a page before any")),
            (
                Phase::Running,
                ToBrowser::Wanted {
                    number,
                    kind,
                    address,
                },
            ) => match self.loading.want(number, &address) {
                Ok(address) => Outcome::Wanted(Wanted {
                    file: FileId {
                        page: self.page,
                        number,
                    },
                    kind,
                    address,
                }),
                Err(what) => Outcome::Stop(Fault::BadMessage(what)),
            },
            (Phase::Running, ToBrowser::Ready) => {
                if std::mem::replace(&mut self.loading.ready, true) {
                    return Outcome::Stop(Fault::BadMessage("a page ready twice"));
                }
                Outcome::Ready
            }
            (Phase::Running, ToBrowser::Complete) => {
                let all_there = self.loading.ready && self.loading.has_all();
                if std::mem::replace(&mut self.loading.complete, true) || !all_there {
                    return Outcome::Stop(Fault::BadMessage("a page complete too early or twice"));
                }
                Outcome::Complete
            }
            (Phase::Running, ToBrowser::NoText) => {
                let latest = &self.loading;
                let may = latest.stopped || latest.broke_off;
                if !may || latest.ready || !latest.has_all() {
                    return Outcome::Stop(Fault::BadMessage(
                        "a page gone that was neither stopped nor broke off, or too early",
                    ));
                }
                let before = self.before.take().map(|before| before.loading);
                self.loading = before.unwrap_or_else(Loading::none);
                Outcome::NoText
            }
            (Phase::Running, ToBrowser::LinkFollowed { .. }) if !self.loading.ready => {
                Outcome::Stop(Fault::BadMessage("a link of a page that is not ready"))
            }
            (Phase::Running, ToBrowser::LinkFollowed { address, opens }) => {
                match self.clicks.checked_sub(1) {
                    Some(left) => {
                        self.clicks = left;
                        Outcome::LinkFollowed { address, opens }
                    }
                    None => Outcome::Stop(Fault::BadMessage("a link followed without a click")),
                }
            }
            (Phase::Running, ToBrowser::Title(title)) => Outcome::Title(title),
            (Phase::Running, ToBrowser::Notice(notice)) => {
                self.loading.broke_off |= notice == Notice::Incomplete;
                Outcome::Notice(notice)
            }
            (Phase::Running, ToBrowser::Forwards { address }) => {
                // It is found while the page is read, which one that was left still may be.
                let again = std::mem::replace(&mut self.loading.forwards, true);
                if again || self.loading.complete && !self.loading.was_left {
                    let what = "a page forwarding twice, or once it is complete";
                    return Outcome::Stop(Fault::BadMessage(what));
                }
                Outcome::Forwards(address)
            }
            (Phase::Running, ToBrowser::StyleSheetMissing { number, problem }) => {
                let at = (number as usize).checked_sub(1);
                // Only of one that all has come of can a page know, unless it was left.
                let is_over = at.is_some_and(|at| self.loading.files.get(at) == Some(&true));
                if at.is_some() && !is_over && !self.loading.was_left {
                    let what = "a style sheet missing that is not over or was never wanted";
                    return Outcome::Stop(Fault::BadMessage(what));
                }
                let page = self.page;
                Outcome::StyleSheetMissing {
                    file: is_over.then_some(FileId { page, number }),
                    problem,
                }
            }
            (Phase::Running, ToBrowser::Scrolled { after, x, y }) => match after.cmp(&self.jump) {
                Ordering::Less => Outcome::ScrolledBefore {
                    jump: after,
                    to: [x, y],
                },
                Ordering::Equal => Outcome::Scrolled([x, y]),
                Ordering::Greater => {
                    Outcome::Stop(Fault::BadMessage("a scroll position after no jump"))
                }
            },
            (Phase::Running, ToBrowser::MotionHandled) => {
                match self.motion.unanswered.checked_sub(1) {
                    Some(left) => {
                        self.motion.unanswered = left;
                        Outcome::MotionHandled
                    }
                    None => Outcome::Stop(Fault::BadMessage("an answer to input never sent")),
                }
            }
            (Phase::Running, ToBrowser::StillHere { number }) => {
                if self.questions.answered(number) {
                    Outcome::StillHere
                } else {
                    Outcome::Stop(Fault::BadMessage("an answer to a question never asked"))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://a.example/page";

    fn scrolled(after: u32, y: f32) -> ToBrowser {
        ToBrowser::Scrolled { after, x: 0.0, y }
    }

    #[test]
    fn a_position_from_before_a_jump_is_of_the_place_left() {
        let mut session = running();
        assert_eq!(
            session.receive(scrolled(0, 5.0)),
            Outcome::Scrolled([0.0, 5.0])
        );
        assert_eq!((session.next_jump(), session.next_jump()), (1, 2));
        for before in [0, 1] {
            let of_before = Outcome::ScrolledBefore {
                jump: before,
                to: [0.0, 7.0],
            };
            assert_eq!(session.receive(scrolled(before, 7.0)), of_before);
        }
        for y in [9.0, 10.0] {
            assert_eq!(session.receive(scrolled(2, y)), Outcome::Scrolled([0.0, y]));
        }
        // They are counted on over the pages of a page process.
        session.next_page(PAGE);
        assert_eq!(session.next_jump(), 3);
        assert!(stops(&mut running(), scrolled(1, 0.0)));
    }

    fn running() -> Session {
        let mut session = Session::new();
        assert_eq!(
            session.receive(ToBrowser::Started {
                refused: ACCESS_DENIED
            }),
            Outcome::Confirmed
        );
        session
    }

    /// A page process that has opened a page from this address.
    fn opened(address: &str) -> Session {
        let mut session = running();
        let number = session.next_page(address);
        let said = session.receive(ToBrowser::PageOpened { number });
        assert_eq!(said, Outcome::Opened);
        session
    }

    /// The same, and the page can be shown.
    fn ready() -> Session {
        let mut session = opened(PAGE);
        assert_eq!(session.receive(ToBrowser::Ready), Outcome::Ready);
        session
    }

    fn wanted(number: u32, address: &str) -> ToBrowser {
        ToBrowser::Wanted {
            number,
            kind: FileKind::Picture,
            address: address.into(),
        }
    }

    /// The file that the page asks for with this.
    fn file(session: &mut Session, number: u32) -> FileId {
        match session.receive(wanted(number, "https://b.example/file")) {
            Outcome::Wanted(Wanted { file, .. }) => file,
            other => panic!("{other:?}"),
        }
    }

    fn stops(session: &mut Session, message: ToBrowser) -> bool {
        matches!(
            session.receive(message),
            Outcome::Stop(Fault::BadMessage(_))
        )
    }

    #[test]
    fn a_page_may_ask_for_public_files_and_one_of_the_browsers_own_for_those_too() {
        let own = "rust-browser:test/start";
        for (page, address, may) in [
            (PAGE, "https://b.example/a.css?b=c", true),
            (PAGE, "https://b.example:8443/a.css", true),
            // The page process changes these before it asks.
            (PAGE, "http://b.example/a.css", false),
            (PAGE, "https://b.example/a.css#part", false),
            (PAGE, "https://B.example/a.css", false),
            (PAGE, " https://b.example/a.css", false),
            (PAGE, "https://b.example", false),
            (PAGE, "rust-browser:test/start.css", false),
            (PAGE, "file:///C:/a.css", false),
            (PAGE, "data:text/css,a", false),
            (PAGE, "a.css", false),
            (PAGE, "", false),
            (own, "rust-browser:test/start.css", true),
            (own, "https://b.example/a.css", true),
            (own, "http://b.example/a.css", false),
            (own, "file:///C:/a.css", false),
        ] {
            let mut session = opened(page);
            match session.receive(wanted(1, address)) {
                Outcome::Wanted(Wanted {
                    file,
                    kind: FileKind::Picture,
                    address: read,
                }) => {
                    assert!(may && read.as_str() == address, "{address} on {page}");
                    assert_eq!(file.number(), 1);
                }
                Outcome::Stop(Fault::BadMessage(_)) => assert!(!may, "{address} on {page}"),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn files_are_numbered_one_after_the_other_and_limited() {
        for wrong in [0, 2, u32::MAX] {
            assert!(stops(&mut opened(PAGE), wanted(wrong, PAGE)));
        }
        let mut session = opened(PAGE);
        for number in 1..=MAX_FILES as u32 {
            file(&mut session, number);
        }
        assert!(stops(&mut session, wanted(MAX_FILES as u32 + 1, PAGE)));
        let mut session = opened(PAGE);
        file(&mut session, 1);
        assert!(stops(&mut session, wanted(1, PAGE)));
    }

    #[test]
    fn nothing_about_a_page_comes_before_there_is_one() {
        for message in [
            wanted(1, PAGE),
            ToBrowser::Ready,
            ToBrowser::Complete,
            ToBrowser::NoText,
        ] {
            assert!(stops(&mut running(), message.clone()), "{message:?}");
            // About the page before one that is being opened, it is late.
            let mut session = ready();
            session.next_page(PAGE);
            assert_eq!(session.receive(message), Outcome::Late);
        }
    }

    #[test]
    fn a_file_is_told_of_only_until_its_end_and_only_to_the_page_that_asked() {
        let mut session = opened(PAGE);
        let [first, second] = [1, 2].map(|number| file(&mut session, number));
        let contents = FilePart::Contents(vec![1]);
        assert!(session.may_tell(first, &contents));
        assert!(session.may_tell(first, &contents));
        assert!(session.may_tell(first, &FilePart::Whole));
        assert!(!session.may_tell(first, &contents));
        assert!(!session.may_tell(first, &FilePart::Missing));
        // The first file of the next page is another one.
        let number = session.next_page(PAGE);
        session.receive(ToBrowser::PageOpened { number });
        file(&mut session, 1);
        assert!(!session.may_tell(first, &contents));
        assert!(!session.may_tell(second, &FilePart::Missing));
    }

    #[test]
    fn a_page_is_complete_once_and_only_with_all_that_belongs_to_it() {
        let mut session = opened(PAGE);
        assert!(session.end() && !session.end());
        let file = file(&mut session, 1);
        assert_eq!(session.receive(ToBrowser::Ready), Outcome::Ready);
        assert!(session.may_tell(file, &FilePart::Missing));
        assert_eq!(session.receive(ToBrowser::Complete), Outcome::Complete);
        assert!(stops(&mut session, ToBrowser::Complete));

        // Before the end of its contents, before it is ready, or without a file.
        assert!(stops(&mut ready(), ToBrowser::Complete));
        let mut session = opened(PAGE);
        session.end();
        assert!(stops(&mut session, ToBrowser::Complete));
        let mut session = ready();
        session.end();
        self::file(&mut session, 1);
        assert!(stops(&mut session, ToBrowser::Complete));

        assert!(stops(&mut ready(), ToBrowser::Ready));
    }

    /// Its style sheets can name other pictures for another size of the page area.
    #[test]
    fn a_complete_page_may_ask_for_more_files_and_is_not_complete_again() {
        let mut session = ready();
        session.end();
        let first = file(&mut session, 1);
        assert!(session.may_tell(first, &FilePart::Missing));
        assert_eq!(session.receive(ToBrowser::Complete), Outcome::Complete);
        // By the same rules as before.
        let second = file(&mut session, 2);
        assert!(session.may_tell(second, &FilePart::Missing));
        assert!(!session.may_tell(second, &FilePart::Missing));
        assert!(stops(&mut session, ToBrowser::Complete));
        let complete = || {
            let mut session = ready();
            session.end();
            session.receive(ToBrowser::Complete);
            session
        };
        assert!(stops(&mut complete(), wanted(2, PAGE)));
        assert!(stops(&mut complete(), wanted(1, "file:///C:/a.png")));
        let mut session = complete();
        for number in 1..=MAX_FILES as u32 {
            file(&mut session, number);
        }
        assert!(stops(&mut session, wanted(MAX_FILES as u32 + 1, PAGE)));
    }

    #[test]
    fn no_page_at_all_asks_for_no_files() {
        // The page broke off without text, and there was none before it.
        let mut session = opened(PAGE);
        session.end();
        session.receive(ToBrowser::Notice(Notice::Incomplete));
        assert_eq!(session.receive(ToBrowser::NoText), Outcome::NoText);
        assert!(stops(&mut session, wanted(1, PAGE)));
    }

    #[test]
    fn a_page_that_is_not_ready_has_no_picture() {
        for size in [1, 2] {
            let picture = ToBrowser::Picture {
                size,
                complete: true,
                background: [9; 3],
            };
            let mut session = opened(PAGE);
            session.next_size();
            session.next_size();
            assert!(stops(&mut session, picture));
        }
    }

    fn picture_for(size: u32) -> ToBrowser {
        ToBrowser::Picture {
            size,
            complete: true,
            background: [9; 3],
        }
    }

    /// A page is shown and the next was opened.
    fn in_the_gap() -> Session {
        let mut session = ready();
        session.next_size();
        let number = session.next_page(PAGE);
        assert!(session.keeps_before());
        // Its last picture may still be on its way.
        let copied = session.receive(picture_for(1));
        assert!(matches!(copied, Outcome::Copy { size: 1, .. }));
        session.receive(ToBrowser::PageOpened { number });
        session
    }

    #[test]
    fn until_a_page_is_ready_pictures_are_of_the_page_before() {
        let mut session = in_the_gap();
        let size = session.next_size();
        let copied = session.receive(picture_for(size));
        assert!(matches!(copied, Outcome::Copy { size: 2, .. }));
        assert_eq!(session.receive(ToBrowser::Ready), Outcome::Ready);
        // Until the latest is seen, there is a way back.
        assert!(session.drop_before() && !session.drop_before());

        // One that was replaced before it showed is not kept, nor its pictures.
        let mut session = in_the_gap();
        let number = session.next_page(PAGE);
        assert!(session.keeps_before());
        assert_eq!(session.receive(ToBrowser::Ready), Outcome::Late);
        let given_back = session.receive(picture_for(1));
        assert_eq!(given_back, Outcome::GiveBack { size: 1 });
        session.receive(ToBrowser::PageOpened { number });
        assert!(session.keeps_before());
    }

    #[test]
    fn a_page_gives_way_only_after_it_was_stopped_and_has_all_that_comes() {
        let mut session = in_the_gap();
        let file = file(&mut session, 1);
        assert!(session.stop_page() && !session.stop_page());
        session.end();
        assert_eq!(session.open_files(), [file]);
        assert!(session.may_tell(file, &FilePart::Missing));
        assert_eq!(session.open_files(), []);
        assert_eq!(session.receive(ToBrowser::NoText), Outcome::NoText);
        // The page before is shown again, and nothing more comes of it.
        assert!(session.ready() && !session.takes_contents());
        let copied = session.receive(picture_for(1));
        assert!(matches!(copied, Outcome::Copy { .. }));
        let scrolled = session.receive(scrolled(0, 1.0));
        assert_eq!(scrolled, Outcome::Scrolled([0.0, 1.0]));
        session.clicked(Instant::now());
        assert!(matches!(
            session.receive(link()),
            Outcome::LinkFollowed { .. }
        ));
        assert!(!session.stop_page());
        assert!(stops(&mut session, wanted(1, PAGE)));

        // Not stopped, not all there, ready already, or twice.
        let mut session = in_the_gap();
        session.end();
        assert!(stops(&mut session, ToBrowser::NoText));
        let mut session = in_the_gap();
        session.stop_page();
        assert!(stops(&mut session, ToBrowser::NoText));
        let mut session = in_the_gap();
        session.stop_page();
        session.end();
        session.receive(ToBrowser::Ready);
        assert!(stops(&mut session, ToBrowser::NoText));
        let mut session = in_the_gap();
        session.stop_page();
        session.end();
        session.receive(ToBrowser::NoText);
        assert!(stops(&mut session, ToBrowser::NoText));
    }

    #[test]
    fn a_page_that_broke_off_may_be_gone_too() {
        let mut session = in_the_gap();
        assert!(session.break_off() && !session.break_off());
        assert!(stops(&mut session, ToBrowser::NoText), "not at its end");

        let mut session = in_the_gap();
        assert!(session.break_off() && session.end() && !session.break_off());
        assert_eq!(session.receive(ToBrowser::NoText), Outcome::NoText);

        // The page process unpacks it, so only that can tell when it is damaged.
        let mut session = in_the_gap();
        assert!(session.end() && !session.break_off());
        let notice = Outcome::Notice(Notice::Incomplete);
        let damaged = ToBrowser::Notice(Notice::Incomplete);
        assert_eq!(session.receive(damaged), notice);
        assert_eq!(session.receive(ToBrowser::NoText), Outcome::NoText);
        // The next page is another.
        session.next_page(PAGE);
        session.end();
        let number = session.page;
        session.receive(ToBrowser::PageOpened { number });
        assert!(stops(&mut session, ToBrowser::NoText));
    }

    #[test]
    fn a_page_forwards_once_and_only_while_it_loads() {
        let to = |address: &str| ToBrowser::Forwards {
            address: address.into(),
        };
        let mut session = opened(PAGE);
        // Nobody has to click for it, and it is any text: the browser reads it later.
        let said = session.receive(to("mailto:x"));
        assert_eq!(said, Outcome::Forwards("mailto:x".into()));
        assert!(stops(&mut session, to(PAGE)), "twice");

        let mut session = opened(PAGE);
        session.end();
        session.receive(ToBrowser::Ready);
        session.receive(ToBrowser::Complete);
        assert!(stops(&mut session, to(PAGE)), "complete");
        assert!(stops(&mut running(), to(PAGE)), "before any page");

        // What the page before said crossed with the next page, which has one of its own.
        let mut session = opened(PAGE);
        session.receive(to(PAGE));
        let number = session.next_page(PAGE);
        assert_eq!(session.receive(to(PAGE)), Outcome::Late);
        session.receive(ToBrowser::PageOpened { number });
        assert_eq!(session.receive(to(PAGE)), Outcome::Forwards(PAGE.into()));
    }

    #[test]
    fn a_style_sheet_is_only_missing_once_all_came_of_it() {
        let missing = |number| ToBrowser::StyleSheetMissing {
            number,
            problem: SheetProblem::Missing,
        };
        let said = |file| Outcome::StyleSheetMissing {
            file,
            problem: SheetProblem::Missing,
        };
        let mut session = opened(PAGE);
        // One that no page may have, so nobody was asked for it.
        assert_eq!(session.receive(missing(0)), said(None));
        let file = file(&mut session, 1);
        assert!(session.may_tell(file, &FilePart::Missing));
        assert_eq!(session.receive(missing(1)), said(Some(file)));
        assert!(stops(&mut session, missing(2)), "never wanted");

        let mut session = opened(PAGE);
        session.receive(wanted(1, PAGE));
        assert!(stops(&mut session, missing(1)), "still under way");
        assert!(stops(&mut running(), missing(0)), "before any page");
    }

    /// What it still waited for ended when it was left, and what it asked for last may have
    /// come too late to be known.
    #[test]
    fn a_page_that_was_left_may_lack_any_style_sheet() {
        let missing = |number| ToBrowser::StyleSheetMissing {
            number,
            problem: SheetProblem::Missing,
        };
        let mut session = opened(PAGE);
        session.next_size();
        let over = file(&mut session, 1);
        assert!(session.may_tell(over, &FilePart::Missing));
        file(&mut session, 2);
        assert!(session.end());
        assert_eq!(session.receive(ToBrowser::Ready), Outcome::Ready);
        session.next_page(PAGE);
        assert_eq!(session.receive(wanted(3, PAGE)), Outcome::Late);
        let number = session.page;
        session.receive(ToBrowser::PageOpened { number });
        let number = session.go_back().unwrap();
        session.receive(ToBrowser::PageOpened { number });
        for number in 1..=3 {
            let Outcome::StyleSheetMissing { file, .. } = session.receive(missing(number)) else {
                panic!("{number}");
            };
            assert_eq!(file.map(FileId::number), (number == 1).then_some(1));
        }
    }

    /// It reads on what had arrived of it, so it can find where it forwards to only then.
    #[test]
    fn a_page_that_was_left_may_still_forward_once() {
        let to = || ToBrowser::Forwards {
            address: PAGE.into(),
        };
        let mut session = opened(PAGE);
        session.next_size();
        assert_eq!(session.receive(ToBrowser::Ready), Outcome::Ready);
        let number = session.next_page(PAGE);
        session.receive(ToBrowser::PageOpened { number });
        let number = session.go_back().unwrap();
        session.receive(ToBrowser::PageOpened { number });
        assert_eq!(session.receive(to()), Outcome::Forwards(PAGE.into()));
        assert!(stops(&mut session, to()));
    }

    #[test]
    fn a_page_that_is_gone_back_from_counts_for_nothing_any_more() {
        for is_ready in [false, true] {
            let mut session = in_the_gap();
            if is_ready {
                session.receive(ToBrowser::Ready);
            }
            let number = session.go_back().unwrap();
            assert_eq!(session.go_back(), None);
            assert!(session.ready() && !session.takes_contents());
            // What it had sent before it heard so.
            for late in [ToBrowser::Title("T".into()), wanted(1, PAGE)] {
                assert_eq!(session.receive(late), Outcome::Late);
            }
            let given_back = session.receive(picture_for(1));
            assert_eq!(given_back, Outcome::GiveBack { size: 1 });
            session.receive(ToBrowser::PageOpened { number });
            let copied = session.receive(picture_for(1));
            assert!(matches!(copied, Outcome::Copy { .. }));
            assert!(stops(&mut session, wanted(1, PAGE)));
        }
    }

    #[test]
    fn a_page_process_may_give_up_the_page_before_while_there_is_one() {
        let mut session = in_the_gap();
        assert_eq!(session.receive(ToBrowser::BeforeGone), Outcome::BeforeGone);
        assert!(!session.keeps_before() && session.go_back().is_none());
        assert!(stops(&mut session, ToBrowser::BeforeGone));

        // Just before it was told to go back there.
        let mut session = in_the_gap();
        let number = session.go_back().unwrap();
        assert_eq!(session.receive(ToBrowser::BeforeGone), Outcome::PageGone);
        session.receive(ToBrowser::PageOpened { number });
        assert!(stops(&mut session, ToBrowser::BeforeGone));
        assert!(stops(&mut running(), ToBrowser::BeforeGone));
    }

    #[test]
    fn a_page_process_without_a_page_before_has_none_after_it_gave_way() {
        let mut session = opened(PAGE);
        assert!(!session.keeps_before());
        session.next_size();
        session.stop_page();
        session.end();
        assert_eq!(session.receive(ToBrowser::NoText), Outcome::NoText);
        assert!(!session.ready());
        assert!(stops(&mut session, picture_for(1)));
    }

    #[test]
    fn only_a_refused_file_confirms_the_lockdown() {
        for error in [0, 2, 3, 1314] {
            let mut session = Session::new();
            assert_eq!(
                session.receive(ToBrowser::Started { refused: error }),
                Outcome::Stop(Fault::LockdownNotConfirmed { error })
            );
            assert!(session.stopped());
        }
        assert!(running().confirmed());
    }

    #[test]
    fn nothing_but_started_comes_first() {
        for message in [
            ToBrowser::Title("T".into()),
            ToBrowser::Notice(Notice::TooLarge),
            ToBrowser::Picture {
                size: 1,
                complete: true,
                background: [9; 3],
            },
        ] {
            let mut session = Session::new();
            session.next_size();
            assert!(matches!(
                session.receive(message),
                Outcome::Stop(Fault::BadMessage(_))
            ));
        }
        let mut session = running();
        assert!(matches!(
            session.receive(ToBrowser::Started {
                refused: ACCESS_DENIED
            }),
            Outcome::Stop(Fault::BadMessage(_))
        ));
    }

    #[test]
    fn a_picture_for_an_old_size_is_ignored_and_one_never_set_stops_the_page() {
        let mut session = ready();
        assert!(matches!(
            session.receive(ToBrowser::Picture {
                size: 1,
                complete: true,
                background: [9; 3],
            }),
            Outcome::Stop(_)
        ));

        let mut session = ready();
        let first = session.next_size();
        let second = session.next_size();
        assert_eq!(
            session.receive(ToBrowser::Picture {
                size: first,
                complete: true,
                background: [9; 3],
            }),
            Outcome::Late
        );
        assert_eq!(
            session.receive(ToBrowser::Picture {
                size: second,
                complete: false,
                background: [9; 3],
            }),
            Outcome::Copy {
                size: second,
                complete: false,
                background: [9; 3],
            }
        );
        assert!(matches!(
            session.receive(ToBrowser::Picture {
                size: second + 1,
                complete: true,
                background: [9; 3],
            }),
            Outcome::Stop(_)
        ));
        assert!(matches!(
            session.receive(ToBrowser::Title("after".into())),
            Outcome::Stop(_)
        ));
    }

    #[test]
    fn titles_and_notices_pass_once_running() {
        let mut session = running();
        assert_eq!(
            session.receive(ToBrowser::Title("Start".into())),
            Outcome::Title("Start".into())
        );
        assert_eq!(
            session.receive(ToBrowser::Notice(Notice::BrokenStructure)),
            Outcome::Notice(Notice::BrokenStructure)
        );
    }

    #[test]
    fn only_the_latest_question_may_be_answered_and_only_once() {
        let mut session = running();
        assert!(matches!(
            session.receive(ToBrowser::StillHere { number: 1 }),
            Outcome::Stop(Fault::BadMessage(_))
        ));

        let mut session = running();
        assert!(!session.waiting_for_answer());
        let first = session.next_ping();
        assert!(session.waiting_for_answer());
        assert_eq!(
            session.receive(ToBrowser::StillHere { number: first }),
            Outcome::StillHere
        );
        assert!(!session.waiting_for_answer());
        assert!(matches!(
            session.receive(ToBrowser::StillHere { number: first }),
            Outcome::Stop(Fault::BadMessage(_))
        ));

        let mut session = running();
        let first = session.next_ping();
        let second = session.next_ping();
        assert!(matches!(
            session.receive(ToBrowser::StillHere { number: first }),
            Outcome::Stop(Fault::BadMessage(_))
        ));
        let mut session = running();
        session.next_ping();
        assert!(matches!(
            session.receive(ToBrowser::StillHere { number: second + 1 }),
            Outcome::Stop(Fault::BadMessage(_))
        ));
    }

    #[test]
    fn moves_and_wheel_turns_merge_until_the_last_ones_are_answered() {
        let mut session = running();
        assert_eq!(session.motion_due(), []);
        session.wheel(0.0, 100.0);
        assert_eq!(session.motion_due(), [ToPage::Wheel { x: 0.0, y: 100.0 }]);
        session.wheel(0.0, 100.0);
        session.wheel(8.0, -30.0);
        session.pointer_moved(1.0, 2.0, false);
        session.pointer_moved(3.0, 4.0, true);
        assert_eq!(session.motion_due(), []);
        assert_eq!(
            session.receive(ToBrowser::MotionHandled),
            Outcome::MotionHandled
        );
        assert_eq!(
            session.motion_due(),
            [
                ToPage::PointerMoved {
                    x: 3.0,
                    y: 4.0,
                    held: true
                },
                ToPage::Wheel { x: 8.0, y: 70.0 }
            ]
        );
        // Both have to be answered before the next.
        session.wheel(0.0, 5.0);
        session.receive(ToBrowser::MotionHandled);
        assert_eq!(session.motion_due(), []);
        // A key does not wait, nor does what came before it.
        assert_eq!(session.motion_now(), [ToPage::Wheel { x: 0.0, y: 5.0 }]);
    }

    #[test]
    fn an_answer_to_input_never_sent_stops_the_page() {
        let mut session = running();
        session.wheel(0.0, 1.0);
        session.motion_due();
        session.receive(ToBrowser::MotionHandled);
        assert!(matches!(
            session.receive(ToBrowser::MotionHandled),
            Outcome::Stop(Fault::BadMessage(_))
        ));
    }

    #[test]
    fn the_scroll_position_passes_once_running() {
        assert_eq!(
            running().receive(ToBrowser::Scrolled {
                after: 0,
                x: 7.0,
                y: 40.0
            }),
            Outcome::Scrolled([7.0, 40.0])
        );
    }

    fn link() -> ToBrowser {
        ToBrowser::LinkFollowed {
            address: "rust-browser:test/boxes".into(),
            opens: Opens::Here,
        }
    }

    fn menu(number: u32) -> ToBrowser {
        ToBrowser::MenuAt {
            number,
            marked: false,
            link: Some(PAGE.into()),
        }
    }

    #[test]
    fn a_menu_is_about_what_the_latest_question_asked() {
        let now = Instant::now();
        let after = |seconds| now + Duration::from_secs(seconds);
        let opens = || {
            Outcome::MenuAt(MenuAbout {
                marked: false,
                link: Some(PAGE.into()),
            })
        };

        let mut session = ready();
        assert!(stops(&mut session, menu(1)), "never asked");
        let mut session = ready();
        let first = session.ask_menu(now);
        assert_eq!(session.receive(menu(first)), opens());
        assert!(session.take_menu(after(5)) && !session.take_menu(after(5)));
        assert!(stops(&mut session, menu(first)), "answered twice");

        let mut session = ready();
        let [first, second] = [0, 1].map(|seconds| session.ask_menu(after(seconds)));
        assert_eq!(session.receive(menu(first)), Outcome::Late);
        assert_eq!(session.receive(menu(second)), opens());
        // The person went on meanwhile.
        assert!(!session.take_menu(after(7)));
        let mut session = ready();
        session.ask_menu(now);
        assert!(stops(&mut session, menu(2)), "not in order");

        // Whatever else is done, and another page, make an answer late.
        type Does = fn(&mut Session);
        let others: [Does; 3] = [Session::forget_menu, Session::hidden, |session| {
            session.next_page(PAGE);
        }];
        for other in others {
            let mut session = ready();
            let number = session.ask_menu(now);
            other(&mut session);
            assert_eq!(session.receive(menu(number)), Outcome::Late);
            let next = session.ask_menu(now);
            assert_eq!(next, number + 1);
        }
        // The browser was busy itself.
        let mut session = ready();
        session.ask_menu(now);
        session.not_looked(Duration::from_secs(20), after(20));
        assert!(session.take_menu(after(25)));

        // Of a page that does not show there is no link to know of, but there is a menu.
        let mut session = opened(PAGE);
        let number = session.ask_menu(now);
        let on = |number, marked| ToBrowser::MenuAt {
            number,
            marked,
            link: None,
        };
        let about = Outcome::MenuAt(MenuAbout::default());
        assert_eq!(session.receive(on(number, false)), about);
        let number = session.ask_menu(now);
        assert!(stops(&mut session, on(number, true)));
        let mut session = opened(PAGE);
        let number = session.ask_menu(now);
        assert!(stops(&mut session, menu(number)));
    }

    fn found(number: u32, count: u32) -> ToBrowser {
        let found = matches(count);
        ToBrowser::Found { number, found }
    }

    fn matches(count: u32) -> Found {
        Found {
            current: count.min(1),
            count,
            more: false,
        }
    }

    #[test]
    fn one_question_about_words_is_asked_at_a_time() {
        let find = |number, words: &str| {
            let words = words.into();
            Some(ToPage::Find { number, words })
        };
        let next = |number, forward| Some(ToPage::FindNext { number, forward });

        let mut session = ready();
        assert!(stops(&mut session, found(0, 0)));
        assert!(stops(&mut ready(), found(1, 1)), "never asked");

        let mut session = ready();
        session.find_next(true);
        assert_eq!(session.find_due(), None, "the bar is not open");
        session.find("w".into());
        assert_eq!(session.find_due(), find(1, "w"));
        // Typed on before the answer: only the latest words are asked for, and what the
        // answer says of the ones before does not count.
        session.find("wo".into());
        session.find_next(true);
        session.find("wor".into());
        session.find_next(false);
        assert_eq!(session.find_due(), None);
        assert_eq!(session.receive(found(1, 9)), Outcome::Late);
        assert_eq!(session.find_due(), find(2, "wor"));
        assert_eq!(session.receive(found(2, 3)), Outcome::Found(matches(3)));
        assert_eq!(session.find_due(), next(3, false));
        assert_eq!(session.find_due(), None);
        // More of the page came before the page process heard that.
        assert_eq!(session.receive(found(2, 4)), Outcome::Late);
        assert_eq!(session.receive(found(3, 4)), Outcome::Found(matches(4)));
        assert_eq!(session.receive(found(3, 5)), Outcome::Found(matches(5)));
        assert!(stops(&mut session, found(2, 4)), "it had answered the next");

        // Of a held key only so many steps wait.
        let mut session = ready();
        session.find("w".into());
        for _ in 0..100 {
            session.find_next(true);
        }
        let mut asked = 0;
        while session.find_due().is_some() {
            asked += 1;
            session.receive(found(asked, 3));
        }
        assert_eq!(asked as usize, 1 + MOST_STEPS);

        // Closed, and on another page.
        let mut session = ready();
        session.find("w".into());
        session.find_due();
        session.find_next(true);
        assert!(session.close_find() && !session.close_find());
        assert_eq!(session.receive(found(1, 1)), Outcome::Late);
        assert_eq!(session.find_due(), None);
        session.find("x".into());
        session.find_due();
        let number = session.next_page(PAGE);
        assert!(!session.close_find());
        assert_eq!(session.receive(found(2, 1)), Outcome::Late);
        session.receive(ToBrowser::PageOpened { number });
        assert_eq!(session.receive(found(2, 1)), Outcome::Late);
    }

    #[test]
    fn a_marked_line_is_the_one_answer_to_the_latest_question() {
        let line = |number, text: &str| ToBrowser::MarkedLine {
            number,
            text: text.into(),
        };
        let now = Instant::now();
        assert!(stops(&mut ready(), line(1, "")));
        let mut session = ready();
        session.ask_marked_line(now);
        session.ask_marked_line(now);
        assert_eq!(session.receive(line(1, "old")), Outcome::Late);
        let new = Outcome::MarkedLine("new".into());
        assert_eq!(session.receive(line(2, "new")), new);
        assert!(stops(&mut session, line(2, "new")));
        let mut session = ready();
        session.ask_marked_line(now);
        session.hidden();
        assert_eq!(session.receive(line(1, "late")), Outcome::Late);
    }

    fn piece(number: u32, text: &str) -> ToBrowser {
        ToBrowser::CopiedText {
            number,
            text: text.into(),
        }
    }

    fn copy_end(number: u32) -> ToBrowser {
        let whole = true;
        ToBrowser::CopyEnd { number, whole }
    }

    #[test]
    fn text_to_copy_is_the_one_answer_to_the_latest_question() {
        let now = Instant::now();
        let after = |millis| now + Duration::from_millis(millis);
        let copied = |text: &str| Outcome::Copied(Ok(text.into()));

        // Nobody asked.
        assert!(stops(&mut ready(), piece(1, "a")));
        assert!(stops(&mut ready(), copy_end(1)));

        // Once, in time.
        let mut session = ready();
        let first = session.ask_copy(now);
        assert_eq!(session.receive(piece(first, "one ")), Outcome::MoreText);
        assert_eq!(session.receive(piece(first, "two")), Outcome::MoreText);
        assert_eq!(session.receive(copy_end(first)), copied("one two"));
        assert!(session.take_copy(after(1999)));
        assert!(!session.copy_is_over(after(5000)));
        assert!(stops(&mut session, piece(first, "again")));
        let mut session = ready();
        let first = session.ask_copy(now);
        assert_eq!(session.receive(copy_end(first)), copied(""));
        assert!(!session.take_copy(after(2000)));
        assert!(stops(&mut session, copy_end(first)), "answered twice");

        // The person asked again: only that answer counts.
        let mut session = ready();
        let first = session.ask_copy(now);
        assert_eq!(session.receive(piece(first, "old")), Outcome::MoreText);
        let second = session.ask_copy(after(1000));
        assert_eq!(session.receive(piece(first, "old")), Outcome::Late);
        assert_eq!(session.receive(copy_end(first)), Outcome::Late);
        assert_eq!(session.receive(piece(second, "new")), Outcome::MoreText);
        assert_eq!(session.receive(copy_end(second)), copied("new"));

        // Too long to wait for, which is said once.
        let mut session = ready();
        let number = session.ask_copy(now);
        assert!(!session.copy_is_over(after(1999)));
        assert!(session.copy_is_over(after(2000)) && !session.copy_is_over(after(2001)));
        assert_eq!(session.receive(piece(number, "late")), Outcome::Late);
        assert_eq!(session.receive(copy_end(number)), Outcome::Late);
        // It was the browser that was busy.
        let mut session = ready();
        session.ask_copy(now);
        session.not_looked(Duration::from_secs(3), after(3500));
        assert!(!session.copy_is_over(after(4900)) && session.copy_is_over(after(5000)));
        // Before the person asked.
        let mut session = ready();
        session.ask_copy(now);
        session.not_looked(Duration::from_secs(3), now);
        assert!(session.copy_is_over(after(2000)));
        // Nor can the page process that does not answer be asked.
        let mut session = ready();
        session.await_copy(now);
        assert!(session.copy_is_over(after(2000)));
        // What it was asked before is late, even if the person asks again meanwhile.
        let mut session = ready();
        let number = session.ask_copy(now);
        session.receive(piece(number, "old "));
        assert!(session.copy_is_over(after(2000)));
        session.await_copy(after(6000));
        assert_eq!(session.receive(piece(number, "text")), Outcome::Late);
        assert_eq!(session.receive(copy_end(number)), Outcome::Late);
        assert!(session.copy_is_over(after(8000)));

        // Nobody looks at the page any more, or it is another.
        type Does = fn(&mut Session);
        let others: [Does; 2] = [Session::hidden, |session| {
            session.next_page(PAGE);
        }];
        for other in others {
            let mut session = ready();
            let number = session.ask_copy(now);
            session.receive(piece(number, "one"));
            other(&mut session);
            assert_eq!(session.receive(piece(number, "two")), Outcome::Late);
            assert_eq!(session.receive(copy_end(number)), Outcome::Late);
            assert!(!session.copy_is_over(after(9000)));
        }

        // A page that does not show has nothing marked.
        let mut session = opened(PAGE);
        let number = session.ask_copy(now);
        assert!(stops(&mut session, piece(number, "a")));
        let mut session = opened(PAGE);
        let number = session.ask_copy(now);
        assert_eq!(session.receive(copy_end(number)), copied(""));
    }

    #[test]
    fn text_to_copy_has_a_limit() {
        let mut session = ready();
        let number = session.ask_copy(Instant::now());
        let long = "x".repeat(crate::message::COPIED_PIECE);
        for _ in 0..MAX_COPIED / long.len() {
            assert_eq!(session.receive(piece(number, &long)), Outcome::MoreText);
        }
        assert!(stops(&mut session, piece(number, "x")));

        let mut session = ready();
        let number = session.ask_copy(Instant::now());
        let whole = false;
        let too_long = ToBrowser::CopyEnd { number, whole };
        assert_eq!(session.receive(too_long), Outcome::Copied(Err(TooLong)));
    }

    #[test]
    fn a_link_is_followed_at_most_once_for_each_click() {
        // Nothing can be clicked before the page is shown.
        let mut early = opened(PAGE);
        early.clicked(Instant::now());
        assert!(stops(&mut early, link()));
        let mut session = ready();
        session.clicked(Instant::now());
        assert_eq!(
            session.receive(link()),
            Outcome::LinkFollowed {
                address: "rust-browser:test/boxes".into(),
                opens: Opens::Here,
            }
        );
        assert!(matches!(
            session.receive(link()),
            Outcome::Stop(Fault::BadMessage(_))
        ));
    }

    #[test]
    fn a_click_is_good_for_a_link_for_5_seconds_while_the_page_is_shown() {
        let mut session = ready();
        let clicked = Instant::now();
        let after = |seconds| clicked + Duration::from_secs(seconds);
        assert!(!session.take_click(clicked));
        session.clicked(clicked);
        assert!(!session.take_click(after(6)));
        // One that was saved is not good again with the next.
        session.clicked(clicked);
        session.clicked(clicked);
        assert!(session.take_click(after(5)) && !session.take_click(after(5)));
        // Of links that open behind the page, several can be clicked before it answers.
        session.clicked_beside(clicked);
        session.clicked_beside(after(2));
        session.clicked_beside(after(2));
        assert!(!session.take_click(after(2)));
        assert!(session.take_click_beside(after(5)) && session.take_click_beside(after(6)));
        assert!(!session.take_click_beside(after(8)));
        session.clicked_beside(clicked);
        session.hidden();
        assert!(!session.take_click_beside(clicked));
        session.clicked(clicked);
        session.not_looked(Duration::from_secs(20), after(20));
        assert!(session.take_click(after(25)));
        session.clicked(clicked);
        session.hidden();
        assert!(!session.take_click(clicked));
        // Nor is it good for a link of the next page.
        session.clicked(clicked);
        session.next_page(PAGE);
        assert!(!session.take_click(clicked));
    }

    #[test]
    fn word_of_the_page_before_is_ignored_until_the_next_is_open() {
        let mut session = running();
        let size = session.next_size();
        let picture = || ToBrowser::Picture {
            size,
            complete: true,
            background: [9; 3],
        };
        let first = session.next_page(PAGE);
        assert_eq!(
            session.receive(ToBrowser::PageOpened { number: first }),
            Outcome::Opened
        );
        session.clicked(Instant::now());
        let second = session.next_page(PAGE);
        for late in [
            link(),
            ToBrowser::Title("Before".into()),
            scrolled(0, 5.0),
            ToBrowser::Notice(Notice::BrokenStructure),
        ] {
            assert_eq!(session.receive(late), Outcome::Late);
        }
        assert_eq!(session.receive(picture()), Outcome::GiveBack { size });
        assert_eq!(
            session.receive(ToBrowser::PageOpened { number: second }),
            Outcome::Opened
        );
        assert_eq!(session.receive(ToBrowser::Ready), Outcome::Ready);
        assert!(matches!(session.receive(picture()), Outcome::Copy { .. }));
        assert_eq!(
            session.receive(ToBrowser::Title("Now".into())),
            Outcome::Title("Now".into())
        );
        // The click was on the page before.
        assert!(matches!(session.receive(link()), Outcome::Stop(_)));
    }

    #[test]
    fn moves_and_turns_waiting_for_the_page_before_never_reach_the_next() {
        let mut session = running();
        session.next_page(PAGE);
        session.wheel(0.0, 10.0);
        assert_eq!(session.motion_due(), [ToPage::Wheel { x: 0.0, y: 10.0 }]);
        session.wheel(0.0, 100.0);
        session.pointer_moved(1.0, 2.0, false);
        session.next_page(PAGE);
        // The turn sent before is still answered.
        assert_eq!(
            session.receive(ToBrowser::MotionHandled),
            Outcome::MotionHandled
        );
        assert_eq!(session.motion_due(), []);
    }

    #[test]
    fn pages_open_once_each_in_the_order_sent() {
        for wrong in [0, 2, 3] {
            let mut session = running();
            session.next_page(PAGE);
            session.next_page(PAGE);
            assert!(matches!(
                session.receive(ToBrowser::PageOpened { number: wrong }),
                Outcome::Stop(Fault::BadMessage(_))
            ));
        }
        for wrong in [1, 2] {
            let mut session = running();
            let number = session.next_page(PAGE);
            session.receive(ToBrowser::PageOpened { number });
            assert!(matches!(
                session.receive(ToBrowser::PageOpened { number: wrong }),
                Outcome::Stop(Fault::BadMessage(_))
            ));
        }
    }
}
