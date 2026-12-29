//! Compares what the own engine shows for a saved page with the system engine's recording,
//! by the rules of issue #190. `engine/tests/saved-pages/README.md` explains them.
//!
//! The own engine has other fonts than many pages ask for, so lines can end at other words.
//! That moves words inside a paragraph without anything being wrong. So places are judged
//! by the outline of a whole [`Run`]: the texts that go on where the one before ends.

use crate::own::{Opened, WordNote};
use crate::recording::{Layout, Picture, PictureKind, Shown, Text};
use own_engine::EmptyBoxes;

/// More than this of the page's letters out of place, in percent, fails it.
pub(crate) const MOST_OUT_OF_PLACE: usize = 10;
/// The same for letters that are hard to see.
const MOST_HARD_TO_SEE: usize = 5;

/// A text is out of place if it moved sideways by more than this, in CSS pixels, ...
pub(crate) const MOVED: f64 = 24.0;
/// ... or if its width changed by more than this and more than a quarter. As in the
/// research that chose the 10% (issue #177).
const WIDER: f64 = 40.0;

/// Text is hard to see below this contrast, which WCAG asks of large letters, ...
const LEAST_CONTRAST: f64 = 3.0;
/// ... if the system engine's is at least this many times better.
const BETTER: f64 = 1.5;

/// Words are over each other if more than this much of one's height is: lines may be so close
/// that the room for their letters overlaps a little. ...
const OVER: f64 = 0.25;
/// ... And only if that is this much more than in the system engine.
const MORE_OVER: f64 = 0.15;

/// More than this much of a word or picture has to be cut off to count, as the room around
/// a word's letters may be cut.
const MOST_CUT: f64 = 0.25;

/// A picture with a side of at most this shows nothing: it only takes room.
const SPACER: f64 = 2.0;
/// How far a picture may be from the text nearest to it, up or down, compared with where
/// it is in the system engine: about three lines.
const PICTURE_MOVED: f64 = 60.0;

/// What was counted for one page in one view. Numbers only: they are public, and what the
/// page says is not (decision record 0013).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Numbers {
    /// Those a person sees in either engine.
    pub letters: usize,
    pub out_of_place: usize,
    pub hard_to_see: usize,
    /// Words the system engine shows and the own engine does not.
    pub missing: usize,
    /// Words over or under other words, or over a picture.
    pub overlapping: usize,
    pub cut_off: usize,
    /// Texts on the other side of the text before them.
    pub out_of_order: usize,
    /// Those of the contents.
    pub pictures: usize,
    pub pictures_missing: usize,
    pub pictures_misplaced: usize,
    pub excepted: Excepted,
}

/// The accepted exceptions (issues #187 and #254), by the words or pictures that would have
/// counted. A new one needs the owner's agreement and a reason.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Excepted {
    /// GOV.UK's footer has its links in one column: there are no CSS columns yet.
    pub footer: usize,
    /// Empty boxes stand for letters that none of the shipped fonts has.
    pub empty_boxes: usize,
    /// Hebrew is written from left to right, so its words are in the wrong order.
    pub hebrew: usize,
    /// `<details>` is always open.
    pub details: usize,
    /// Only a box that a person can scroll cuts them off: the shipped fonts are wider than
    /// many others, so other words are at the edge of such a box.
    pub scrolled: usize,
    /// Pictures of a kind that the own engine does not have, for which the page does not
    /// give both a width and a height: the size is only in the file, which never reaches a
    /// page process (issue #185).
    pub unsized_pictures: usize,
}

impl Numbers {
    pub fn passes(&self) -> bool {
        let share = |part: usize, most: usize| part * 100 <= self.letters * most;
        // An engine that finds nothing on a page must not pass it.
        self.letters > 0
            && share(self.out_of_place, MOST_OUT_OF_PLACE)
            && share(self.hard_to_see, MOST_HARD_TO_SEE)
            && self.missing + self.overlapping + self.cut_off + self.out_of_order == 0
            && self.pictures_missing + self.pictures_misplaced == 0
    }
}

/// Takes what is said about a page, **with its text**: only for the person at this computer.
pub type Tell<'a> = &'a mut dyn FnMut(String);

