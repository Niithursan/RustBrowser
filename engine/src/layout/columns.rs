//! Columns (CSS Multi-column Layout and CSS Fragmentation).
//!
//! What is in a box with columns is first laid out as one strip, as wide as one column
//! ([`Strip`]). Once all of it is there, [`Layout::divide`] finds how tall the columns are and
//! where the strip is cut, and lines and boxes go to their columns. Nothing is laid out
//! again for that, so another height costs only another look at the list of what cannot be
//! cut ([`Contents`]).
//!
//! What the standard leaves open follows Edge, measured, as do the numbers in the tests:
//!
//! - Lines are never cut, and neither is what is laid out on its own: floats, flex containers,
//!   grids, tables, boxes out of the flow, boxes that scroll or cut with `hidden`, pictures
//!   and boxes with columns of their own. Edge divides some of those, which this does not. All
//!   that is different on purpose is in `engine/tests/edge-columns/README.md`.
//! - A cut leaves out the margins it falls into, but for the margin after a forced break.
//! - Balanced columns are as tall as a share of the strip if everything fits then, and
//!   otherwise as low as they can be.
//! - A box that is divided reaches down to the end of each column but its last.
//!
//! A box that was divided stays one box ([`super::BlockBox::parts`]).

use super::{BlockBox, Frame, Layout};
use crate::lines::SLACK;
use crate::style::Border;
use crate::style::columns::Break;
use crate::style::{ComputedStyle, Display};

/// How many columns all boxes of a page together can have something in, and into how many
/// parts their contents can be divided. Each box with columns has its share, whatever the
/// others need, so that how it looks goes by the page alone, and can have two whatever its share. In the last column that a box
/// can have is all that is left, and a box past the parts is drawn only where it starts.
const MOST_COLUMNS: usize = 100_000;
const MOST_PARTS: usize = 200_000;

/// How often a height is tried before the columns are as low as they will be: enough for the
/// last bit of any.
const TRIES: usize = 40;

/// One part of a box that is divided between columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slice {
    /// Where the corner of the whole box would be for this part of it to be in its place, from the
    /// corner of its first part.
    pub x: f32,
    pub y: f32,
    /// Which part it is, from the top of the whole box.
    pub from: f32,
    pub to: f32,
}

/// Columns beside each other.
#[derive(Clone, Copy, Debug)]
pub struct Spread {
    /// The left edge of the first.
    pub left: f32,
    pub width: f32,
    /// From one to the next.
    pub apart: f32,
}

impl Spread {
    /// The number of the column nearest to a place, with none before the first.
    pub fn nearest(&self, x: f32) -> usize {
        let gap = (self.apart - self.width) / 2.0;
        // Columns without any width can all be in one place.
        ((x - self.left + gap) / self.apart.max(f32::MIN_POSITIVE)).max(0.0) as usize
    }

    /// The number of the column that something of this width is in.
    pub fn of(&self, left: f32, width: f32) -> usize {
        // It can reach out of its column, but its middle hardly does.
        self.nearest(left + width.min(self.width) / 2.0)
    }
}

/// The lines between the columns of a box.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub border: Border,
    /// The middle of the first from the corner of the box, and how far apart they are.
    pub middle: f32,
    pub apart: f32,
    pub count: usize,
    /// How far from the upper and the lower edge of the box they stay: as its contents do, however
    /// tall it is made afterwards.
    pub above: f32,
    pub below: f32,
}

/// The columns that a box has room for.
#[derive(Clone, Copy, Debug)]
pub(super) struct Columns {
    pub count: u32,
    pub width: f32,
    pub gap: f32,
}

/// What is in a box with columns, in the order of the page.
#[derive(Clone, Copy, Debug)]
enum Part {
    /// A box starts that can be divided, with its margin above, and with so much border and
    /// padding at its top.
    Open {
        index: usize,
        flow: usize,
        margin: f32,
        above: f32,
    },
    /// It ends: with so much border and padding, below so much that nothing is in.
    Close {
        index: usize,
        flow: usize,
        below: f32,
        blank: f32,
    },
    /// A paragraph in this box.
    Lines {
        index: usize,
        from: usize,
        to: usize,
        orphans: u32,
        widows: u32,
    },
    /// The marker of this list item, one of its lines.
    Marker { index: usize, line: usize },
    /// A box that was laid out on its own.
    Whole {
        index: usize,
        flow: usize,
        margin: f32,
    },
    /// A box out of the flow, in [`Layout::outs`].
    Out { at: usize, on_line: bool },
}

