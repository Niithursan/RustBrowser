//! How tall the rows of a table are. CSS leaves most of it open; this is what Chromium
//! does. Lengths are in CSS pixels, shared out in whole units as those of columns are.

use super::columns::whole_units;
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Row {
    pub height: f64,
    /// Of the height of its group, in percent.
    pub percent: Option<f64>,
    /// The page says how tall it is.
    pub set: bool,
    /// A cell starts in it that spans more rows.
    pub spans: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Group {
    pub height: f64,
    pub percent: Option<f64>,
    pub set: bool,
    pub body: bool,
}

/// Something that can get taller.
trait Tall {
    fn height(&mut self) -> &mut f64;
}

impl Tall for Row {
    fn height(&mut self) -> &mut f64 {
        &mut self.height
    }
}

impl Tall for Group {
    fn height(&mut self) -> &mut f64 {
        &mut self.height
    }
}

/// Makes those at these places taller by `extra` together, in proportion to `share`. The
/// last one gets what rounding leaves.
fn hand_out<T: Tall>(all: &mut [T], places: &[usize], extra: f64, share: impl Fn(&T) -> f64) {
    let shares: Vec<f64> = places.iter().map(|&at| share(&all[at])).collect();
    let whole: f64 = shares.iter().sum();
    let mut left = extra;
    for (which, (&at, share)) in places.iter().zip(&shares).enumerate() {
        let part = if which + 1 == places.len() {
            left
        } else if whole > 0.0 {
            whole_units(extra * share / whole)
        } else {
            whole_units(extra / places.len() as f64)
        };
        *all[at].height() += part;
        left -= part;
    }
}

/// How much is missing for a percentage `of` a height.
fn missing(percent: Option<f64>, of: f64, height: f64) -> f64 {
    let wanted = percent.map_or(0.0, |percent| whole_units(of * percent / 100.0));
    (wanted - height).max(0.0)
}

/// Gives those with a percentage `of` a height as much of `extra` as they are missing, and
/// returns what is left.
fn give_percent<T: Tall>(
    all: &mut [T],
    extra: f64,
    of: f64,
    percent: impl Fn(&T) -> (Option<f64>, f64),
) -> f64 {
    let lacks = |one: &T| {
        let (percent, height) = percent(one);
        missing(percent, of, height)
    };
    let places: Vec<usize> = (0..all.len()).filter(|&at| lacks(&all[at]) > 0.0).collect();
    let asked: f64 = places.iter().map(|&at| lacks(&all[at])).sum();
    let given = extra.min(asked);
    if given > 0.0 {
        hand_out(all, &places, given, lacks);
    }
    extra - given
}

/// What rows have to be taller for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum For {
    /// A cell that spans them. What their percentages are of is not known then.
    Cell,
    /// Their group, which percentages are of.
    Group,
}

/// Makes rows taller until they are `height` together, with `gap` between them.
pub(super) fn grow(rows: &mut [Row], height: f64, gap: f64, whose: For) {
    let spanned = whose == For::Cell;
    let of = (!spanned).then_some(height);
    let taken: f64 = rows.iter().map(|row| row.height).sum();
    let gaps = gap * rows.len().saturating_sub(1) as f64;
    let mut extra = height - gaps - taken;
    if extra <= 0.0 || rows.is_empty() {
        return;
    }
    let pick = |rows: &[Row], of: &dyn Fn(usize, &Row) -> bool| -> Vec<usize> {
        let rows = rows.iter().enumerate();
        rows.filter(|(at, row)| of(*at, row))
            .map(|(at, _)| at)
            .collect()
    };
    // What a percentage makes taller is not empty, even if that is nothing at all.
    let empty: Vec<bool> = rows
        .iter()
        .map(|row| row.height == 0.0 && of.is_none_or(|of| missing(row.percent, of, 0.0) <= 0.0))
        .collect();
    let set = |row: &Row| row.set && (row.percent.is_none() || of.is_some());
    if let Some(of) = of {
        extra = give_percent(rows, extra, of, |row| (row.percent, row.height));
        if extra <= 0.0 {
            return;
        }
    }
    let spanning = pick(rows, &|at, row| spanned && at > 0 && row.spans);
    if !spanning.is_empty() {
        return hand_out(rows, &spanning, extra, |_| 1.0);
    }
    let open = pick(rows, &|at, row| !empty[at] && !set(row));
    if !open.is_empty() {
        return hand_out(rows, &open, extra, |row| row.height);
    }
    let empties = pick(rows, &|at, _| empty[at]);
    if let Some(&last) = empties.last() {
        if !spanned {
            let open = pick(rows, &|at, row| empty[at] && !set(row));
            let places = if open.is_empty() { empties } else { open };
            return hand_out(rows, &places, extra, |_| 1.0);
        }
        if empties.len() == rows.len() {
            rows[last].height += extra;
            return;
        }
    }
    let others = pick(rows, &|at, _| !empty[at]);
    hand_out(rows, &others, extra, |row| row.height);
}