/// Compares the two. `address` is the page's. `tell` gets a line for everything that counts.
pub fn compare(address: &str, system: &Layout, own: &Opened, tell: Tell<'_>) -> Numbers {
    let mut numbers = Numbers::default();
    let texts = pairs(system, own);
    let both = count_words(&texts, &mut numbers, tell);
    let runs = runs(&both);
    let footer = is_gov_uk(address)
        .then(|| Footer::new(&texts, &both))
        .flatten();
    judge_places(&texts, &runs, footer, &mut numbers, tell);
    judge_order(&texts, &runs, footer, &mut numbers, tell);
    judge_overlaps(&both, system, own, &mut numbers, tell);
    judge_pictures(system, own, &both, &mut numbers, tell);
    numbers
}

fn is_gov_uk(address: &str) -> bool {
    let address = web_address::WebAddress::parse(address).ok();
    let host = address.and_then(|address| Some(address.host()?.to_string()));
    host.is_some_and(|host| host == "www.gov.uk")
}

/// Left, top, width and height.
pub(crate) type Rect = [f64; 4];

fn right(rect: Rect) -> f64 {
    rect[0] + rect[2]
}

fn bottom(rect: Rect) -> f64 {
    rect[1] + rect[3]
}

/// A word in one of the engines.
struct Word<'a> {
    text: &'a str,
    /// Where it is, with a piece for each line it is on.
    pieces: Vec<Rect>,
    /// `None` for one without a place.
    shown: Option<Shown>,
    /// Of the own engine only.
    note: WordNote,
}

impl Word<'_> {
    fn is_shown(&self) -> bool {
        self.shown == Some(Shown::Yes)
    }

    fn letters(&self) -> usize {
        self.text.chars().count()
    }

    fn width(&self) -> f64 {
        self.pieces.iter().map(|piece| piece[2]).sum()
    }

    /// Whether it is cut off, but only until a person scrolls the boxes around it.
    fn shows_by_scrolling(&self) -> bool {
        matches!(self.shown, Some(Shown::Yes | Shown::Cut))
            && self.note.cut > MOST_CUT
            && self.note.cut_for_good <= MOST_CUT
    }

    /// Whether all its letters are Hebrew.
    fn is_hebrew(&self) -> bool {
        let is_hebrew = |c| matches!(c, '\u{590}'..='\u{5ff}' | '\u{fb1d}'..='\u{fb4f}');
        self.text.contains(is_hebrew)
            && !self
                .text
                .contains(|c: char| c.is_alphabetic() && !is_hebrew(c))
    }
}

fn words<'a>(layout: &'a Layout, text: usize, notes: &[WordNote]) -> Vec<Word<'a>> {
    let mut words: Vec<Word<'a>> = Vec::new();
    for (number, (written, place)) in layout.texts[text].words.iter().enumerate() {
        if !written.is_empty() || words.is_empty() {
            words.push(Word {
                text: written,
                pieces: Vec::new(),
                shown: place.map(|place| place.shown),
                note: WordNote::default(),
            });
        }
        let Some(word) = words.last_mut() else {
            continue;
        };
        word.pieces.extend(place.map(|place| place.at));
        let piece = notes.get(number).copied().unwrap_or_default();
        word.note.cut = word.note.cut.max(piece.cut);
        word.note.cut_for_good = word.note.cut_for_good.max(piece.cut_for_good);
        if word.note.boxes == EmptyBoxes::None {
            word.note.boxes = piece.boxes;
        }
    }
    words
}

/// The same text in both engines. One that only one of them has is empty in the other.
struct Pair<'a> {
    system: Vec<Word<'a>>,
    own: Vec<Word<'a>>,
    system_contrast: Option<f64>,
    own_contrast: Option<f64>,
    /// There is a picture behind it in the system engine and none in the own one.
    lost_picture: bool,
    /// In the system engine it is in a closed `<details>`.
    is_closed: bool,
    in_footer: bool,
}

