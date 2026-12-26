//! Compares what the own engine shows for a saved page with the system engine's recording,
//! by the rules of issue #190. `engine/tests/saved-pages/README.md` explains them.
//!
//! The own engine has other fonts than many pages ask for, so lines can end at other words.
//! That moves words inside a paragraph without anything being wrong. So places are judged
//! for a whole text at a time, and a text that only goes on where the one before it ends is
//! where that one is.

use crate::own::Opened;
use crate::recording::{Layout, Picture, PictureKind, Shown};
use own_engine::EmptyBoxes;

/// More than this of the page's letters out of place, in percent, fails it.
const MOST_OUT_OF_PLACE: usize = 10;
/// The same for letters that are hard to see.
const MOST_HARD_TO_SEE: usize = 5;

/// A text is out of place if it moved sideways by more than this, in CSS pixels, ...
const MOVED: f64 = 24.0;
/// ... or if its width changed by more than this and more than a quarter. As in the
/// research that chose the 10% (issue #177).
const WIDER: f64 = 40.0;

/// Text is hard to see below this contrast, which WCAG asks of large letters, ...
const LEAST_CONTRAST: f64 = 3.0;
/// ... if the system engine's is at least this many times better.
const BETTER: f64 = 1.5;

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
    /// Words with other words over them.
    pub overlapping: usize,
    pub cut_off: usize,
    /// Texts on the other side of the text before them.
    pub out_of_order: usize,
    /// Those of the contents.
    pub pictures: usize,
    pub pictures_missing: usize,
    pub pictures_misplaced: usize,
    /// What would have counted, in words.
    pub excepted: Excepted,
}

/// The accepted exceptions (issue #187). A new one needs the owner's agreement and a reason.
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
    let columns = is_gov_uk(address);
    let texts = pairs(system, own, columns);
    let both = count_words(&texts, &mut numbers, tell);
    judge_places(&texts, &both, &mut numbers, tell);
    judge_order(&texts, &both, &mut numbers, tell);
    judge_overlaps(&both, &mut numbers, tell);
    judge_pictures(system, own, &both, &mut numbers, tell);
    numbers
}

fn is_gov_uk(address: &str) -> bool {
    let address = web_address::WebAddress::parse(address).ok();
    let host = address.and_then(|address| Some(address.host()?.to_string()));
    host.is_some_and(|host| host == "www.gov.uk")
}

/// Left, top, width and height.
type Rect = [f64; 4];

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
    boxes: EmptyBoxes,
}

impl Word<'_> {
    fn is_shown(&self) -> bool {
        self.shown == Some(Shown::Yes)
    }

    fn letters(&self) -> usize {
        self.text.chars().count()
    }

    fn is_hebrew(&self) -> bool {
        let hebrew = |c| matches!(c, '\u{590}'..='\u{5ff}' | '\u{fb1d}'..='\u{fb4f}');
        self.text.contains(hebrew)
    }
}

fn words<'a>(layout: &'a Layout, text: usize, boxes: Option<&[EmptyBoxes]>) -> Vec<Word<'a>> {
    let mut words: Vec<Word<'a>> = Vec::new();
    for (number, (written, place)) in layout.texts[text].words.iter().enumerate() {
        if !written.is_empty() || words.is_empty() {
            words.push(Word {
                text: written,
                pieces: Vec::new(),
                shown: place.map(|place| place.shown),
                boxes: EmptyBoxes::None,
            });
        }
        let Some(word) = words.last_mut() else {
            continue;
        };
        word.pieces.extend(place.map(|place| place.at));
        let more = boxes.and_then(|boxes| boxes.get(number)).copied();
        if word.boxes == EmptyBoxes::None {
            word.boxes = more.unwrap_or_default();
        }
    }
    words
}

/// The same text in both engines. One that only one of them has is empty in the other.
struct Pair<'a> {
    system: Vec<Word<'a>>,
    own: Vec<Word<'a>>,
    contrast: [Option<f64>; 2],
    over_picture: [bool; 2],
    /// In the system engine it is in a closed `<details>`.
    is_closed: bool,
    excuse: Option<Excuse>,
}

/// Why a text may be out of place or out of order.
#[derive(Clone, Copy)]
enum Excuse {
    Footer,
    EmptyBoxes,
    Hebrew,
}

impl Excepted {
    fn of(&mut self, excuse: Excuse) -> &mut usize {
        match excuse {
            Excuse::Footer => &mut self.footer,
            Excuse::EmptyBoxes => &mut self.empty_boxes,
            Excuse::Hebrew => &mut self.hebrew,
        }
    }
}

