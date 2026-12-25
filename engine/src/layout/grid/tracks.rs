//! How wide the columns and how tall the rows of a grid are (CSS Grid 1 section 12).
//!
//! Repeated tracks that nothing tells apart are one [`Set`], so thousands of empty ones
//! cost as much as one; tracks that a page writes out each have their own. Between two lines where an item starts or ends the
//! tracks repeat a pattern of sets ([`Stretch`]). Sums are in double precision, since a
//! grid can have thousands of tracks.

use super::place::{Explicit, Lines};
use crate::style::grid::{self, Breadth, MOST_TRACKS, Times, TrackList, TrackSize, Tracks, Units};
use crate::style::values::Length;
use std::ops::Range;

/// How many sets a grid may look at for each group of items between the same lines, and
/// how many besides. Past it, items over more than one track make none of them larger.
const LOOKS_FOR_ITEM: usize = 256;
const LOOKS: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Base {
    Fixed(f64),
    Auto,
    MinContent,
    MaxContent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Limit {
    Fixed(f64),
    Auto,
    MinContent,
    MaxContent,
    Fit(f64),
    Fr(f64),
}

impl Base {
    fn is_intrinsic(self) -> bool {
        !matches!(self, Base::Fixed(_))
    }
}

impl Limit {
    fn is_intrinsic(self) -> bool {
        !matches!(self, Limit::Fixed(_) | Limit::Fr(_))
    }

    /// Goes by how large contents are when nothing in them wraps.
    fn is_widest(self) -> bool {
        matches!(self, Limit::Auto | Limit::MaxContent | Limit::Fit(_))
    }

    fn factor(self) -> Option<f64> {
        match self {
            Limit::Fr(factor) => Some(factor),
            _ => None,
        }
    }
}

/// So many tracks with one size.
#[derive(Clone, Debug)]
struct Set {
    count: f64,
    min: Base,
    max: Limit,
    /// How large each is, and how large it may get.
    base: f64,
    limit: f64,
    /// `limit` was only just found, and does not hold yet.
    grows: bool,
    /// How much larger the items that were looked at make it, if they are over it.
    plan: Option<f64>,
    /// How long the tracks before it in a turn of its stretch are, once they have places.
    into_turn: f64,
}

impl Set {
    fn new(size: &TrackSize, units: &Units, percent_of: Option<f64>, count: u32) -> Set {
        let length = |length: &Length| grid::resolve(length, units, percent_of);
        let min = match &size.min {
            Breadth::Length(l) => length(l).map_or(Base::Auto, Base::Fixed),
            Breadth::MinContent => Base::MinContent,
            Breadth::MaxContent => Base::MaxContent,
            Breadth::Auto | Breadth::Fr(_) | Breadth::FitContent(_) => Base::Auto,
        };
        let max = match &size.max {
            Breadth::Length(l) => length(l).map_or(Limit::Auto, Limit::Fixed),
            Breadth::Fr(factor) => Limit::Fr((*factor).into()),
            Breadth::MinContent => Limit::MinContent,
            Breadth::MaxContent => Limit::MaxContent,
            Breadth::Auto => Limit::Auto,
            Breadth::FitContent(l) => length(l).map_or(Limit::MaxContent, Limit::Fit),
        };
        let mut set = Set {
            count: count.into(),
            min,
            max,
            base: 0.0,
            limit: 0.0,
            grows: false,
            plan: None,
            into_turn: 0.0,
        };
        set.start_over();
        set
    }

    /// Its size before anything in it counts.
    fn start_over(&mut self) {
        self.base = match self.min {
            Base::Fixed(size) => size,
            _ => 0.0,
        };
        self.limit = match self.max {
            Limit::Fixed(size) => size.max(self.base),
            Limit::Fr(_) => self.base,
            _ => f64::INFINITY,
        };
    }

    /// Its size, if nothing in it can change that.
    fn known(&self) -> Option<f64> {
        match (self.min, self.max) {
            (Base::Fixed(min), Limit::Fixed(max)) if max <= min => Some(min),
            _ => None,
        }
    }

    /// The size that its limit is so far.
    fn limit_so_far(&self) -> f64 {
        if self.limit.is_finite() {
            self.limit
        } else {
            self.base
        }
    }
}

/// Tracks between two lines, with no line in between that an item goes by.
#[derive(Debug)]
struct Stretch {
    first: u32,
    count: u32,
    /// Their sets, in turns.
    sets: Range<usize>,
    /// They are empty and take no room.
    closed: bool,
    /// Where they start, and how many tracks that are not closed come before.
    at: f64,
    before: u32,
    /// How long one turn of its sets is, once they have places.
    turn: f64,
}

/// What is known of the tracks before a stretch while nothing has a size yet. Kept, as
/// adding up all tracks of every item could take a page as long as both together.
#[derive(Clone, Copy, Debug, Default)]
struct Known {
    length: f64,
    /// How many sets go by what is in them.
    unknown: usize,
    open: u32,
}

/// What a grid says about its tracks along one axis.
#[derive(Clone, Copy)]
pub(super) struct Template<'s> {
    pub explicit: &'s Explicit,
    pub list: Option<&'s Tracks<TrackList>>,
    pub auto: Option<&'s Tracks<[TrackSize]>>,
    /// How many tracks there are before the explicit ones, and in all.
    pub before: u32,
    pub tracks: u32,
}

