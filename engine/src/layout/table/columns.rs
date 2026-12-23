//! How wide the columns of a table are. CSS leaves most of it open; this is what
//! Chromium does, which follows the draft of CSS Tables 3.
//!
//! Lengths are in CSS pixels, of whole cells with their borders and padding. As in
//! Chromium a part of a length is a whole number of [`UNIT`]s, and the last one gets
//! what that leaves.

/// The smallest length a table shares out.
pub(super) const UNIT: f64 = 1.0 / 64.0;

/// As wide as a table gets that wants all the room there is.
pub(super) const WIDEST: f64 = 1.0e6;

pub(super) fn whole_units(length: f64) -> f64 {
    (length / UNIT).floor() * UNIT
}

/// The whole number of units closest to a length.
pub(super) fn near_unit(length: f32) -> f64 {
    (f64::from(length) / UNIT).round() * UNIT
}

/// The next whole number of units from a length, but for rounding errors.
pub(super) fn up_to_unit(length: f32) -> f32 {
    ((f64::from(length) / UNIT - 0.01).ceil() * UNIT) as f32
}

/// What cells ask of a column, or of several together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Wish {
    /// How wide it has to be, and how wide it is when nothing in it wraps.
    pub min: f64,
    pub max: f64,
    /// Of the table's width, in percent.
    pub percent: Option<f64>,
    /// The page says how wide it is: that is `max`.
    pub set: bool,
}

impl Wish {
    /// Adds what another cell in the same column asks for.
    pub fn add(&mut self, other: Wish) {
        self.min = self.min.max(other.min);
        self.max = match (self.set, other.set) {
            (true, false) => self.max.max(other.min),
            (false, true) => self.min.max(other.max),
            _ => self.max.max(other.max),
        }
        .max(self.min);
        self.set |= other.set;
        self.percent = match (self.percent, other.percent) {
            (Some(own), Some(other)) => Some(own.max(other)),
            (own, other) => own.or(other),
        };
    }
}

/// So many columns side by side that are all the same. None at all if no cell starts in
/// them and nothing says how wide they are: those take no room.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Columns {
    pub count: usize,
    pub wish: Wish,
}

impl Columns {
    fn count(&self) -> f64 {
        self.count as f64
    }
}

/// What a cell that spans several columns asks for.
#[derive(Clone, Copy, Debug)]
pub(super) struct Span {
    /// Among the [`Columns`].
    pub from: usize,
    pub to: usize,
    /// How many columns that is, those included that take no room.
    pub columns: usize,
    pub wish: Wish,
}

fn count(columns: &[Columns]) -> f64 {
    columns.iter().map(Columns::count).sum()
}

fn sum(columns: &[Columns], of: impl Fn(&Wish) -> f64) -> f64 {
    columns.iter().map(|c| c.count() * of(&c.wish)).sum()
}

/// Gives each column its part of `extra` on top of what it has, in proportion to
/// `share`, and what rounding leaves to the last one that gets any.
fn hand_out(
    columns: &[Columns],
    widths: &mut [f64],
    extra: f64,
    share: impl Fn(usize, &Wish) -> f64,
) {
    let shares = |at: usize, columns: &Columns| columns.count() * share(at, &columns.wish);
    let all: f64 = columns
        .iter()
        .enumerate()
        .map(|(at, c)| shares(at, c))
        .sum();
    if all <= 0.0 {
        return;
    }
    let mut left = extra;
    let mut last = None;
    for (at, column) in columns.iter().enumerate() {
        let own = share(at, &column.wish);
        if own > 0.0 && column.count > 0 {
            let part = whole_units(extra * own / all);
            widths[at] += part;
            left -= part * column.count();
            last = Some(at);
        }
    }
    if let Some(at) = last {
        widths[at] += left / columns[at].count();
    }
}