/// The most rows that the cells of a table that span more than one go through to make them
/// taller, if that is more than [`STEPS_PER_CELL`]. Past it a cell makes only its last row
/// taller, so that a page of countless cells over countless rows does not take minutes.
const MOST_STEPS: usize = 4 << 20;
const STEPS_PER_CELL: usize = 64;

/// How tall rows are together, for any of them that follow each other, without going
/// through them (a Fenwick tree).
struct Sums(Vec<f64>);

impl Sums {
    fn of(rows: &[Row]) -> Sums {
        let mut sums = Sums(vec![0.0; rows.len()]);
        for (at, row) in rows.iter().enumerate() {
            sums.add(at, row.height);
        }
        sums
    }

    fn add(&mut self, mut at: usize, height: f64) {
        while let Some(sum) = self.0.get_mut(at) {
            *sum += height;
            at |= at + 1;
        }
    }

    fn before(&self, mut end: usize) -> f64 {
        let mut sum = 0.0;
        while end > 0 {
            sum += self.0[end - 1];
            end &= end - 1;
        }
        sum
    }
}

/// Makes rows as tall as the cells over several of them need, each with its rows and its
/// height, those over the fewest rows first.
pub(super) fn grow_under(rows: &mut [Row], cells: &[(Range<usize>, f64)], gap: f64) {
    let mut left = MOST_STEPS.max(cells.len().saturating_mul(STEPS_PER_CELL));
    let mut sums = Sums::of(rows);
    for (range, height) in cells {
        let gaps = gap * range.len().saturating_sub(1) as f64;
        let extra = height - gaps - (sums.before(range.end) - sums.before(range.start));
        if extra <= 0.0 || range.is_empty() {
            continue;
        }
        let from = match left.checked_sub(range.len()) {
            Some(rest) => {
                left = rest;
                range.start
            }
            None => range.end - 1,
        };
        let before: Vec<f64> = rows[from..range.end].iter().map(|row| row.height).collect();
        if from == range.start {
            grow(&mut rows[range.clone()], *height, gap, For::Cell);
        } else {
            rows[from].height += extra;
        }
        for (at, before) in (from..range.end).zip(before) {
            if rows[at].height != before {
                sums.add(at, rows[at].height - before);
            }
        }
    }
}

/// Makes groups taller until they are `height` together, without the gaps between them.
pub(super) fn grow_groups(groups: &mut [Group], height: f64) {
    let taken: f64 = groups.iter().map(|group| group.height).sum();
    let extra = height - taken;
    if extra <= 0.0 {
        return;
    }
    let extra = give_percent(groups, extra, height, |group| (group.percent, group.height));
    if extra <= 0.0 {
        return;
    }
    let pick = |of: &dyn Fn(&Group) -> bool| -> Vec<usize> {
        (0..groups.len()).filter(|&at| of(&groups[at])).collect()
    };
    let auto = |group: &Group| !group.set && group.percent.is_none();
    let choices = [
        pick(&|group| group.body && auto(group)),
        pick(&|group| group.body && group.percent.is_none()),
        pick(&|group| group.body),
        pick(&auto),
        pick(&|_| true),
    ];
    let Some(places) = choices.into_iter().find(|places| !places.is_empty()) else {
        return;
    };
    let empty = places.iter().all(|&at| groups[at].height <= 0.0);
    hand_out(groups, &places, extra, |group| {
        if empty { 1.0 } else { group.height }
    });
}

/// How tall rows are together, with the gaps between them.
pub(super) fn height(rows: &[Row], range: Range<usize>, gap: f64) -> f64 {
    let rows = rows.get(range).unwrap_or_default();
    let gaps = gap * rows.len().saturating_sub(1) as f64;
    rows.iter().map(|row| row.height).sum::<f64>() + gaps
}