fn pairs<'a>(system: &'a Layout, own: &'a Opened, columns: bool) -> Vec<Pair<'a>> {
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
        let of_system = a.map(|a| words(system, a, None)).unwrap_or_default();
        let of_own = b.map(|b| words(&own.layout, b, note.map(|n| &n.boxes[..])));
        let of_own = of_own.unwrap_or_default();
        let texts = [a.map(|a| &system.texts[a]), b.map(|b| &own.layout.texts[b])];
        let excuse = if columns && note.is_some_and(|note| note.in_footer) {
            Some(Excuse::Footer)
        } else if of_own.iter().any(Word::is_hebrew) {
            Some(Excuse::Hebrew)
        } else if of_own.iter().any(|w| w.boxes == EmptyBoxes::NoFontHasIt) {
            Some(Excuse::EmptyBoxes)
        } else {
            None
        };
        Pair {
            contrast: texts.map(|text| text.and_then(|text| text.contrast)),
            over_picture: texts.map(|text| text.is_some_and(|text| text.over_picture)),
            is_closed: texts[0].is_some_and(|text| text.size.is_none()),
            system: of_system,
            own: of_own,
            excuse,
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
                    match own.boxes {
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

/// Groups the words of each text.
fn by_text<'b, 'a>(both: &'b [Both<'a>]) -> impl Iterator<Item = (usize, &'b [Both<'a>])> {
    let mut start = 0;
    both.chunk_by(|a, b| a.text == b.text).map(move |words| {
        start += words.len();
        (start - words.len(), words)
    })
}

/// One engine's places of the words that both show.
struct Side {
    first: Vec<Rect>,
    last: Vec<Rect>,
    /// The right end of the words that follow each other on the line of this one's start.
    line_end: Vec<f64>,
}

impl Side {
    fn new<'a>(both: &[Both<'a>], word: fn(&Both<'a>) -> &'a Word<'a>) -> Side {
        let piece = |one: &Both<'a>, last: bool| {
            let pieces = &word(one).pieces;
            let piece = if last { pieces.last() } else { pieces.first() };
            piece.copied().unwrap_or_default()
        };
        let first: Vec<Rect> = both.iter().map(|one| piece(one, false)).collect();
        let last: Vec<Rect> = both.iter().map(|one| piece(one, true)).collect();
        let mut line_end: Vec<f64> = first.iter().map(|&rect| right(rect)).collect();
        for at in (1..both.len()).rev() {
            let is_whole = word(&both[at - 1]).pieces.len() == 1;
            if is_whole && goes_on(last[at - 1], first[at]) {
                line_end[at - 1] = line_end[at - 1].max(line_end[at]);
            }
        }
        Side {
            first,
            last,
            line_end,
        }
    }

    fn goes_on(&self, at: usize) -> bool {
        goes_on(self.last[at - 1], self.first[at])
    }

    /// Whether the word starts a new line because it had no room on the one before, which
    /// has at least the room that the `other` engine used: words went on to there.
    fn had_to_wrap(&self, at: usize, other: &Side) -> bool {
        let (before, word) = (self.last[at - 1], self.first[at]);
        let height = before[3];
        let is_below = (before[1] + height * 0.5..before[1] + height * 3.0).contains(&word[1]);
        let needed = right(before) + height * 0.5 + word[2];
        is_below && needed + MOVED >= other.line_end[at]
    }
}

/// Whether a word is on the same line right after another, with no more than a wide space
/// between them.
fn goes_on(before: Rect, word: Rect) -> bool {
    let gap = word[0] - right(before);
    on_one_line(before, word) && (-2.0..=before[3].max(word[3])).contains(&gap)
}

fn on_one_line(a: Rect, b: Rect) -> bool {
    let (small, large) = if a[3] < b[3] { (a, b) } else { (b, a) };
    (large[1]..bottom(large)).contains(&(small[1] + small[3] / 2.0))
}