fn pairs<'a>(system: &'a Layout, own: &'a Opened) -> Vec<Pair<'a>> {
    let written = |layout: &'a Layout, text: usize| {
        let words = layout.texts[text].words.iter();
        words
            .map(|(word, _)| word.as_str())
            .filter(|w| !w.is_empty())
    };
    let same = |a: usize, b: usize| written(system, a).eq(written(&own.layout, b));
    let aligned = align(system.texts.len(), own.layout.texts.len(), &same);
    let pair = |(a, b): (Option<usize>, Option<usize>)| {
        let note = b.and_then(|b| own.notes.get(b));
        let notes = note.map_or(&[][..], |note| &note.words);
        let (theirs, ours) = (a.map(|a| &system.texts[a]), b.map(|b| &own.layout.texts[b]));
        let over_picture = |text: Option<&Text>| text.is_some_and(|text| text.over_picture);
        Pair {
            system: a.map(|a| words(system, a, &[])).unwrap_or_default(),
            own: b.map(|b| words(&own.layout, b, notes)).unwrap_or_default(),
            system_contrast: theirs.and_then(|text| text.contrast),
            own_contrast: ours.and_then(|text| text.contrast),
            lost_picture: over_picture(theirs) && !over_picture(ours),
            is_closed: theirs.is_some_and(|text| text.size.is_none()),
            in_footer: note.is_some_and(|note| note.in_footer),
        }
    };
    aligned.into_iter().map(pair).collect()
}

/// Which of two lists' entries belong together, in order. Where they differ, the nearest
/// place at which they agree again counts.
fn align(
    a: usize,
    b: usize,
    same: &dyn Fn(usize, usize) -> bool,
) -> Vec<(Option<usize>, Option<usize>)> {
    /// How far ahead that place is looked for.
    const AHEAD: usize = 300;
    let mut aligned = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a && j < b {
        if !same(i, j) {
            let mut steps = (1..=AHEAD).flat_map(|far| (0..=far).map(move |x| (x, far - x)));
            let next = steps.find(|(x, y)| i + x < a && j + y < b && same(i + x, j + y));
            let (x, y) = next.unwrap_or((1, 1));
            aligned.extend((i..i + x).map(|i| (Some(i), None)));
            aligned.extend((j..j + y).map(|j| (None, Some(j))));
            (i, j) = (i + x, j + y);
            continue;
        }
        aligned.push((Some(i), Some(j)));
        (i, j) = (i + 1, j + 1);
    }
    aligned.extend((i..a).map(|i| (Some(i), None)));
    aligned.extend((j..b).map(|j| (None, Some(j))));
    aligned
}

/// A word that both engines show.
#[derive(Clone, Copy)]
struct Both<'a> {
    /// Its text's place in the list of pairs.
    text: usize,
    system: &'a Word<'a>,
    own: &'a Word<'a>,
}

/// Counts the words that are there and those that are not, and finds the words that both
/// engines show.
fn count_words<'a>(texts: &'a [Pair<'a>], numbers: &mut Numbers, tell: Tell<'_>) -> Vec<Both<'a>> {
    let mut both = Vec::new();
    for (number, text) in texts.iter().enumerate() {
        for at in 0..text.system.len().max(text.own.len()) {
            let (system, own) = (text.system.get(at), text.own.get(at));
            let is_shown = |word: Option<&Word>| word.is_some_and(Word::is_shown);
            let Some(word) = system.or(own) else { continue };
            let letters = word.letters();
            match (is_shown(system), is_shown(own)) {
                (false, false) => continue,
                (false, true) if text.is_closed => {
                    numbers.excepted.details += 1;
                    continue;
                }
                (false, true) => {
                    tell(format!("only the own engine shows {:?}", word.text));
                    numbers.out_of_place += letters;
                }
                (true, false) if own.is_some_and(Word::shows_by_scrolling) => {
                    numbers.excepted.scrolled += 1;
                    continue;
                }
                (true, false) => {
                    let why = own.and_then(|own| own.shown);
                    tell(format!("{:?} does not show: {why:?}", word.text));
                    numbers.out_of_place += letters;
                    match why {
                        Some(Shown::Cut | Shown::Outside) => numbers.cut_off += 1,
                        _ => numbers.missing += 1,
                    }
                }
                (true, true) => {
                    let (Some(system), Some(own)) = (system, own) else {
                        continue;
                    };
                    if own.shows_by_scrolling() {
                        numbers.excepted.scrolled += 1;
                    } else if own.note.cut > MOST_CUT {
                        tell(format!("{:?} is cut off: {}", word.text, own.note.cut));
                        numbers.cut_off += 1;
                    }
                    match own.note.boxes {
                        EmptyBoxes::None => {}
                        EmptyBoxes::NoFontHasIt => numbers.excepted.empty_boxes += 1,
                        // Boxes for letters that could have been there.
                        EmptyBoxes::AnotherFontHasIt => {
                            tell(format!("{:?} has boxes for letters we have", word.text));
                            numbers.missing += 1;
                        }
                    }
                    both.push(Both {
                        text: number,
                        system,
                        own,
                    });
                }
            }
            numbers.letters += letters;
        }
    }
    both
}

