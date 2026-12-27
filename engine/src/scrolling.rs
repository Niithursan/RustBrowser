//! Scrolling by hand, of the page and of the boxes on it that scroll on their own: with the
//! wheel, by their scrollbars, and past the edge while text is marked. Keys scroll only the
//! page.

use crate::bars::{self, ACROSS, Bars, DOWN, Hold, Scrolled};
use crate::flow::Source;
use crate::planes::{Plane, Positions};
use crate::sections::{Reached, Spot, Target, scrolled_into_view};
use crate::selection::past_edge;
use crate::{Drawing, Event, Page, SCREEN};
use std::time::{Duration, Instant};

/// How long until a box goes on scrolling while the pointer is held past its edge: as often
/// as the browser does it for the page.
const PAST_EDGE_WAIT: Duration = Duration::from_millis(16);

/// What the main button holds after it went down on a scrollbar.
#[derive(Clone, Copy, Debug)]
pub struct Held {
    /// The box whose bar it is, or `None` for the page's own.
    pub on: Option<Source>,
    /// Places in it are from the corner of that box, inside its border.
    pub hold: Hold,
}

/// Bars that can be held.
struct Holdable<'a> {
    bars: &'a Bars,
    /// Their corner in the page area, in screen pixels.
    corner: [f32; 2],
    scrolled: [Scrolled; 2],
}

impl Drawing {
    fn box_number(&self, source: Source) -> Option<usize> {
        let mut boxes = self.tree.scroll_boxes.iter();
        boxes.position(|shown| shown.source == source)
    }

    /// Where everything is when the page is scrolled this many screen pixels.
    pub fn positions(&self, page: [f32; 2], held: Option<Held>) -> Positions<'_> {
        let held = held.and_then(|held| Some((self.box_number(held.on?)?, held.hold)));
        let boxes = (&self.tree.scroll_boxes[..], &self.box_scrolls[..]);
        Positions::new(page, boxes, self.bars.scale(), held)
    }

    /// Scrolls so that something is at the top of the page area and of each box around it.
    /// Sideways they go only as far as it takes to see it, the page from `across`.
    pub fn bring_into_view(&self, spot: &Spot, across: f32) -> Reached {
        let Spot {
            mut left,
            mut top,
            width,
            mut plane,
        } = *spot;
        let mut boxes = Vec::new();
        while let Some(number) = plane.scroll_box()
            && let Some(around) = self.tree.scroll_boxes.get(number)
            && let Some(&[across, _]) = self.box_scrolls.get(number)
        {
            let (start, room) = (left - around.outer.left, around.bars.room().width);
            let across = scrolled_into_view(start, width, across, room);
            let to = around.clamp([across, top - around.outer.top]);
            boxes.push((number, to));
            (left, top) = (left - to[ACROSS], top - to[DOWN]);
            plane = around.plane;
        }
        let page = (plane != Plane::FIXED).then(|| {
            let across = scrolled_into_view(left, width, across, self.bars.room().width);
            Target::both([across, top.min(self.furthest[DOWN]).max(0.0)])
        });
        Reached { page, boxes }
    }
}

