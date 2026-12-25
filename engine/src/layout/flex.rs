//! Flexbox (CSS Flexible Box Layout 1, with `gap` and the alignment keywords of CSS
//! Box Alignment 3).
//!
//! Every item is laid out on its own, as a float is, so the walk through the tree goes
//! step by step ([`Step`]) and the items are laid out between the steps:
//!
//! 1. In a column, items whose height comes from their contents are laid out first.
//! 2. [`Layout::flex_main`] puts the items on lines and shares out the room along each.
//!    Then every item is laid out at the size that gave it.
//! 3. [`Layout::flex_cross`] finds how thick each line is and stretches what stretches.
//! 4. [`Layout::flex_end`] puts everything in its place.
//!
//! So an item can be asked for more than once, and flex containers in each other could
//! double the work with every level. What keeps it down:
//!
//! - One that only becomes taller or shorter is not laid out again: its box gets the
//!   new height. Only where something in it goes by its height
//!   ([`Item::height_matters`]) is that not enough.
//! - An item laid out again takes over what is in it where that comes out the same
//!   ([`Layout::kept`]).
//! - Everything laid out again counts toward the limit for the whole page
//!   ([`super::AGAIN`]). Past it an item only gets its new size, and what is in it
//!   stays as it was laid out before. What is taken over costs nothing, or that limit would end pages that take no time.
//!
//! "Main" is the direction the items go in and "cross" the other one. The start of
//! each is a side of the container that `row-reverse` and `wrap-reverse` can turn
//! around: positions are from there until [`Layout::flex_end`] turns them.

use super::{
    Alone, Ask, Cost, Known, Layout, Measures, Out, Picture, Sizing, Space, Walk, Whole,
    push_contents,
};
use crate::controls::Mark;
use crate::controls::Shrinks;
use crate::flow::Content;
use crate::lines::SLACK;
use crate::style::{Align, Alignment, BOTTOM, BoxSizing, ComputedStyle, LEFT, RIGHT, Size, TOP};
use std::ops::Range;

/// How often the room along one line is shared out again because some item was at its
/// smallest or largest size. Each time settles at least one item, and a page could make
/// it just one; past this the others keep what they have.
const MOST_ROUNDS: usize = 256;

/// How far no items reach above and below their baseline.
const NOTHING: (f32, f32) = (f32::NEG_INFINITY, f32::NEG_INFINITY);

/// The next thing to do for the innermost flex container.
#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    /// Of the box of the flow tree at this place, whose box was just opened.
    Start(usize),
    Main,
    Cross,
    End,
    /// An item to lay out, by its place in [`Flex::items`], and whether that is the size
    /// it keeps.
    Open(usize, bool),
    Close(usize),
}

/// The size of its own that an item has, as a picture or a control does.
#[derive(Clone, Copy)]
struct Own {
    picture: Option<Picture>,
    /// How wide a picture is for its height.
    ratio: Option<f32>,
    /// Of a control.
    width: Option<f32>,
    height: Option<f32>,
}

/// The size of the content box that `flex-basis` gives, if that does not depend on the
/// contents. Percentages are `of` that length, `size` is what `width` or `height` says,
/// and `edges` are the padding and border on both sides.
fn wanted(style: &ComputedStyle, of: Option<f32>, size: Option<f32>, edges: f32) -> Option<f32> {
    let less = match style.box_sizing {
        BoxSizing::ContentBox => 0.0,
        BoxSizing::BorderBox => edges,
    };
    match style.flex.basis? {
        Size::Auto => size,
        basis => basis.definite(of).map(|basis| (basis - less).max(0.0)),
    }
}

/// Where items go along the main axis. The left and the right are sides of a row only.
fn along_main(justify: Alignment, column: bool) -> Alignment {
    let at = match justify.at {
        Align::Left | Align::Right if column => Align::Start,
        at => at,
    };
    Alignment { at, ..justify }
}

/// A flex container that is being laid out.
pub(super) struct Flex {
    column: bool,
    /// The main and the cross start are on the right or at the bottom.
    reverse: bool,
    wrap_reverse: bool,
    wraps: bool,
    /// Of its content box.
    width: f32,
    /// `None` when it is as tall as its contents.
    height: Option<f32>,
    limits: (f32, f32),
    /// What percentages of a height are of.
    percent_height: Option<f32>,
    /// Between items on a line, and between lines.
    gap: f32,
    line_gap: f32,
    justify: Alignment,
    align_lines: Alignment,
    items: Vec<Item>,
    /// The boxes out of the flow in it.
    outs: Vec<usize>,
    lines: Vec<Line>,
    /// How long its content box is along the main axis.
    main: f32,
    /// The cost of what was laid out before its items.
    cost: Cost,
}

struct Line {
    items: Range<usize>,
    cross: f32,
    /// How far the items that stand on one baseline reach above it and below it, by
    /// first and by last baselines.
    first: (f32, f32),
    last: (f32, f32),
}

/// Sizes are of content boxes.
struct Item {
    flow: usize,
    /// By side; `auto` is 0 here.
    margin: [f32; 4],
    auto: [bool; 4],
    /// Borders and padding, across and down.
    edges: (f32, f32),
    align: Alignment,
    /// It is as thick as its line, within its limits.
    stretches: bool,
    /// The limits of its cross size.
    cross_limits: (f32, f32),
    grow: f32,
    shrink: f32,
    /// How long it is before the room is shared out, and its limits.
    base: f32,
    min: f32,
    max: f32,
    /// What of those waits for the height of its contents.
    waits: Waits,
    width: f32,
    /// `None` for as tall as its contents.
    height: Option<f32>,
    /// Percentages in it are of its height.
    definite: bool,
    /// The proportion of its picture that its width or height follows, if any.
    ratio: Option<f32>,
    /// It has to be laid out again to have another height.
    height_matters: bool,
    clips: bool,
    /// It has no smallest size of its own accord.
    can_vanish: bool,
    made: Option<Made>,
}

#[derive(Clone, Copy, Default)]
struct Waits {
    base: bool,
    /// The most the smallest height can be, if it is as tall as its contents.
    min: Option<f32>,
}

impl Waits {
    fn any(self) -> bool {
        self.base || self.min.is_some()
    }
}

/// How an item came out.
#[derive(Clone, Copy)]
struct Made {
    alone: Alone,
    width: f32,
    height: Option<f32>,
    definite: bool,
    /// Its boxes in the layout tree are from this time.
    whole: bool,
}

/// `size` within a smallest and a largest size, of which the smallest wins.
fn within(size: f32, (min, max): (f32, f32)) -> f32 {
    size.min(max).max(min).max(0.0)
}

impl Item {
    fn margins(&self, column: bool) -> f32 {
        if column {
            self.margin[TOP] + self.margin[BOTTOM]
        } else {
            self.margin[LEFT] + self.margin[RIGHT]
        }
    }

    /// Its margins, borders and padding along the page's height or its width.
    fn around(&self, down: bool) -> f32 {
        self.margins(down) + if down { self.edges.1 } else { self.edges.0 }
    }

    fn hypothetical(&self) -> f32 {
        within(self.base, (self.min, self.max))
    }

    /// Its border box.
    fn outer(&self, down: bool) -> f32 {
        if down {
            self.made.map_or(0.0, |made| made.alone.height)
        } else {
            self.width + self.edges.0
        }
    }

    /// Where its first or last baseline is, from the top of its border box, which is
    /// where the baseline of a row goes by.
    fn baseline(&self, last: bool) -> f32 {
        let height = self.outer(true);
        let made = self.made.map(|made| made.alone);
        let baseline = made.and_then(|alone| {
            if last {
                alone.baseline
            } else {
                alone.first_baseline
            }
        });
        match baseline {
            // One that cuts its lines has no baseline below its bottom.
            Some(baseline) if self.clips => baseline.clamp(0.0, height.max(0.0)),
            baseline => baseline.unwrap_or(height),
        }
    }

    /// The baseline it stands on with others of its line: the last one, or the first.
    fn stands_on(&self, column: bool) -> Option<bool> {
        let (before, after) = if column { (LEFT, RIGHT) } else { (TOP, BOTTOM) };
        if self.auto[before] || self.auto[after] {
            return None;
        }
        match self.align.at {
            Align::Baseline => Some(false),
            Align::LastBaseline => Some(true),
            _ => None,
        }
    }

    /// How far its margin box reaches above and below that baseline. In a column a
    /// baseline goes down the page, along the left of the border box.
    fn beside_baseline(&self, last: bool, column: bool) -> (f32, f32) {
        if column {
            return (self.margin[LEFT], self.outer(false) + self.margin[RIGHT]);
        }
        let baseline = self.baseline(last);
        (
            self.margin[TOP] + baseline,
            self.outer(true) - baseline + self.margin[BOTTOM],
        )
    }
}