fn judge_places(texts: &[Pair], both: &[Both], numbers: &mut Numbers, tell: Tell<'_>) {
    let system = Side::new(both, |one| one.system);
    let own = Side::new(both, |one| one.own);
    // Whether the text before is out of place.
    let mut is_out = false;
    for (start, words) in by_text(both) {
        let text = &texts[words[0].text];
        let letters = words.iter().map(|one| one.own.letters()).sum::<usize>();
        let continues = start > 0
            && match (system.goes_on(start), own.goes_on(start)) {
                (true, true) => true,
                (true, false) => own.had_to_wrap(start, &system),
                (false, true) => system.had_to_wrap(start, &own),
                (false, false) => false,
            };
        let [before, now] = [
            around(words.iter().map(|one| one.system)),
            around(words.iter().map(|one| one.own)),
        ];
        is_out = if continues {
            is_out
        } else {
            has_moved(before, now)
        };
        if is_out {
            match text.excuse {
                Some(excuse) => *numbers.excepted.of(excuse) += words.len(),
                None => {
                    numbers.out_of_place += letters;
                    tell(format!(
                        "{:?} is at {now:.0?}, not {before:.0?}",
                        said(words)
                    ));
                }
            }
        }
        let [good, seen] = text.contrast;
        let lost_picture = text.over_picture == [true, false];
        let is_worse = |seen: f64| good.is_none_or(|good| good >= seen * BETTER) || lost_picture;
        if let Some(seen) = seen.filter(|&seen| seen < LEAST_CONTRAST && is_worse(seen)) {
            numbers.hard_to_see += letters;
            tell(format!(
                "{:?} has the contrast {seen}, not {good:?}",
                said(words)
            ));
        }
    }
}

/// The start of a text.
fn said(words: &[Both]) -> String {
    let words: Vec<&str> = words.iter().take(8).map(|one| one.own.text).collect();
    words.join(" ")
}

/// The rectangle around these words, each of which has a place.
fn around<'a>(words: impl Iterator<Item = &'a Word<'a>>) -> Rect {
    let edges = words.flat_map(|word| &word.pieces).fold(
        [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
        |[left, top, far, low], &piece| {
            [
                left.min(piece[0]),
                top.min(piece[1]),
                far.max(right(piece)),
                low.max(bottom(piece)),
            ]
        },
    );
    [edges[0], edges[1], edges[2] - edges[0], edges[3] - edges[1]]
}

/// Whether something is elsewhere sideways, or much wider or narrower. Text at the right or
/// in the middle keeps its right edge or middle when another font makes it wider.
fn has_moved(before: Rect, now: Rect) -> bool {
    let wider = (now[2] - before[2]).abs();
    let moved = sideways(before, now);
    moved > MOVED || (wider > WIDER && wider > before[2] / 4.0)
}

fn sideways(before: Rect, now: Rect) -> f64 {
    let left = now[0] - before[0];
    let far = right(now) - right(before);
    let middle = f64::midpoint(left, far);
    left.abs().min(far.abs()).min(middle.abs())
}

/// Where a word is from the one before it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Right,
    Left,
    Below,
    Above,
}

impl Way {
    fn from(before: Rect, word: Rect) -> Way {
        let is_past = |a: f64, b: f64| a > b;
        if on_one_line(before, word) {
            if is_past(word[0], before[0]) {
                Way::Right
            } else {
                Way::Left
            }
        } else if is_past(word[1], before[1]) {
            Way::Below
        } else {
            Way::Above
        }
    }

    fn opposite(self) -> Way {
        match self {
            Way::Right => Way::Left,
            Way::Left => Way::Right,
            Way::Below => Way::Above,
            Way::Above => Way::Below,
        }
    }
}

/// Finds texts that changed sides with the text before them in the page's HTML.
fn judge_order(texts: &[Pair], both: &[Both], numbers: &mut Numbers, tell: Tell<'_>) {
    let ways = |before: &Word, word: &Word| {
        let before = before.pieces.last().copied().unwrap_or_default();
        Way::from(before, word.pieces.first().copied().unwrap_or_default())
    };
    for (start, words) in by_text(both) {
        let Some(before) = start.checked_sub(1).map(|at| both[at]) else {
            continue;
        };
        let system = ways(before.system, words[0].system);
        if ways(before.own, words[0].own) != system.opposite() {
            continue;
        }
        let excuses = [before.text, words[0].text].map(|text| texts[text].excuse);
        match excuses[0].or(excuses[1]) {
            // Only its width is another one.
            Some(excuse @ (Excuse::Footer | Excuse::Hebrew)) => {
                *numbers.excepted.of(excuse) += 1;
            }
            _ => {
                numbers.out_of_order += 1;
                let (one, other) = (before.own.text, said(words));
                tell(format!("{other:?} is on the other side of {one:?}"));
            }
        }
    }
}

