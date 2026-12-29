//! What flex and grid containers share: each lays its items out on their own, then finds
//! what size they have, and only lays those out again that this changes.
//!
//! Containers in each other could double the work with every level. What keeps it down:
//!
//! - An item that only becomes taller or shorter is not laid out again: its box gets the
//!   new height. Only where something in it goes by its height
//!   ([`Body::height_matters`]) is that not enough.
//! - An item laid out again takes over what is in it where that comes out the same
//!   ([`Layout::kept`]).
//! - Everything laid out again counts toward the limit for the whole page
//!   ([`super::AGAIN`]). Past it an item only gets its new size, and what is in it
//!   stays as it was laid out before. What is taken over costs nothing, or that limit
//!   would end pages that take no time.

use super::{
    Alone, Ask, ContainingSize, Known, Layout, Measures, Sizing, Walk, Whole, push_contents,
};
use crate::controls::Mark;
use crate::style::{Align, Alignment, BOTTOM, LEFT, RIGHT, Size, TOP};

/// An item and the size it has so far. Sizes are of its content box.
#[derive(Clone, Copy)]
pub(super) struct Body {
    pub flow: usize,
    /// By side; `auto` is 0 here.
    pub margin: [f32; 4],
    pub auto: [bool; 4],
    /// Borders and padding, across and down.
    pub edges: (f32, f32),
    pub width: f32,
    /// `None` for as tall as its contents.
    pub height: Option<f32>,
    /// Percentages in it are of its height.
    pub definite: bool,
    /// [`Sizing::passes_on`], which can change once the rows of a grid have their heights.
    pub passes_on: Option<f32>,
    /// It has to be laid out again to have another height.
    pub height_matters: bool,
    clips: bool,
    pub made: Option<Made>,
}

/// How an item came out.
#[derive(Clone, Copy)]
pub(super) struct Made {
    pub alone: Alone,
    width: f32,
    height: Option<f32>,
    definite: bool,
    pub passes_on: Option<f32>,
    /// Its boxes in the layout tree are from this time.
    pub whole: bool,
}

/// `size` within a smallest and a largest size, of which the smallest wins.
pub(super) fn within(size: f32, (min, max): (f32, f32)) -> f32 {
    size.min(max).max(min).max(0.0)
}

impl Body {
    /// Its margins along the page's height or its width.
    pub fn margins(&self, down: bool) -> f32 {
        if down {
            self.margin[TOP] + self.margin[BOTTOM]
        } else {
            self.margin[LEFT] + self.margin[RIGHT]
        }
    }

    /// Those with its borders and padding.
    pub fn around(&self, down: bool) -> f32 {
        self.margins(down) + if down { self.edges.1 } else { self.edges.0 }
    }

    /// Its border box.
    pub fn outer(&self, down: bool) -> f32 {
        if down {
            self.made.map_or(0.0, |made| made.alone.height)
        } else {
            self.width + self.edges.0
        }
    }

    fn line(&self, last: bool) -> Option<f32> {
        let alone = self.made?.alone;
        if last {
            alone.baseline
        } else {
            alone.first_baseline
        }
    }

    /// Whether it has a baseline of its own, instead of its bottom.
    pub fn has_baseline(&self, last: bool) -> bool {
        self.line(last).is_some()
    }

    /// Where its first or last baseline is, from the top of its border box, which is
    /// where the baseline of a row goes by.
    pub fn baseline(&self, last: bool) -> f32 {
        let height = self.outer(true);
        match self.line(last) {
            // One that cuts its lines has no baseline below its bottom.
            Some(baseline) if self.clips => baseline.clamp(0.0, height.max(0.0)),
            baseline => baseline.unwrap_or(height),
        }
    }

