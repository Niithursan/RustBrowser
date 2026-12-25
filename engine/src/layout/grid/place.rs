//! Which rows and columns each item of a grid is in (CSS Grid 1 section 8).
//!
//! A grid has at most [`MOST_TRACKS`] rows and as many columns, and a page can ask for
//! that many with a few bytes, so nothing here goes over all of them. Repeated tracks
//! stay a pattern and how often it is repeated, and what cells are taken is kept only
//! for the rows that something is in. The work on that has a limit too.

use crate::style::grid::{Areas, GridFlow, GridLine, MOST_TRACKS, Times, TrackList};
use std::collections::HashMap;
use std::sync::Arc;

const MOST: i32 = MOST_TRACKS.cast_signed();

/// How often a grid may look at a piece of 64 cells for each of its items, and how
/// often besides. Past it, what is left goes in rows of its own.
const LOOKS_FOR_ITEM: usize = 1000;
const LOOKS: usize = 10_000;

/// The lines that something is between, from 0.
pub(super) type Lines = [u32; 2];

/// A part of a template: a pattern of tracks that is there so often.
#[derive(Clone, Copy, Debug)]
pub(super) struct Part {
    pub first: u32,
    pub length: u32,
    pub times: u32,
    /// What no item is in takes no room.
    pub fits: bool,
}

impl Part {
    pub fn end(&self) -> u32 {
        let tracks = u64::from(self.first) + u64::from(self.length) * u64::from(self.times);
        u32::try_from(tracks).unwrap_or(u32::MAX).min(MOST_TRACKS)
    }
}

/// Lines with one name: these offsets after `first`, over again every `period` lines.
#[derive(Debug)]
struct Chunk {
    /// How many lines have the name before these.
    before: u32,
    first: i32,
    period: u32,
    times: u32,
    /// From 1 to `period`.
    offsets: Vec<u32>,
}

impl Chunk {
    fn count(&self) -> u32 {
        let offsets = u32::try_from(self.offsets.len()).unwrap_or(u32::MAX);
        self.times.saturating_mul(offsets)
    }

    fn nth(&self, n: u32) -> Option<i32> {
        let offsets = u32::try_from(self.offsets.len()).ok()?;
        let offset = self.offsets.get((n % offsets) as usize)?;
        let line = u64::from(n / offsets) * u64::from(self.period) + u64::from(*offset);
        Some(
            self.first
                .saturating_add(i32::try_from(line).unwrap_or(i32::MAX)),
        )
    }

    /// How many of its lines are before this one.
    fn before(&self, line: i32) -> u32 {
        let Ok(after) = u32::try_from(line.saturating_sub(self.first)) else {
            return 0;
        };
        let whole = (after.saturating_sub(1) / self.period.max(1)).min(self.times);
        let offsets = u32::try_from(self.offsets.len()).unwrap_or(u32::MAX);
        let mut count = whole.saturating_mul(offsets);
        if whole < self.times {
            let rest = after - whole * self.period;
            let some = self.offsets.partition_point(|offset| *offset < rest);
            count += u32::try_from(some).unwrap_or(0);
        }
        count
    }
}

/// The lines with one name, in order: those of the template, and the side of an area.
struct Named<'e> {
    chunks: &'e [Chunk],
    area: Option<i32>,
}

impl Named<'_> {
    fn in_chunks(&self) -> u32 {
        self.chunks
            .last()
            .map_or(0, |last| last.before + last.count())
    }

    fn chunks_before(&self, line: i32) -> u32 {
        let at = self.chunks.partition_point(|chunk| chunk.first < line);
        let chunk = at.checked_sub(1).and_then(|at| self.chunks.get(at));
        chunk.map_or(0, |chunk| chunk.before + chunk.before(line))
    }

    /// The side of the area, unless the template gives that line the same name.
    fn extra(&self) -> Option<i32> {
        self.area
            .filter(|&line| self.chunks_before(line + 1) == self.chunks_before(line))
    }

    fn count(&self) -> u32 {
        self.in_chunks() + u32::from(self.extra().is_some())
    }

    fn before(&self, line: i32) -> u32 {
        let extra = self.extra().is_some_and(|extra| extra < line);
        self.chunks_before(line) + u32::from(extra)
    }

    fn nth(&self, mut n: u32) -> Option<i32> {
        if let Some(extra) = self.extra() {
            let before = self.chunks_before(extra);
            if n == before {
                return Some(extra);
            }
            n -= u32::from(n > before);
        }
        let at = self.chunks.partition_point(|chunk| chunk.before <= n);
        let chunk = self.chunks.get(at.checked_sub(1)?)?;
        let n = n - chunk.before;
        (n < chunk.count()).then(|| chunk.nth(n))?
    }
}