#[derive(Debug)]
pub(super) struct Strip {
    columns: Columns,
    parts: Vec<Part>,
}

/// From the top of the strip's box, as everything here.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Interval {
    top: f32,
    bottom: f32,
}

/// A place where a new column starts whatever fits.
#[derive(Clone, Copy, Debug)]
struct Forced {
    /// Where what is before it ends, and where the column starts, which leaves out the
    /// margin before it but not the one after it.
    end: f32,
    start: f32,
}

#[derive(Clone, Copy, Debug)]
struct Text {
    /// Where it starts, with the edges of the boxes it is first in.
    top: f32,
    /// Its lines in [`Contents::lines`].
    from: usize,
    to: usize,
    orphans: usize,
    widows: usize,
}

/// Which rules a cut keeps. Those that cannot be kept give way in this order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Rule {
    /// `avoid`, `orphans` and `widows`.
    All,
    /// The latter two.
    Lines,
    /// The border and padding below the last thing in a box stay with it, and those at its
    /// top are not cut.
    Edges,
    /// Lines and whole boxes are never cut.
    Whole,
}

/// What is in the strip as far as cutting it goes.
#[derive(Debug, Default)]
struct Contents {
    /// What cannot be cut, and below that the same with more that should not be. Nothing in a
    /// list overlaps anything else in it.
    whole: Vec<Interval>,
    /// The same with the edges below it of the boxes that end with it, and edges at the top of
    /// boxes.
    edged: Vec<Interval>,
    kept: Vec<Interval>,
    /// Everything that is not a margin, by its top, with the lowest end so far.
    solid: Vec<Interval>,
    lines: Vec<Interval>,
    texts: Vec<Text>,
    forced: Vec<Forced>,
    /// The least height that keeps everything together that should be.
    tallest: f32,
}

/// The part of the strip that is in one column.
#[derive(Clone, Copy, Debug)]
struct Cut {
    start: f32,
    end: f32,
}

/// The strip with the columns it is cut into.
#[derive(Debug)]
struct Division {
    cuts: Vec<Cut>,
    /// The height of the columns.
    height: f32,
    /// Where the first starts.
    top: f32,
    /// From one column to the next.
    apart: f32,
}

/// What a strip that was divided says about the box with the columns.
pub(super) struct Divided {
    /// Where its contents end.
    pub bottom: f32,
    /// The right edge of the last column with something in it, if there are several.
    pub right: Option<f32>,
}

/// How far two places can be apart that are the same but for rounding.
fn slack(y: f32) -> f32 {
    SLACK / 2.0 + y.abs() * 5e-7
}

/// The larger of two numbers, as far as there are any.
fn higher(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    a.map_or(b, |a| Some(b.map_or(a, |b| a.max(b))))
}

/// The one of `groups`, which do not overlap, that `y` is in, unless it is at an edge.
fn around(groups: &[Interval], y: f32) -> Option<Interval> {
    let slack = slack(y);
    let after = groups.partition_point(|group| group.top < y - slack);
    let group = groups.get(after.checked_sub(1)?)?;
    (group.bottom > y + slack).then_some(*group)
}

/// Joins what overlaps.
fn joined(mut intervals: Vec<Interval>) -> Vec<Interval> {
    intervals.sort_by(|a, b| a.top.total_cmp(&b.top));
    let mut groups: Vec<Interval> = Vec::with_capacity(intervals.len());
    for next in intervals {
        match groups.last_mut() {
            Some(last) if next.top < last.bottom - slack(next.top) => {
                last.bottom = last.bottom.max(next.bottom);
            }
            _ => groups.push(next),
        }
    }
    groups
}

/// The list of [`Contents`] while the strip is gone through.
#[derive(Default)]
struct Reading {
    contents: Contents,
    whole: Vec<Interval>,
    edged: Vec<Interval>,
    kept: Vec<Interval>,
    /// The top of the outermost box that started after the last thing in the flow, and the
    /// margins above it.
    opened: Option<(f32, f32)>,
    /// What the boxes that ended and started since then say about a cut between them.
    says: Break,
    /// The last thing in the flow, and whether it can be cut.
    last: Option<(Interval, bool)>,
    /// How many things in the flow there were.
    count: usize,
}