/// How wide each column is when they share `room`, without the gaps between them: never
/// less than it has to be. `all` is whether columns whose width the page says get what no
/// other column takes.
pub(super) fn share(columns: &[Columns], room: f64, all: bool) -> Vec<f64> {
    let of_room = |wish: &Wish| {
        let percent = wish
            .percent
            .map(|percent| whole_units(room * percent / 100.0));
        percent.map(|part| part.max(wish.min))
    };
    let is_set = |wish: &Wish| wish.percent.is_none() && wish.set;
    let is_auto = |wish: &Wish| wish.percent.is_none() && !wish.set;
    // Each guess gives more columns all they ask for.
    let with_percent = |wish: &Wish| of_room(wish).unwrap_or(wish.min);
    let with_set = |wish: &Wish| {
        if is_set(wish) {
            wish.max
        } else {
            with_percent(wish)
        }
    };
    let with_all = |wish: &Wish| {
        if is_auto(wish) {
            wish.max
        } else {
            with_set(wish)
        }
    };
    let widths = |guess: &dyn Fn(&Wish) -> f64| -> Vec<f64> {
        columns.iter().map(|c| guess(&c.wish)).collect()
    };
    let guesses: [&dyn Fn(&Wish) -> f64; 4] =
        [&|wish| wish.min, &with_percent, &with_set, &with_all];
    let mut before = guesses[0];
    if sum(columns, before) >= room {
        return widths(before);
    }
    for guess in &guesses[1..] {
        if sum(columns, guess) >= room {
            let mut widths = widths(before);
            let extra = room - sum(columns, before);
            hand_out(columns, &mut widths, extra, |_, wish| {
                guess(wish) - before(wish)
            });
            return widths;
        }
        before = *guess;
    }
    let mut widths = widths(&with_all);
    let extra = room - sum(columns, with_all);
    let any = |of: &dyn Fn(&Wish) -> bool| columns.iter().any(|c| c.count > 0 && of(&c.wish));
    let (auto, sets) = (any(&is_auto), any(&is_set));
    let pick = |own: bool, of: f64| if own { of } else { 0.0 };
    if auto {
        // Those with nothing in them only get something if all are like that.
        let empty = sum(columns, |wish| pick(is_auto(wish), wish.max)) <= 0.0;
        hand_out(columns, &mut widths, extra, |_, wish| {
            pick(is_auto(wish), if empty { 1.0 } else { wish.max })
        });
    } else if sets && all {
        let empty = sum(columns, |wish| pick(is_set(wish), wish.max)) <= 0.0;
        hand_out(columns, &mut widths, extra, |_, wish| {
            pick(is_set(wish), if empty { 1.0 } else { wish.max })
        });
    } else {
        let none = sum(columns, |wish| wish.percent.unwrap_or(0.0)) <= 0.0;
        hand_out(columns, &mut widths, extra, |_, wish| {
            wish.percent
                .map_or(0.0, |percent| if none { 1.0 } else { percent })
        });
    }
    widths
}

/// Adds what cells that span several columns ask for, the ones with fewer columns first.
/// `gap` is between two columns.
pub(super) fn add_spans(columns: &mut [Columns], spans: &mut [Span], gap: f64) {
    spans.sort_by_key(|span| (span.columns, span.from));
    for span in spans {
        let columns = &mut columns[span.from..span.to];
        let gaps = gap * (count(columns) - 1.0).max(0.0);
        if let Some(percent) = span.wish.percent {
            add_percent(columns, percent);
        }
        let min = share(columns, (span.wish.min - gaps).max(0.0), true);
        for (column, min) in columns.iter_mut().zip(min) {
            column.wish.min = column.wish.min.max(min);
            column.wish.max = column.wish.max.max(column.wish.min);
        }
        let max = share(columns, (span.wish.max - gaps).max(0.0), span.wish.set);
        for (column, max) in columns.iter_mut().zip(max) {
            column.wish.max = column.wish.max.max(max);
        }
    }
}