/// The rows or the columns that a page names itself, which lines are counted from.
#[derive(Debug, Default)]
pub(super) struct Explicit {
    pub parts: Vec<Part>,
    /// How many tracks those are, and how many with those that only have an area.
    pub template: u32,
    pub tracks: u32,
    names: HashMap<Arc<str>, Vec<Chunk>>,
    areas: HashMap<Arc<str>, Lines>,
}

/// Where a line that a page wrote is.
enum Spot {
    Auto,
    Line(i32),
    Span(u32),
    SpanTo(u32, Arc<str>),
}

/// Where an item goes along one axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Place {
    /// Between these lines, counted from the start of the explicit grid.
    At(i32, i32),
    /// Wherever there is room for so many tracks.
    Anywhere(u32),
}

impl Explicit {
    /// The tracks of a template. `fitted` is how often tracks are there that are
    /// repeated as often as they fit.
    pub fn new(
        list: Option<&TrackList>,
        areas: Option<&Areas>,
        axis: usize,
        fitted: u32,
    ) -> Explicit {
        let mut explicit = Explicit::default();
        for part in list.iter().flat_map(|list| &list.parts) {
            if explicit.template >= MOST_TRACKS {
                break;
            }
            let length = u32::try_from(part.sizes.len())
                .unwrap_or(MOST_TRACKS)
                .max(1);
            let times = match part.times {
                Times::Number(times) => times,
                Times::Fill | Times::Fit => fitted,
            };
            let room = (MOST_TRACKS - explicit.template).div_ceil(length);
            let part = Part {
                first: explicit.template,
                length,
                times: times.min(room),
                fits: part.times == Times::Fit,
            };
            explicit.template = part.end();
            explicit.parts.push(part);
        }
        let with_areas = areas.map_or(0, |areas| [areas.columns, areas.rows][axis]);
        explicit.tracks = explicit.template.max(with_areas.min(MOST_TRACKS));
        explicit
    }

    /// Makes the lines known by their names.
    pub fn name(&mut self, list: Option<&TrackList>, areas: Option<&Areas>, axis: usize) {
        let parts = list.map_or(&[][..], |list| &list.parts);
        // Of the line where a part starts, or where the last one ends.
        let start_names = |at: usize| {
            let part = parts.get(at).filter(|_| at < self.parts.len());
            let own = part.and_then(|part| part.names.first());
            let before = list.and_then(|list| list.between.get(at));
            before.into_iter().chain(own).flatten()
        };
        let mut names: HashMap<Arc<str>, Vec<Chunk>> = HashMap::new();
        let mut add = |name: &Arc<str>, first: i32, period: u32, times: u32, offset: u32| {
            let chunks = names.entry(Arc::clone(name)).or_default();
            match chunks.last_mut() {
                Some(chunk) if chunk.first == first => {
                    if chunk.offsets.last() != Some(&offset) {
                        chunk.offsets.push(offset);
                    }
                }
                last => {
                    let before = last.map_or(0, |last| last.before + last.count());
                    chunks.push(Chunk {
                        before,
                        first,
                        period,
                        times,
                        offsets: vec![offset],
                    });
                }
            }
        };
        for name in start_names(0) {
            add(name, -1, 1, 1, 1);
        }
        for (at, part) in self.parts.iter().enumerate() {
            let Some(written) = parts.get(at) else {
                break;
            };
            let first = part.first.cast_signed();
            let last = part.first + part.length * part.times.saturating_sub(1);
            // The last time is apart: what comes after it is another part.
            let again = part.times.saturating_sub(1);
            for (first, times) in [(first, again), (last.cast_signed(), 1)] {
                if times == 0 {
                    continue;
                }
                for (offset, names) in (1..=part.length).zip(written.names.iter().skip(1)) {
                    for name in names {
                        add(name, first, part.length, times, offset);
                    }
                }
            }
            if again > 0 {
                for name in written.names.first().into_iter().flatten() {
                    add(name, first, part.length, again, part.length);
                }
            }
            for name in start_names(at + 1) {
                add(name, last.cast_signed(), part.length, 1, part.length);
            }
        }
        self.names = names;
        let named = areas.into_iter().flat_map(|areas| &areas.named);
        let named = named.map(|(name, lines)| (Arc::clone(name), lines[axis]));
        self.areas = named.collect();
    }