impl Reading {
    fn says(&mut self, says: Break) {
        self.says = match (self.says, says) {
            (Break::Column, _) | (_, Break::Column) => Break::Column,
            (Break::Avoid, _) | (_, Break::Avoid) => Break::Avoid,
            _ => Break::Auto,
        };
    }

    fn open(&mut self, top: f32, margin: f32, above: f32) {
        let (first, before) = self.opened.get_or_insert((top, 0.0));
        if above > 0.0 {
            // With those of the boxes that it is first in.
            self.edged.push(Interval {
                top: first.min(top),
                bottom: top + above,
            });
        }
        // Margins of boxes that start together are one.
        *before = before.max(margin);
    }

    /// Something in the flow comes next. Gives where it starts, with the edges of the boxes
    /// it is first in.
    fn next(&mut self, at: Interval, can_be_cut: bool) -> f32 {
        let (top, margin) = self.opened.take().unwrap_or((at.top, 0.0));
        let top = top.min(at.top);
        if let Some((last, _)) = self.last {
            match std::mem::take(&mut self.says) {
                Break::Column => self.contents.forced.push(Forced {
                    end: last.bottom,
                    start: (top - margin).max(last.bottom.min(top)),
                }),
                Break::Avoid => self.kept.push(Interval {
                    top: last.top,
                    bottom: at.bottom,
                }),
                Break::Auto => {}
            }
        }
        // Nothing comes before the first column.
        self.says = Break::Auto;
        let at = Interval { top, ..at };
        self.last = Some((at, can_be_cut));
        self.count += 1;
        if can_be_cut {
            self.contents.solid.push(at);
        } else {
            self.whole.push(at);
            self.edged.push(at);
        }
        top
    }

    /// The box around the last thing ends at `bottom`, `below` of which are its edges.
    fn close(&mut self, bottom: f32, below: f32, blank: f32) {
        let Some((last, can_be_cut)) = &mut self.last else {
            return;
        };
        let inner = bottom - below;
        if blank > 0.0 {
            self.contents.solid.push(Interval {
                top: inner - blank,
                bottom: inner,
            });
        }
        if bottom <= last.bottom {
            return;
        }
        let edges = Interval { top: inner, bottom };
        let joins = blank <= 0.0 && inner <= last.bottom + slack(inner);
        last.bottom = bottom;
        if below <= 0.0 {
            return;
        }
        match self.edged.last_mut() {
            Some(whole) if joins && !*can_be_cut => {
                whole.bottom = whole.bottom.max(bottom);
                self.contents.solid.push(edges);
            }
            _ => self.edged.push(edges),
        }
    }

    fn done(self) -> Contents {
        let mut contents = self.contents;
        contents.solid.extend(&self.edged);
        contents.solid.sort_by(|a, b| a.top.total_cmp(&b.top));
        let mut lowest = f32::NEG_INFINITY;
        for solid in &mut contents.solid {
            lowest = lowest.max(solid.bottom);
            solid.bottom = lowest;
        }
        contents.whole = joined(self.whole);
        contents.edged = joined(self.edged);
        let mut kept = self.kept;
        kept.extend(&contents.edged);
        contents.kept = joined(kept);
        contents.texts.sort_by(|a, b| a.top.total_cmp(&b.top));
        let texts = contents.texts.iter();
        let together = texts.filter_map(|text| Some(contents.first_lines(text)? - text.top));
        let groups = contents.kept.iter().map(|kept| kept.bottom - kept.top);
        contents.tallest = together.chain(groups).fold(0.0, f32::max);
        contents
    }
}

impl Contents {
    /// Where everything ends that is not a margin.
    fn end(&self) -> f32 {
        self.solid.last().map_or(0.0, |last| last.bottom)
    }

    /// Where the next column starts after a cut at `y`: below the margins there. `None` if
    /// nothing comes after it.
    fn after(&self, y: f32) -> Option<f32> {
        let slack = slack(y);
        let next = self.solid.partition_point(|solid| solid.top < y - slack);
        let before = next.checked_sub(1).and_then(|at| self.solid.get(at));
        if before.is_some_and(|before| before.bottom > y + slack) {
            return Some(y);
        }
        self.solid.get(next).map(|solid| solid.top)
    }

