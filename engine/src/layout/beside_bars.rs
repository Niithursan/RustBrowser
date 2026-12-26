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

/// A layout of a page beside its bars that is under way.
pub struct BesideBars {
    pub viewport: Viewport,
    bars: Bars,
    /// The vertical bar is there only to see whether the page needs it.
    tries: bool,
    /// `None` once it is done.
    layout: Option<Layout>,
    /// A layout that turned out to need other bars, until the next one starts.
    again: Option<(LayoutTree, LayoutCache)>,
    done: Option<(LayoutTree, LayoutCache)>,
}

impl BesideBars {
    /// `cache` is what the last layout of the page left.
    pub fn new(sources: Sources<'_>, viewport: Viewport, cache: LayoutCache) -> BesideBars {
        let (_, overflow) = page_overflow(sources.document, sources.styles);
        let has_bars = viewport.scrollbar > 0;
        let tries = has_bars && overflow[DOWN] == Overflow::Auto;
        let always = overflow.map(|way| has_bars && way == Overflow::Scroll);
        let bars = Bars::new(viewport, [always[ACROSS], always[DOWN] || tries]);
        BesideBars {
            viewport,
            layout: Some(sources.layout(&bars, cache)),
            bars,
            tries,
            again: None,
            done: None,
        }
    }

    /// Lays out as far as the pace allows, always from the same `sources`.
    pub fn run(&mut self, sources: Sources<'_>, pace: &mut Pace) -> Progress {
        loop {
            if let Some((tree, cache)) = self.again.take() {
                if pace.ends_before_long_step() {
                    self.again = Some((tree, cache));
                    return Progress::More;
                }
                // Before the next one is made, as two do not fit in memory.
                drop(tree);
                self.layout = Some(sources.layout(&self.bars, cache));
            }
            let Some(layout) = &mut self.layout else {
                break;
            };
            let progress = layout.run(pace);
            if progress != Progress::Done {
                return progress;
            }
            let Some(layout) = self.layout.take() else {
                break;
            };
            let (tree, cache) = layout.into_tree();
            let needed = self
                .bars
                .furthest(tree.reach)
                .map(|furthest| furthest > 0.0);
            let tried = std::mem::take(&mut self.tries);
            let shown = if tried && !needed[DOWN] {
                [self.bars.shown[ACROSS], false]
            } else {
                [ACROSS, DOWN].map(|way| self.bars.shown[way] || needed[way])
            };
            if self.viewport.scrollbar == 0 || shown == self.bars.shown {
                self.done = Some((tree, cache));
                break;
            }
            self.bars = Bars::new(self.viewport, shown);
            self.again = Some((tree, cache));
        }
        Progress::Done
    }

    /// The layout, what it leaves for the next and the bars beside it, once it is done.
    pub fn finish(self) -> Option<(LayoutTree, LayoutCache, Bars)> {
        let (tree, cache) = self.done?;
        Some((tree, cache, self.bars))
    }
}