    fn named(&self, name: &str) -> Named<'_> {
        let side = |suffix: &str, side: usize| {
            let area = self.areas.get(name.strip_suffix(suffix)?)?;
            Some(area[side].min(MOST_TRACKS).cast_signed())
        };
        Named {
            chunks: self.names.get(name).map_or(&[], Vec::as_slice),
            area: side("-start", 0).or_else(|| side("-end", 1)),
        }
    }

    /// This one of the lines with a name. All lines outside the explicit grid have it.
    fn number_of(&self, number: i32, name: &str) -> i32 {
        let named = self.named(name);
        let count = named.count();
        let wanted = number.unsigned_abs();
        let past = || (wanted - count).min(MOST_TRACKS).cast_signed();
        if number > 0 {
            let line = wanted.checked_sub(1).filter(|_| wanted <= count);
            line.and_then(|n| named.nth(n))
                .unwrap_or_else(|| self.tracks.cast_signed() + past())
        } else {
            let line = count.checked_sub(wanted);
            line.and_then(|n| named.nth(n)).unwrap_or_else(|| -past())
        }
    }

    fn spot(&self, line: &GridLine, side: usize) -> Spot {
        match line {
            GridLine::Auto => Spot::Auto,
            GridLine::Number(number) if *number > 0 => Spot::Line(number - 1),
            GridLine::Number(number) => Spot::Line(self.tracks.cast_signed() + 1 + number),
            GridLine::NumberOf(number, name) => Spot::Line(self.number_of(*number, name)),
            GridLine::Named(name) => {
                let of_area = format!("{name}{}", ["-start", "-end"][side]);
                let of_area = self.named(&of_area).nth(0);
                Spot::Line(of_area.unwrap_or_else(|| self.number_of(1, name)))
            }
            GridLine::Span(tracks) => Spot::Span(*tracks),
            GridLine::SpanTo(number, name) => Spot::SpanTo(*number, Arc::clone(name)),
        }
    }

    /// The line this many lines with a name after `line`, or before it.
    fn reach(&self, line: i32, number: u32, name: &str, after: bool) -> i32 {
        let named = self.named(name);
        if after {
            let wanted = named.before(line.saturating_add(1)) + number - 1;
            let past = wanted.saturating_sub(named.count()).min(MOST_TRACKS);
            let past = self.tracks.cast_signed().max(line) + 1 + past.cast_signed();
            named.nth(wanted).unwrap_or(past)
        } else {
            let before = named.before(line);
            let found = before.checked_sub(number).and_then(|n| named.nth(n));
            let past = (number - before.min(number)).min(MOST_TRACKS).cast_signed();
            found.unwrap_or_else(|| line.min(0) - past)
        }
    }

    /// The lines an item is between, as far as that is said. Those of a box out of the
    /// flow stand for themselves.
    pub fn lines(&self, lines: &[GridLine; 2]) -> [Option<i32>; 2] {
        let spots = (self.spot(&lines[0], 0), self.spot(&lines[1], 1));
        let (start, end) = match spots {
            (Spot::Line(start), Spot::Line(end)) if start == end => (start, start + 1),
            (Spot::Line(start), Spot::Line(end)) => (start.min(end), start.max(end)),
            (Spot::Line(start), Spot::Span(tracks)) => (start, start + tracks.cast_signed()),
            (Spot::Line(start), Spot::SpanTo(number, name)) => {
                (start, self.reach(start, number, &name, true))
            }
            (Spot::Span(tracks), Spot::Line(end)) => (end - tracks.cast_signed(), end),
            (Spot::SpanTo(number, name), Spot::Line(end)) => {
                (self.reach(end, number, &name, false), end)
            }
            (Spot::Line(start), _) => return [Some(start), None],
            (_, Spot::Line(end)) => return [None, Some(end)],
            _ => return [None, None],
        };
        [Some(start), Some(end)]
    }

    pub fn place(&self, lines: &[GridLine; 2]) -> Place {
        match self.lines(lines) {
            [Some(start), Some(end)] => Place::At(start, end),
            [Some(start), None] => Place::At(start, start + 1),
            [None, Some(end)] => Place::At(end - 1, end),
            [None, None] => Place::Anywhere(match lines {
                [GridLine::Span(tracks), _] | [GridLine::Auto, GridLine::Span(tracks)] => *tracks,
                _ => 1,
            }),
        }
    }
}

