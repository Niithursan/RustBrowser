//! Boxes that scroll on their own (`overflow: auto` and `scroll`): the room that their
//! scrollbars take, and how far their contents reach.
//!
//! What reaches out of such a box is measured as Edge does it. What is in the flow counts
//! with its margins and the padding after it, and anything further out only with its box.
//! What sticks out on the left or at the top cannot be reached.

use super::{Frame, Layout, LayoutTree, line_reach, reach};
use crate::Viewport;
use crate::bars::{ACROSS, Bars, DOWN};
use crate::display::Edges;
use crate::flow::{Content, Source};
use crate::lines::Piece;
use crate::paint::Clip;
use crate::planes::{Plane, ScrollBox};
use crate::style::values::Overflow;
use crate::style::{BOTTOM, LEFT, RIGHT, TOP};
use std::collections::{HashMap, HashSet};

/// The scrollbars that a layout gives the boxes of a page.
#[derive(Clone, Debug)]
pub struct BoxBars {
    /// How wide one is in screen pixels, 0 for none.
    scrollbar: u32,
    scale: f32,
    /// Those of `overflow: auto` that boxes turned out to need, by their place in the flow
    /// tree. `overflow: scroll` always has its own.
    found: HashMap<usize, [bool; 2]>,
}

/// Those beside contents, which widths that go by contents depend on: how wide one is, as
/// bits, and the boxes that were found to need one.
pub type Beside = (u32, Vec<usize>);

/// The bars that a layout turned out to need.
pub enum Needed {
    /// Those that it was laid out with.
    These(BoxBars),
    More(BoxBars),
}

impl BoxBars {
    /// Before any box turned out to need one.
    pub fn none(viewport: Viewport) -> BoxBars {
        BoxBars {
            scrollbar: viewport.scrollbar,
            scale: viewport.scale,
            found: HashMap::new(),
        }
    }

    /// Whether a box has a bar for each way it scrolls.
    fn has(&self, flow: usize, overflow: [Overflow; 2]) -> [bool; 2] {
        let found = self.found.get(&flow).copied().unwrap_or_default();
        [ACROSS, DOWN]
            .map(|way| self.scrollbar > 0 && (found[way] || overflow[way] == Overflow::Scroll))
    }

    /// How wide one is in CSS pixels.
    fn width(&self) -> f32 {
        self.scrollbar as f32 / self.scale
    }

    pub fn beside(&self) -> Beside {
        let beside = self.found.iter().filter(|(_, shown)| shown[DOWN]);
        let mut boxes: Vec<usize> = beside.map(|(&flow, _)| flow).collect();
        boxes.sort_unstable();
        (self.width().to_bits(), boxes)
    }
}

/// What is in the flow of a box that scrolls. Places are from the corner of its border box.
#[derive(Clone, Copy, Debug, Default)]
pub struct InFlow {
    /// Where it ends, with the margin after the last block, but not in every case with those
    /// of items.
    end: [f32; 2],
    content_width: f32,
    /// The padding after it.
    padding: [f32; 2],
}

/// A box that scrolls, once everything is laid out.
pub struct Scrolling {
    /// In the flow tree and in the layout tree.
    flow: usize,
    index: usize,
    source: Source,
    overflow: [Overflow; 2],
    /// How far what is in its flow reaches from the corner of its border box.
    reach: [f32; 2],
}

impl Layout {
    /// Whether a box of the flow tree scrolls on its own, and which ways.
    pub(super) fn scrolls(&self, flow: usize) -> Option<[bool; 2]> {
        let ways = self.style(flow).scrolls();
        // What controls say is only cut.
        let can = ways != [false; 2]
            && self.clips(flow)
            && self.picture(flow).is_none()
            && self.own(flow).is_none();
        can.then_some(ways)
    }

    /// How much room the scrollbars of a box take of its height and of its width, each at
    /// the place of the way it scrolls.
    pub(super) fn bar_room(&self, flow: usize) -> [f32; 2] {
        if self.scrolls(flow).is_none() {
            return [0.0; 2];
        }
        let has = self.bars.has(flow, self.style(flow).overflow);
        has.map(|has| if has { self.bars.width() } else { 0.0 })
    }

    /// Notes what is in the flow of a box that was laid out on its own, down to `bottom`,
    /// if it scrolls.
    pub(super) fn note_in_flow(&mut self, frame: &Frame, bottom: f32) {
        let tracks = self.tracks_end.take().unwrap_or_default();
        if self.scrolls(frame.flow).is_some() {
            let in_flow = InFlow {
                end: [tracks[ACROSS], tracks[DOWN].max(bottom)],
                content_width: frame.content_width,
                padding: frame.padding_end,
            };
            self.in_flow.insert(frame.box_index, in_flow);
        }
    }

    /// The boxes that scroll, in the order of the layout tree.
    pub(super) fn take_scrolling(&mut self) -> Vec<Scrolling> {
        let flows = std::mem::take(&mut self.scrolling);
        let scrolling = flows.into_iter().filter_map(|flow| {
            let index = self.box_at(flow)?;
            Some(Scrolling {
                flow,
                index,
                source: self.tree.boxes.get(flow)?.source,
                overflow: self.style(flow).overflow,
                reach: self.in_flow_reach(flow, index),
            })
        });
        scrolling.collect()
    }