/// How far the first of `count` things is from the start, and how much more room than
/// their gap is between them, when `free` is left over. `reversed` is whether the start
/// is on the right or at the bottom.
fn spread(alignment: Alignment, free: f32, count: usize, reversed: bool) -> (f32, f32) {
    let (top_left, bottom_right) = if reversed { (free, 0.0) } else { (0.0, free) };
    if alignment.safe && free < 0.0 {
        return (top_left, 0.0);
    }
    let count = count as f32;
    let start = match alignment.at {
        Align::Auto | Align::Normal | Align::Stretch | Align::Baseline | Align::FlexStart => 0.0,
        // Edge stretches the lines for `last baseline`; the standard says this.
        Align::FlexEnd | Align::LastBaseline => free,
        Align::Start | Align::Left => top_left,
        Align::End | Align::Right => bottom_right,
        Align::Center => free / 2.0,
        Align::SpaceBetween if free > 0.0 && count > 1.0 => return (0.0, free / (count - 1.0)),
        Align::SpaceAround if free > 0.0 => return (free / count / 2.0, free / count),
        Align::SpaceEvenly if free > 0.0 => {
            let part = free / (count + 1.0);
            return (part, part);
        }
        Align::SpaceBetween => 0.0,
        Align::SpaceAround | Align::SpaceEvenly => top_left,
    };
    (start, 0.0)
}

/// Shares out a line that is `room` long among its items: the size along the main axis
/// of each (CSS Flexbox 1 section 9.7).
fn share_out(items: &[Item], room: f32, gap: f32, column: bool) -> Vec<f32> {
    let gaps = f64::from(gap) * items.len().saturating_sub(1) as f64;
    let around: f64 = items.iter().map(|i| f64::from(i.around(column))).sum();
    let room = f64::from(room) - around - gaps;
    let mut sizes: Vec<f32> = items.iter().map(Item::hypothetical).collect();
    let taken: f64 = sizes.iter().map(|&size| f64::from(size)).sum();
    let grows = taken < room;
    let factor = |item: &Item| f64::from(if grows { item.grow } else { item.shrink });
    // Those that can still change, and how much the others take.
    let mut open: Vec<usize> = Vec::new();
    let mut settled = 0.0;
    for (at, item) in items.iter().enumerate() {
        let size = sizes[at];
        let past = if grows {
            item.base > size
        } else {
            item.base < size
        };
        if factor(item) == 0.0 || past {
            settled += f64::from(size);
        } else {
            open.push(at);
        }
    }
    let bases = |open: &[usize]| -> f64 { open.iter().map(|&at| f64::from(items[at].base)).sum() };
    let first_free = room - settled - bases(&open);
    for round in 0.. {
        if open.is_empty() {
            break;
        }
        let mut free = room - settled - bases(&open);
        let factors: f64 = open.iter().map(|&at| factor(&items[at])).sum();
        if factors < 1.0 && (first_free * factors).abs() < free.abs() {
            free = first_free * factors;
        }
        // An item shrinks by its factor and by how long it is.
        let part = |item: &Item| factor(item) * if grows { 1.0 } else { f64::from(item.base) };
        let parts: f64 = open.iter().map(|&at| part(&items[at])).sum();
        let mut past = 0.0;
        let mut wanted = Vec::with_capacity(open.len());
        for &at in &open {
            let item = &items[at];
            let share = if parts > 0.0 {
                free * part(item) / parts
            } else {
                0.0
            };
            let size = (f64::from(item.base) + share) as f32;
            sizes[at] = within(size, (item.min, item.max));
            past += f64::from(sizes[at]) - f64::from(size);
            wanted.push(size);
        }
        // Too much in all: the largest limits hold for sure, and the other way round.
        let mut kept = Vec::new();
        for (&at, &wanted) in open.iter().zip(&wanted) {
            let size = sizes[at];
            let settles = round + 1 >= MOST_ROUNDS
                || past == 0.0
                || (past > 0.0 && size > wanted)
                || (past < 0.0 && size < wanted);
            if settles {
                settled += f64::from(size);
            } else {
                kept.push(at);
            }
        }
        // Rounding could settle none.
        if kept.len() == open.len() {
            break;
        }
        open = kept;
    }
    sizes
}

/// How wide a picture is without a width of its own: by its height if that is known,
/// or else its own size within its limits for the height.
fn picture_width(picture: &Picture, sizing: &Sizing, height: Option<f32>, ratio: f32) -> f32 {
    match height {
        Some(height) => height * ratio,
        None => {
            let limits = Sizing {
                min_width: 0.0,
                max_width: f32::INFINITY,
                ..sizing.clone()
            };
            limits.fit_limits(picture.width, picture.height).0
        }
    }
}

impl Layout {
    /// How wide the contents of a flex container have to be, and how wide they are when
    /// nothing in them wraps.
    pub(super) fn flex_extremes(&self, flow: usize) -> (f32, f32) {
        let style = &self.style(flow).flex;
        let gap = style.column_gap.definite(None).unwrap_or(0.0);
        let (mut narrowest, mut widest) = (0.0f32, 0.0f32);
        let contents = self.tree.boxes.get(flow).map(|holder| &holder.contents);
        let items = contents.into_iter().flatten().filter_map(|content| {
            let Content::Block(item) = content else {
                return None;
            };
            Some(*item)
        });
        for (at, item) in items.enumerate() {
            let (mut least, mut most) = self.outer_extremes(item);
            if let Some(width) = self.stretched_width(flow, item) {
                (least, most) = (width, width);
            }
            if style.direction.column {
                (narrowest, widest) = (narrowest.max(least), widest.max(most));
                continue;
            }
            // One that starts from another size and cannot go to that of its contents
            // stays there.
            if let Some((base, stays)) = self.starting_width(item) {
                let flex = &self.style(item).flex;
                let kept = |size: f32| {
                    let factor = if size > base { flex.grow } else { flex.shrink };
                    size != base && factor == 0.0
                };
                if kept(least) && !style.wrap.wraps {
                    least = stays;
                }
                if kept(most) {
                    most = stays;
                }
            }
            let gap = if at > 0 { gap } else { 0.0 };
            widest += gap + most;
            if style.wrap.wraps {
                narrowest = narrowest.max(least);
            } else {
                narrowest += gap + least;
            }
        }
        (narrowest.max(0.0), widest.max(narrowest).max(0.0))
    }

    /// The width of the margin box of a picture that is as tall as the row it is in,
    /// if that says how tall it is.
    fn stretched_width(&self, container: usize, flow: usize) -> Option<f32> {
        let picture = self.picture(flow).filter(|picture| picture.has_shape())?;
        let (around, style) = (self.style(container).flex, self.style(flow));
        let align = match style.flex.align_self.at {
            Align::Auto => around.align_items.at,
            own => own,
        };
        let auto = [
            style.width,
            style.height,
            style.margin[TOP],
            style.margin[BOTTOM],
        ];
        if around.direction.column
            || around.wrap.wraps
            || !matches!(align, Align::Normal | Align::Stretch)
            || auto.map(|size| size == Size::Auto) != [true, true, false, false]
        {
            return None;
        }
        let holder = self.sizing(container, None, None);
        let height = holder.clamp_height(holder.height?);
        let sizing = self.plain_sizing(flow, None, None);
        let margin = |side: usize| style.margin[side].resolve(0.0);
        let height = height - margin(TOP) - margin(BOTTOM) - sizing.edge(TOP) - sizing.edge(BOTTOM);
        let height = within(height, (sizing.min_height, sizing.max_height));
        let width = sizing.clamp_width(height * picture.width / picture.height);
        let width = width + sizing.horizontal + margin(LEFT) + margin(RIGHT);
        width.is_finite().then_some(width)
    }

    /// The least and the most width that the contents of an item take. What a control
    /// says is not broken.
    fn contents_width(&self, flow: usize) -> (f32, f32) {
        let (least, most) = self.extremes.get(flow).copied().unwrap_or_default();
        match self.own(flow).map(|own| own.shrinks) {
            None | Some(Shrinks::AsAnyBox) => (least, most),
            Some(Shrinks::Never | Shrinks::WithPercentage) => (most, most),
        }
    }

    /// Whether an item has no smallest size of its own accord along the main axis.
    fn can_vanish(&self, flow: usize, column: bool) -> bool {
        let style = self.style(flow);
        match self.own(flow).map(|own| own.shrinks) {
            None | Some(Shrinks::AsAnyBox) => style.clips,
            Some(Shrinks::Never) => false,
            Some(Shrinks::WithPercentage) => !column && matches!(style.width, Size::Percent(_)),
        }
    }

    /// The least an item in a row is wide, when its contents have to be `least`.
    fn smallest_width(&self, flow: usize, sizing: &Sizing, least: f32) -> f32 {
        // A table is never narrower than what is in it, which is part of its limits.
        if self.style(flow).min_width != Size::Auto || self.is_table(flow) {
            return sizing.min_width;
        }
        if self.can_vanish(flow, false) {
            return 0.0;
        }
        let asked = sizing.width.unwrap_or(f32::INFINITY);
        least.min(asked).min(sizing.max_width)
    }