/// Where everything in a grid went.
pub(super) struct Placed {
    /// How many tracks there are before the explicit ones, across and down.
    pub before: [u32; 2],
    pub tracks: [u32; 2],
    /// Of each item.
    pub areas: Vec<[Lines; 2]>,
}

/// Which cells are taken, for each row one bit a column. In a grid that fills one column
/// after the other, rows and columns change places here.
struct Taken {
    rows: Vec<Vec<u64>>,
    looks: usize,
    /// The first row and column that everything is before.
    end: [u32; 2],
}

impl Taken {
    /// The bits of the columns `lines` in the piece at `word`.
    fn mask(lines: Lines, word: usize) -> u64 {
        let first = word as u32 * 64;
        let below = |line: u32| match line.saturating_sub(first) {
            64.. => u64::MAX,
            bits => (1 << bits) - 1,
        };
        below(lines[1]) & !below(lines[0])
    }

    fn look(&mut self) -> bool {
        self.looks = self.looks.saturating_sub(1);
        self.looks > 0
    }

    /// The column after the last one that is taken in this area, if any is.
    fn blocked(&mut self, columns: Lines, rows: Lines) -> Option<u32> {
        let mut blocked = None;
        for row in rows[0]..rows[1] {
            for word in (columns[0] / 64..columns[1].div_ceil(64)).rev() {
                let word = word as usize;
                if !self.look() {
                    return blocked;
                }
                let Some(taken) = self.rows.get(row as usize) else {
                    return blocked;
                };
                let taken = taken.get(word).copied().unwrap_or(0) & Taken::mask(columns, word);
                if taken != 0 {
                    let column = word as u32 * 64 + 64 - taken.leading_zeros();
                    blocked = blocked.max(Some(column));
                    break;
                }
            }
        }
        blocked
    }

    fn take(&mut self, columns: Lines, rows: Lines) {
        self.end = [self.end[0].max(columns[1]), self.end[1].max(rows[1])];
        for row in rows[0]..rows[1] {
            let row = row as usize;
            if self.rows.len() <= row {
                self.rows.resize_with(row + 1, Vec::new);
            }
            let words = columns[1].div_ceil(64) as usize;
            if self.rows[row].len() < words {
                self.rows[row].resize(words, 0);
            }
            for word in (columns[0] / 64) as usize..words {
                if !self.look() {
                    return;
                }
                self.rows[row][word] |= Taken::mask(columns, word);
            }
        }
    }
}

/// An area from its first lines and how many tracks it covers, inside the grid.
fn within(first: u32, tracks: u32) -> Lines {
    let tracks = tracks.clamp(1, MOST_TRACKS);
    let first = first.min(MOST_TRACKS - tracks);
    [first, first + tracks]
}