/// The rows or the columns of a grid.
#[derive(Debug)]
pub(super) struct Axis {
    stretches: Vec<Stretch>,
    /// Of the tracks before each stretch, and of all.
    known: Vec<Known>,
    sets: Vec<Set>,
    tracks: u32,
    /// How many tracks take room, and what is between two of them.
    open: u32,
    gap: f64,
    start: f64,
}

/// What an item needs of the tracks it is in, its margins included.
#[derive(Clone, Copy, Debug)]
pub(super) struct Need {
    pub lines: Lines,
    /// The least it can be, and whether that is only so because it says no size: then it
    /// is what `min` says where its tracks go by their contents.
    pub least: f64,
    pub automatic: bool,
    /// As narrow and as wide as its contents can be.
    pub min: f64,
    pub max: f64,
}

/// A need, by the stretches it is over.
struct Over {
    stretches: Range<usize>,
    flexible: bool,
    tracks: u32,
    gaps: f64,
    least: f64,
    min: f64,
    max: f64,
}

/// The room there is for the tracks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Room {
    Known(f64),
    /// As narrow as the contents can be.
    Least,
    /// As much as the contents take.
    Any,
}

/// Which tracks of an item get what it needs.
#[derive(Clone, Copy)]
struct Phase {
    needs: fn(&Over) -> f64,
    affects: fn(&Set) -> bool,
    /// Which of those get what is left when all are at their limit. All, if none.
    beyond: fn(&Set) -> bool,
    /// Their limits grow.
    limits: bool,
}

/// Shares `room` equally among tracks, none of which takes more than it has headroom
/// for. Gives what is left. Each is a place, how many tracks it stands for and that
/// headroom; what one track got replaces the headroom.
fn fill(tracks: &mut [(usize, f64, f64)], mut room: f64) -> f64 {
    let mut count: f64 = tracks.iter().map(|track| track.1).sum();
    if tracks.iter().any(|track| track.2 * count < room) {
        tracks.sort_by(|a, b| a.2.total_cmp(&b.2));
    }
    for (_, tracks, headroom) in tracks {
        let share = room / count.max(1.0);
        *headroom = headroom.min(share).max(0.0);
        room -= *headroom * *tracks;
        count -= *tracks;
    }
    room.max(0.0)
}

/// What a length is rounded to in browsers.
const SMALLEST: f64 = 1.0 / 64.0;

/// How large 1fr is for these tracks to fill `room`.
fn fr_to_fill(sets: &[Set], room: f64) -> f64 {
    let mut flexible: Vec<(f64, f64, f64)> = Vec::new();
    let mut left = room;
    let mut factors = 0.0;
    for set in sets {
        match set.max.factor() {
            Some(factor) => {
                flexible.push((set.base / factor, factor * set.count, set.base * set.count));
                factors += factor * set.count;
            }
            None => left -= set.base * set.count,
        }
    }
    // One that is larger than its part is not flexible, and leaves less for the others. One
    // that is as large only seems larger at times.
    flexible.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (fr, factor, size) in flexible {
        let part = left / f64::max(factors, 1.0);
        if fr <= part + SMALLEST {
            return part.max(0.0);
        }
        left -= size;
        factors -= factor;
    }
    0.0
}