    /// The width of the margin box of the item in a row that it starts from before the
    /// room is shared out, and the same within its limits, when the container has no
    /// width yet. None when its contents say where it starts.
    fn starting_width(&self, flow: usize) -> Option<(f32, f32)> {
        let style = self.style(flow);
        let sizing = self.plain_sizing(flow, None, None);
        let (least, _) = self.contents_width(flow);
        let margin = |side: usize| style.margin[side].resolve(0.0);
        let around = sizing.horizontal + margin(LEFT) + margin(RIGHT);
        let asked = match style.flex.basis {
            None => None,
            _ => wanted(style, None, sizing.width, sizing.horizontal).or(sizing.width),
        };
        let base = asked?;
        let min = self.smallest_width(flow, &sizing, least);
        Some((
            base + around,
            within(base, (min, sizing.max_width)) + around,
        ))
    }

    pub(super) fn flex_step(&mut self, step: Step, walk: &mut Vec<Walk>) {
        match step {
            Step::Start(flow) => self.flex_start(flow, walk),
            Step::Open(at, keeps) => self.open_item(at, keeps, walk),
            Step::Close(at) => {
                if let Some(alone) = self.close_alone() {
                    self.item_made(at, alone, true);
                }
            }
            Step::Main | Step::Cross | Step::End => {
                let Some(mut flex) = self.flexes.pop() else {
                    return;
                };
                match step {
                    Step::Main => self.flex_main(&mut flex, walk),
                    Step::Cross => self.flex_cross(&mut flex, walk),
                    _ => {
                        self.flex_end(&flex);
                        return;
                    }
                }
                self.flexes.push(flex);
            }
        }
    }

    fn flex_start(&mut self, flow: usize, walk: &mut Vec<Walk>) {
        let (Some(frame), Some(holder)) = (self.frames.last(), self.tree.boxes.get(flow)) else {
            return;
        };
        let style = self.style(flow).flex;
        let column = style.direction.column;
        let row_gap = style.row_gap.definite(frame.definite_height).unwrap_or(0.0);
        let column_gap = style.column_gap.resolve(frame.content_width);
        let (gap, line_gap) = if column {
            (row_gap, column_gap)
        } else {
            (column_gap, row_gap)
        };
        let mut flex = Flex {
            column,
            reverse: style.direction.reverse,
            wrap_reverse: style.wrap.reverse,
            wraps: style.wrap.wraps,
            width: frame.content_width,
            height: frame.height.map(|height| frame.clamp(height).max(0.0)),
            limits: (frame.min_height, frame.max_height),
            percent_height: frame.definite_height,
            gap,
            line_gap,
            justify: along_main(style.justify_content, column),
            align_lines: style.align_content,
            items: Vec::new(),
            outs: Vec::new(),
            lines: Vec::new(),
            main: 0.0,
            cost: self.flow.cost,
        };
        let align = style.align_items;
        let mut items = Vec::with_capacity(holder.contents.len());
        for content in &holder.contents {
            match content {
                Content::Block(item) => items.push(self.flex_item(&flex, *item, align)),
                Content::Out(out) => flex.outs.push(*out),
                // There are no others in a flex container.
                Content::Lines(_) | Content::Float(_) => {}
            }
        }
        flex.items = items;
        walk.push(Walk::Flex(Step::Main));
        let first = (0..flex.items.len()).rev();
        let first = first.filter(|&at| flex.items[at].waits.any());
        walk.extend(first.map(|at| Walk::Flex(Step::Open(at, false))));
        self.flexes.push(flex);
    }

    /// An item before anything of it is laid out.
    fn flex_item(&self, flex: &Flex, flow: usize, align_items: Alignment) -> Item {
        let style = self.style(flow);
        let sizing = self.plain_sizing(flow, Some(flex.width), flex.percent_height);
        let edges = (sizing.horizontal, sizing.edge(TOP) + sizing.edge(BOTTOM));
        let auto = style.margin.map(|margin| margin == Size::Auto);
        let align = match style.flex.align_self {
            Alignment::AUTO => align_items,
            own => own,
        };
        let (sides, size) = if flex.column {
            ([LEFT, RIGHT], style.width)
        } else {
            ([TOP, BOTTOM], style.height)
        };
        let stretches = matches!(align.at, Align::Normal | Align::Stretch)
            && size == Size::Auto
            && !sides.iter().any(|&side| auto[side]);
        // A box to tick stays square, in the middle of the room it would fill.
        let holder = self.tree.boxes.get(flow);
        let ticked = holder.and_then(|holder| holder.mark);
        let square = stretches && matches!(ticked, Some(Mark::Check { .. } | Mark::Radio { .. }));
        let align = if square {
            Alignment {
                at: Align::Center,
                safe: false,
            }
        } else {
            align
        };
        let stretches = stretches && !square;
        let picture = self.picture(flow).copied();
        let ratio = picture.map(|picture| picture.width / picture.height);
        let ratio = ratio.filter(|ratio| ratio.is_finite() && *ratio > 0.0);
        let across = (sizing.min_width, sizing.max_width);
        let down = (sizing.min_height, sizing.max_height);
        let mut item = Item {
            flow,
            margin: style.margin.map(|margin| margin.resolve(flex.width)),
            auto,
            edges,
            align,
            stretches,
            cross_limits: if flex.column { across } else { down },
            grow: style.flex.grow,
            shrink: style.flex.shrink,
            base: 0.0,
            min: if flex.column { down.0 } else { across.0 },
            max: if flex.column { down.1 } else { across.1 },
            waits: Waits::default(),
            width: 0.0,
            height: None,
            definite: true,
            ratio: None,
            height_matters: holder.is_some_and(|holder| {
                let shares_out = holder.flex || holder.grid.is_some();
                shares_out || holder.height_matters || holder.picture.is_some()
            }) || self.own(flow).is_some(),
            clips: self.clips(flow),
            can_vanish: self.can_vanish(flow, flex.column),
            made: None,
        };
        let own_height = self.sizing(flow, None, None).height;
        let own = Own {
            picture,
            ratio,
            width: self.own(flow).and_then(|own| own.width),
            height: own_height.filter(|_| self.own(flow).is_some()),
        };
        if flex.column {
            self.column_item(flex, &mut item, &sizing, own);
        } else {
            self.row_item(flex, &mut item, &sizing, own);
        }
        item
    }

    /// Gives an item in a row its size and limits along the row, and its height as far
    /// as that is known.
    fn row_item(&self, flex: &Flex, item: &mut Item, sizing: &Sizing, own: Own) {
        let style = self.style(item.flow);
        let down = item.cross_limits;
        let stretched = flex
            .height
            .filter(|_| item.stretches && !flex.wraps)
            .map(|height| within(height - item.around(true), down));
        item.height = sizing
            .height
            .map(|height| within(height, down))
            .or(stretched);
        let (least, most) = match (own.picture, own.width) {
            (Some(picture), _) => {
                let ratio = own.ratio.unwrap_or(0.0);
                let width = picture_width(&picture, sizing, item.height, ratio);
                (width, width)
            }
            (None, Some(width)) => (width, width),
            (None, None) => self.contents_width(item.flow),
        };
        let wanted = wanted(style, Some(flex.width), sizing.width, item.edges.0);
        item.base = wanted.unwrap_or(most);
        item.min = self.smallest_width(item.flow, sizing, least);
        if item.height.is_none() {
            item.ratio = own.ratio;
            item.height = own.height.map(|height| within(height, down));
        }
    }

    /// The same in a column.
    fn column_item(&self, flex: &Flex, item: &mut Item, sizing: &Sizing, own: Own) {
        let flow = item.flow;
        let style = self.style(flow);
        let free = flex.width - item.around(false);
        let width = match sizing.width {
            Some(width) => width,
            None if item.stretches && !flex.wraps => free,
            None => match (own.picture, own.width) {
                // What `height` says comes in as its size along the column.
                (Some(picture), _) => {
                    let limits = Sizing {
                        min_height: 0.0,
                        max_height: f32::INFINITY,
                        ..sizing.clone()
                    };
                    limits.fit_limits(picture.width, picture.height).0
                }
                (None, Some(width)) => width,
                (None, None) => self.shrink(flow, free),
            },
        };
        item.width = within(width, item.cross_limits);
        if sizing.width.is_none() && (flex.wraps || !item.stretches) {
            item.ratio = own.ratio;
        }
        // How tall it is by what it shows, if it is not laid out to know that.
        let shown = match own.picture {
            Some(picture) => Some(own.ratio.map_or(picture.height, |ratio| item.width / ratio)),
            None => own.height,
        };
        let base = wanted(style, flex.percent_height, sizing.height, item.edges.1);
        // One that starts from a known height counts as having one.
        item.definite = flex.percent_height.is_some() || base.is_some();
        match base.or(shown) {
            Some(base) => item.base = base,
            None => item.waits.base = true,
        }
        if self.is_table(flow) {
            // It is never shorter than what is in it.
            item.waits.min = Some(f32::INFINITY);
        } else if style.min_height == Size::Auto {
            let most = item.max.min(sizing.height.unwrap_or(f32::INFINITY));
            // Nothing makes it shorter than the height it asks for.
            let keeps = sizing.height.is_some()
                && style.flex.basis == Some(Size::Auto)
                && (item.shrink == 0.0 || (flex.height.is_none() && flex.limits.1.is_infinite()));
            if !(item.can_vanish || keeps) {
                match shown {
                    Some(shown) => item.min = shown.min(most),
                    None => item.waits.min = Some(most),
                }
            }
        }
    }