    /// Where what is above a cut at `y` ends.
    fn before(&self, y: f32) -> f32 {
        let next = self.solid.partition_point(|solid| solid.top < y - slack(y));
        let last = next.checked_sub(1).and_then(|at| self.solid.get(at));
        last.map_or(y, |last| last.bottom.min(y))
    }

    /// Where a paragraph has to be cut instead of at `y`, in a column that starts at `start`,
    /// by its `orphans` and `widows`.
    fn between_lines(&self, start: f32, y: f32) -> Option<f32> {
        let after = self.texts.partition_point(|text| text.top < y - slack(y));
        let text = self.texts.get(after.checked_sub(1)?)?;
        let lines = self.lines.get(text.from..text.to)?;
        let first = lines.partition_point(|line| line.top < start - slack(start));
        let here = lines.partition_point(|line| line.bottom <= y + slack(y));
        let (here, left) = (here.saturating_sub(first), lines.len() - here);
        if left == 0 {
            return None;
        }
        if first == 0 && here < text.orphans {
            return Some(text.top);
        }
        if left < text.widows {
            // As many as can go to the next column with the rest.
            let fewer = (here + left).saturating_sub(text.widows).max(text.orphans);
            if fewer < here {
                return lines.get(first + fewer).map(|line| line.top);
            }
        }
        None
    }

    /// The best place for a cut at `limit` or above it.
    fn cut(&self, start: f32, limit: f32) -> f32 {
        // A margin alone is not enough in a column.
        let least = self.after(start).unwrap_or(start);
        for rule in [Rule::All, Rule::Lines, Rule::Edges, Rule::Whole] {
            let groups = match rule {
                Rule::All => &self.kept,
                Rule::Lines | Rule::Edges => &self.edged,
                Rule::Whole => &self.whole,
            };
            let mut at = limit;
            while at > least + slack(least) {
                let before = at;
                if let Some(group) = around(groups, at) {
                    at = group.top;
                }
                if matches!(rule, Rule::All | Rule::Lines)
                    && let Some(higher) = self.between_lines(start, at)
                {
                    at = at.min(higher);
                }
                if at >= before {
                    return at;
                }
            }
        }
        // What cannot be cut is taller than a column.
        let next = around(&self.whole, limit.max(least + 2.0 * slack(least)));
        next.map_or(limit, |group| group.bottom)
    }

    /// Cuts the strip into columns of this height, and gives them if there are at most `most`.
    /// With `all_that_is_left`, the last one takes what does not fit.
    fn cuts(&self, top: f32, height: f32, most: usize, all_that_is_left: bool) -> Option<Vec<Cut>> {
        // Even without a height there is something in each.
        let height = height.max(1.0);
        let end = self.end();
        let mut cuts = Vec::new();
        let mut start = top;
        let mut forced = self.forced.iter().peekable();
        loop {
            if cuts.len() == most {
                return None;
            }
            if all_that_is_left && cuts.len() + 1 == most {
                cuts.push(Cut { start, end });
                return Some(cuts);
            }
            while forced
                .next_if(|forced| forced.start < start - slack(start))
                .is_some()
            {}
            let limit = start + height;
            let near = limit + slack(limit);
            let (at, next) = match forced.peek() {
                Some(forced) if forced.end <= near => (forced.end.max(start), None),
                _ if end <= near => (end, None),
                _ => {
                    let at = self.cut(start, limit);
                    (at, self.after(at))
                }
            };
            // What cannot be cut can reach further than the column.
            let is_there = |forced: &&Forced| forced.end <= at + slack(at);
            let next = forced.next_if(is_there).map(|f| f.start).or(next);
            cuts.push(Cut { start, end: at });
            match next {
                Some(next) => start = next.max(start),
                None => return Some(cuts),
            }
        }
    }