impl Axis {
    /// The tracks before anything in them counts. `lines` are those of the items, and
    /// percentages are `percent_of` that length, if it is known.
    pub fn new(
        template: Template<'_>,
        lines: impl Iterator<Item = Lines> + Clone,
        percent_of: Option<f64>,
        gap: f64,
    ) -> Axis {
        let Template {
            explicit, before, ..
        } = template;
        let tracks = template.tracks;
        let ends = explicit.parts.iter().map(|part| part.end() + before);
        let mut cuts = vec![0, before.min(tracks), tracks];
        cuts.extend(ends.map(|end| end.min(tracks)));
        cuts.extend(lines.clone().flatten().map(|line| line.min(tracks)));
        cuts.sort_unstable();
        cuts.dedup();

        let parts = template.list.map_or(&[][..], |list| &list.list.parts);
        let auto = template.auto.map_or(&[][..], |auto| &auto.list);
        let auto = if auto.is_empty() {
            &[TrackSize::AUTO][..]
        } else {
            auto
        };
        let units = |tracks: Option<Units>| tracks.unwrap_or_default();
        let list_units = units(template.list.map(|list| list.units));
        let auto_units = units(template.auto.map(|auto| auto.units));
        let turn = |track: i64| {
            let length = i64::try_from(auto.len()).unwrap_or(1);
            usize::try_from(track.rem_euclid(length)).unwrap_or(0)
        };
        let mut axis = Axis {
            stretches: Vec::with_capacity(cuts.len()),
            known: Vec::with_capacity(cuts.len()),
            sets: Vec::new(),
            tracks,
            open: 0,
            gap,
            start: 0.0,
        };
        let mut part_at = 0;
        for cut in cuts.windows(2) {
            let (first, count) = (cut[0], cut[1] - cut[0]);
            let track = i64::from(first) - i64::from(before);
            while explicit
                .parts
                .get(part_at)
                .is_some_and(|part| i64::from(part.end()) <= track)
            {
                part_at += 1;
            }
            let part = explicit.parts.get(part_at).filter(|_| track >= 0);
            let written = part.and_then(|part| Some((part, parts.get(part_at)?)));
            let (sizes, phase, units, fits) = match written {
                Some((part, written)) => {
                    let into = usize::try_from(track - i64::from(part.first)).unwrap_or(0);
                    let phase = into % written.sizes.len().max(1);
                    (written.sizes.as_slice(), phase, &list_units, part.fits)
                }
                None if track < 0 => (auto, turn(track), &auto_units, false),
                None => {
                    let after = track - i64::from(explicit.template);
                    (auto, turn(after), &auto_units, false)
                }
            };
            let length = u32::try_from(sizes.len()).unwrap_or(MOST_TRACKS);
            let kinds = length.min(count);
            let from = axis.sets.len();
            for kind in 0..kinds {
                let size = &sizes[(phase + kind as usize) % sizes.len()];
                let of_it = (count - kind).div_ceil(kinds);
                axis.sets.push(Set::new(size, units, percent_of, of_it));
            }
            axis.stretches.push(Stretch {
                first,
                count,
                sets: from..axis.sets.len(),
                closed: fits,
                at: 0.0,
                before: 0,
                turn: 0.0,
            });
        }
        if axis.stretches.iter().any(|stretch| stretch.closed) {
            axis.open_where_items_are(lines);
        }
        let mut known = Known::default();
        for stretch in &axis.stretches {
            axis.known.push(known);
            for set in &axis.sets[stretch.sets.clone()] {
                match set.known() {
                    Some(size) => known.length += size * set.count,
                    None => known.unknown += 1,
                }
            }
            known.open += if stretch.closed { 0 } else { stretch.count };
        }
        axis.known.push(known);
        axis.open = known.open;
        axis
    }