    /// How far its margin box reaches above and below that baseline.
    pub fn beside_baseline(&self, last: bool) -> (f32, f32) {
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
pub(super) fn spread(alignment: Alignment, free: f32, count: usize, reversed: bool) -> (f32, f32) {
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

impl Layout {
    /// An item before anything of it is laid out, with margins that are percentages of
    /// `containing`.
    pub(super) fn item_body(&self, flow: usize, sizing: &Sizing, containing: f32) -> Body {
        let style = self.style(flow);
        let holder = self.tree.boxes.get(flow);
        Body {
            flow,
            margin: style
                .margin
                .each_ref()
                .map(|margin| margin.resolve(containing)),
            auto: style.margin.each_ref().map(|margin| *margin == Size::Auto),
            edges: (sizing.horizontal, sizing.edge(TOP) + sizing.edge(BOTTOM)),
            width: 0.0,
            height: None,
            definite: true,
            passes_on: None,
            height_matters: holder.is_some_and(|holder| {
                let shares_out = holder.items.is_some() || holder.table.is_some();
                shares_out || holder.height_matters || holder.picture.is_some()
            }) || self.own(flow).is_some(),
            clips: self.clips(flow),
            made: None,
        }
    }

    /// Whether an item is a box to tick. It stays square, in the middle of the room it
    /// would fill.
    pub(super) fn is_ticked(&self, flow: usize) -> bool {
        let mark = self.tree.boxes.get(flow).and_then(|holder| holder.mark);
        matches!(mark, Some(Mark::Check { .. } | Mark::Radio { .. }))
    }

    /// Lays an item out at the size it has now, or takes that over: then this is how it
    /// came out, and whether its boxes in the layout tree are from then. `close` is the
    /// step of the walk that ends it otherwise. `keeps` is whether that is the size it
    /// keeps, and `again` whether the container may ask for it again.
    pub(super) fn open_item(
        &mut self,
        body: &Body,
        sizing: &Sizing,
        containing: ContainingSize,
        (keeps, again): (bool, bool),
        close: Walk,
        walk: &mut Vec<Walk>,
    ) -> Option<(Alone, bool)> {
        let (flow, width) = (body.flow, body.width);
        match self.known(flow, &Measures::new(sizing, width)) {
            Some(Known::Whole(Whole(alone))) => {
                self.shifts[alone.index] = self.shift(flow, self.style(flow), containing);
                Some((alone, true))
            }
            // Its boxes are only needed at the size it keeps.
            Some(Known::Size(alone)) if !keeps => Some((alone, false)),
            _ => {
                self.open_alone(&Ask {
                    flow,
                    sizing,
                    width,
                    containing,
                    again,
                    repeats: body.made.is_some_and(|made| made.whole),
                });
                walk.push(close);
                push_contents(walk, &self.tree, flow);
                None
            }
        }
    }

    /// Notes how an item came out.
    pub(super) fn item_made(&self, body: &mut Body, mut alone: Alone, whole: bool) {
        // One that is given its height has it, also with a taller marker. Only a
        // table can still be taller.
        if let Some(height) = body.height.filter(|_| !self.is_table(body.flow)) {
            alone.height = height + body.edges.1;
        }
        body.made = Some(Made {
            alone,
            width: body.width,
            height: body.height,
            definite: body.definite,
            passes_on: body.passes_on,
            whole,
        });
    }

    /// Whether an item has to be laid out to have the size it has now. If only its
    /// height is another one, that can be all there is to change.
    pub(super) fn has_to_be_made(&self, body: &mut Body, settled: bool) -> bool {
        let Some(made) = &mut body.made else {
            return true;
        };
        if !made.whole && settled {
            return true;
        }
        let Some(height) = body.height else {
            let passes_other = body.height_matters && made.passes_on != body.passes_on;
            return made.width != body.width
                || (passes_other && self.may_repeat(made.alone.cost.boxes));
        };
        let outer = height + body.edges.1;
        let as_before = made.height == body.height && made.definite == body.definite;
        // Only percentages tell a height that is known from the same one that is not.
        let tells = |flow: usize| self.tree.boxes.get(flow).is_some_and(|b| b.height_matters);
        let same_height =
            as_before || (made.alone.height == outer && !(body.definite && tells(body.flow)));
        let changes = made.width != body.width || (body.height_matters && !same_height);
        if changes && (!made.whole || self.may_repeat(made.alone.cost.boxes)) {
            return true;
        }
        // A table can be taller than it is told to be.
        made.alone.height = if self.is_table(body.flow) {
            outer.max(made.alone.height)
        } else {
            outer
        };
        made.height = body.height;
        false
    }
}
