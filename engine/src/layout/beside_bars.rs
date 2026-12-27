//! Lays a page out beside the scrollbars that it needs.
//!
//! A bar takes room from the page, and with less room the page can need the other bar too,
//! or fit no longer. As in Edge, a page is laid out beside a vertical bar first. If it is
//! not higher than its area then, there is none, and it is laid out again without; bars it
//! turns out to need after that are only added. So the bars go by nothing but the page and
//! its area, and most long pages are laid out once.
//!
//! Boxes with `overflow: auto` do the same in it: none has a bar at first, and those that
//! turn out to need one get it, until no more do. Only then the page's own bars are looked
//! at. A box that is as wide as its contents grows by its bar this way, with all that are as
//! wide as theirs around it, as in Edge.

use super::scroll_boxes::{BoxBars, Needed};
use super::{Layout, LayoutCache, LayoutTree, page_overflow};
use crate::Viewport;
use crate::bars::{ACROSS, Bars, DOWN};
use crate::dom::Document;
use crate::flow::FlowTree;
use crate::font::Fonts;
use crate::pace::{Pace, Progress};
use crate::style::Styles;
use crate::style::values::Overflow;
use std::sync::Arc;

/// What every layout of a page reads.
#[derive(Clone, Copy)]
pub struct Sources<'a> {
    pub document: &'a Document,
    pub styles: &'a Arc<Styles>,
    pub flow: &'a Arc<FlowTree>,
    pub fonts: &'a Fonts,
}

impl Sources<'_> {
    /// A layout in what `bars` leave of the page area, with these bars of boxes in it.
    /// `cache` is what the last one left.
    fn layout(self, bars: &Bars, boxes: BoxBars, cache: LayoutCache) -> Layout {
        let (styles, flow) = (Arc::clone(self.styles), Arc::clone(self.flow));
        let area = bars.room();
        Layout::new(
            self.document,
            styles,
            flow,
            self.fonts,
            (area, boxes),
            cache,
        )
    }
}

/// How often a page is laid out for the bars of its boxes, beside the same bars of its own.
/// The second time is for all boxes that something reaches out of, the others for those that
/// need one only because of the bars of others around or in them, of which ordinary pages
/// have few. Those left over scroll without one.
const MOST_TIMES: usize = 6;

/// A page laid out, what that leaves for the next time, and the bars beside it.
type Laid = (LayoutTree, LayoutCache, Bars);

/// A layout of a page beside its bars that is under way.
pub struct BesideBars {
    pub viewport: Viewport,
    bars: Bars,
    /// The vertical bar is there only to see whether the page needs it.
    tries: bool,
    /// How often it is still laid out for the bars of boxes.
    times: usize,
    stage: Stage,
}

enum Stage {
    UnderWay(Box<Layout>),
    /// Laid out beside other bars than it turned out to need: `bars`, and these in it.
    Again(Box<(LayoutTree, BoxBars, LayoutCache)>),
}

impl BesideBars {
    /// `cache` is what the last layout of the page left.
    pub fn new(sources: Sources<'_>, viewport: Viewport, cache: LayoutCache) -> BesideBars {
        let (_, overflow) = page_overflow(sources.document, sources.styles);
        let has_bars = viewport.scrollbar > 0;
        let tries = has_bars && overflow[DOWN] == Overflow::Auto;
        let always = overflow.map(|way| has_bars && way == Overflow::Scroll);
        let bars = Bars::new(viewport, [always[ACROSS], always[DOWN] || tries]);
        let boxes = BoxBars::none(viewport);
        let stage = Stage::UnderWay(Box::new(sources.layout(&bars, boxes, cache)));
        BesideBars {
            viewport,
            bars,
            tries,
            times: MOST_TIMES,
            stage,
        }
    }

    /// Lays out as far as the pace allows, always from the same `sources`. If that is not
    /// all, gives itself back to go on with.
    pub fn run(
        mut self: Box<Self>,
        sources: Sources<'_>,
        pace: &mut Pace,
    ) -> Result<Laid, (Box<Self>, Progress)> {
        loop {
            let mut layout = match self.stage {
                Stage::UnderWay(layout) => layout,
                Stage::Again(before) => {
                    if pace.ends_before_long_step() {
                        self.stage = Stage::Again(before);
                        return Err((self, Progress::More));
                    }
                    let (tree, boxes, cache) = *before;
                    // Before the next one is made, as two do not fit in memory.
                    drop(tree);
                    Box::new(sources.layout(&self.bars, boxes, cache))
                }
            };
            let progress = layout.run(pace);
            if progress != Progress::Done {
                self.stage = Stage::UnderWay(layout);
                return Err((self, progress));
            }
            let (tree, boxes, cache) = layout.into_tree();
            self.times -= 1;
            let boxes = match boxes {
                Needed::More(boxes) if self.times > 0 => {
                    self.stage = Stage::Again(Box::new((tree, boxes, cache)));
                    continue;
                }
                Needed::More(boxes) | Needed::These(boxes) => boxes,
            };
            let shown = self.bars.needed(tree.reach, self.tries);
            if shown == self.bars.shown {
                return Ok((tree, cache, self.bars));
            }
            // With more room a box may need none of its bars any more.
            let has_more_room = self.tries && !shown[DOWN];
            let boxes = if has_more_room {
                BoxBars::none(self.viewport)
            } else {
                boxes
            };
            self.tries = false;
            self.times = MOST_TIMES;
            self.bars = Bars::new(self.viewport, shown);
            self.stage = Stage::Again(Box::new((tree, boxes, cache)));
        }
    }
}