/// Shares out what a percentage of several columns leaves for those without one.
fn add_percent(columns: &mut [Columns], percent: f64) {
    let left = percent - sum(columns, |wish| wish.percent.unwrap_or(0.0));
    let open = |c: &Columns| c.wish.percent.is_none() && c.count > 0;
    let others = columns.iter().filter(|c| open(c));
    let others: Vec<Columns> = others.copied().collect();
    if left <= 0.0 || others.is_empty() {
        return;
    }
    let widest = sum(&others, |wish| wish.max);
    for column in columns.iter_mut().filter(|c| open(c)) {
        column.wish.percent = Some(if widest > 0.0 {
            left * column.wish.max / widest
        } else {
            left / count(&others)
        });
    }
}

/// Cuts percentages so that they are no more than 100 together.
pub(super) fn limit_percent(columns: &mut [Columns]) {
    let mut left = 100.0f64;
    for column in columns {
        if let Some(percent) = &mut column.wish.percent {
            *percent = percent.min(left / column.count.max(1) as f64);
            left -= *percent * column.count as f64;
        }
    }
}

/// How wide all columns have to be together, and how wide they are when nothing in them
/// wraps, without the gaps. `percentages` is whether those count: a table can be so wide
/// that each column has its part of it.
pub(super) fn extremes(columns: &[Columns], percentages: bool) -> (f64, f64) {
    let min = sum(columns, |wish| wish.min);
    let mut max = sum(columns, |wish| wish.max);
    let percent = sum(columns, |wish| wish.percent.unwrap_or(0.0));
    if percentages && percent > 0.0 {
        let others = sum(columns, |wish| {
            if wish.percent.is_none() {
                wish.max
            } else {
                0.0
            }
        });
        if others > 0.0 {
            max = max.max(if percent >= 100.0 {
                WIDEST
            } else {
                others * 100.0 / (100.0 - percent)
            });
        }
        for wish in columns.iter().filter(|c| c.count > 0).map(|c| &c.wish) {
            if let Some(percent) = wish.percent.filter(|&percent| percent > 0.0) {
                max = max.max((wish.max * 100.0 / percent).min(WIDEST));
            }
        }
    }
    (min, max)
}

/// How wide each column is with `table-layout: fixed`, where nothing in them counts.
/// `edges` are what the borders and padding of a cell add to a percentage.
pub(super) fn fixed(columns: &[Columns], edges: &[f64], room: f64) -> Vec<f64> {
    let set = |wish: &Wish| {
        if wish.percent.is_none() && wish.set {
            wish.max
        } else {
            0.0
        }
    };
    let mut widths: Vec<f64> = columns.iter().map(|c| set(&c.wish)).collect();
    let left = (room - sum(columns, set)).max(0.0);
    // More than all of the table is all of it.
    let whole = sum(columns, |wish| wish.percent.unwrap_or(0.0)).max(100.0);
    let percents: Vec<f64> = columns
        .iter()
        .zip(edges)
        .map(|(column, edges)| {
            let percent = column.wish.percent;
            percent.map_or(0.0, |percent| {
                (whole_units(room * percent / whole) + edges).max(column.wish.min)
            })
        })
        .collect();
    let asked: f64 = columns
        .iter()
        .zip(&percents)
        .map(|(c, part)| c.count() * part)
        .sum();
    if asked > left {
        hand_out(columns, &mut widths, left, |at, _| percents[at]);
        return widths;
    }
    for (width, percent) in widths.iter_mut().zip(&percents) {
        *width += percent;
    }
    let left = left - asked;
    let auto = |wish: &Wish| wish.percent.is_none() && !wish.set;
    let any = |of: &dyn Fn(&Wish) -> bool| columns.iter().any(|c| c.count > 0 && of(&c.wish));
    if any(&auto) {
        hand_out(columns, &mut widths, left, |_, wish| {
            if auto(wish) { 1.0 } else { 0.0 }
        });
    } else if sum(columns, set) > 0.0 {
        hand_out(columns, &mut widths, left, |_, wish| set(wish));
    } else {
        hand_out(columns, &mut widths, left, |at, _| percents[at]);
    }
    widths
}