/// Texts that go on where the one before ends, such as a paragraph with links in it.
struct Run<'b, 'a>(Vec<Part<'b, 'a>>);

/// The words of one text that both engines show.
#[derive(Clone, Copy)]
struct Part<'b, 'a> {
    words: &'b [Both<'a>],
    system: Lines,
    own: Lines,
}

/// Where one engine has a text.
#[derive(Clone, Copy)]
struct Lines {
    first: Rect,
    last: Rect,
    whole: Rect,
}

impl Part<'_, '_> {
    fn text(&self) -> usize {
        self.words[0].text
    }

    fn is_hebrew(&self) -> bool {
        self.words.iter().all(|word| word.own.is_hebrew())
    }

    fn said(&self) -> String {
        let words: Vec<&str> = self.words.iter().take(8).map(|one| one.own.text).collect();
        words.join(" ")
    }
}

impl Lines {
    fn new(pieces: &[Rect]) -> Lines {
        let line_of = |piece: Option<&Rect>| {
            let piece = piece.copied().unwrap_or_default();
            let on_line = pieces.iter().filter(|other| on_one_line(piece, **other));
            around(on_line.copied().chain([piece]))
        };
        Lines {
            first: line_of(pieces.first()),
            last: line_of(pieces.last()),
            whole: around(pieces.iter().copied()),
        }
    }
}

fn runs<'b, 'a>(both: &'b [Both<'a>]) -> Vec<Run<'b, 'a>> {
    let mut runs: Vec<Run<'b, 'a>> = Vec::new();
    for words in both.chunk_by(|a, b| a.text == b.text) {
        let system: Vec<Rect> = words
            .iter()
            .flat_map(|one| one.system.pieces.clone())
            .collect();
        let own: Vec<Rect> = words
            .iter()
            .flat_map(|one| one.own.pieces.clone())
            .collect();
        let part = Part {
            words,
            system: Lines::new(&system),
            own: Lines::new(&own),
        };
        match runs.last_mut() {
            Some(run) if run.goes_on_with(&part) => run.0.push(part),
            _ => runs.push(Run(vec![part])),
        }
    }
    runs
}

impl Run<'_, '_> {
    fn system(&self) -> Rect {
        around(self.0.iter().map(|part| part.system.whole))
    }

    fn own(&self) -> Rect {
        around(self.0.iter().map(|part| part.own.whole))
    }

    fn goes_on_with(&self, next: &Part) -> bool {
        let Some(last) = self.0.last() else {
            return false;
        };
        let on_one_line = on_one_line(last.system.last, next.system.first)
            && on_one_line(last.own.last, next.own.first);
        if on_one_line && last.is_hebrew() && next.is_hebrew() {
            return true;
        }
        let system = goes_on(last.system.last, next.system.first);
        let own = goes_on(last.own.last, next.own.first);
        let first = |word: &Word| word.pieces.first().copied().unwrap_or_default();
        let (system_word, own_word) = (first(next.words[0].system), first(next.words[0].own));
        match (system, own) {
            (true, true) => true,
            (true, false) => had_to_wrap(self.own(), last.own.last, own_word, next.system.first),
            (false, true) => {
                had_to_wrap(self.system(), last.system.last, system_word, next.own.first)
            }
            (false, false) => false,
        }
    }
}