    /// The edges and sizes that an item is laid out at.
    fn item_sizing(&self, flex: &Flex, item: &Item) -> Sizing {
        let width = Some(flex.width);
        let mut sizing = self.plain_sizing(item.flow, width, flex.percent_height);
        sizing.height = item.height;
        sizing.definite = item.definite;
        if flex.column {
            // Its height is within its limits already, or the one of its contents is
            // what is asked for.
            (sizing.min_height, sizing.max_height) = (0.0, f32::INFINITY);
        }
        sizing
    }

    /// Lays an item out at the size it has now, or takes that over.
    fn open_item(&mut self, at: usize, keeps: bool, walk: &mut Vec<Walk>) {
        let Some(flex) = self.flexes.last() else {
            return;
        };
        let Some(item) = flex.items.get(at) else {
            return;
        };
        let sizing = self.item_sizing(flex, item);
        let (flow, width) = (item.flow, item.width);
        let containing = (flex.width, flex.percent_height);
        match self.known(flow, &Measures::new(&sizing, width)) {
            Some(Known::Whole(Whole(alone))) => {
                self.shifts[alone.index] = self.shift(flow, self.style(flow), containing);
                self.item_made(at, alone, true);
            }
            // Its boxes are only needed at the size it keeps.
            Some(Known::Size(alone)) if !keeps => self.item_made(at, alone, false),
            _ => {
                let ask = Ask {
                    flow,
                    sizing: &sizing,
                    width,
                    containing,
                    again: item.height_matters || (flex.column && flex.wraps),
                    repeats: item.made.is_some_and(|made| made.whole),
                };
                self.open_alone(&ask);
                walk.push(Walk::Flex(Step::Close(at)));
                push_contents(walk, &self.tree, flow);
            }
        }
    }

    fn item_made(&mut self, at: usize, mut alone: Alone, whole: bool) {
        let item = |flex: &Flex| flex.items.get(at).map(|item| item.flow);
        let flow = self.flexes.last().and_then(item);
        let table = flow.is_some_and(|flow| self.is_table(flow));
        let flex = self.flexes.last_mut();
        if let Some(item) = flex.and_then(|flex| flex.items.get_mut(at)) {
            // One that is given its height has it, also with a taller marker. Only a
            // table can still be taller.
            if let Some(height) = item.height.filter(|_| !table) {
                alone.height = height + item.edges.1;
            }
            item.made = Some(Made {
                alone,
                width: item.width,
                height: item.height,
                definite: item.definite,
                whole,
            });
        }
    }

    /// Whether an item has to be laid out to have the size it has now. If only its
    /// height is another one, that can be all there is to change.
    fn has_to_be_made(&self, item: &mut Item, settled: bool) -> bool {
        let Some(made) = &mut item.made else {
            return true;
        };
        if !made.whole && settled {
            return true;
        }
        let Some(height) = item.height else {
            return made.width != item.width;
        };
        let outer = height + item.edges.1;
        let as_before = made.height == item.height && made.definite == item.definite;
        // Only percentages tell a height that is known from the same one that is not.
        let tells = |flow: usize| self.tree.boxes.get(flow).is_some_and(|b| b.height_matters);
        let same_height =
            as_before || (made.alone.height == outer && !(item.definite && tells(item.flow)));
        let changes = made.width != item.width || (item.height_matters && !same_height);
        if changes && (!made.whole || self.may_repeat(made.alone.cost.boxes)) {
            return true;
        }
        // A table can be taller than it is told to be.
        let table = self.is_table(item.flow);
        made.alone.height = if table {
            outer.max(made.alone.height)
        } else {
            outer
        };
        made.height = item.height;
        false
    }

    /// Lays out those items that need it, and then takes the next step.
    fn make_items(&self, flex: &mut Flex, next: Step, walk: &mut Vec<Walk>) {
        walk.push(Walk::Flex(next));
        let settled = matches!(next, Step::End);
        for at in (0..flex.items.len()).rev() {
            if self.has_to_be_made(&mut flex.items[at], settled) {
                walk.push(Walk::Flex(Step::Open(at, settled)));
            }
        }
    }

    /// Puts the items on lines and gives each its size along them.
    fn flex_main(&mut self, flex: &mut Flex, walk: &mut Vec<Walk>) {
        let column = flex.column;
        for item in &mut flex.items {
            let Some(made) = item.made.filter(|_| item.waits.any()) else {
                continue;
            };
            let contents = (made.alone.height - item.edges.1).max(0.0);
            if item.waits.base {
                item.base = contents;
            }
            if let Some(most) = item.waits.min {
                item.min = item.min.max(contents.min(most));
            }
        }

        let room = if column {
            let longest = within(f32::INFINITY, flex.limits);
            flex.height.unwrap_or(longest)
        } else {
            flex.width
        };
        let mut start = 0;
        let (mut length, mut longest) = (0.0f32, 0.0f32);
        for (at, item) in flex.items.iter().enumerate() {
            let outer = item.hypothetical() + item.around(column);
            if at == start {
                length = outer;
            } else if flex.wraps && length + flex.gap + outer > room + SLACK {
                flex.lines.push(Line::new(start..at));
                longest = longest.max(length);
                start = at;
                length = outer;
            } else {
                length += flex.gap + outer;
            }
        }
        if start < flex.items.len() {
            flex.lines.push(Line::new(start..flex.items.len()));
            longest = longest.max(length);
        }
        flex.main = if column {
            let contents = within(longest, flex.limits);
            flex.height.unwrap_or(contents)
        } else {
            flex.width
        };

        for line in &flex.lines {
            let items = &mut flex.items[line.items.clone()];
            let sizes = share_out(items, flex.main, flex.gap, column);
            for (item, size) in items.iter_mut().zip(sizes) {
                if column {
                    item.height = Some(size);
                    if let Some(ratio) = item.ratio {
                        item.width = within(size * ratio, item.cross_limits);
                    }
                } else {
                    item.width = size;
                    if let Some(ratio) = item.ratio {
                        item.height = Some(within(size / ratio, item.cross_limits));
                    }
                }
            }
        }
        self.make_items(flex, Step::Cross, walk);
    }

    /// Finds how thick each line is, and stretches what is as thick as its line.
    fn flex_cross(&mut self, flex: &mut Flex, walk: &mut Vec<Walk>) {
        let column = flex.column;
        for line in &mut flex.lines {
            let mut thickest = 0.0f32;
            for item in &flex.items[line.items.clone()] {
                if let Some(last) = item.stands_on(column) {
                    let (above, below) = item.beside_baseline(last, column);
                    let group = if last {
                        &mut line.last
                    } else {
                        &mut line.first
                    };
                    *group = (group.0.max(above), group.1.max(below));
                } else {
                    thickest = thickest.max(item.outer(!column) + item.margins(!column));
                }
            }
            let together = |(above, below): (f32, f32)| above + below;
            line.cross = thickest
                .max(together(line.first))
                .max(together(line.last))
                .max(0.0);
        }
        let room = if column {
            flex.width
        } else {
            let gaps = flex.line_gap * flex.lines.len().saturating_sub(1) as f32;
            let lines: f32 = flex.lines.iter().map(|line| line.cross).sum();
            flex.height.unwrap_or(within(lines + gaps, flex.limits))
        };
        let free = room - flex.thickness();
        let count = flex.lines.len() as f32;
        if !flex.wraps {
            for line in &mut flex.lines {
                line.cross = room;
            }
        } else if free > 0.0 && matches!(flex.align_lines.at, Align::Normal | Align::Stretch) {
            for line in &mut flex.lines {
                line.cross += free / count;
            }
        }
        for line in &flex.lines {
            for item in &mut flex.items[line.items.clone()] {
                if !item.stretches {
                    continue;
                }
                let size = within(line.cross - item.around(!column), item.cross_limits);
                if column {
                    item.width = size;
                } else {
                    item.height = Some(size);
                }
            }
        }
        self.make_items(flex, Step::End, walk);
    }