    /// Closes only what no item is in.
    fn open_where_items_are(&mut self, lines: impl Iterator<Item = Lines>) {
        let mut changes = vec![0i64; self.stretches.len() + 1];
        for lines in lines {
            let over = self.over(lines);
            changes[over.start] += 1;
            changes[over.end] -= 1;
        }
        let mut items = 0;
        for (stretch, change) in self.stretches.iter_mut().zip(changes) {
            items += change;
            stretch.closed &= items == 0;
            if stretch.closed {
                for set in &mut self.sets[stretch.sets.clone()] {
                    (set.min, set.max) = (Base::Fixed(0.0), Limit::Fixed(0.0));
                    (set.base, set.limit, set.count) = (0.0, 0.0, 0.0);
                }
            }
        }
    }

    /// The stretches between two lines that an item goes by.
    fn over(&self, lines: Lines) -> Range<usize> {
        let at = |line: u32| {
            self.stretches
                .partition_point(|stretch| stretch.first < line)
        };
        at(lines[0])..at(lines[1])
    }

    fn sets_of(&self, stretches: &Range<usize>) -> Range<usize> {
        let sets = |at: usize| self.stretches.get(at).map(|stretch| stretch.sets.clone());
        let start = sets(stretches.start).map_or(self.sets.len(), |sets| sets.start);
        let end = sets(stretches.end.wrapping_sub(1)).map_or(start, |sets| sets.end);
        start..end.max(start)
    }

    fn gaps(&self, tracks: u32) -> f64 {
        self.gap * f64::from(tracks.saturating_sub(1))
    }

    /// How long all tracks are together, with what is between them.
    pub fn total(&self) -> f64 {
        let sizes: f64 = self.sets.iter().map(|set| set.base * set.count).sum();
        sizes + self.gaps(self.open)
    }

    /// Whether the sizes of the tracks between these lines are known before anything in
    /// them is, and then how long they are together.
    pub fn known(&self, lines: Lines) -> Option<f64> {
        let over = self.over(lines);
        let (before, after) = (self.known.get(over.start)?, self.known.get(over.end)?);
        let length = after.length - before.length + self.gaps(after.open - before.open);
        (after.unknown == before.unknown).then_some(length)
    }

    /// Whether any track goes by what is in it.
    pub fn goes_by_contents(&self) -> bool {
        let mut sets = self.sets.iter();
        sets.any(|set| set.min.is_intrinsic() || !matches!(set.max, Limit::Fixed(_)))
    }

    /// Gives every track its size. `stretches` is whether those that are `auto` share
    /// what is left of the room.
    pub fn size(&mut self, needs: &[Need], room: Room, stretches: bool) {
        for set in &mut self.sets {
            set.start_over();
        }
        let over = if self.goes_by_contents() {
            self.gather(needs)
        } else {
            Vec::new()
        };
        for group in
            over.chunk_by(|a, b| a.flexible == b.flexible && (a.flexible || a.tracks == b.tracks))
        {
            self.make_room(group);
        }
        for set in &mut self.sets {
            set.limit = set.limit_so_far().max(set.base);
        }

        // What is left goes to the tracks up to their limits.
        if room == Room::Any {
            for set in &mut self.sets {
                set.base = set.limit;
            }
        } else if let Room::Known(length) = room {
            let mut tracks: Vec<_> = (self.sets.iter().enumerate())
                .map(|(at, set)| (at, set.count, set.limit - set.base))
                .collect();
            let free = length - self.total();
            if free > 0.0 {
                fill(&mut tracks, free);
                for (at, _, more) in tracks {
                    self.sets[at].base += more;
                }
            }
        }

        self.share_by_factor(&over, room);

        if let Room::Known(length) = room
            && stretches
        {
            let auto = |set: &&mut Set| set.max == Limit::Auto;
            let count: f64 = self.sets.iter_mut().filter(auto).map(|set| set.count).sum();
            let free = length - self.total();
            if free > 0.0 && count > 0.0 {
                for set in self.sets.iter_mut().filter(auto) {
                    set.base += free / count;
                }
            }
        }
        self.arrange(0.0, 0.0);
    }