/// Whether a word begins a line of the run because it had no room on the one before. That
/// has at least the room that the other engine used, where the text went on to the end of
/// `other`.
fn had_to_wrap(run: Rect, before: Rect, word: Rect, other: Rect) -> bool {
    let height = before[3];
    let is_below = (before[1] + height * 0.5..before[1] + height * 3.0).contains(&word[1]);
    let begins_line = word[0] <= run[0] + MOVED;
    let needed = right(before) + height * 0.5 + word[2];
    is_below && begins_line && needed + MOVED >= right(other)
}

/// Whether a word is on the same line right after another, with no more than a wide space
/// between them.
pub(crate) fn goes_on(before: Rect, word: Rect) -> bool {
    let gap = word[0] - right(before);
    on_one_line(before, word) && (-2.0..=before[3].max(word[3])).contains(&gap)
}

fn on_one_line(a: Rect, b: Rect) -> bool {
    let (small, large) = if a[3] < b[3] { (a, b) } else { (b, a) };
    (large[1]..bottom(large)).contains(&(small[1] + small[3] / 2.0))
}

/// Where GOV.UK's footer has its first column, which is the only one in the own engine.
#[derive(Clone, Copy)]
struct Footer {
    left: f64,
}

impl Footer {
    fn new(texts: &[Pair], both: &[Both]) -> Option<Footer> {
        let words = both.iter().filter(|one| texts[one.text].in_footer);
        let lefts = words.flat_map(|one| one.system.pieces.iter().map(|piece| piece[0]));
        lefts.reduce(f64::min).map(|left| Footer { left })
    }

    fn has(self, texts: &[Pair], part: &Part) -> bool {
        texts[part.text()].in_footer && (part.own.whole[0] - self.left).abs() <= MOVED
    }
}

fn judge_places(
    texts: &[Pair],
    runs: &[Run],
    footer: Option<Footer>,
    numbers: &mut Numbers,
    tell: Tell<'_>,
) {
    for run in runs {
        // Empty boxes have widths of their own.
        let words = run.0.iter().flat_map(|part| part.words);
        let boxes = words.filter(|one| one.own.note.boxes != EmptyBoxes::None);
        let slack = boxes.map(|one| (one.own.width() - one.system.width()).abs());
        let (system, own) = (run.system(), run.own());
        let is_out = has_moved(system, own, slack.sum());
        for part in &run.0 {
            let letters = part
                .words
                .iter()
                .map(|one| one.own.letters())
                .sum::<usize>();
            if is_out && footer.is_some_and(|footer| footer.has(texts, part)) {
                numbers.excepted.footer += part.words.len();
            } else if is_out {
                numbers.out_of_place += letters;
                let said = part.said();
                tell(format!("{said:?} is in {own:.0?}, not {system:.0?}"));
            }
            let text = &texts[part.text()];
            let good = text.system_contrast;
            let is_worse =
                |seen: f64| good.is_none_or(|good| good >= seen * BETTER) || text.lost_picture;
            let seen = text.own_contrast.filter(|&seen| seen < LEAST_CONTRAST);
            if let Some(seen) = seen.filter(|&seen| is_worse(seen)) {
                numbers.hard_to_see += letters;
                tell(format!(
                    "{:?} has the contrast {seen}, not {good:?}",
                    part.said()
                ));
            }
        }
    }
}

/// The rectangle around these.
pub(crate) fn around(places: impl Iterator<Item = Rect>) -> Rect {
    let edges = places.map(|at| [at[0], at[1], right(at), bottom(at)]);
    let edges = edges.reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    });
    let [left, top, right, bottom] = edges.unwrap_or_default();
    [left, top, right - left, bottom - top]
}

/// Whether something is elsewhere sideways, or much wider or narrower: more than by the
/// `slack`. Text at the right or in the middle keeps its right edge or middle when another
/// font makes it wider.
pub(crate) fn has_moved(system: Rect, own: Rect, slack: f64) -> bool {
    let wider = (own[2] - system[2]).abs() - slack;
    sideways(system, own) > MOVED || (wider > WIDER && wider > system[2] / 4.0)
}

fn sideways(before: Rect, now: Rect) -> f64 {
    let left = now[0] - before[0];
    let far = right(now) - right(before);
    let middle = f64::midpoint(left, far);
    left.abs().min(far.abs()).min(middle.abs())
}

