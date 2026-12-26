//! Lays a page out beside the scrollbars that it needs.
//!
//! A bar takes room from the page, and with less room the page can need the other bar too,
//! or fit no longer. As in Edge, a page is laid out beside a vertical bar first. If it is
//! not higher than its area then, there is none, and it is laid out again without; bars it
//! turns out to need after that are only added. So the bars go by nothing but the page and
//! its area, and most long pages are laid out once.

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
    /// A layout in what `bars` leave of the page area. `cache` is what the last one left.
    fn layout(self, bars: &Bars, cache: LayoutCache) -> Layout {
        let (styles, flow) = (Arc::clone(self.styles), Arc::clone(self.flow));
        Layout::new(self.document, styles, flow, self.fonts, bars.room(), cache)
    }
}

/// A page laid out, what that leaves for the next time, and the bars beside it.
type Laid = (LayoutTree, LayoutCache, Bars);

/// A layout of a page beside its bars that is under way.
pub struct BesideBars {
    pub viewport: Viewport,
    bars: Bars,
    /// The vertical bar is there only to see whether the page needs it.
    tries: bool,
    stage: Stage,
}

enum Stage {
    UnderWay(Box<Layout>),
    /// Laid out beside other bars than `bars`, which it turned out to need.
    Again(Box<(LayoutTree, LayoutCache)>),
}

impl BesideBars {
    /// `cache` is what the last layout of the page left.
    pub fn new(sources: Sources<'_>, viewport: Viewport, cache: LayoutCache) -> BesideBars {
        let (_, overflow) = page_overflow(sources.document, sources.styles);
        let has_bars = viewport.scrollbar > 0;
        let tries = has_bars && overflow[DOWN] == Overflow::Auto;
        let always = overflow.map(|way| has_bars && way == Overflow::Scroll);
        let bars = Bars::new(viewport, [always[ACROSS], always[DOWN] || tries]);
        let stage = Stage::UnderWay(Box::new(sources.layout(&bars, cache)));
        BesideBars {
            viewport,
            bars,
            tries,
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
                    let (tree, cache) = *before;
                    // Before the next one is made, as two do not fit in memory.
                    drop(tree);
                    Box::new(sources.layout(&self.bars, cache))
                }
            };
            let progress = layout.run(pace);
            if progress != Progress::Done {
                self.stage = Stage::UnderWay(layout);
                return Err((self, progress));
            }
            let (tree, cache) = layout.into_tree();
            let shown = self.bars.needed(tree.reach, self.tries);
            if shown == self.bars.shown {
                return Ok((tree, cache, self.bars));
            }
            self.tries = false;
            self.bars = Bars::new(self.viewport, shown);
            self.stage = Stage::Again(Box::new((tree, cache)));
        }
    }
}