    /// The lowest height at which the strip, which ends at `end` with its last margin, could
    /// fit into `count` columns if it could be cut anywhere.
    fn share(&self, top: f32, end: f32, count: usize) -> f32 {
        let starts = std::iter::once(top).chain(self.forced.iter().map(|forced| forced.start));
        let ends = self.forced.iter().map(|forced| forced.end);
        let ends = ends.chain(std::iter::once(end));
        let runs: Vec<f64> = starts
            .zip(ends)
            .map(|(start, end)| f64::from(end - start).max(0.0))
            .collect();
        let of = |run: f64, height: f64| (run / height - 1e-9).ceil().max(1.0);
        let total: f64 = runs.iter().sum();
        if total <= 0.0 {
            return 0.0;
        }
        let count = count as f64;
        let fits = |height: f64| runs.iter().map(|&run| of(run, height)).sum::<f64>() <= count;
        let (mut low, mut high) = (total / count, runs.iter().copied().fold(0.0, f64::max));
        if fits(low) {
            high = low;
        } else {
            for _ in 0..TRIES {
                let middle = f64::midpoint(low, high);
                if fits(middle) {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            let exact = runs.iter().map(|&run| run / of(run, high));
            high = exact.fold(0.0, f64::max);
        }
        ((high * 64.0 - 1e-6).ceil() / 64.0) as f32
    }

    /// How far down the first thing reaches that has to be in a column that starts at `start`.
    fn first_after(&self, start: f32) -> Option<f32> {
        let top = self.after(start)?;
        let group = around(&self.kept, top + 2.0 * slack(top));
        let text = self
            .texts
            .partition_point(|text| text.top < top - slack(top));
        let text = self
            .texts
            .get(text)
            .filter(|text| text.top <= top + slack(top));
        let ends = [
            group.map(|group| group.bottom),
            text.and_then(|text| self.first_lines(text)),
        ];
        let end = ends.into_iter().flatten().fold(top, f32::max);
        Some(end - start)
    }

    /// Where the lines of a paragraph end that go together at its start.
    fn first_lines(&self, text: &Text) -> Option<f32> {
        let last = text.to.min(text.from + text.orphans).checked_sub(1)?;
        self.lines.get(last).map(|line| line.bottom)
    }

    /// The height of balanced columns: as low as it can be with everything in `count` of
    /// them.
    fn balanced(&self, top: f32, end: f32, count: usize) -> f32 {
        // Nothing can go to the next column to be below a margin that a column starts with.
        let starts = std::iter::once(top).chain(self.forced.iter().map(|forced| forced.start));
        let first = starts.filter_map(|start| self.first_after(start));
        let first = first.fold(self.tallest, f32::max);
        let first = first.max(self.share(top, end, count));
        let columns = |height: f32| self.cuts(top, height, count, false);
        if columns(first).is_some() {
            return first;
        }
        let (mut low, mut high) = (first, (self.end() - top).max(first));
        for _ in 0..TRIES {
            let middle = f32::midpoint(low, high);
            if middle <= low || middle >= high || high - low < SLACK / 4.0 {
                break;
            }
            if columns(middle).is_some() {
                high = middle;
            } else {
                low = middle;
            }
        }
        // They end where what is in them does.
        let cuts = columns(high).unwrap_or_default();
        let used = cuts.iter().map(|cut| self.before(cut.end) - cut.start);
        used.fold(0.0, f32::max).max(first)
    }
}

impl Division {
    /// The column that what starts at `y` is in.
    fn column(&self, y: f32) -> usize {
        let after = self.cuts.partition_point(|cut| cut.start <= y + slack(y));
        after.saturating_sub(1)
    }

    /// How far everything in a column moves.
    fn shift(&self, column: usize) -> (f32, f32) {
        let start = self.cuts.get(column).map_or(self.top, |cut| cut.start);
        (column as f32 * self.apart, self.top - start)
    }

    /// Moves a box to its column.
    fn shift_box(&self, block: &mut BlockBox) {
        let shift = self.shift_at(block.y);
        (block.x, block.y) = (block.x + shift.0, block.y + shift.1);
    }

    /// Where what is at `y` goes.
    fn shift_at(&self, y: f32) -> (f32, f32) {
        self.shift(self.column(y))
    }

    /// The parts of a box that is `height` tall at `y`, if it is in more than one column. Only
    /// the first if there are more than `most`.
    fn slices(&self, y: f32, height: f32, most: usize) -> Option<Vec<Slice>> {
        let first = self.column(y);
        let bottom = y + height;
        let after = self
            .cuts
            .partition_point(|cut| cut.start < bottom - slack(bottom));
        let last = after.saturating_sub(1);
        if last <= first {
            return None;
        }
        let shown = if last - first < most { last } else { first };
        let corner = y + self.shift(first).1;
        let mut from = 0.0;
        let slice = |column: usize| {
            let start = if column == first { corner } else { self.top };
            let cut = self.cuts[column];
            let height = if column == last {
                bottom - cut.start
            } else {
                // What cannot be cut can be taller than the column.
                let end = self.top + self.height.max(cut.end - cut.start);
                (end - start).max(0.0)
            };
            let slice = Slice {
                x: (column - first) as f32 * self.apart,
                y: start - corner - from,
                from,
                to: from + height,
            };
            from = slice.to;
            slice
        };
        Some((first..=shown).map(slice).collect())
    }
}

impl Layout {
    /// The columns of a box of the flow tree whose content box is `available` wide, if it has
    /// any.
    pub(super) fn columns(&self, flow: usize, available: f32) -> Option<Columns> {
        if !self.has_columns(flow) {
            return None;
        }
        let style = self.style(flow);
        let gap = column_gap(style, available);
        let fit = |width: f32| {
            let fit = (available + gap) / (width.max(1.0) + gap);
            fit.clamp(1.0, u32::MAX as f32) as u32
        };
        let count = match (style.columns.count, style.columns.width.map(fit)) {
            (Some(count), Some(fit)) => count.min(fit),
            (Some(count), None) => count,
            (None, fit) => fit.unwrap_or(1),
        };
        let width = (available - gap * (count - 1) as f32) / count as f32;
        Some(Columns {
            count,
            width: width.max(0.0),
            gap,
        })
    }

    /// Whether a box of the flow tree divides what is in it, be it into one column. Flex
    /// containers, grids, tables, pictures and form controls never do.
    pub(super) fn has_columns(&self, flow: usize) -> bool {
        let style = self.style(flow);
        let holder = self.tree.boxes.get(flow);
        style.columns.divides()
            && (!style.display.is_table_part()
                || matches!(style.display, Display::Cell | Display::Caption))
            && style.clamp.is_none()
            && self.picture(flow).is_none()
            && self.own(flow).is_none()
            && holder.is_some_and(|holder| holder.table.is_none() && holder.items.is_none())
    }

    /// The least and the most width of the contents of a box with columns, from those of one
    /// column. Percentages in the gap count as nothing.
    pub(super) fn columns_extremes(&self, flow: usize, (least, most): (f32, f32)) -> (f32, f32) {
        if !self.has_columns(flow) {
            return (least, most);
        }
        let style = self.style(flow);
        let gap = column_gap(style, 0.0);
        let side_by_side = |width: f32| {
            let count = style.columns.count.unwrap_or(1) as f32;
            (width * count + gap * (count - 1.0)).min(crate::style::LARGEST_SIZE)
        };
        match style.columns.width {
            Some(width) => (least.min(width), side_by_side(most.max(width))),
            None => (side_by_side(least), side_by_side(most)),
        }
    }

    /// Notes what is in the innermost strip, if there is one.
    fn note(&mut self, part: impl FnOnce(&Layout) -> Part) {
        if self.flow.strip.is_some() {
            let part = part(self);
            if let Some(strip) = &mut self.flow.strip {
                strip.parts.push(part);
            }
        }
    }

    pub(super) fn start_strip(&mut self, columns: Columns) {
        self.flow.strip = Some(Box::new(Strip {
            columns,
            parts: Vec::new(),
        }));
    }

    /// The innermost box starts.
    pub(super) fn note_open(&mut self, index: usize, flow: usize, margin: f32) {
        self.note(|layout| Part::Open {
            index,
            flow,
            margin,
            above: layout.frames.last().map_or(0.0, |frame| frame.above),
        });
    }

    pub(super) fn note_close(&mut self, frame: &Frame, blank: f32) {
        self.note(|_| Part::Close {
            index: frame.box_index,
            flow: frame.flow,
            below: frame.below,
            blank,
        });
    }

    pub(super) fn note_whole(&mut self, index: usize, flow: usize, margin: f32) {
        self.note(|_| Part::Whole {
            index,
            flow,
            margin,
        });
    }

    /// The lines of box `index` from `from` on are a paragraph.
    pub(super) fn note_lines(&mut self, index: usize, flow: usize, from: usize) {
        self.note(|layout| {
            let columns = &layout.style(flow).columns;
            Part::Lines {
                index,
                from,
                to: layout.boxes.get(index).map_or(from, |b| b.lines.len()),
                orphans: columns.orphans,
                widows: columns.widows,
            }
        });
    }

    /// The last line of box `index` is its marker.
    pub(super) fn note_marker(&mut self, index: usize) {
        self.note(|layout| Part::Marker {
            index,
            line: layout.boxes.get(index).map_or(0, |b| b.lines.len()).max(1) - 1,
        });
    }

    pub(super) fn note_static_place(&mut self, at: usize, on_line: bool) {
        self.note(|_| Part::Out { at, on_line });
    }

    /// What of a strip can be cut where.
    fn read_strip(&self, parts: &[Part]) -> Contents {
        let mut reading = Reading::default();
        // The boxes around, with how many things came before each.
        let mut open: Vec<usize> = Vec::new();
        let edges = |index: usize| {
            let block = self.boxes.get(index);
            block.map_or(
                Interval {
                    top: 0.0,
                    bottom: 0.0,
                },
                |block| Interval {
                    top: block.y,
                    bottom: block.y + block.height,
                },
            )
        };
        for part in parts {
            match *part {
                Part::Open {
                    index,
                    flow,
                    margin,
                    above,
                } => {
                    reading.says(self.style(flow).columns.before);
                    reading.open(edges(index).top, margin, above);
                    open.push(reading.count);
                }
                Part::Close {
                    index,
                    flow,
                    below,
                    blank,
                } => {
                    let style = &self.style(flow).columns;
                    let at = edges(index);
                    let is_empty = open.pop() == Some(reading.count);
                    if !is_empty {
                        reading.close(at.bottom, below, blank);
                    } else if at.bottom > at.top
                        // One without any height is enough for a column to end after it.
                        || (reading.last.is_none() && style.after == Break::Column)
                    {
                        reading.next(at, true);
                    }
                    if style.inside == Break::Avoid {
                        reading.kept.push(at);
                    }
                    reading.says(style.after);
                }
                Part::Lines {
                    index,
                    from,
                    to,
                    orphans,
                    widows,
                } => {
                    let lines = self.boxes.get(index).and_then(|b| b.lines.get(from..to));
                    let first = reading.contents.lines.len();
                    let mut top = None;
                    for line in lines.into_iter().flatten() {
                        let at = Interval {
                            top: line.y,
                            bottom: line.y + line.height,
                        };
                        reading.contents.lines.push(at);
                        let start = reading.next(at, false);
                        top.get_or_insert(start);
                    }
                    if let Some(top) = top {
                        reading.contents.texts.push(Text {
                            top,
                            from: first,
                            to: reading.contents.lines.len(),
                            orphans: orphans as usize,
                            widows: widows as usize,
                        });
                    }
                }
                Part::Whole {
                    index,
                    flow,
                    margin,
                } => {
                    let at = edges(index);
                    if self.boxes.get(index).is_some_and(|block| block.floats) {
                        reading.whole.push(at);
                        reading.edged.push(at);
                        continue;
                    }
                    let style = &self.style(flow).columns;
                    reading.says(style.before);
                    reading.open(at.top, margin, 0.0);
                    reading.next(at, false);
                    reading.says(style.after);
                }
                Part::Marker { .. } | Part::Out { .. } => {}
            }
        }
        reading.done()
    }

    /// How many boxes have columns, at least one.
    fn boxes_with_columns(&mut self) -> usize {
        if let Some(boxes) = self.with_columns {
            return boxes;
        }
        let boxes = 0..self.tree.boxes.len();
        let boxes = boxes.filter(|&flow| self.has_columns(flow)).count().max(1);
        self.with_columns = Some(boxes);
        boxes
    }

    /// Cuts the strip of the innermost box, which `frame` was, into its columns. The strip
    /// ends at `end`. Gives nothing if all of it stays
    /// as it was.
    pub(super) fn divide(&mut self, frame: &Frame, end: f32) -> Option<Divided> {
        let strip = self.flow.strip.take()?;
        let contents = self.read_strip(&strip.parts);
        let top = frame.above;
        let set = frame.height.map(|height| frame.clamp(height));
        let limit = set.unwrap_or(frame.max_height.max(frame.min_height));
        let fills = self.style(frame.flow).columns.fills;
        let boxes = self.boxes_with_columns();
        let most = (MOST_COLUMNS / boxes).max(2);
        let count = strip.columns.count.max(1) as usize;
        let count = count.max(contents.forced.len() + 1);
        let height = if fills {
            limit
        } else {
            contents.balanced(top, end, count.min(most)).min(limit)
        };
        let cuts = contents.cuts(top, height, most, true)?;
        if cuts.len() < 2 {
            // Balanced columns are as tall as their share of the last margin at most.
            return (!fills).then_some(Divided {
                bottom: top + height,
                right: None,
            });
        }
        // Without a limit there are only forced cuts.
        let height = if height.is_finite() {
            height
        } else {
            let ends = cuts.iter().map(|cut| cut.end - cut.start);
            ends.fold(0.0, f32::max)
        };
        let division = Division {
            cuts,
            height: height.max(1.0),
            top,
            apart: strip.columns.width + strip.columns.gap,
        };
        let mut lowest: Option<f32> = None;
        let mut parts_left = (MOST_PARTS / boxes).max(2);
        for part in &strip.parts {
            let baseline = self.move_part(part, &division, &mut parts_left);
            // The lowest of any column is that of the box.
            lowest = higher(lowest, baseline);
        }
        self.flow.baseline = lowest.or(self.flow.baseline);
        let count = division.cuts.len();
        self.add_rules(frame, &strip.columns, count);
        if let Some(block) = self.boxes.get_mut(frame.box_index) {
            block.in_columns().spread = Some(Spread {
                left: frame.content_left,
                width: strip.columns.width,
                apart: division.apart,
            });
        }
        let right = frame.content_left + (count - 1) as f32 * division.apart;
        Some(Divided {
            bottom: top + height,
            right: Some(right + strip.columns.width),
        })
    }

    /// Moves something to its column. Gives the lowest baseline of lines.
    fn move_part(
        &mut self,
        part: &Part,
        division: &Division,
        parts_left: &mut usize,
    ) -> Option<f32> {
        match *part {
            Part::Open { .. } => {}
            Part::Close { index, .. } => {
                let block = self.boxes.get_mut(index)?;
                let slices = division.slices(block.y, block.height, *parts_left);
                division.shift_box(block);
                let slices = slices?;
                block.height = slices.last()?.to;
                if slices.len() < 2 {
                    return None;
                }
                *parts_left -= slices.len();
                block.in_columns().slices = slices.into();
            }
            Part::Lines {
                index, from, to, ..
            } => return self.move_lines(index, from..to, division),
            Part::Marker { index, line } => {
                self.move_lines(index, line..line + 1, division);
            }
            Part::Whole { index, .. } => {
                division.shift_box(self.boxes.get_mut(index)?);
            }
            Part::Out { at, on_line } => {
                let out = self.outs.get_mut(at)?;
                // Between blocks it stands below the one before it.
                let above = if on_line { 0.0 } else { 2.0 * slack(out.y) };
                let shift = division.shift_at(out.y - above);
                (out.x, out.y) = (out.x + shift.0, out.y + shift.1);
            }
        }
        None
    }

    /// Moves lines of a box that is still where it was in the strip.
    fn move_lines(
        &mut self,
        index: usize,
        lines: std::ops::Range<usize>,
        division: &Division,
    ) -> Option<f32> {
        let block = self.boxes.get_mut(index)?;
        // Their left edges are from that of the box, which moves too.
        let with_box = division.shift_at(block.y).0;
        let mut lowest: Option<f32> = None;
        for line in block.lines.get_mut(lines)? {
            let shift = division.shift_at(line.y);
            (line.x, line.y) = (line.x + shift.0 - with_box, line.y + shift.1);
            lowest = higher(lowest, Some(line.y + line.baseline));
        }
        lowest
    }

    /// The lines between `count` columns with something in them, as tall as the content box.
    fn add_rules(&mut self, frame: &Frame, columns: &Columns, count: usize) {
        let mut border = self.style(frame.flow).columns.rule;
        border.width = super::snap_border(border.width, self.area.scale);
        if border.width <= 0.0 || count < 2 {
            return;
        }
        if let Some(block) = self.boxes.get_mut(frame.box_index) {
            block.in_columns().rules = Some(Rules {
                border,
                middle: frame.content_left + columns.width + columns.gap / 2.0,
                apart: columns.width + columns.gap,
                count: count - 1,
                above: frame.above,
                below: frame.below,
            });
        }
    }
}

/// `column-gap`, whose `normal` is 1em between columns.
fn column_gap(style: &ComputedStyle, available: f32) -> f32 {
    match &style.flex.column_gap {
        crate::style::Size::Auto => style.font_size,
        gap => gap.resolve(available).max(0.0),
    }
}

#[cfg(test)]
mod tests;