    /// Puts the items in their places, and notes where the boxes out of the flow would
    /// stand.
    fn flex_end(&mut self, flex: &Flex) {
        let Some(frame) = self.frames.last() else {
            return;
        };
        let (parent, left, top) = (frame.box_index, frame.content_left, frame.above);
        let column = flex.column;
        let thickness = flex.thickness();
        let (width, height) = if column {
            (flex.width, flex.main)
        } else {
            let height = flex.height.unwrap_or(within(thickness, flex.limits));
            (flex.width, height)
        };
        let cross = if column { width } else { height };
        let lines = flex.lines.len();
        let (start, between) = if flex.wraps {
            let free = cross - thickness;
            spread(flex.align_lines, free, lines, flex.wrap_reverse)
        } else {
            (0.0, 0.0)
        };
        let mut line_at = start;
        let mut tops = vec![0.0; flex.items.len()];
        for line in &flex.lines {
            let places = flex.along(line);
            for (at, main_at) in line.items.clone().zip(places) {
                let item = &flex.items[at];
                let Some(made) = item.made else {
                    continue;
                };
                let across = line_at + flex.across(line, item);
                let turn = |at: f32, whole: f32, size: f32, turned: bool| {
                    if turned { whole - at - size } else { at }
                };
                let main_at = turn(main_at, flex.main, item.outer(column), flex.reverse);
                let across = turn(across, cross, item.outer(!column), flex.wrap_reverse);
                let (x, y) = if column {
                    (across, main_at)
                } else {
                    (main_at, across)
                };
                if let Some(block) = self.boxes.get_mut(made.alone.index) {
                    (block.x, block.y) = (left + x, top + y);
                    block.width = item.width + item.edges.0;
                    block.height = made.alone.height;
                }
                self.boxes[parent].children.push(made.alone.index);
                tops[at] = top + y;
            }
            line_at += line.cross + flex.line_gap + between;
        }
        for &flow in &flex.outs {
            let (main, cross) = self.out_room(flex, flow, (flex.main, cross));
            let (across, down) = if column { (cross, main) } else { (main, cross) };
            self.note_out(Out {
                flow,
                parent,
                x: left,
                y: top,
                room: [across, down],
            });
        }
        self.flow.first_baseline = flex.baseline(false, &tops);
        self.flow.baseline = flex.baseline(true, &tops);
        self.flow.cursor = top + height;
        // Each item counts once, however often it was laid out.
        self.flow.cost = flex.cost;
        for made in flex.items.iter().filter_map(|item| item.made) {
            self.flow.cost.add(made.alone.cost);
        }
        self.drop_kept();
    }

    /// The room along the main and the cross axis, of these lengths, that a box out of
    /// the flow would stand in: as if it were the only item (section 4.1).
    fn out_room(&self, flex: &Flex, flow: usize, (main, cross): (f32, f32)) -> (Space, Space) {
        let own = self.style(flow).flex.align_self;
        let align = if own == Alignment::AUTO {
            let around = self.frames.last().map(|frame| self.style(frame.flow));
            around.map_or(Alignment::NORMAL, |style| style.flex.align_items)
        } else {
            own
        };
        let align = Alignment {
            at: match align.at {
                Align::Baseline => Align::Start,
                Align::LastBaseline => Align::End,
                at => at,
            },
            ..align
        };
        let share = |alignment: Alignment, reversed: bool| {
            let share = spread(alignment, 1.0, 1, reversed).0;
            if reversed { 1.0 - share } else { share }
        };
        let along = Space {
            length: main,
            share: share(flex.justify, flex.reverse),
            // As in Edge, whatever `justify-content` says.
            safe: false,
        };
        let across = Space {
            length: cross,
            share: share(align, flex.wrap_reverse),
            safe: align.safe,
        };
        (along, across)
    }
}

impl Line {
    fn new(items: Range<usize>) -> Line {
        Line {
            items,
            cross: 0.0,
            first: NOTHING,
            last: NOTHING,
        }
    }
}

impl Flex {
    /// How thick all lines are together, with the gaps between them.
    fn thickness(&self) -> f32 {
        let gaps = self.line_gap * self.lines.len().saturating_sub(1) as f32;
        self.lines.iter().map(|line| line.cross).sum::<f32>() + gaps
    }

    /// The first or last baseline of the container, with the tops of its items: that
    /// of the line at the top or at the bottom. Items that stand on a baseline there
    /// come before the one at that end of the line.
    fn baseline(&self, last: bool, tops: &[f32]) -> Option<f32> {
        let end = |from_end: bool, items: &mut dyn DoubleEndedIterator<Item = usize>| {
            if from_end {
                items.next_back()
            } else {
                items.next()
            }
        };
        let line = end(last != self.wrap_reverse, &mut (0..self.lines.len()))?;
        let items = self.lines.get(line)?.items.clone();
        let stands = |on_last: bool| {
            let mut items = items.clone();
            items
                .find(|&at| !self.column && self.items[at].stands_on(false) == Some(on_last))
                .map(|at| (at, on_last))
        };
        let at_end = || Some((end(last != self.reverse, &mut items.clone())?, last));
        let (at, of_last) = stands(last).or_else(|| stands(!last)).or_else(at_end)?;
        Some(tops.get(at)? + self.items[at].baseline(of_last))
    }

    /// Where the border boxes of a line's items start, from the main start.
    fn along(&self, line: &Line) -> Vec<f32> {
        let items = &self.items[line.items.clone()];
        let column = self.column;
        let outer = |item: &Item| item.outer(column) + item.margins(column);
        let taken: f32 = items.iter().map(outer).sum();
        let gaps = self.gap * items.len().saturating_sub(1) as f32;
        let free = self.main - taken - gaps;
        let (first, second) = match (column, self.reverse) {
            (false, false) => (LEFT, RIGHT),
            (false, true) => (RIGHT, LEFT),
            (true, false) => (TOP, BOTTOM),
            (true, true) => (BOTTOM, TOP),
        };
        let auto = |item: &Item| usize::from(item.auto[first]) + usize::from(item.auto[second]);
        let autos: usize = items.iter().map(auto).sum();
        // Margins that are `auto` take all there is before anything is aligned.
        let each = if autos > 0 {
            free.max(0.0) / autos as f32
        } else {
            0.0
        };
        let left_over = if autos > 0 { free.min(0.0) } else { free };
        let (start, between) = spread(self.justify, left_over, items.len(), self.reverse);
        let margin =
            |item: &Item, side: usize| item.margin[side] + if item.auto[side] { each } else { 0.0 };
        let mut at = start;
        let mut places = Vec::with_capacity(items.len());
        for item in items {
            at += margin(item, first);
            places.push(at);
            at += item.outer(column) + margin(item, second) + self.gap + between;
        }
        places
    }

    /// How far an item's border box is from the cross start of its line.
    fn across(&self, line: &Line, item: &Item) -> f32 {
        let column = self.column;
        let (first, second) = match (column, self.wrap_reverse) {
            (false, false) => (TOP, BOTTOM),
            (false, true) => (BOTTOM, TOP),
            (true, false) => (LEFT, RIGHT),
            (true, true) => (RIGHT, LEFT),
        };
        let free = line.cross - item.outer(!column) - item.margins(!column);
        let before = match (item.auto[first], item.auto[second]) {
            (true, true) => free.max(0.0) / 2.0,
            (true, false) => free.max(0.0),
            (false, true) => 0.0,
            (false, false) => match item.stands_on(column) {
                Some(last) => {
                    let group = if last { line.last } else { line.first };
                    let own = item.beside_baseline(last, column);
                    // First baselines are together at the start of the line, and last
                    // ones at its end.
                    let start = if last {
                        line.cross - group.0 - group.1
                    } else {
                        0.0
                    };
                    start
                        + if self.wrap_reverse {
                            group.1 - own.1
                        } else {
                            group.0 - own.0
                        }
                }
                None => spread(item.align, free, 1, self.wrap_reverse).0,
            },
        };
        before + item.margin[first]
    }
}

#[cfg(test)]
mod tests {
    use crate::layout::tests::assert_rects;