    /// The needs that can make a track larger, one for each pair of lines, those over the
    /// fewest tracks first and those over flexible ones last.
    fn gather(&self, needs: &[Need]) -> Vec<Over> {
        /// Sums over all stretches before one.
        #[derive(Clone, Copy, Default)]
        struct Sums {
            open: u32,
            intrinsic: u32,
            flexible: u32,
            auto: u32,
            unlimited: u32,
            /// Those that are not of a set size at most.
            loose: u32,
            limits: f64,
        }
        let mut sums = vec![Sums::default()];
        let mut sum = Sums::default();
        for stretch in &self.stretches {
            for set in &self.sets[stretch.sets.clone()] {
                let intrinsic = set.min.is_intrinsic() || set.max.is_intrinsic();
                let flexible = set.max.factor().is_some();
                sum.intrinsic += u32::from(intrinsic || flexible);
                sum.flexible += u32::from(flexible);
                sum.auto += u32::from(set.min == Base::Auto);
                sum.loose += u32::from(!matches!(set.max, Limit::Fixed(_)));
                match set.max {
                    Limit::Fixed(size) | Limit::Fit(size) => sum.limits += size * set.count,
                    _ => sum.unlimited += 1,
                }
            }
            if !stretch.closed {
                sum.open += stretch.count;
            }
            sums.push(sum);
        }
        let mut gathered: Vec<Over> = Vec::new();
        for need in needs {
            let stretches = self.over(need.lines);
            let (from, to) = (sums[stretches.start], sums[stretches.end]);
            if to.intrinsic == from.intrinsic {
                continue;
            }
            let tracks = to.open - from.open;
            let gaps = self.gaps(tracks);
            let flexible = to.flexible > from.flexible;
            let most = if to.unlimited > from.unlimited {
                f64::INFINITY
            } else {
                to.limits - from.limits + gaps
            };
            let mut least = need.least;
            if need.automatic && to.auto > from.auto && (tracks <= 1 || !flexible) {
                let most = if to.loose > from.loose {
                    f64::INFINITY
                } else {
                    most
                };
                least = least.max(need.min.min(most));
            }
            gathered.push(Over {
                stretches,
                flexible,
                tracks,
                gaps,
                least,
                min: need.min,
                max: need.max,
            });
        }
        let key = |over: &Over| (over.flexible, over.tracks, over.stretches.start);
        gathered.sort_by_key(key);
        gathered.dedup_by(|next, kept| {
            let same = next.stretches == kept.stretches;
            if same {
                kept.least = kept.least.max(next.least);
                kept.min = kept.min.max(next.min);
                kept.max = kept.max.max(next.max);
            }
            same
        });
        let mut looks = LOOKS + LOOKS_FOR_ITEM * needs.len();
        gathered.retain(|over| {
            let sets = self.sets_of(&over.stretches).len();
            let fits = sets <= looks;
            looks = looks.saturating_sub(sets);
            fits || over.tracks <= 1
        });
        gathered
    }

    /// Makes tracks as large as what is in them asks (sections 12.5.2 to 12.5.4).
    fn make_room(&mut self, group: &[Over]) {
        let flexible = group.first().is_some_and(|over| over.flexible);
        let widest: fn(&Set) -> bool = |set| set.max.is_widest();
        let by_contents: fn(&Set) -> bool = |set| set.max.is_intrinsic();
        self.grow(
            group,
            flexible,
            Phase {
                needs: |over| over.least,
                affects: |set| set.min.is_intrinsic(),
                beyond: by_contents,
                limits: false,
            },
        );
        self.grow(
            group,
            flexible,
            Phase {
                needs: |over| over.min,
                affects: |set| matches!(set.min, Base::MinContent | Base::MaxContent),
                beyond: by_contents,
                limits: false,
            },
        );
        self.grow(
            group,
            flexible,
            Phase {
                needs: |over| over.max,
                affects: |set| set.min == Base::MaxContent,
                beyond: widest,
                limits: false,
            },
        );
        if flexible {
            return;
        }
        self.grow(
            group,
            false,
            Phase {
                needs: |over| over.min,
                affects: by_contents,
                beyond: by_contents,
                limits: true,
            },
        );
        self.grow(
            group,
            false,
            Phase {
                needs: |over| over.max,
                affects: widest,
                beyond: widest,
                limits: true,
            },
        );
        for over in group {
            let sets = self.sets_of(&over.stretches);
            for set in &mut self.sets[sets] {
                set.grows = false;
            }
        }
    }