/// Whether a text comes after another one for a person who reads: right of all of it, as in
/// the next cell of a table, or after its last line.
fn comes_after(before: Lines, text: Lines) -> bool {
    let (last, first) = (before.last, text.first);
    let side = usize::from(!on_one_line(last, first));
    first[0] >= right(before.whole) - 2.0 || first[side] > last[side]
}

/// Finds texts that changed sides with the text before them in the page's HTML.
fn judge_order(
    texts: &[Pair],
    runs: &[Run],
    footer: Option<Footer>,
    numbers: &mut Numbers,
    tell: Tell<'_>,
) {
    // Names in Hebrew stay in one run even when they changed sides.
    for two in runs.iter().flat_map(|run| run.0.windows(2)) {
        let system = comes_after(two[0].system, two[1].system);
        let own = comes_after(two[0].own, two[1].own);
        if own != system && two.iter().all(Part::is_hebrew) {
            numbers.excepted.hebrew += two[1].words.len();
        }
    }
    for runs in runs.windows(2) {
        let (Some(before), Some(text)) = (runs[0].0.last(), runs[1].0.first()) else {
            continue;
        };
        let system = comes_after(before.system, text.system);
        if comes_after(before.own, text.own) == system {
            continue;
        }
        // In one column each text is below the one before.
        let in_footer = |part| footer.is_some_and(|footer| footer.has(texts, part));
        if !system && in_footer(before) && in_footer(text) {
            numbers.excepted.footer += text.words.len();
            continue;
        }
        numbers.out_of_order += 1;
        let (one, other) = (before.said(), text.said());
        tell(format!("{other:?} is on the other side of {one:?}"));
    }
}

/// Finds words that are over others or over a picture where the system engine keeps them
/// apart.
fn judge_overlaps(
    both: &[Both],
    system: &Layout,
    own: &Opened,
    numbers: &mut Numbers,
    tell: Tell<'_>,
) {
    let system_shares = shares_under(both, |one| one.system);
    let own_shares = shares_under(both, |one| one.own);
    let system_pictures = drawn(system);
    let own_pictures = drawn(&own.layout);
    for ((one, system), own) in both.iter().zip(system_shares).zip(own_shares) {
        let over_words = own > OVER && own - system > MORE_OVER;
        let over_picture =
            is_over(one.own, &own_pictures) && !is_over(one.system, &system_pictures);
        if over_words || over_picture {
            numbers.overlapping += 1;
            tell(format!("{:?} overlaps something", one.own.text));
        }
    }
}

/// For each word, the largest share of its height that another one is over.
fn shares_under<'a>(both: &[Both<'a>], word: fn(&Both<'a>) -> &'a Word<'a>) -> Vec<f64> {
    let mut shares = vec![0.0; both.len()];
    let all = both.iter().enumerate();
    let mut pieces: Vec<(usize, Rect)> = all
        .flat_map(|(number, one)| word(one).pieces.iter().map(move |&piece| (number, piece)))
        .collect();
    pieces.sort_by(|(_, a), (_, b)| a[1].total_cmp(&b[1]));
    for (at, &(word, a)) in pieces.iter().enumerate() {
        let next = pieces[at + 1..].iter();
        for &(other, b) in next.take_while(|(_, b)| b[1] < bottom(a)) {
            let across = right(a).min(right(b)) - a[0].max(b[0]);
            if word == other || across <= 2.0 {
                continue;
            }
            let share = (bottom(a).min(bottom(b)) - b[1]) / a[3].min(b[3]);
            for word in [word, other] {
                shares[word] = share.max(shares[word]);
            }
        }
    }
    shares
}

/// Where each `<img>` is that has a picture to show.
fn drawn(layout: &Layout) -> Vec<Rect> {
    let images = layout.pictures.iter().filter(|picture| {
        let is_seen = matches!(picture.place.shown, Shown::Yes | Shown::Covered);
        picture.kind == PictureKind::Image && picture.own.is_some() && is_seen
    });
    images.map(|picture| picture.place.at).collect()
}