    fn in_flow_reach(&self, flow: usize, index: usize) -> [f32; 2] {
        let in_flow = self.in_flow.get(&index).copied().unwrap_or_default();
        let mut end = in_flow.end;
        let Some(block) = self.boxes.get(index) else {
            return end;
        };
        // Lines beside blocks are in a box of their own in Edge, so there is no padding after
        // what sticks out of them.
        let is_block = |&child: &usize| {
            let child = self.boxes.get(child);
            child.is_some_and(|child| !child.floats && !child.item)
        };
        let beside_blocks = block.children.iter().any(is_block);
        let lines = if beside_blocks { &[][..] } else { &block.lines };
        let pieces = lines.iter().flat_map(|line| line.pieces.iter());
        let on_lines = pieces.filter_map(|piece| match piece {
            Piece::Block { index, .. } => Some(*index),
            _ => None,
        });
        // The margins of a float count only if no text or the like is before it, as in Edge.
        let contents = self.tree.boxes.get(flow).map(|holder| &holder.contents);
        let first_floats = contents
            .into_iter()
            .flatten()
            .filter_map(|content| match content {
                Content::Float(flow) => self.box_at(*flow),
                _ => None,
            });
        let first_floats: HashSet<usize> = first_floats.collect();
        for child in block.children.iter().copied().chain(on_lines) {
            let (Some(inner), Some(shift)) = (self.boxes.get(child), self.shifts.get(child)) else {
                continue;
            };
            // Any other counts even if there is nothing to see of it, as in Edge.
            let is_flat = inner.width <= 0.0 || inner.height <= 0.0;
            if inner.floats && (is_flat || !first_floats.contains(&child)) {
                continue;
            }
            let source = Source {
                node: inner.node,
                pseudo: inner.pseudo,
            };
            let margin = |side: usize| {
                let style = source.style(&self.styles);
                style.map_or(0.0, |s| s.margin[side].resolve(in_flow.content_width))
            };
            end[ACROSS] = end[ACROSS].max(inner.x - shift.0 + inner.extent().0 + margin(RIGHT));
            // The margins of blocks are in it already, as far as they do not collapse.
            if inner.item || inner.floats {
                end[DOWN] = end[DOWN].max(inner.y - shift.1 + inner.extent().1 + margin(BOTTOM));
            }
        }
        for line in lines {
            end[ACROSS] = end[ACROSS].max(line.x + line_reach(line).0);
        }
        [ACROSS, DOWN].map(|way| end[way] + in_flow.padding[way])
    }
}

/// Finds how far everything reaches, and notes the boxes that scroll in `tree`. Gives how far
/// the page reaches, and the bars that its boxes need after they were laid out with `bars`.
pub fn settle(
    tree: &mut LayoutTree,
    scrolling: Vec<Scrolling>,
    mut bars: BoxBars,
) -> ([f32; 2], Needed) {
    let no_area = Viewport {
        width: 1,
        height: 1,
        scale: bars.scale,
        scrollbar: bars.scrollbar,
    };
    let boxes = scrolling.iter().map(|of| ScrollBox {
        index: of.index,
        source: of.source,
        plane: Plane::PAGE,
        ways: of.overflow.map(|way| way != Overflow::Hidden),
        whole: Clip::default(),
        outer: Clip::default(),
        cut: None,
        bars: Bars::new(no_area, [false; 2]),
        furthest: [0.0; 2],
    });
    tree.scroll_boxes = boxes.collect();
    let places = tree.places();
    let mut furthest = vec![[0.0; 2]; Plane::inside(scrolling.len()).index()];
    for (number, shown) in tree.scroll_boxes.iter_mut().enumerate() {
        let (Some(block), Some(place)) = (tree.boxes.get(shown.index), places.get(shown.index))
        else {
            continue;
        };
        let border = |side: usize| block.border[side].width;
        shown.plane = place.plane;
        shown.cut = place.clip;
        shown.whole = Clip {
            left: place.left,
            top: place.top,
            right: place.left + block.width,
            bottom: place.top + block.height,
        };
        shown.outer = Clip {
            left: place.left + border(LEFT),
            top: place.top + border(TOP),
            right: place.left + block.width - border(RIGHT),
            bottom: place.top + block.height - border(BOTTOM),
        };
        furthest[Plane::inside(number).index()] = [shown.outer.left, shown.outer.top];
    }
    reach(tree, &places, &mut furthest);
    let mut needs_more = false;
    for (number, (shown, of)) in tree.scroll_boxes.iter_mut().zip(scrolling).enumerate() {
        let Some(place) = places.get(shown.index) else {
            continue;
        };
        let outer = shown.outer;
        let out = furthest[Plane::inside(number).index()];
        let reach = [
            (out[ACROSS] - outer.left).max(of.reach[ACROSS] - (outer.left - place.left)),
            (out[DOWN] - outer.top).max(of.reach[DOWN] - (outer.top - place.top)),
        ];
        let has = bars.has(of.flow, of.overflow);
        let pixels = Edges::of(outer, bars.scale);
        // On the screen the box can be a pixel larger or smaller than its size says, by where
        // its edges are. As in Edge that makes no difference to how far it scrolls.
        let whole = |reach: f32, size: f32, shown: f32| {
            let beside = (reach * bars.scale).round() - (size * bars.scale).round();
            let reach = (shown + beside) / bars.scale;
            if reach.is_finite() { reach } else { 0.0 }
        };
        let (width, height) = (outer.right - outer.left, outer.bottom - outer.top);
        let reach = [
            whole(reach[ACROSS], width, pixels.right - pixels.left),
            whole(reach[DOWN], height, pixels.bottom - pixels.top),
        ];
        let area = Viewport {
            width: (pixels.right - pixels.left).max(1.0) as u32,
            height: (pixels.bottom - pixels.top).max(1.0) as u32,
            ..no_area
        };
        shown.bars = Bars::new(area, has);
        let furthest = shown.bars.furthest(reach);
        shown.furthest =
            [ACROSS, DOWN].map(|way| if shown.ways[way] { furthest[way] } else { 0.0 });
        let needed = shown.bars.needed(reach, false);
        let needed = [ACROSS, DOWN].map(|way| has[way] || (needed[way] && shown.ways[way]));
        if needed != has {
            needs_more = true;
            bars.found.insert(of.flow, needed);
        }
    }
    let needed = if needs_more {
        Needed::More(bars)
    } else {
        Needed::These(bars)
    };
    (furthest[Plane::PAGE.index()], needed)
}