    /// One step of that: every track grows by the most that one of the items asks of it.
    fn grow(&mut self, group: &[Over], flexible: bool, phase: Phase) {
        let mut tracks: Vec<(usize, f64, f64)> = Vec::new();
        let mut beyond = Vec::new();
        for over in group {
            let sets = self.sets_of(&over.stretches);
            let affected = |set: &Set| {
                (phase.affects)(set) && set.count > 0.0 && (!flexible || set.max.factor().is_some())
            };
            let size = |set: &Set| {
                if phase.limits {
                    set.limit_so_far()
                } else {
                    set.base
                }
            };
            tracks.clear();
            let mut taken = over.gaps;
            for at in sets {
                let set = &self.sets[at];
                taken += size(set) * set.count;
                if !affected(set) {
                    continue;
                }
                // How far it goes before all others are at their limits too.
                let most = match (phase.limits, set.max) {
                    (true, Limit::Fit(most)) if set.grows || set.limit.is_infinite() => most,
                    (true, _) if set.grows || set.limit.is_infinite() => f64::INFINITY,
                    _ => set.limit,
                };
                tracks.push((at, set.count, (most - size(set)).max(0.0)));
            }
            let room = ((phase.needs)(over) - taken).max(0.0);
            if flexible {
                let factor = |at: usize| self.sets[at].max.factor().unwrap_or(0.0);
                let factors: f64 = tracks.iter().map(|track| factor(track.0) * track.1).sum();
                let count: f64 = tracks.iter().map(|track| track.1).sum();
                for (at, _, share) in &mut tracks {
                    *share = if factors > 0.0 {
                        room * factor(*at) / factors
                    } else {
                        room / count
                    };
                }
            } else {
                let left = fill(&mut tracks, room);
                if left > 0.0 {
                    let all = !tracks
                        .iter()
                        .any(|track| (phase.beyond)(&self.sets[track.0]));
                    beyond.clear();
                    for &(at, count, share) in &tracks {
                        let set = &self.sets[at];
                        let headroom = match set.max {
                            _ if !all && !(phase.beyond)(set) => continue,
                            Limit::Fit(most) if phase.limits => most - size(set) - share,
                            _ => f64::INFINITY,
                        };
                        beyond.push((at, count, headroom.max(0.0)));
                    }
                    fill(&mut beyond, left);
                    beyond.sort_by_key(|track| track.0);
                    for (at, _, share) in &mut tracks {
                        if let Ok(more) = beyond.binary_search_by_key(at, |track| track.0) {
                            *share += beyond[more].2;
                        }
                    }
                }
            }
            for (at, _, share) in &tracks {
                let set = &mut self.sets[*at];
                set.plan = Some(set.plan.map_or(*share, |plan| plan.max(*share)));
            }
        }
        for over in group {
            let sets = self.sets_of(&over.stretches);
            for set in &mut self.sets[sets] {
                let Some(more) = set.plan.take() else {
                    continue;
                };
                if phase.limits {
                    set.grows |= set.limit.is_infinite();
                    set.limit = set.limit_so_far() + more;
                } else {
                    set.base += more;
                    set.limit = set.limit.max(set.base);
                }
            }
        }
    }

    /// Gives flexible tracks their part (section 12.7).
    fn share_by_factor(&mut self, over: &[Over], room: Room) {
        if !self.is_flexible() {
            return;
        }
        let fr = match room {
            Room::Least => 0.0,
            Room::Known(length) => fr_to_fill(&self.sets, length - self.gaps(self.open)),
            Room::Any => {
                let own = self.sets.iter().filter_map(|set| {
                    let factor = set.max.factor().filter(|_| set.count > 0.0)?;
                    Some(set.base / factor.max(1.0))
                });
                let items = over.iter().filter(|over| over.flexible).map(|over| {
                    let sets = &self.sets[self.sets_of(&over.stretches)];
                    fr_to_fill(sets, over.max - over.gaps)
                });
                own.chain(items).fold(0.0, f64::max)
            }
        };
        for set in &mut self.sets {
            if let Some(factor) = set.max.factor() {
                set.base = set.base.max(fr * factor);
            }
        }
    }