/// Finds words with others over them that the system engine keeps apart.
fn judge_overlaps(both: &[Both], numbers: &mut Numbers, tell: Tell<'_>) {
    let pieces = |word: fn(&Both<'_>) -> Vec<Rect>| {
        let all = both.iter().enumerate();
        let all = all.flat_map(|(number, one)| {
            let pieces = word(one).into_iter();
            pieces.map(move |piece| (number, piece))
        });
        overlapping(both.len(), all.collect())
    };
    let system = pieces(|one| one.system.pieces.clone());
    let own = pieces(|one| one.own.pieces.clone());
    for ((one, system), own) in both.iter().zip(system).zip(own) {
        if own && !system {
            numbers.overlapping += 1;
            tell(format!("{:?} overlaps other text", one.own.text));
        }
    }
}

/// Which of so many words overlap another one. Lines may be so close that the room for
/// their letters overlaps a little.
fn overlapping(count: usize, mut pieces: Vec<(usize, Rect)>) -> Vec<bool> {
    let mut found = vec![false; count];
    pieces.sort_by(|(_, a), (_, b)| a[1].total_cmp(&b[1]));
    for (at, &(word, a)) in pieces.iter().enumerate() {
        let next = pieces[at + 1..].iter();
        for &(other, b) in next.take_while(|(_, b)| b[1] < bottom(a)) {
            let across = right(a).min(right(b)) - a[0].max(b[0]);
            let down = bottom(a).min(bottom(b)) - b[1];
            if word != other && across > 2.0 && down > 0.4 * a[3].min(b[3]) {
                found[word] = true;
                found[other] = true;
            }
        }
    }
    found
}

/// Compares the pictures of the contents: every `<img>` that shows one.
fn judge_pictures(
    system: &Layout,
    own: &Opened,
    both: &[Both],
    numbers: &mut Numbers,
    tell: Tell<'_>,
) {
    let images = |layout: &'_ Layout| -> Vec<Picture> {
        let images = layout.pictures.iter();
        let images = images.filter(|picture| picture.kind == PictureKind::Image);
        images.cloned().collect()
    };
    let (system, ours) = (images(system), images(&own.layout));
    // With a `srcset` the system engine can show another file than `src` names.
    let same = |a: usize, b: usize| system[a].alt == ours[b].alt;
    for (a, b) in align(system.len(), ours.len(), &same) {
        let Some(good) = a.map(|a| &system[a]) else {
            continue;
        };
        let [_, _, width, height] = good.place.at;
        let shows = good.place.shown == Shown::Yes && good.own.is_some();
        if !shows || width <= SPACER || height <= SPACER {
            continue;
        }
        numbers.pictures += 1;
        let is_other_kind = own.other_pictures.contains(&good.address);
        let ours = b.map(|b| &ours[b]);
        let ours = ours.filter(|p| p.place.shown == Shown::Yes);
        let Some(ours) = ours.filter(|p| p.own.is_some() || is_other_kind) else {
            numbers.pictures_missing += 1;
            tell(format!("the picture {} is missing", good.address));
            continue;
        };
        let (before, now) = (good.place.at, ours.place.at);
        let is_sized = |side: usize| {
            let apart = (now[side] - before[side]).abs();
            apart <= 8.0 || apart <= before[side] / 10.0
        };
        let is_placed = sideways(before, now) <= MOVED && drift(before, now, both) <= PICTURE_MOVED;
        if !is_sized(2) || !is_sized(3) || !is_placed {
            numbers.pictures_misplaced += 1;
            let address = &good.address;
            tell(format!(
                "the picture {address} is at {now:.0?}, not {before:.0?}"
            ));
        }
    }
}

/// How much further up or down a picture is from the text that is nearest to it.
fn drift(before: Rect, now: Rect, both: &[Both]) -> f64 {
    let place = |word: &Word| word.pieces.first().copied().unwrap_or_default();
    let apart = |word: Rect| {
        let gap = |from: usize| {
            let (start, end) = (before[from], before[from] + before[from + 2]);
            let (first, last) = (word[from], word[from] + word[from + 2]);
            (first - end).max(start - last).max(0.0)
        };
        gap(0) + gap(1)
    };
    let starts = by_text(both).map(|(_, words)| words[0]);
    let nearest = starts.min_by(|a, b| apart(place(a.system)).total_cmp(&apart(place(b.system))));
    let down = nearest.map_or(0.0, |word| place(word.own)[1] - place(word.system)[1]);
    (now[1] - before[1] - down).abs()
}