#[cfg(test)]
mod tests {
    use crate::Viewport;
    use crate::layout::tests::{BARE, laid_out_in};

    /// Pages with boxes, the size inside the box `a` that its bars leave, and how far it scrolls.
    type Cases<'a> = [(&'a str, &'a [(&'a str, [f32; 4])], [f32; 2], [f32; 2])];

    /// Compares boxes with what Edge 159 makes of them on Windows 11, in a page area of 400x300
    /// beside scrollbars of 15 pixels. Letters are of `Liberation Mono` with 10px, so 6.001
    /// wide, in lines of 12px.
    fn assert_boxes(cases: &Cases<'_>) {
        for &(html, expected, room, furthest) in cases {
            let page = format!(
                "{BARE}<style>body {{ font: 10px/12px 'Liberation Mono' }} p {{ margin: 0 }}
                .auto {{ overflow: auto }}</style>{html}"
            );
            let area = Viewport {
                width: 400,
                height: 300,
                scale: 1.0,
                scrollbar: 15,
            };
            let (tree, found) = laid_out_in(&page, area);
            for (id, rect) in expected {
                let got = found.iter().find(|(name, _)| name == id);
                let (_, got) = got.unwrap_or_else(|| panic!("no #{id} in {html}"));
                let is_same = got.iter().zip(rect).all(|(a, b)| (a - b).abs() < 0.05);
                assert!(is_same, "#{id} is {got:?} and not {rect:?} in {html}");
            }
            let size = found
                .iter()
                .find(|(name, _)| name == "a")
                .map(|(_, rect)| rect);
            let mut boxes = tree.scroll_boxes.iter();
            let shown = boxes.find(|shown| {
                let of = &tree.boxes[shown.index];
                size.is_some_and(|size| size[2..] == [of.width, of.height])
            });
            let shown = shown.unwrap_or_else(|| panic!("no box scrolls in {html}"));
            let [width, height] = shown.bars.pixels().map(|side| side as f32);
            // Edge gives these in whole pixels.
            let is_near =
                |a: [f32; 2], b: [f32; 2]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.7);
            assert!(
                is_near([width, height], room),
                "{width}x{height} and not {room:?} in {html}"
            );
            let goes = shown.furthest;
            assert!(
                is_near(goes, furthest),
                "goes {goes:?} and not {furthest:?} in {html}"
            );
        }
    }

    /// What Edge gives a box: its bars are inside its padding box, and one at the bottom makes a box
    /// taller that is as tall as its contents.
    #[test]
    fn bars_take_room_inside_a_box() {
        assert_boxes(&[
            (
                "<div id=a style='overflow: scroll; width: 100px; height: 50px; padding: 5px; border: 1px solid'><p id=b style='margin: 0'>x</div>",
                &[
                    ("a", [0.0, 0.0, 112.0, 62.0]),
                    ("b", [6.0, 6.0, 85.0, 12.0]),
                ],
                [95.0, 45.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><p id=b style='margin: 0; height: 50px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 100.0, 50.0]),
                ],
                [100.0, 50.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px; padding: 5px'><p id=b style='margin: 0; height: 80px'></div>",
                &[
                    ("a", [0.0, 0.0, 110.0, 60.0]),
                    ("b", [5.0, 5.0, 85.0, 80.0]),
                ],
                [95.0, 60.0],
                [0.0, 30.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; padding: 5px'><p id=b style='margin: 0; height: 20px; width: 150px'></div>",
                &[
                    ("a", [0.0, 0.0, 110.0, 45.0]),
                    ("b", [5.0, 5.0, 150.0, 20.0]),
                ],
                [110.0, 30.0],
                [50.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; max-height: 30px'><p id=b style='margin: 0; height: 20px; width: 150px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 30.0]),
                    ("b", [0.0, 0.0, 150.0, 20.0]),
                ],
                [85.0, 15.0],
                [65.0, 5.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 30px'><p id=b style='margin: 0; height: 20px; width: 150px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 30.0]),
                    ("b", [0.0, 0.0, 150.0, 20.0]),
                ],
                [85.0, 15.0],
                [65.0, 5.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><p id=b style='margin: 0; height: 80px; width: 95px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 95.0, 80.0]),
                ],
                [85.0, 35.0],
                [10.0, 45.0],
            ),
            (
                "<div id=a style='overflow-x: auto; width: 100px'><p id=b style='margin: 0; height: 80px; width: 150px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 95.0]),
                    ("b", [0.0, 0.0, 150.0, 80.0]),
                ],
                [100.0, 80.0],
                [50.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 100px'><p id=b style='margin: 0; height: 100%; width: 150px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 100.0]),
                    ("b", [0.0, 0.0, 150.0, 85.0]),
                ],
                [100.0, 85.0],
                [50.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50.4px'><p id=b style='margin: 0; height: 50.6px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.39]),
                    ("b", [0.0, 0.0, 85.0, 50.59]),
                ],
                [85.0, 50.0],
                [0.0, 1.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><p id=b style='margin: 0; height: 50.6px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 85.0, 50.59]),
                ],
                [85.0, 50.0],
                [0.0, 1.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><p id=b style='margin: 0; height: 50.4px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 100.0, 50.39]),
                ],
                [100.0, 50.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 12px'>aaaa</div>",
                &[("a", [0.0, 0.0, 100.0, 12.0])],
                [100.0, 12.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 65px; height: 24px'>aaaa bbbb cccc dddd</div>",
                &[("a", [0.0, 0.0, 65.0, 24.0])],
                [65.0, 24.0],
                [0.0, 0.0],
            ),
            (
                "<div style='width: 200px'><div id=a style='overflow-y: scroll; width: 50%; padding: 10%'>aaa</div></div>",
                &[("a", [0.0, 0.0, 140.0, 52.0])],
                [125.0, 52.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><p id=b style='margin: 10px 0; height: 30px'></p></div><div id=c style='overflow: auto'><p id=d style='margin: 10px 0; height: 30px'></p></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 10.0, 100.0, 30.0]),
                    ("c", [0.0, 50.0, 400.0, 50.0]),
                    ("d", [0.0, 60.0, 400.0, 30.0]),
                ],
                [100.0, 50.0],
                [0.0, 0.0],
            ),
        ]);
    }

    #[test]
    fn a_moved_box_is_scrolled_to_from_both_its_places() {
        let page = |padding: &str, child: &str| {
            format!(
                "<div id=a class=auto style='width: 100px; height: 50px; padding: {padding}'>\
                 <p style='margin: 0; height: 10px; {child}'></div>"
            )
        };
        for (padding, child, room, reach) in [
            (
                "0",
                "width: 200px; transform: translateX(-50px)",
                [100.0, 35.0],
                [100.0, 0.0],
            ),
            // The room after what is in the flow is not moved with it.
            (
                "10px",
                "width: 50px; transform: translateX(60px)",
                [120.0, 70.0],
                [0.0, 0.0],
            ),
            (
                "0",
                "width: 50px; margin-right: 20px; transform: translateX(60px)",
                [100.0, 35.0],
                [10.0, 0.0],
            ),
        ] {
            assert_boxes(&[(&page(padding, child), &[], room, reach)]);
        }
    }

    #[test]
    fn how_far_a_box_scrolls_goes_by_everything_in_it() {
        assert_boxes(&[
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><p id=b style='margin: 10px 20px 30px 7px; height: 80px; width: 150px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [7.0, 10.0, 150.0, 80.0]),
                ],
                [85.0, 35.0],
                [92.0, 85.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><p id=b style='margin: 0 0 30px; height: 40px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 85.0, 40.0]),
                ],
                [85.0, 50.0],
                [0.0, 20.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px; padding: 10px'><p id=b style='margin: 0 -30px -30px 0; height: 80px; width: 150px'></div>",
                &[
                    ("a", [0.0, 0.0, 120.0, 70.0]),
                    ("b", [10.0, 10.0, 150.0, 80.0]),
                ],
                [105.0, 55.0],
                [55.0, 35.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px; padding: 10px'><p id=b style='float: left; margin: 3px; height: 80px; width: 150px'></div>",
                &[
                    ("a", [0.0, 0.0, 120.0, 70.0]),
                    ("b", [13.0, 13.0, 150.0, 80.0]),
                ],
                [105.0, 55.0],
                [71.0, 51.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; padding: 10px; white-space: nowrap'>aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa</div>",
                &[("a", [0.0, 0.0, 120.0, 47.0])],
                [120.0, 32.0],
                [92.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px; padding: 10px'><p id=b style='position: relative; left: 80px; top: 40px; margin: 0; height: 20px; width: 50px'></div>",
                &[
                    ("a", [0.0, 0.0, 120.0, 70.0]),
                    ("b", [90.0, 50.0, 50.0, 20.0]),
                ],
                [105.0, 55.0],
                [35.0, 15.0],
            ),
            (
                "<div id=a class=auto style='position: relative; width: 100px; height: 50px; padding: 10px'><p id=b style='position: absolute; left: 80px; top: 40px; margin: 3px; height: 40px; width: 50px'></div>",
                &[
                    ("a", [0.0, 0.0, 120.0, 70.0]),
                    ("b", [83.0, 43.0, 50.0, 40.0]),
                ],
                [105.0, 55.0],
                [28.0, 28.0],
            ),
            (
                "<div id=a class=auto style='position: relative; width: 100px; height: 50px; padding: 10px'><p id=b style='position: absolute; right: 0; bottom: 0; margin: 0; height: 4px; width: 5px'></p><p id=c style='margin: 0; height: 200px'></div>",
                &[
                    ("a", [0.0, 0.0, 120.0, 70.0]),
                    ("b", [100.0, 66.0, 5.0, 4.0]),
                    ("c", [10.0, 10.0, 85.0, 200.0]),
                ],
                [105.0, 70.0],
                [0.0, 150.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><p id=b style='position: relative; left: -10px; top: -10px; margin: 0; height: 50px; width: 100px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [-10.0, -10.0, 100.0, 50.0]),
                ],
                [100.0, 50.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><p id=b style='position: absolute; margin: 0; width: 300px; height: 200px'></p></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 300.0, 200.0]),
                ],
                [100.0, 50.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='position: relative; width: 100px; height: 50px'><p id=b style='position: fixed; margin: 0; width: 300px; height: 200px'></p></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 300.0, 200.0]),
                ],
                [100.0, 50.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><div style='position: relative'><p id=b style='position: absolute; top: 30px; margin: 0; width: 30px; height: 200px'></p>x</div></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 30.0, 30.0, 200.0]),
                ],
                [85.0, 50.0],
                [0.0, 180.0],
            ),
            (
                "<div id=a class=auto style='position: relative; width: 100px; height: 50px'><p id=b style='position: absolute; margin: 0; width: 100%; height: 100%; top: 0'></p><p style='margin: 0; height: 90px'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 85.0, 50.0]),
                ],
                [85.0, 50.0],
                [0.0, 40.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 50px'><div style='overflow: hidden; height: 20px'><p style='width: 300px; height: 100px'></div></div>",
                &[("a", [0.0, 0.0, 100.0, 50.0])],
                [100.0, 50.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 50px; height: 14px; padding: 5px'>aaaa bbbb</div>",
                &[("a", [0.0, 0.0, 60.0, 24.0])],
                [45.0, 24.0],
                [0.0, 10.0],
            ),
            (
                "<div id=a class=auto style='width: 50px; height: 40px; padding: 5px'><div id=b style='display: inline-block; width: 40px; height: 20px; margin: 10px'></div></div>",
                &[
                    ("a", [0.0, 0.0, 60.0, 50.0]),
                    ("b", [15.0, 15.0, 40.0, 20.0]),
                ],
                [45.0, 35.0],
                [25.0, 19.0],
            ),
            (
                "<div id=a class=auto style='width: 50px; height: 30px'>aaaa<span style='position: relative; left: 40px'>bbb</span></div>",
                &[("a", [0.0, 0.0, 50.0, 30.0])],
                [50.0, 15.0],
                [32.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 60px'><div id=b class=auto style='height: 50px'><p id=c style='margin: 0; width: 200px; height: 20px'></div><p id=d style='height: 5px; margin: 0'></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 60.0]),
                    ("b", [0.0, 0.0, 100.0, 50.0]),
                    ("c", [0.0, 0.0, 200.0, 20.0]),
                    ("d", [0.0, 50.0, 100.0, 5.0]),
                ],
                [100.0, 60.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width: 100px; height: 60px'><div id=b class=auto style=''><p id=c style='margin: 0; width: 200px; height: 50px'></div></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 60.0]),
                    ("b", [0.0, 0.0, 85.0, 65.0]),
                    ("c", [0.0, 0.0, 200.0, 50.0]),
                ],
                [85.0, 60.0],
                [0.0, 5.0],
            ),
            (
                "<ul id=a class=auto style='width: 100px; height: 20px; margin: 0; padding: 0 0 0 20px'><li>a<li>b<li>c</ul>",
                &[("a", [0.0, 0.0, 120.0, 20.0])],
                [105.0, 20.0],
                [0.0, 16.0],
            ),
        ]);
    }

    #[test]
    fn a_box_as_wide_as_its_contents_grows_by_its_bar() {
        assert_boxes(&[
            (
                "<div id=a class=auto style='float: left; height: 50px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</div>",
                &[
                    ("a", [0.0, 0.0, 75.02, 50.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                ],
                [60.0, 50.0],
                [0.0, 30.0],
            ),
            (
                "<div id=a class=auto style='display: inline-block; max-height: 20px'>aaaaaaaaaa<br>bbb<br>ccc</div>",
                &[("a", [0.0, 0.0, 75.02, 20.0])],
                [60.0, 20.0],
                [0.0, 16.0],
            ),
            (
                "<div id=a style='overflow: scroll; float: left; height: 50px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</div>",
                &[
                    ("a", [0.0, 0.0, 75.02, 50.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                ],
                [60.0, 35.0],
                [0.0, 45.0],
            ),
            (
                "<div id=a class=auto style='position: absolute; height: 50px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</div>",
                &[
                    ("a", [0.0, 0.0, 75.02, 50.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                ],
                [60.0, 50.0],
                [0.0, 30.0],
            ),
            (
                "<div style='width: 65px'><div id=a class=auto style='float: left; height: 50px'><p id=b style='margin: 0; height: 80px'>aaaaa aaaaa aaaa</div></div>",
                &[("a", [0.0, 0.0, 65.0, 50.0]), ("b", [0.0, 0.0, 50.0, 80.0])],
                [50.0, 50.0],
                [0.0, 30.0],
            ),
            (
                "<div id=f style='float: left'><div id=a class=auto style='height: 50px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div></div>",
                &[
                    ("f", [0.0, 0.0, 75.02, 50.0]),
                    ("a", [0.0, 0.0, 75.02, 50.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                ],
                [60.0, 50.0],
                [0.0, 30.0],
            ),
            (
                "<div id=f style='float: left'><div id=a class=auto style='height: 50px; float: left'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div></div>",
                &[
                    ("f", [0.0, 0.0, 75.02, 50.0]),
                    ("a", [0.0, 0.0, 75.02, 50.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                ],
                [60.0, 50.0],
                [0.0, 30.0],
            ),
            (
                "<div style='display: flex; width: 300px'><div id=f><div id=a class=auto style='height: 30px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div></div><div id=c>bb</div></div>",
                &[
                    ("f", [0.0, 0.0, 75.02, 30.0]),
                    ("a", [0.0, 0.0, 75.02, 30.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                    ("c", [75.02, 0.0, 12.02, 30.0]),
                ],
                [60.0, 30.0],
                [0.0, 50.0],
            ),
            (
                "<div id=f style='position: absolute'><div id=a class=auto style='height: 50px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div></div>",
                &[
                    ("f", [0.0, 0.0, 75.02, 50.0]),
                    ("a", [0.0, 0.0, 75.02, 50.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                ],
                [60.0, 50.0],
                [0.0, 30.0],
            ),
            (
                "<table cellspacing=0 cellpadding=0><tr><td id=f><div id=a class=auto style='height: 30px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div><td id=c>bb</table>",
                &[
                    ("f", [0.0, 0.0, 75.02, 30.0]),
                    ("a", [0.0, 0.0, 75.02, 30.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                    ("c", [75.02, 0.0, 12.02, 30.0]),
                ],
                [60.0, 30.0],
                [0.0, 50.0],
            ),
            (
                "<div id=a class=auto style='position: absolute; left: 10px; right: 20px; top: 5px; height: 50px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div>",
                &[
                    ("a", [10.0, 5.0, 370.0, 50.0]),
                    ("b", [10.0, 5.0, 355.0, 80.0]),
                ],
                [355.0, 50.0],
                [0.0, 30.0],
            ),
            (
                "<div id=a class=auto style='position: absolute; top: 5px; bottom: 245px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div>",
                &[
                    ("a", [0.0, 5.0, 75.02, 50.0]),
                    ("b", [0.0, 5.0, 60.02, 80.0]),
                ],
                [60.0, 50.0],
                [0.0, 30.0],
            ),
            (
                "<div style='float: left; width: 50px; height: 30px'></div><div id=a class=auto style='height: 20px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div>",
                &[
                    ("a", [50.0, 0.0, 350.0, 20.0]),
                    ("b", [50.0, 0.0, 335.0, 80.0]),
                ],
                [335.0, 20.0],
                [0.0, 60.0],
            ),
        ]);
    }

    #[test]
    fn items_and_cells_scroll() {
        assert_boxes(&[
            (
                "<div style='display: flex; width: 300px'><div id=a class=auto style='height: 30px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</div><div id=c>bb</div></div>",
                &[
                    ("a", [0.0, 0.0, 75.02, 30.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                    ("c", [75.02, 0.0, 12.02, 30.0]),
                ],
                [60.0, 30.0],
                [0.0, 50.0],
            ),
            (
                "<div style='display: flex; flex-direction: column; height: 60px; width: 200px'><div id=c style='flex: none; height: 20px'></div><div id=a class=auto><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</div></div>",
                &[
                    ("c", [0.0, 0.0, 200.0, 20.0]),
                    ("a", [0.0, 20.0, 200.0, 40.0]),
                    ("b", [0.0, 20.0, 185.0, 80.0]),
                ],
                [185.0, 40.0],
                [0.0, 40.0],
            ),
            (
                "<div id=a class=auto style='display: flex; width: 100px; padding: 5px'><p id=b style='margin: 0 9px 0 0; flex: none; width: 80px; height: 20px'></p><p id=c style='margin: 0 9px 4px 0; flex: none; width: 80px; height: 20px'></p></div>",
                &[
                    ("a", [0.0, 0.0, 110.0, 49.0]),
                    ("b", [5.0, 5.0, 80.0, 20.0]),
                    ("c", [94.0, 5.0, 80.0, 20.0]),
                ],
                [110.0, 34.0],
                [78.0, 0.0],
            ),
            (
                "<div id=a class=auto style='display: grid; width: 100px; padding: 5px; grid-template-columns: 80px 80px'><p id=b style='margin: 0; width: 20px; height: 20px'></p><p id=c style='margin: 0; width: 20px; height: 20px'></p></div>",
                &[
                    ("a", [0.0, 0.0, 110.0, 45.0]),
                    ("b", [5.0, 5.0, 20.0, 20.0]),
                    ("c", [85.0, 5.0, 20.0, 20.0]),
                ],
                [110.0, 30.0],
                [60.0, 0.0],
            ),
            (
                "<div style='display: flex; width: 300px; height: 40px'><div id=a class=auto style='flex: 1'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div><div id=c style='flex: 1'>bb</div></div>",
                &[
                    ("a", [0.0, 0.0, 150.0, 40.0]),
                    ("b", [0.0, 0.0, 135.0, 80.0]),
                    ("c", [150.0, 0.0, 150.0, 40.0]),
                ],
                [135.0, 40.0],
                [0.0, 40.0],
            ),
            (
                "<div style='display: flex; width: 300px; height: 40px'><div id=a class=auto style='flex: 1 1 40px; box-sizing: border-box; padding: 4px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div><div id=c style='flex: 1'>bb</div></div>",
                &[
                    ("a", [0.0, 0.0, 170.0, 40.0]),
                    ("b", [4.0, 4.0, 147.0, 80.0]),
                    ("c", [170.0, 0.0, 130.0, 40.0]),
                ],
                [155.0, 40.0],
                [0.0, 48.0],
            ),
            (
                "<div style='display: flex; width: 100px; height: 40px'><div id=a class=auto style='flex: 0 1 80px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div><div id=c style='flex: 0 1 80px; min-width: 0'>bb</div></div>",
                &[
                    ("a", [0.0, 0.0, 50.0, 40.0]),
                    ("b", [0.0, 0.0, 35.0, 80.0]),
                    ("c", [50.0, 0.0, 50.0, 40.0]),
                ],
                [35.0, 25.0],
                [25.0, 55.0],
            ),
            (
                "<div style='display: flex; flex-direction: column; width: 100px; height: 100px'><div id=a style='flex: 1; overflow-x: scroll'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div><div id=c style='flex: 1'>bb</div></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 85.0, 80.0]),
                    ("c", [0.0, 50.0, 100.0, 50.0]),
                ],
                [85.0, 35.0],
                [0.0, 45.0],
            ),
            (
                "<div id=f style='display: flex; float: left; height: 40px'><div id=a class=auto style='flex: 1'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div><div id=c style='flex: 1'>bb</div></div>",
                &[
                    ("f", [0.0, 0.0, 87.03, 40.0]),
                    ("a", [0.0, 0.0, 43.52, 40.0]),
                    ("b", [0.0, 0.0, 28.52, 80.0]),
                    ("c", [43.52, 0.0, 43.52, 40.0]),
                ],
                [29.0, 25.0],
                [31.0, 55.0],
            ),
            (
                "<div id=a class=auto style='display: flex; flex-direction: column; width: 100px; height: 50px; padding: 5px'><p id=b style='margin: 0 0 7px; flex: none; height: 80px; width: 120px'></p></div>",
                &[
                    ("a", [0.0, 0.0, 110.0, 60.0]),
                    ("b", [5.0, 5.0, 120.0, 80.0]),
                ],
                [95.0, 45.0],
                [35.0, 52.0],
            ),
            (
                "<div id=a class=auto style='display: flex; flex-direction: column; width: 100px; height: 50px'><p id=b style='margin: 0; height: 80px; width: 120px'></p></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 50.0]),
                    ("b", [0.0, 0.0, 120.0, 35.0]),
                ],
                [100.0, 35.0],
                [20.0, 0.0],
            ),
            (
                "<div id=a class=auto style='display: flex; flex-wrap: wrap; width: 100px; height: 30px'><p style='margin: 0; height: 20px; width: 45px'></p><p style='margin: 0; height: 20px; width: 45px'></p><p style='margin: 0; height: 20px; width: 45px'></p><p style='margin: 0; height: 20px; width: 45px'></p></div>",
                &[("a", [0.0, 0.0, 100.0, 30.0])],
                [85.0, 30.0],
                [0.0, 50.0],
            ),
            (
                "<div style='display: grid; width: 300px; grid-template-columns: auto auto; justify-content: start'><div id=a class=auto style='height: 30px'><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div><div id=c>bb</div></div>",
                &[
                    ("a", [0.0, 0.0, 75.02, 30.0]),
                    ("b", [0.0, 0.0, 60.02, 80.0]),
                    ("c", [75.02, 0.0, 12.02, 30.0]),
                ],
                [60.0, 30.0],
                [0.0, 50.0],
            ),
            (
                "<div style='display: grid; width: 300px; height: 40px; grid-template-columns: 1fr 1fr'><div id=a class=auto><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div><div id=c>bb</div></div>",
                &[
                    ("a", [0.0, 0.0, 150.0, 40.0]),
                    ("b", [0.0, 0.0, 135.0, 80.0]),
                    ("c", [150.0, 0.0, 150.0, 40.0]),
                ],
                [135.0, 40.0],
                [0.0, 40.0],
            ),
            (
                "<div style='display: grid; width: 300px; height: 40px; grid-template-rows: 10px minmax(0,1fr)'><div id=c>bb</div><div id=a class=auto><p id=b style='margin: 0; height: 80px'>aaaaaaaaaa</p></div></div>",
                &[
                    ("c", [0.0, 0.0, 300.0, 10.0]),
                    ("a", [0.0, 10.0, 300.0, 30.0]),
                    ("b", [0.0, 10.0, 285.0, 80.0]),
                ],
                [285.0, 30.0],
                [0.0, 50.0],
            ),
            (
                "<div style='display: grid; width: 200px; grid-template-columns: 1fr 1fr'><div id=a class=auto><div style='width: 300px; height: 10px'></div></div><div id=c>b</div></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 25.0]),
                    ("c", [100.0, 0.0, 100.0, 25.0]),
                ],
                [100.0, 10.0],
                [200.0, 0.0],
            ),
            (
                "<div id=a class=auto style='display: grid; width: 100px; height: 40px; padding: 3px'><p id=b style='margin: 4px 5px 6px 7px; height: 60px; width: 145px'></p></div>",
                &[
                    ("a", [0.0, 0.0, 106.0, 46.0]),
                    ("b", [10.0, 7.0, 145.0, 60.0]),
                ],
                [91.0, 31.0],
                [72.0, 45.0],
            ),
            (
                "<table cellspacing=0 cellpadding=0><tr><td><div></div><td id=a class=auto style='max-width: 50px'><div style='width: 150px; height: 50px'></div></table>",
                &[("a", [0.0, 0.0, 50.0, 65.0])],
                [50.0, 50.0],
                [100.0, 0.0],
            ),
            (
                "<table cellspacing=0 cellpadding=0 height=90><tr><td id=a class=auto><div style='width: 50px; height: 50px'></div><td id=c>x</table>",
                &[
                    ("a", [0.0, 0.0, 50.0, 90.0]),
                    ("c", [50.0, 0.0, 6.02, 90.0]),
                ],
                [50.0, 90.0],
                [0.0, 0.0],
            ),
            (
                "<table cellspacing=0 cellpadding=0><tr><td id=a style='overflow: scroll; height: 30px'><div style='width: 50px; height: 50px'></div><td id=c>x</table>",
                &[
                    ("a", [0.0, 0.0, 65.0, 65.0]),
                    ("c", [65.0, 0.0, 6.02, 65.0]),
                ],
                [50.0, 50.0],
                [0.0, 0.0],
            ),
        ]);
    }

    #[test]
    fn overflow_can_differ_by_direction() {
        for (style, room, furthest) in [
            (
                "overflow-x: auto; overflow-y: hidden",
                [100.0, 15.0],
                [50.0, 0.0],
            ),
            (
                "overflow-x: hidden; overflow-y: auto",
                [85.0, 30.0],
                [0.0, 50.0],
            ),
            (
                "overflow-x: scroll; overflow-y: visible",
                [85.0, 15.0],
                [65.0, 65.0],
            ),
            // By the standard `clip` is `hidden` beside a direction that scrolls.
            (
                "overflow-x: scroll; overflow-y: clip",
                [100.0, 15.0],
                [50.0, 0.0],
            ),
            (
                "overflow: scroll; width: 10px; height: 5px",
                [1.0, 1.0],
                [140.0, 75.0],
            ),
        ] {
            let page = format!(
                "{BARE}<div style='width: 100px; height: 30px; {style}'>
                    <p style='margin: 0; height: 80px; width: 150px'></div>"
            );
            let area = Viewport {
                width: 400,
                height: 300,
                scale: 1.0,
                scrollbar: 15,
            };
            let (tree, _) = laid_out_in(&page, area);
            let shown = &tree.scroll_boxes[0];
            assert_eq!(shown.bars.pixels().map(|side| side as f32), room, "{style}");
            if room != [1.0, 1.0] {
                assert_eq!(shown.furthest, furthest, "{style}");
            }
        }
    }

    /// A box in a cell that scrolls down and says its height in percent makes the cell no taller,
    /// if the cell or its table has a height. Any other makes it as tall as its contents.
    #[test]
    fn what_scrolls_in_a_cell_does_not_stretch_it() {
        assert_boxes(&[
            (
                "<table id=t style='height:100%'><td id=c><div id=a style='width:100px;min-height:100px;height:100%;overflow-y:scroll'><div id=b style='height:200px'></div></div></td></table>",
                &[
                    ("c", [2.0, 2.0, 102.0, 102.0]),
                    ("a", [3.0, 3.0, 100.0, 100.0]),
                ],
                [85.0, 100.0],
                [0.0, 100.0],
            ),
            (
                "<table id=t style='height:50px'><td id=c><div id=a style='width:100px;height:100%;overflow-y:scroll'><div id=b style='height:200px'></div></div></td></table>",
                &[
                    ("c", [2.0, 2.0, 102.0, 46.0]),
                    ("a", [3.0, 3.0, 100.0, 44.0]),
                ],
                [85.0, 44.0],
                [0.0, 156.0],
            ),
            (
                "<table id=t><td id=c style='height:50px'><div id=a style='width:100px;height:100%;overflow-y:scroll'><div id=b style='height:200px'></div></div></td></table>",
                &[
                    ("c", [2.0, 2.0, 102.0, 52.0]),
                    ("a", [3.0, 3.0, 100.0, 50.0]),
                ],
                [85.0, 50.0],
                [0.0, 150.0],
            ),
            (
                "<table id=t style='height:60px'><td id=c><div id=a style='width:100px;height:50%;overflow-y:scroll'><div id=b style='height:200px'></div></div>x</td></table>",
                &[
                    ("c", [2.0, 2.0, 102.0, 56.0]),
                    ("a", [3.0, 10.5, 100.0, 27.0]),
                ],
                [85.0, 27.0],
                [0.0, 173.0],
            ),
            (
                "<table id=t style='height:60px'><td id=c><div id=a style='width:100px;height:calc(100% - 10px);overflow:auto'><div id=b style='height:200px'></div></div></td></table>",
                &[
                    ("c", [2.0, 2.0, 102.0, 56.0]),
                    ("a", [3.0, 8.0, 100.0, 44.0]),
                ],
                [85.0, 44.0],
                [0.0, 156.0],
            ),
            (
                "<table id=t style='height:50px'><td id=c><div><div id=a style='width:100px;height:100%;overflow-y:scroll'><div id=b style='height:200px'></div></div></div></td></table>",
                &[
                    ("c", [2.0, 2.0, 102.0, 202.0]),
                    ("a", [3.0, 3.0, 100.0, 200.0]),
                ],
                [85.0, 200.0],
                [0.0, 0.0],
            ),
            (
                "<table id=t><td id=c><div id=a style='width:100px;height:100%;overflow-y:scroll'><div id=b style='height:200px'></div></div></td></table>",
                &[
                    ("c", [2.0, 2.0, 102.0, 202.0]),
                    ("a", [3.0, 3.0, 100.0, 200.0]),
                ],
                [85.0, 200.0],
                [0.0, 0.0],
            ),
            (
                "<table id=t style='height:60px'><td id=c><div id=a style='float:left;width:100px;height:100%;overflow:auto'><div id=b style='height:200px'></div></div></td></table>",
                &[
                    ("c", [2.0, 2.0, 102.0, 202.0]),
                    ("a", [3.0, 3.0, 100.0, 200.0]),
                ],
                [100.0, 200.0],
                [0.0, 0.0],
            ),
        ]);
    }

    /// Boxes with nothing to see of them count, unless they float, and so do margins at the end
    /// of a line. Floats have no padding after them.
    #[test]
    fn flat_boxes_and_margins_count() {
        assert_boxes(&[
            (
                "<div id=a class=auto style='width:100px;height:50px;padding:5px'><div style='width:150px;height:0'></div>x</div>",
                &[("a", [0.0, 0.0, 110.0, 60.0])],
                [110.0, 45.0],
                [50.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width:100px;height:50px'><div style='float:left;width:150px;height:0'></div>x</div>",
                &[("a", [0.0, 0.0, 100.0, 50.0])],
                [100.0, 50.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width:100px;height:50px;display:flex;padding:5px'><div style='flex:none;width:150px;height:0'></div></div>",
                &[("a", [0.0, 0.0, 110.0, 60.0])],
                [110.0, 45.0],
                [50.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width:100px;height:50px'><div style='display:inline-block;width:150px;height:0'></div></div>",
                &[("a", [0.0, 0.0, 100.0, 50.0])],
                [100.0, 35.0],
                [50.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width:100px;height:50px'><div><div style='width:150px;height:0'></div></div>x</div>",
                &[("a", [0.0, 0.0, 100.0, 50.0])],
                [100.0, 50.0],
                [0.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width:100px;height:50px'><div>x<div style='display:inline-block;width:95px;height:9px;margin-right:30px'></div></div></div>",
                &[("a", [0.0, 0.0, 100.0, 50.0])],
                [100.0, 35.0],
                [25.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width:100px;height:90px'><div style='float:left;width:95px;height:9px;margin-right:30px'></div>x</div>",
                &[],
                [100.0, 75.0],
                [25.0, 0.0],
            ),
            (
                "<div id=a class=auto style='width:100px;height:90px'>x<div style='float:left;width:95px;height:9px;margin-right:30px'></div></div>",
                &[],
                [100.0, 90.0],
                [0.0, 0.0],
            ),
        ]);
    }
}