    pub fn is_flexible(&self) -> bool {
        self.sets.iter().any(|set| set.max.factor().is_some())
    }

    /// How many tracks take room.
    pub fn open(&self) -> u32 {
        self.open
    }

    /// Puts the tracks in their places: the first one starts at `start`, and `between`
    /// comes to the gap between two.
    pub fn arrange(&mut self, start: f64, between: f64) {
        self.start = start;
        self.gap += between;
        let (mut at, mut before) = (start, 0);
        for stretch in &mut self.stretches {
            (stretch.at, stretch.before) = (at, before);
            if stretch.closed {
                continue;
            }
            let sets = &mut self.sets[stretch.sets.clone()];
            at += sets.iter().map(|set| set.base * set.count).sum::<f64>();
            stretch.turn = 0.0;
            for set in sets {
                set.into_turn = stretch.turn;
                stretch.turn += set.base;
            }
            at += self.gap * f64::from(stretch.count);
            before += stretch.count;
        }
    }

    /// Where the track after this line starts, or the one before it ends.
    pub fn line(&self, line: u32, ends: bool) -> f64 {
        let ends = line > 0 && (ends || line >= self.tracks);
        let track = line - u32::from(ends);
        let after = self
            .stretches
            .partition_point(|stretch| stretch.first <= track);
        let Some(stretch) = after.checked_sub(1).and_then(|at| self.stretches.get(at)) else {
            return self.start;
        };
        if stretch.closed {
            // Closed tracks are on either side of the one gap around them.
            let is_after = stretch.before > 0 && (ends || stretch.before == self.open);
            return stretch.at - if is_after { self.gap } else { 0.0 };
        }
        let sets = &self.sets[stretch.sets.clone()];
        let into = track - stretch.first;
        let turns = u32::try_from(sets.len()).unwrap_or(1).max(1);
        let (whole, rest) = (into / turns, (into % turns) as usize);
        let (into_turn, base) =
            (sets.get(rest)).map_or((0.0, 0.0), |set| (set.into_turn, set.base));
        stretch.at
            + self.gap * f64::from(into)
            + into_turn
            + stretch.turn * f64::from(whole)
            + if ends { base } else { 0.0 }
    }

    pub fn tracks(&self) -> u32 {
        self.tracks
    }

    /// Where an area starts and how long it is.
    pub fn area(&self, lines: Lines) -> (f32, f32) {
        let (start, end) = (self.line(lines[0], false), self.line(lines[1], true));
        (start as f32, (end - start).max(0.0) as f32)
    }
}

/// The sizes of a pattern and of what is written besides, to know how often it fits.
pub(super) fn times_to_fit(
    list: &Tracks<TrackList>,
    percent_of: Option<f64>,
    gap: f64,
    (room, covers): (f64, bool),
) -> u32 {
    let fixed = |breadth: &Breadth| match breadth {
        Breadth::Length(length) => grid::resolve(length, &list.units, percent_of),
        _ => None,
    };
    let of = |sizes: &[TrackSize]| -> f64 {
        let size = |size: &TrackSize| {
            let (min, max) = (fixed(&size.min), fixed(&size.max));
            let size = match (min, max) {
                (Some(min), Some(max)) => max.max(min),
                (min, max) => max.or(min).unwrap_or(0.0),
            };
            size + gap
        };
        sizes.iter().map(size).sum()
    };
    let (mut pattern, mut besides) = (0.0, 0.0);
    for part in &list.list.parts {
        match part.times {
            Times::Number(times) => besides += of(&part.sizes) * f64::from(times),
            Times::Fill | Times::Fit => pattern = of(&part.sizes),
        }
    }
    // The last track has no gap after it.
    let times = (room + gap - besides) / f64::max(pattern, 1.0);
    let times = if covers {
        (times - 0.0001).ceil()
    } else {
        (times + 0.0001).floor()
    };
    times.clamp(1.0, f64::from(MOST_TRACKS)) as u32
}