/// Puts the items at these places in a grid that has these explicit tracks.
pub(super) fn place(items: &[[Place; 2]], explicit: [u32; 2], flow: GridFlow) -> Placed {
    let mut before = [0, 0];
    for (axis, before) in before.iter_mut().enumerate() {
        let starts = items.iter().filter_map(|item| match item[axis] {
            Place::At(start, _) => Some(start),
            Place::Anywhere(_) => None,
        });
        let first = starts.min().unwrap_or(0).min(0);
        *before = (-first).min(MOST - explicit[axis].cast_signed()).max(0);
    }
    // From here on lines are counted from the first one there is.
    let at = |item: usize, axis: usize| match items[item][axis] {
        Place::At(start, end) => {
            let start = (start + before[axis]).clamp(0, MOST - 1);
            let end = (end + before[axis]).clamp(start + 1, MOST);
            Ok([start.cast_unsigned(), end.cast_unsigned()])
        }
        Place::Anywhere(tracks) => Err(tracks),
    };
    let before = before.map(i32::cast_unsigned);
    // Without explicit tracks nothing holds the grid open up to the first line (Edge).
    let mut tracks = [0, 1].map(|axis| match explicit[axis] {
        0 => 0,
        explicit => explicit + before[axis],
    });
    let (across, down) = if flow.column { (1, 0) } else { (0, 1) };
    let mut areas: Vec<Option<[Lines; 2]>> = vec![None; items.len()];
    let anywhere = |item: &[Place; 2]| item.iter().any(|at| matches!(at, Place::Anywhere(_)));
    let mut taken = Taken {
        rows: Vec::new(),
        looks: LOOKS + LOOKS_FOR_ITEM * items.len(),
        end: [explicit[across] + before[across], 0],
    };
    let needs_cells = items.iter().any(anywhere);
    for (item, area) in areas.iter_mut().enumerate() {
        match (at(item, across), at(item, down)) {
            (Ok(columns), Ok(rows)) => {
                if needs_cells {
                    taken.take(columns, rows);
                }
                *area = Some([columns, rows]);
            }
            // The columns that are asked for are all there from the start.
            (Ok(columns), Err(_)) => taken.end[0] = taken.end[0].max(columns[1]),
            (Err(tracks), _) => taken.end[0] = taken.end[0].max(tracks.min(MOST_TRACKS)),
        }
    }

    // Those that are bound to a row fill it from the start.
    let mut filled: HashMap<Lines, u32> = HashMap::new();
    for (item, area) in areas.iter_mut().enumerate() {
        let (Err(tracks), Ok(rows)) = (at(item, across), at(item, down)) else {
            continue;
        };
        let from = filled.entry(if flow.dense { rows } else { [rows[0], 0] });
        let from = from.or_insert(0);
        let mut columns = within(*from, tracks);
        while let Some(next) = taken.blocked(columns, rows) {
            let same = columns;
            columns = within(next, tracks);
            if columns == same {
                break;
            }
        }
        if taken.looks == 0 {
            columns = within(taken.end[0], tracks);
        }
        // In a dense grid a smaller one could still fit before it.
        *from = if flow.dense { 0 } else { columns[1] };
        taken.take(columns, rows);
        *area = Some([columns, rows]);
    }

    let width = taken.end[0].clamp(1, MOST_TRACKS);
    let mut cursor = (0, 0);
    // Where the last one of the same shape went in a dense grid: nothing is free before.
    let mut searched: HashMap<(Option<u32>, u32, u32), (u32, u32)> = HashMap::new();
    for (item, area) in areas.iter_mut().enumerate() {
        let Err(height) = at(item, down) else {
            continue;
        };
        let height = height.clamp(1, MOST_TRACKS);
        let (locked, tracks) = match at(item, across) {
            Ok(columns) => (Some(columns[0]), columns[1] - columns[0]),
            Err(tracks) => (None, tracks.clamp(1, width)),
        };
        let shape = (locked, tracks, height);
        let (mut row, mut column) = if flow.dense {
            searched.get(&shape).copied().unwrap_or_default()
        } else {
            cursor
        };
        if let Some(locked) = locked {
            row += u32::from(locked < column);
            column = locked;
        }
        let last = MOST_TRACKS - height;
        while row <= last && taken.looks > 0 {
            if column + tracks > width {
                (row, column) = (row + 1, 0);
                continue;
            }
            let rows = [row, row + height];
            match taken.blocked([column, column + tracks], rows) {
                None => break,
                Some(_) if locked.is_some() => row += 1,
                Some(next) => column = next,
            }
        }
        if taken.looks == 0 {
            (row, column) = (taken.end[1], locked.unwrap_or(0));
        }
        cursor = (row.min(last), column.min(width - tracks));
        searched.insert(shape, cursor);
        let columns = [cursor.1, cursor.1 + tracks];
        let rows = [cursor.0, cursor.0 + height];
        taken.take(columns, rows);
        *area = Some([columns, rows]);
    }

    let areas: Vec<[Lines; 2]> = areas
        .into_iter()
        .map(|area| {
            let [minor, major] = area.unwrap_or([[0, 1], [0, 1]]);
            let area = if flow.column {
                [major, minor]
            } else {
                [minor, major]
            };
            for (tracks, lines) in tracks.iter_mut().zip(&area) {
                *tracks = (*tracks).max(lines[1]);
            }
            area
        })
        .collect();
    Placed {
        before,
        tracks: tracks.map(|tracks| tracks.min(MOST_TRACKS)),
        areas,
    }
}