fn is_over(word: &Word, pictures: &[Rect]) -> bool {
    word.pieces.iter().any(|piece| {
        let (x, y) = (piece[0] + piece[2] / 2.0, piece[1] + piece[3] / 2.0);
        let has = |at: &Rect| (at[0]..right(*at)).contains(&x) && (at[1]..bottom(*at)).contains(&y);
        pictures.iter().any(has)
    })
}

/// Compares the pictures of the contents: every `<img>` that shows one.
fn judge_pictures(
    system: &Layout,
    own: &Opened,
    both: &[Both],
    numbers: &mut Numbers,
    tell: Tell<'_>,
) {
    let theirs = system.pictures.iter();
    let theirs = theirs.filter(|picture| picture.kind == PictureKind::Image);
    let theirs: Vec<&Picture> = theirs.collect();
    let ours: Vec<(&Picture, f64)> = own
        .layout
        .pictures
        .iter()
        .zip(own.cut_pictures.iter().copied())
        .collect();
    // With a `srcset` the system engine can show another file than `src` names.
    let same = |a: usize, b: usize| theirs[a].alt == ours[b].0.alt;
    for (a, b) in align(theirs.len(), ours.len(), &same) {
        let Some(system) = a.map(|a| theirs[a]) else {
            continue;
        };
        let [_, _, width, height] = system.place.at;
        let shows = system.place.shown == Shown::Yes && system.own.is_some();
        if !shows || width <= SPACER || height <= SPACER {
            continue;
        }
        numbers.pictures += 1;
        let address = &system.address;
        let is_unsized = |address: &String| {
            own.other_pictures.contains(address) && own.unsized_pictures.contains(address)
        };
        // One of a kind that the own engine does not have only keeps its space.
        let ours = b.map(|b| ours[b]).filter(|(picture, _)| {
            let is_there = picture.own.is_some() || own.other_pictures.contains(&picture.address);
            picture.place.shown == Shown::Yes && is_there
        });
        let Some((picture, cut)) = ours else {
            // It is not in the list, so it is known by the address alone.
            if is_unsized(address) {
                numbers.excepted.unsized_pictures += 1;
                continue;
            }
            numbers.pictures_missing += 1;
            tell(format!("the picture {address} is missing"));
            continue;
        };
        let is_unsized = is_unsized(&picture.address);
        let (system, own) = (system.place.at, picture.place.at);
        let is_placed = sideways(system, own) <= MOVED && drift(system, own, both) <= PICTURE_MOVED;
        let is_sized = !is_resized(system[2], own[2]) && !is_resized(system[3], own[3]);
        // Another size moves its left edge if it stands on the right, and its top on a line.
        let end = |place: Rect| [place[0], place[1] + place[3], place[2], 0.0];
        let is_beside = is_placed
            || (sideways(system, own) <= MOVED
                && drift(end(system), end(own), both) <= PICTURE_MOVED);
        if is_unsized && !is_sized && is_beside && cut <= MOST_CUT {
            numbers.excepted.unsized_pictures += 1;
        } else if !is_sized || !is_placed || cut > MOST_CUT {
            numbers.pictures_misplaced += 1;
            tell(format!(
                "the picture {address} is at {own:.0?}, not {system:.0?}, and {cut} of it cut off"
            ));
        }
    }
}

/// Whether the side of a picture has another length.
pub(crate) fn is_resized(before: f64, now: f64) -> bool {
    let apart = (now - before).abs();
    apart > 8.0 && apart > before / 10.0
}

/// How much further up or down a picture is from the text that is nearest to it.
fn drift(system: Rect, own: Rect, both: &[Both]) -> f64 {
    let place = |word: &Word| word.pieces.first().copied().unwrap_or_default();
    let apart = |word: Rect| {
        let gap = |side: usize| {
            let (start, end) = (system[side], system[side] + system[side + 2]);
            let (first, last) = (word[side], word[side] + word[side + 2]);
            (first - end).max(start - last).max(0.0)
        };
        gap(0) + gap(1)
    };
    let starts = both.chunk_by(|a, b| a.text == b.text).map(|words| words[0]);
    let nearest = starts.min_by(|a, b| apart(place(a.system)).total_cmp(&apart(place(b.system))));
    let down = nearest.map_or(0.0, |word| place(word.own)[1] - place(word.system)[1]);
    (own[1] - system[1] - down).abs()
}