    #[test]
    fn items_stand_in_a_row_or_a_column_in_either_direction() {
        assert_rects(
            "<div id=f style='display: flex; width: 300px'>\
             <div id=b style='width: 50px; height: 20px'></div>\
             <div id=c style='width: 60px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 20.0]),
                ("b", [0.0, 0.0, 50.0, 20.0]),
                ("c", [50.0, 0.0, 60.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px; flex-direction: row-reverse'>\
             <div id=b style='width: 50px; height: 20px'></div>\
             <div id=c style='width: 60px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 20.0]),
                ("b", [250.0, 0.0, 50.0, 20.0]),
                ("c", [190.0, 0.0, 60.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px; flex-direction: column'>\
             <div id=b style='width: 50px; height: 20px'></div>\
             <div id=c style='height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 30.0]),
                ("b", [0.0, 0.0, 50.0, 20.0]),
                ("c", [0.0, 20.0, 300.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 90px; flex-direction: column-reverse'>\
             <div id=b style='width: 50px; height: 20px'></div>\
             <div id=c style='height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 90.0]),
                ("b", [0.0, 70.0, 50.0, 20.0]),
                ("c", [0.0, 60.0, 300.0, 10.0]),
            ],
        );
    }

    #[test]
    fn free_room_goes_to_the_items_by_flex_grow() {
        assert_rects(
            "<div id=f style='display: flex; width: 300px'>\
             <div id=b style='flex: 1; height: 10px'></div>\
             <div id=c style='flex: 2; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 10.0]),
                ("b", [0.0, 0.0, 100.0, 10.0]),
                ("c", [100.0, 0.0, 200.0, 10.0]),
            ],
        );
        // Below 1 in all, some is left.
        assert_rects(
            "<div id=f style='display: flex; width: 300px'>\
             <div id=b style='width: 100px; height: 10px; flex-grow: 0.25'></div>\
             <div id=c style='width: 100px; height: 10px; flex-grow: 0.25'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 10.0]),
                ("b", [0.0, 0.0, 125.0, 10.0]),
                ("c", [125.0, 0.0, 125.0, 10.0]),
            ],
        );
        // What one may not take goes to the others.
        assert_rects(
            "<div id=f style='display: flex; width: 300px'>\
             <div id=b style='flex: 1; max-width: 40px; height: 10px'></div>\
             <div id=c style='flex: 1; height: 10px'></div>\
             <div id=d style='flex: 1; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 10.0]),
                ("b", [0.0, 0.0, 40.0, 10.0]),
                ("c", [40.0, 0.0, 130.0, 10.0]),
                ("d", [170.0, 0.0, 130.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; height: 200px; flex-direction: column'>\
             <div id=b style='flex: 1'></div>\
             <div id=c style='flex: 3; min-height: 170px'></div></div>",
            &[
                ("f", [0.0, 0.0, 800.0, 200.0]),
                ("b", [0.0, 0.0, 800.0, 30.0]),
                ("c", [0.0, 30.0, 800.0, 170.0]),
            ],
        );
    }

    #[test]
    fn items_shrink_by_their_size_and_flex_shrink_but_not_below_their_contents() {
        assert_rects(
            "<div id=f style='display: flex; width: 100px'>\
             <div id=b style='width: 100px; height: 10px'></div>\
             <div id=c style='width: 300px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 10.0]),
                ("b", [0.0, 0.0, 25.0, 10.0]),
                ("c", [25.0, 0.0, 75.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 100px'>\
             <div id=b style='width: 100px; height: 10px; flex-shrink: 0'></div>\
             <div id=c style='width: 300px; height: 10px; min-width: 20px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 10.0]),
                ("b", [0.0, 0.0, 100.0, 10.0]),
                ("c", [100.0, 0.0, 20.0, 10.0]),
            ],
        );
        // The item with contents 80 pixels wide stays that wide.
        assert_rects(
            "<div id=f style='display: flex; width: 100px'><div id=b style='width: 90px'>\
             <div id=c style='width: 80px; height: 10px'></div></div>\
             <div id=d style='width: 90px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 10.0]),
                ("b", [0.0, 0.0, 80.0, 10.0]),
                ("c", [0.0, 0.0, 80.0, 10.0]),
                ("d", [80.0, 0.0, 20.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 100px'>\
             <div id=b style='width: 90px; min-width: 0'>\
             <div id=c style='width: 80px; height: 10px'></div></div>\
             <div id=d style='width: 90px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 10.0]),
                ("b", [0.0, 0.0, 50.0, 10.0]),
                ("c", [0.0, 0.0, 80.0, 10.0]),
                ("d", [50.0, 0.0, 50.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 100px'>\
             <div id=b style='width: 90px; overflow: hidden'>\
             <div id=c style='width: 80px; height: 10px'></div></div>\
             <div id=d style='width: 90px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 10.0]),
                ("b", [0.0, 0.0, 50.0, 10.0]),
                ("c", [0.0, 0.0, 80.0, 10.0]),
                ("d", [50.0, 0.0, 50.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; height: 50px; flex-direction: column'>\
             <div id=b style='height: 90px'>\
             <div id=c style='width: 80px; height: 40px'></div></div>\
             <div id=d style='width: 90px; height: 90px'></div></div>",
            &[
                ("f", [0.0, 0.0, 800.0, 50.0]),
                ("b", [0.0, 0.0, 800.0, 40.0]),
                ("c", [0.0, 0.0, 80.0, 40.0]),
                ("d", [0.0, 40.0, 90.0, 10.0]),
            ],
        );
    }

    #[test]
    fn flex_basis_goes_before_the_width() {
        assert_rects(
            "<div id=f style='display: flex; width: 300px'>\
             <div id=b style='width: 50px; height: 10px; flex-basis: 80px'></div>\
             <div id=c style='width: 50px; height: 10px; flex-basis: 25%'></div>\
             <div id=d style='width: 50px; height: 10px; flex-basis: auto'></div>\
             <div id=e style='width: 50px; flex-basis: content'>\
             <div style='width: 70px'></div></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 10.0]),
                ("b", [0.0, 0.0, 80.0, 10.0]),
                ("c", [80.0, 0.0, 75.0, 10.0]),
                ("d", [155.0, 0.0, 50.0, 10.0]),
                ("e", [205.0, 0.0, 70.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px'>\
             <div id=b style='width: 50px; height: 10px; flex-basis: 80px; padding: 5px; border: 1px solid'></div>\
             <div id=c style='width: 50px; height: 10px; flex-basis: 80px; padding: 5px; border: 1px solid; box-sizing: border-box'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 22.0]),
                ("b", [0.0, 0.0, 92.0, 22.0]),
                ("c", [92.0, 0.0, 80.0, 12.0]),
            ],
        );
        // Without a height to be a part of, a percentage is as tall as the contents.
        assert_rects(
            "<div id=f style='display: flex; flex-direction: column'>\
             <div id=b style='flex-basis: 50%'><div style='height: 15px'></div></div></div>",
            &[
                ("f", [0.0, 0.0, 800.0, 15.0]),
                ("b", [0.0, 0.0, 800.0, 15.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; height: 100px; flex-direction: column'>\
             <div id=b style='flex-basis: 50%'><div style='height: 15px'></div></div></div>",
            &[
                ("f", [0.0, 0.0, 800.0, 100.0]),
                ("b", [0.0, 0.0, 800.0, 50.0]),
            ],
        );
    }

    #[test]
    fn items_wrap_onto_lines() {
        assert_rects(
            "<div id=f style='display: flex; width: 100px; flex-wrap: wrap'>\
             <div id=b style='width: 60px; height: 20px'></div>\
             <div id=c style='width: 40px; height: 10px'></div>\
             <div id=d style='width: 50px; height: 10px'></div>\
             <div id=e style='width: 60px; height: 30px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 60.0]),
                ("b", [0.0, 0.0, 60.0, 20.0]),
                ("c", [60.0, 0.0, 40.0, 10.0]),
                ("d", [0.0, 20.0, 50.0, 10.0]),
                ("e", [0.0, 30.0, 60.0, 30.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 100px; flex-wrap: wrap-reverse'>\
             <div id=b style='width: 60px; height: 20px'></div>\
             <div id=c style='width: 40px; height: 10px'></div>\
             <div id=d style='width: 50px; height: 10px'></div>\
             <div id=e style='width: 60px; height: 30px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 60.0]),
                ("b", [0.0, 40.0, 60.0, 20.0]),
                ("c", [60.0, 50.0, 40.0, 10.0]),
                ("d", [0.0, 30.0, 50.0, 10.0]),
                ("e", [0.0, 0.0, 60.0, 30.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 100px; flex-wrap: wrap'>\
             <div id=b style='height: 10px; flex: 1 1 60px'></div>\
             <div id=c style='height: 10px; flex: 1 1 60px'></div>\
             <div id=d style='height: 10px; flex: 1 1 30px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 20.0]),
                ("b", [0.0, 0.0, 100.0, 10.0]),
                ("c", [0.0, 10.0, 65.0, 10.0]),
                ("d", [65.0, 10.0, 35.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 100px; height: 50px; flex-flow: column wrap'>\
             <div id=b style='width: 20px; height: 30px'></div>\
             <div id=c style='width: 30px; height: 30px'></div>\
             <div id=d style='width: 10px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 50.0]),
                ("b", [0.0, 0.0, 20.0, 30.0]),
                ("c", [45.0, 0.0, 30.0, 30.0]),
                ("d", [45.0, 30.0, 10.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 100px; height: 50px; flex-flow: column wrap-reverse'>\
             <div id=b style='width: 20px; height: 30px'></div>\
             <div id=c style='width: 30px; height: 30px'></div>\
             <div id=d style='width: 10px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 50.0]),
                ("b", [80.0, 0.0, 20.0, 30.0]),
                ("c", [25.0, 0.0, 30.0, 30.0]),
                ("d", [45.0, 30.0, 10.0, 10.0]),
            ],
        );
    }

    #[test]
    fn gaps_stand_between_items_and_between_lines_only() {
        assert_rects(
            "<div id=f style='display: flex; width: 100px; flex-wrap: wrap; gap: 4px 10px'>\
             <div id=b style='width: 50px; height: 10px'></div>\
             <div id=c style='width: 40px; height: 10px'></div>\
             <div id=d style='width: 50px; height: 10px'></div>\
             <div id=e style='height: 10px; flex: 1'></div></div>",
            &[
                ("f", [0.0, 0.0, 100.0, 24.0]),
                ("b", [0.0, 0.0, 50.0, 10.0]),
                ("c", [60.0, 0.0, 40.0, 10.0]),
                ("d", [0.0, 14.0, 50.0, 10.0]),
                ("e", [60.0, 14.0, 40.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 200px; column-gap: 10%'>\
             <div id=b style='flex: 1; height: 10px'></div>\
             <div id=c style='flex: 1; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 200.0, 10.0]),
                ("b", [0.0, 0.0, 90.0, 10.0]),
                ("c", [110.0, 0.0, 90.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; height: 100px; flex-direction: column; row-gap: 10%'>\
             <div id=b style='flex: 1'></div><div id=c style='flex: 1'></div></div>",
            &[
                ("f", [0.0, 0.0, 800.0, 100.0]),
                ("b", [0.0, 0.0, 800.0, 45.0]),
                ("c", [0.0, 55.0, 800.0, 45.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; flex-direction: column; row-gap: 10%'>\
             <div id=b style='height: 10px'></div><div id=c style='height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 800.0, 20.0]),
                ("b", [0.0, 0.0, 800.0, 10.0]),
                ("c", [0.0, 10.0, 800.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 200px; justify-content: space-between; gap: 88px'>\
             <div id=b style='width: 50px; height: 10px'></div>\
             <div id=c style='width: 50px; height: 10px'></div>\
             <div id=d style='width: 50px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 200.0, 10.0]),
                ("b", [0.0, 0.0, 8.0, 10.0]),
                ("c", [96.0, 0.0, 8.0, 10.0]),
                ("d", [192.0, 0.0, 8.0, 10.0]),
            ],
        );
    }

    #[test]
    fn justify_content_places_items_along_the_line() {
        // Where both items start: with room left, with too little, and in a reversed row.
        for (value, starts) in [
            ("flex-start", [[0.0, 30.0], [0.0, 30.0], [170.0, 120.0]]),
            ("flex-end", [[120.0, 150.0], [-20.0, 10.0], [50.0, 0.0]]),
            ("center", [[60.0, 90.0], [-10.0, 20.0], [110.0, 60.0]]),
            ("space-between", [[0.0, 150.0], [0.0, 30.0], [170.0, 0.0]]),
            ("space-around", [[30.0, 120.0], [0.0, 30.0], [140.0, 30.0]]),
            ("space-evenly", [[40.0, 110.0], [0.0, 30.0], [130.0, 40.0]]),
            ("left", [[0.0, 30.0], [0.0, 30.0], [50.0, 0.0]]),
            ("right", [[120.0, 150.0], [-20.0, 10.0], [170.0, 120.0]]),
            ("start", [[0.0, 30.0], [0.0, 30.0], [50.0, 0.0]]),
            ("end", [[120.0, 150.0], [-20.0, 10.0], [170.0, 120.0]]),
            ("safe center", [[60.0, 90.0], [0.0, 30.0], [110.0, 60.0]]),
        ] {
            let containers = [
                "width: 200px",
                "width: 60px",
                "width: 200px; flex-direction: row-reverse",
            ];
            for (container, [b, c]) in containers.into_iter().zip(starts) {
                let page = format!(
                    "<div style='display: flex; {container}; justify-content: {value}'>\
                     <div id=b style='flex: none; width: 30px; height: 10px'></div>\
                     <div id=c style='flex: none; width: 50px; height: 10px'></div></div>"
                );
                assert_rects(
                    &page,
                    &[("b", [b, 0.0, 30.0, 10.0]), ("c", [c, 0.0, 50.0, 10.0])],
                );
            }
        }
    }

    #[test]
    fn align_items_and_align_self_place_items_across_the_line() {
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 60px'>\
             <div id=b style='width: 20px'></div>\
             <div id=c style='width: 20px; height: 10px; align-self: center'></div>\
             <div id=d style='width: 20px; height: 10px; align-self: flex-end'></div>\
             <div id=e style='width: 20px; height: 10px; align-self: flex-start'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 60.0]),
                ("b", [0.0, 0.0, 20.0, 60.0]),
                ("c", [20.0, 25.0, 20.0, 10.0]),
                ("d", [40.0, 50.0, 20.0, 10.0]),
                ("e", [60.0, 0.0, 20.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 60px; align-items: center'>\
             <div id=b style='width: 20px'></div><div id=c style='width: 20px; height: 90px'></div>\
             <div id=d style='width: 20px; height: 90px; align-self: safe center'></div>\
             <div id=e style='width: 20px; align-self: stretch; margin: 5px; max-height: 30px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 60.0]),
                ("b", [0.0, 30.0, 20.0, 0.0]),
                ("c", [20.0, -15.0, 20.0, 90.0]),
                ("d", [40.0, 0.0, 20.0, 90.0]),
                ("e", [65.0, 5.0, 20.0, 30.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 60px; flex-wrap: wrap-reverse'>\
             <div id=b style='width: 20px; height: 10px'></div>\
             <div id=c style='width: 20px; height: 10px; align-self: start'></div>\
             <div id=d style='width: 20px; height: 10px; align-self: flex-start'></div>\
             <div id=e style='width: 20px; height: 10px; align-self: end'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 60.0]),
                ("b", [0.0, 50.0, 20.0, 10.0]),
                ("c", [20.0, 0.0, 20.0, 10.0]),
                ("d", [40.0, 50.0, 20.0, 10.0]),
                ("e", [60.0, 50.0, 20.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px; flex-direction: column'>\
             <div id=b style='height: 10px'></div>\
             <div id=c style='width: 20px; height: 10px; align-self: center'></div>\
             <div id=d style='width: 20px; height: 10px; align-self: flex-end'></div>\
             <div id=e style='align-self: flex-start'>\
             <div style='width: 40px; height: 10px'></div></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 40.0]),
                ("b", [0.0, 0.0, 300.0, 10.0]),
                ("c", [140.0, 10.0, 20.0, 10.0]),
                ("d", [280.0, 20.0, 20.0, 10.0]),
                ("e", [0.0, 30.0, 40.0, 10.0]),
            ],
        );
    }

    #[test]
    fn align_content_places_lines() {
        // The top and the height of the item on each line.
        for (value, b, c) in [
            ("normal", [0.0, 40.0], [40.0, 60.0]),
            ("flex-start", [0.0, 10.0], [10.0, 30.0]),
            ("flex-end", [60.0, 10.0], [70.0, 30.0]),
            ("center", [30.0, 10.0], [40.0, 30.0]),
            ("space-between", [0.0, 10.0], [70.0, 30.0]),
            ("space-around", [15.0, 10.0], [55.0, 30.0]),
            ("space-evenly", [20.0, 10.0], [50.0, 30.0]),
            ("stretch", [0.0, 40.0], [40.0, 60.0]),
        ] {
            let page = format!(
                "<div style='display: flex; width: 50px; height: 100px; flex-wrap: wrap; align-content: {value}'>\
                 <div id=b style='width: 40px; min-height: 10px'></div>\
                 <div id=c style='width: 40px; min-height: 30px'></div></div>"
            );
            assert_rects(
                &page,
                &[
                    ("b", [0.0, b[0], 40.0, b[1]]),
                    ("c", [0.0, c[0], 40.0, c[1]]),
                ],
            );
        }
    }

    #[test]
    fn items_stand_on_a_shared_baseline() {
        assert_rects(
            "<div id=f style='display: flex; width: 300px; align-items: baseline; font-size: 10px'>\
             <div id=b style='width: 50px; line-height: 20px'>a</div>\
             <div id=c style='width: 50px; line-height: 40px'>a</div>\
             <div id=d style='width: 50px; height: 5px'></div>\
             <div id=e style='width: 50px; line-height: 20px'>a<br>a</div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 50.0]),
                ("b", [0.0, 10.0, 50.0, 20.0]),
                ("c", [50.0, 0.0, 50.0, 40.0]),
                ("d", [100.0, 18.0, 50.0, 5.0]),
                ("e", [150.0, 10.0, 50.0, 40.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px; align-items: last baseline; font-size: 10px'>\
             <div id=b style='width: 50px; line-height: 20px'>a</div>\
             <div id=c style='width: 50px; line-height: 40px'>a</div>\
             <div id=e style='width: 50px; line-height: 20px'>a<br>a</div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 50.0]),
                ("b", [0.0, 20.0, 50.0, 20.0]),
                ("c", [50.0, 10.0, 50.0, 40.0]),
                ("e", [100.0, 0.0, 50.0, 40.0]),
            ],
        );
        assert_rects(
            "<div style='font-size: 10px; line-height: 40px'><b id=b style='display: inline-block; width: 10px; height: 0'></b><span id=f style='display: inline-flex; flex-direction: column; line-height: 20px'>\
             <div id=c style='width: 30px'>a</div><div id=d>a</div></span></div>",
            &[
                ("b", [0.0, 23.0, 10.0, 0.0]),
                ("f", [10.0, 10.0, 30.0, 40.0]),
                ("c", [10.0, 10.0, 30.0, 20.0]),
                ("d", [10.0, 30.0, 30.0, 20.0]),
            ],
        );
    }

    #[test]
    fn auto_margins_take_the_free_room_before_anything_else() {
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 50px; justify-content: center'>\
             <div id=b style='width: 50px; height: 10px'></div>\
             <div id=c style='width: 50px; height: 10px; margin-left: auto'></div>\
             <div id=d style='width: 50px; height: 10px; margin: auto'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 50.0]),
                ("b", [0.0, 0.0, 50.0, 10.0]),
                ("c", [100.0, 0.0, 50.0, 10.0]),
                ("d", [200.0, 20.0, 50.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 80px; flex-direction: column'>\
             <div id=b style='width: 50px; height: 10px; margin: auto'></div>\
             <div id=c style='height: 10px; margin-top: auto'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 80.0]),
                ("b", [125.0, 20.0, 50.0, 10.0]),
                ("c", [0.0, 70.0, 300.0, 10.0]),
            ],
        );
        // Without free room they are nothing.
        assert_rects(
            "<div id=f style='display: flex; width: 60px; height: 10px'>\
             <div id=b style='width: 50px; height: 20px; flex: none; margin: auto'></div>\
             <div id=c style='width: 50px; height: 10px; flex: none; margin: auto'></div></div>",
            &[
                ("f", [0.0, 0.0, 60.0, 10.0]),
                ("b", [0.0, 0.0, 50.0, 20.0]),
                ("c", [50.0, 0.0, 50.0, 10.0]),
            ],
        );
    }

    #[test]
    fn order_changes_where_items_stand() {
        assert_rects(
            "<div id=f style='display: flex; width: 300px'>\
             <div id=b style='width: 10px; height: 10px; order: 1'></div>\
             <div id=c style='width: 20px; height: 10px'></div>\
             <div id=d style='width: 30px; height: 10px; order: -1'></div>\
             <div id=e style='width: 40px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 10.0]),
                ("b", [90.0, 0.0, 10.0, 10.0]),
                ("c", [30.0, 0.0, 20.0, 10.0]),
                ("d", [0.0, 0.0, 30.0, 10.0]),
                ("e", [50.0, 0.0, 40.0, 10.0]),
            ],
        );
    }

    #[test]
    fn floats_and_boxes_out_of_the_flow_in_a_flex_container() {
        // An item does not float.
        assert_rects(
            "<div id=f style='display: flex; width: 300px'>\
             <div id=b style='width: 50px; height: 20px; float: right'></div>\
             <div id=c style='width: 50px; height: 10px; clear: both'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 20.0]),
                ("b", [0.0, 0.0, 50.0, 20.0]),
                ("c", [50.0, 0.0, 50.0, 10.0]),
            ],
        );
        // A float inside an item stays inside it.
        assert_rects(
            "<div id=f style='display: flex; width: 300px'><div id=b>\
             <div id=c class=l style='width: 40px; height: 30px'></div></div>\
             <div id=d style='flex: 1'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 30.0]),
                ("b", [0.0, 0.0, 40.0, 30.0]),
                ("c", [0.0, 0.0, 40.0, 30.0]),
                ("d", [40.0, 0.0, 260.0, 30.0]),
            ],
        );
        // A box out of the flow is no item, and stands as if it were the only one.
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 60px; justify-content: space-between; position: relative'>\
             <div id=b style='width: 50px; height: 10px'></div>\
             <div id=c style='width: 20px; height: 10px; position: absolute; align-self: flex-end'></div>\
             <div id=d style='width: 50px; height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 60.0]),
                ("b", [0.0, 0.0, 50.0, 10.0]),
                ("c", [0.0, 50.0, 20.0, 10.0]),
                ("d", [250.0, 0.0, 50.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 60px; justify-content: center; align-items: center'>\
             <div id=b style='width: 20px; height: 10px; position: absolute'></div>\
             <div id=c style='width: 20px; height: 80px; position: absolute; align-self: safe center'></div>\
             <div id=d style='width: 400px; height: 10px; position: absolute; margin-left: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 60.0]),
                ("b", [140.0, 25.0, 20.0, 10.0]),
                ("c", [140.0, 0.0, 20.0, 80.0]),
                ("d", [-45.0, 25.0, 400.0, 10.0]),
            ],
        );
        // A flex container does not go around floats beside it.
        assert_rects(
            "<div style='width: 200px'><div class='l s'></div><div id=f style='display: flex; '>\
             <div id=b style='flex: 1; height: 10px'></div></div></div>",
            &[
                ("f", [60.0, 0.0, 140.0, 10.0]),
                ("b", [60.0, 0.0, 140.0, 10.0]),
            ],
        );
    }

    #[test]
    fn flex_containers_in_each_other() {
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 100px'>\
             <div id=b style='display: flex; flex: 1; flex-direction: column'>\
             <div id=c style='flex: 1'></div><div id=d style='height: 10px'></div></div>\
             <div id=e style='width: 100px'></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 100.0]),
                ("b", [0.0, 0.0, 200.0, 100.0]),
                ("c", [0.0, 0.0, 200.0, 90.0]),
                ("d", [0.0, 90.0, 200.0, 10.0]),
                ("e", [200.0, 0.0, 100.0, 100.0]),
            ],
        );
        // An item with a set or stretched size is one that percentages count from.
        assert_rects(
            "<div id=f style='display: flex; width: 300px; height: 100px'>\
             <div id=b style='flex: 1'><div id=c style='height: 50%; width: 50%'></div></div>\
             <div id=d style='flex: 1; align-self: flex-start'>\
             <div id=e style='height: 50%'></div></div></div>",
            &[
                ("f", [0.0, 0.0, 300.0, 100.0]),
                ("b", [0.0, 0.0, 150.0, 100.0]),
                ("c", [0.0, 0.0, 75.0, 50.0]),
                ("d", [150.0, 0.0, 150.0, 0.0]),
                ("e", [150.0, 0.0, 150.0, 0.0]),
            ],
        );
        assert_rects(
            "<div id=b class=l style='display: flex'><div id=c style='display: flex; padding: 5px'>\
             <div id=d style='width: 30px; height: 10px'></div>\
             <div id=e style='width: 20px; height: 10px'></div></div>\
             <div id=g style='width: 10px; height: 10px'></div></div>",
            &[
                ("b", [0.0, 0.0, 70.0, 20.0]),
                ("c", [0.0, 0.0, 60.0, 20.0]),
                ("d", [5.0, 5.0, 30.0, 10.0]),
                ("e", [35.0, 5.0, 20.0, 10.0]),
                ("g", [60.0, 0.0, 10.0, 10.0]),
            ],
        );
    }

    #[test]
    fn a_flex_container_is_as_wide_as_its_items_where_nothing_else_sets_it() {
        assert_rects(
            "<div style='width: 100px'><div id=f class=l style='display: flex; gap: 5px'>\
             <div id=b style='width: 60px; height: 10px'></div>\
             <div id=c style='width: 70px; height: 10px'></div></div></div>",
            &[
                ("f", [0.0, 0.0, 135.0, 10.0]),
                ("b", [0.0, 0.0, 60.0, 10.0]),
                ("c", [65.0, 0.0, 70.0, 10.0]),
            ],
        );
        assert_rects(
            "<div style='width: 100px'>\
             <div id=f style='display: inline-flex; flex-wrap: wrap; vertical-align: top'>\
             <div id=b style='width: 60px; height: 10px'></div>\
             <div id=c style='width: 30px; height: 10px'></div></div></div>",
            &[
                ("f", [0.0, 0.0, 90.0, 10.0]),
                ("b", [0.0, 0.0, 60.0, 10.0]),
                ("c", [60.0, 0.0, 30.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=f class=l style='display: flex; flex-direction: column'>\
             <div id=b style='width: 60px; height: 10px'></div>\
             <div id=c style='height: 10px'></div></div>",
            &[
                ("f", [0.0, 0.0, 60.0, 20.0]),
                ("b", [0.0, 0.0, 60.0, 10.0]),
                ("c", [0.0, 10.0, 60.0, 10.0]),
            ],
        );
    }

    #[test]
    fn controls_and_embedded_pages_keep_their_width_unless_it_is_a_percentage() {
        let row = |item: &str| {
            format!(
                "<div style='display: flex; align-items: flex-start; width: 200px'>{item}\
                 <div id=b style='flex: none; width: 80px; height: 10px'></div></div>"
            )
        };
        let plain = "margin: 0; padding: 0; border: 0; height: 20px";
        // What shrinks below its own size is a control with a part of the room.
        let field = row(&format!("<input id=a style='{plain}; width: 100%'>"));
        assert_rects(
            &field,
            &[
                ("a", [0.0, 0.0, 120.0, 20.0]),
                ("b", [120.0, 0.0, 80.0, 10.0]),
            ],
        );
        let list = row(&format!(
            "<select id=a style='{plain}; width: 100%'><option>One</select>"
        ));
        assert_rects(
            &list,
            &[
                ("a", [0.0, 0.0, 120.0, 20.0]),
                ("b", [120.0, 0.0, 80.0, 10.0]),
            ],
        );
        for (style, width) in [("flex: 1", 300.0), ("width: 100%", 200.0), ("", 300.0)] {
            let page = row(&format!("<iframe id=a style='{plain}; {style}'></iframe>"));
            assert_rects(
                &page,
                &[
                    ("a", [0.0, 0.0, width, 20.0]),
                    ("b", [width, 0.0, 80.0, 10.0]),
                ],
            );
        }
        // In a column too.
        assert_rects(
            "<div style='display: flex; flex-direction: column; height: 12px'>\
             <iframe id=a style='border: 0; width: 300px'></iframe></div>",
            &[("a", [0.0, 0.0, 300.0, 150.0])],
        );
    }

    #[test]
    fn place_items_and_place_self_align_items_down() {
        for (container, item, top) in [
            ("place-items: center", "", 25.0),
            ("place-items: end start", "", 50.0),
            ("place-items: center", "place-self: end", 50.0),
        ] {
            assert_rects(
                &format!(
                    "<div style='display: flex; width: 300px; height: 60px; {container}'>\
                     <div id=b style='width: 20px; height: 10px; {item}'></div></div>"
                ),
                &[("b", [0.0, top, 20.0, 10.0])],
            );
        }
    }
}