impl Page {
    /// Where everything is now in the page area.
    pub(crate) fn positions(&self) -> Option<Positions<'_>> {
        // Where the picture shows the page, which is on a whole screen pixel.
        let scroll = self.scroll_pixels(self.viewport?);
        Some(self.drawing.as_ref()?.positions(scroll, self.hold))
    }

    /// Scrolls the boxes of a new layout to where they were, as far as they reach.
    pub(crate) fn scroll_boxes_back(&mut self) {
        let Some(drawing) = &mut self.drawing else {
            return;
        };
        for (shown, scroll) in drawing
            .tree
            .scroll_boxes
            .iter()
            .zip(&mut drawing.box_scrolls)
        {
            if let Some(&to) = self.box_scrolls.get(&shown.source) {
                *scroll = shown.clamp(to);
            }
        }
    }

    /// Scrolls a box to a place, or as near as its contents reach. Whether that is another
    /// than before.
    pub(crate) fn scroll_box(&mut self, number: usize, to: [f32; 2]) -> bool {
        let Some(drawing) = &mut self.drawing else {
            return false;
        };
        let (Some(shown), Some(scroll)) = (
            drawing.tree.scroll_boxes.get(number),
            drawing.box_scrolls.get_mut(number),
        ) else {
            return false;
        };
        let before = std::mem::replace(scroll, shown.clamp(to));
        let kept = self.box_scrolls.entry(shown.source).or_insert(before);
        let mut moved = false;
        for way in [ACROSS, DOWN] {
            if scroll[way] != before[way] {
                kept[way] = scroll[way];
                moved = true;
            }
        }
        moved
    }

    /// The same because a person asked for it.
    fn scroll_box_by_hand(&mut self, number: usize, to: [f32; 2]) -> Option<Event> {
        self.goal = None;
        self.stay_where_scrolled();
        self.scroll_box(number, to).then_some(Event::Changed)
    }

    /// The wheel turned: scrolls the innermost box at the pointer that still goes that way,
    /// or else the page.
    pub(crate) fn turn_wheel(&mut self, by: [f32; 2]) -> Vec<Event> {
        // Looking up what is there goes through the whole page.
        let on_box = |at: &(f32, f32)| self.positions().is_some_and(|p| p.is_on_box(*at));
        let pointer = self.pointer.filter(on_box);
        let plane = pointer.and_then(|(x, y)| self.find(x, y));
        let plane = plane.map_or(Plane::PAGE, |found| found.plane);
        let numbers = match self.positions() {
            Some(positions) => positions.around(plane).collect(),
            None => Vec::new(),
        };
        let mut page = by;
        let mut changed = None;
        for number in numbers {
            let Some(at) = self.box_scroll(number) else {
                continue;
            };
            let goes = self.goes(number, page);
            if goes == [false; 2] {
                continue;
            }
            let own = [ACROSS, DOWN].map(|way| if goes[way] { page[way] } else { 0.0 });
            changed = self
                .scroll_box_by_hand(number, [at[ACROSS] + own[ACROSS], at[DOWN] + own[DOWN]])
                .or(changed);
            // The rest of a turn does not go on to what is around the box.
            page = [ACROSS, DOWN].map(|way| if goes[way] { 0.0 } else { page[way] });
        }
        let scrolled = if page == [0.0; 2] && by != page {
            None
        } else {
            let [x, y] = self.scroll;
            self.scroll_by_hand([x + page[ACROSS], y + page[DOWN]])
        };
        // A selection being made goes on to what is at the pointer now.
        let mut events: Vec<Event> = scrolled.into_iter().chain(changed).collect();
        events.extend(self.reach().filter(|event| !events.contains(event)));
        events
    }

    fn box_scroll(&self, number: usize) -> Option<[f32; 2]> {
        self.drawing.as_ref()?.box_scrolls.get(number).copied()
    }

    /// Whether a box can still scroll `by` some distance, across and down.
    fn goes(&self, number: usize, by: [f32; 2]) -> [bool; 2] {
        let shown = self.drawing.as_ref();
        let shown = shown.and_then(|drawing| drawing.tree.scroll_boxes.get(number));
        let (Some(shown), Some(at)) = (shown, self.box_scroll(number)) else {
            return [false; 2];
        };
        [ACROSS, DOWN].map(|way| {
            (by[way] < 0.0 && at[way] > 0.0) || (by[way] > 0.0 && at[way] < shown.furthest[way])
        })
    }

    /// The bars of the page, or of a box on it.
    fn holdable(&self, on: Option<Source>) -> Option<Holdable<'_>> {
        let drawing = self.drawing.as_ref()?;
        let Some(source) = on else {
            return Some(Holdable {
                bars: &drawing.bars,
                corner: [0.0; 2],
                scrolled: drawing.scrolled(self.scroll),
            });
        };
        let number = drawing.box_number(source)?;
        let shown = drawing.tree.scroll_boxes.get(number)?;
        let outer = shown
            .outer_pixels()
            .moved(self.positions()?.of(shown.plane).by);
        Some(Holdable {
            bars: &shown.bars,
            corner: [outer.left, outer.top],
            scrolled: shown.scrolled(self.box_scroll(number)?),
        })
    }

    /// Scrolls the page or a box one way because its bar was used.
    fn scroll_by_bar(&mut self, on: Option<Source>, way: usize, to: f32) -> Option<Event> {
        let Some(source) = on else {
            let mut scroll = self.scroll;
            scroll[way] = to;
            return self.scroll_by_hand(scroll);
        };
        let number = self.drawing.as_ref()?.box_number(source)?;
        let mut scroll = self.box_scroll(number)?;
        scroll[way] = to;
        self.scroll_box_by_hand(number, scroll)
    }

    /// A point of the page area, in CSS pixels, from the corner of what has these bars, in
    /// screen pixels.
    fn beside(&self, on: Option<Source>, (x, y): (f32, f32)) -> Option<[f32; 2]> {
        let scale = self.viewport?.scale;
        let [left, top] = self.holdable(on)?.corner;
        Some([x * scale - left, y * scale - top])
    }

    /// The main button went down: gives what that did if it was on a scrollbar.
    pub(crate) fn press_bar(&mut self, x: f32, y: f32) -> Option<Vec<Event>> {
        let hold = |page: &Page, on| {
            let bars = page.holdable(on)?;
            let hold = bars.bars.hold(page.beside(on, (x, y))?, bars.scrolled)?;
            Some(Held { on, hold })
        };
        self.hold = hold(self, None);
        if self.hold.is_none() {
            let number = self.find(x, y)?.bar?;
            let source = self.drawing.as_ref()?.tree.scroll_boxes.get(number)?.source;
            self.hold = hold(self, Some(source));
        }
        let held = self.hold?;
        // Nothing on the page is held any more, if something still was.
        self.pressed = None;
        self.release();
        Some(match held.hold {
            Hold::Thumb { .. } => vec![Event::Changed],
            Hold::Beside { .. } => self
                .go_on_beside_thumb(bars::FIRST_WAIT)
                .into_iter()
                .collect(),
            Hold::Nothing => Vec::new(),
        })
    }

    /// The pointer moved while the button holds something of a scrollbar, wherever it is
    /// now.
    pub(crate) fn drag_bar(&mut self, Held { on, hold }: Held, x: f32, y: f32) -> Vec<Event> {
        let Some(pointer) = self.beside(on, (x, y)) else {
            return Vec::new();
        };
        match hold {
            // What moved by itself, or by the wheel, stays there until the pointer does move
            // along the bar.
            Hold::Thumb { way, at, .. } if at == pointer[way] => Vec::new(),
            Hold::Thumb {
                way, from_start, ..
            } => {
                let at = pointer[way];
                let hold = Hold::Thumb {
                    way,
                    from_start,
                    at,
                };
                self.hold = Some(Held { on, hold });
                let to = self.holdable(on).and_then(|held| {
                    let scrolled = held.scrolled[way];
                    held.bars.scroll_for(way, at - from_start, scrolled)
                });
                let scrolled = to.and_then(|to| self.scroll_by_bar(on, way, to));
                scrolled.into_iter().collect()
            }
            Hold::Beside {
                way, back, next, ..
            } => {
                let hold = Hold::Beside {
                    way,
                    back,
                    at: pointer[way],
                    next,
                };
                self.hold = Some(Held { on, hold });
                let is_due = next <= Instant::now();
                let scrolled = is_due.then(|| self.go_on_beside_thumb(bars::NEXT_WAIT));
                scrolled.flatten().into_iter().collect()
            }
            Hold::Nothing => Vec::new(),
        }
    }

    pub(crate) fn let_go_of_bar(&mut self) -> Vec<Event> {
        match self.hold.take().map(|held| held.hold) {
            // It looks different while it is held.
            Some(Hold::Thumb { .. }) => vec![Event::Changed],
            _ => Vec::new(),
        }
    }

    /// Where the bar scrolls to next that is held beside its thumb, unless the thumb is at
    /// the pointer or at the end of the bar.
    fn next_beside_thumb(&self) -> Option<f32> {
        let Held { on, hold } = self.hold?;
        let Hold::Beside { way, back, at, .. } = hold else {
            return None;
        };
        let Holdable { bars, scrolled, .. } = self.holdable(on)?;
        let thumb = bars.thumb(way, scrolled[way])?;
        let is_there = if back {
            at >= thumb.start
        } else {
            at < thumb.end
        };
        let room = bars.room();
        let screen = [room.width, room.height][way] * SCREEN;
        let by = if back { -screen } else { screen };
        let Scrolled { to, furthest } = scrolled[way];
        let next = (to + by).clamp(0.0, furthest);
        (!is_there && next != to).then_some(next)
    }

    /// Goes a screen towards the pointer that is held beside a thumb, unless the thumb is
    /// there, and not again before `wait` is over.
    fn go_on_beside_thumb(&mut self, wait: Duration) -> Option<Event> {
        let held = self.hold.as_mut()?;
        let (on, Hold::Beside { way, next, .. }) = (held.on, &mut held.hold) else {
            return None;
        };
        *next = Instant::now() + wait;
        let way = *way;
        let to = self.next_beside_thumb()?;
        self.scroll_by_bar(on, way, to)
    }

    /// The box to scroll while text is marked and the pointer is past its edge, and how far.
    /// It is the innermost one around where that began that still goes there.
    pub(crate) fn box_past_edge(&self) -> Option<(usize, [f32; 2])> {
        let (inside, (x, y)) = self.marking.marks_from()?;
        let drawing = self.drawing.as_ref()?;
        let scale = drawing.bars.scale();
        let [width, height] = drawing.bars.pixels();
        let positions = self.positions()?;
        let mut boxes = positions.around(Plane::inside(drawing.box_number(inside)?));
        boxes.find_map(|number| {
            let room = positions.room_of(number)?;
            let past = [
                past_edge(x * scale, [room.left, room.right], width),
                past_edge(y * scale, [room.top, room.bottom], height),
            ];
            let past = past.map(|past| past / scale);
            let goes = self.goes(number, past);
            let by = [ACROSS, DOWN].map(|way| if goes[way] { past[way] } else { 0.0 });
            (goes != [false; 2]).then_some((number, by))
        })
    }

    /// Scrolls that box, if it is time to.
    pub(crate) fn scroll_past_edge(&mut self) -> Option<Event> {
        let (number, by) = self.box_past_edge()?;
        if !self.marking.goes_on_after(PAST_EDGE_WAIT) {
            return None;
        }
        let [x, y] = self.box_scroll(number)?;
        self.scroll_box_by_hand(number, [x + by[ACROSS], y + by[DOWN]])
    }

    /// When a box goes on scrolling although the pointer does not move. For the page itself
    /// the browser sees to that.
    pub(crate) fn box_goes_on_at(&self) -> Option<Instant> {
        if let Some(held) = self.hold {
            let Hold::Beside { next, .. } = held.hold else {
                return None;
            };
            return (held.on.is_some() && self.next_beside_thumb().is_some()).then_some(next);
        }
        self.box_past_edge()?;
        self.marking.next_scroll()
    }

    /// Scrolls a box on for which it is time.
    pub(crate) fn go_on_in_box(&mut self) {
        if self.box_goes_on_at().is_none_or(|at| at > Instant::now()) {
            return;
        }
        let changed = if self.hold.is_some() {
            self.go_on_beside_thumb(bars::NEXT_WAIT)
        } else {
            let scrolled = self.scroll_past_edge();
            self.reach().or(scrolled)
        };
        if let Some(event) = changed.filter(|event| !self.events.contains(event)) {
            self.events.push_back(event);
        }
    }
}
