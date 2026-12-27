//! What scrolls as a whole: the page, and what is in each box that scrolls on its own.
//!
//! The layout and the drawing list hold positions as if nothing was scrolled, each in one
//! of these planes. Only [`Positions`] knows how far they are scrolled, so scrolling lays
//! nothing out again and leaves the drawing list as it is.

use crate::bars::{ACROSS, BarPart, Bars, DOWN, Hold, Scrolled};
use crate::display::Edges;
use crate::flow::Source;
use crate::paint::Clip;

/// One of them, by its number. It is small, because everything painted has one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plane(u32);

impl Plane {
    pub const PAGE: Plane = Plane(0);
    /// The page area, which does not scroll.
    pub const FIXED: Plane = Plane(1);

    /// What is in the box at this place in [`crate::layout::LayoutTree::scroll_boxes`].
    pub fn inside(number: usize) -> Plane {
        Plane(u32::try_from(number + 2).unwrap_or(u32::MAX))
    }

    /// The place of the box there whose contents it is.
    pub fn scroll_box(self) -> Option<usize> {
        (self.0 as usize).checked_sub(2)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A box that a person scrolls on its own.
#[derive(Clone, Debug)]
pub struct ScrollBox {
    /// In [`crate::layout::LayoutTree::boxes`].
    pub index: usize,
    pub source: Source,
    /// The plane it is in itself. Those of boxes around it come before its own.
    pub plane: Plane,
    /// Whether it scrolls across and down, if there is anything to scroll to.
    pub ways: [bool; 2],
    /// Its border box.
    pub whole: Clip,
    /// Its padding box, which has the bars in it, and what cuts the box itself.
    pub outer: Clip,
    pub cut: Option<Clip>,
    pub bars: Bars,
    pub furthest: [f32; 2],
}

impl ScrollBox {
    /// Its padding box in whole screen pixels.
    pub fn outer_pixels(&self) -> Edges {
        Edges::of(self.outer, self.bars.scale())
    }

    /// The part of that where its contents show, which its bars leave.
    fn room(&self) -> Edges {
        let outer = self.outer_pixels();
        let [width, height] = self.bars.pixels().map(|side| side as f32);
        Edges {
            right: outer.right.min(outer.left + width),
            bottom: outer.bottom.min(outer.top + height),
            ..outer
        }
    }

    /// How much of its padding box its bars take on the right and at the bottom, in CSS pixels.
    #[cfg(feature = "layout-tests")]
    pub fn right_and_bottom_bar(&self) -> [f32; 2] {
        let (outer, room) = (self.outer_pixels(), self.room());
        let scale = self.bars.scale();
        [
            (outer.right - room.right) / scale,
            (outer.bottom - room.bottom) / scale,
        ]
    }

    /// How far it is scrolled when it should be scrolled `to` a place.
    pub fn clamp(&self, to: [f32; 2]) -> [f32; 2] {
        [ACROSS, DOWN].map(|way| to[way].clamp(0.0, self.furthest[way]))
    }

    pub fn scrolled(&self, to: [f32; 2]) -> [Scrolled; 2] {
        [ACROSS, DOWN].map(|way| Scrolled {
            to: to[way],
            furthest: self.furthest[way],
        })
    }
}

/// Where a plane is in the page area, in whole screen pixels.
#[derive(Clone, Copy, Debug, Default)]
pub struct Moved {
    /// How far it is scrolled to the right and down, with all that is around it.
    pub by: [f32; 2],
    /// The part of the page area where it shows, if that is not all of it.
    pub cut: Option<Edges>,
}

/// What cuts the contents of each plane while nothing is scrolled, in CSS pixels on the page.
#[cfg(feature = "layout-tests")]
pub struct Unscrolled<'a> {
    boxes: &'a [ScrollBox],
    cuts: Vec<Option<Clip>>,
}

#[cfg(feature = "layout-tests")]
impl<'a> Unscrolled<'a> {
    pub fn new(boxes: &'a [ScrollBox], scale: f32) -> Unscrolled<'a> {
        let scrolls = vec![[0.0; 2]; boxes.len()];
        let positions = Positions::new([0.0; 2], (boxes, &scrolls), scale, None);
        let cuts = positions.planes.iter().map(|plane| {
            plane.cut.map(|cut| Clip {
                left: cut.left / scale,
                top: cut.top / scale,
                right: cut.right / scale,
                bottom: cut.bottom / scale,
            })
        });
        Unscrolled {
            boxes,
            cuts: cuts.collect(),
        }
    }

    /// What cuts something on a plane that `clip` cuts there.
    pub fn cut(&self, plane: Plane, clip: Option<Clip>) -> Option<Clip> {
        let cut = self.cuts.get(plane.index()).copied().flatten();
        cut.map_or(clip, |cut| Some(cut.within(clip)))
    }

    /// The part of an area on a plane that shows once a person has scrolled every box around
    /// it as far toward it as each goes. `clip` cuts it on its own plane.
    pub fn shown_by_scrolling(&self, plane: Plane, clip: Option<Clip>, area: Clip) -> Clip {
        let mut area = area.within(clip);
        let mut next = plane.scroll_box();
        while let Some(shown) = next.and_then(|number| self.boxes.get(number)) {
            let (room, scale) = (shown.room(), shown.bars.scale());
            let way = |way: usize, (from, to): (f32, f32), (start, end): (f32, f32)| {
                let furthest = if shown.ways[way] {
                    shown.furthest[way]
                } else {
                    0.0
                };
                // To its start, if there is not room for all of it.
                let by = (to - end / scale).min(from - start / scale);
                by.clamp(0.0, furthest.max(0.0))
            };
            let x = way(ACROSS, (area.left, area.right), (room.left, room.right));
            let y = way(DOWN, (area.top, area.bottom), (room.top, room.bottom));
            let there = Clip {
                left: room.left / scale,
                top: room.top / scale,
                right: room.right / scale,
                bottom: room.bottom / scale,
            };
            area = Clip {
                left: area.left - x,
                top: area.top - y,
                right: area.right - x,
                bottom: area.bottom - y,
            }
            .within(Some(there.within(shown.cut)));
            next = shown.plane.scroll_box();
        }
        area
    }
}

/// Where everything is once the page and its boxes are scrolled.
pub struct Positions<'a> {
    boxes: &'a [ScrollBox],
    /// How far each of them is scrolled, in CSS pixels.
    scrolls: &'a [[f32; 2]],
    planes: Vec<Moved>,
    /// Screen pixels in a CSS pixel.
    scale: f32,
    /// What the main button holds of the bars of one of them.
    hold: Option<(usize, Hold)>,
}

impl<'a> Positions<'a> {
    /// `page` is how far the page is scrolled in whole screen pixels.
    pub fn new(
        page: [f32; 2],
        (boxes, scrolls): (&'a [ScrollBox], &'a [[f32; 2]]),
        scale: f32,
        hold: Option<(usize, Hold)>,
    ) -> Positions<'a> {
        let mut planes = Vec::with_capacity(boxes.len() + 2);
        planes.push(Moved {
            by: page,
            cut: None,
        });
        planes.push(Moved::default());
        for (shown, scroll) in boxes.iter().zip(scrolls) {
            let around: Moved = planes.get(shown.plane.index()).copied().unwrap_or_default();
            let mut cut = shown.room();
            if let Some(clip) = shown.cut {
                cut = cut.within(Edges::of(clip, scale));
            }
            let mut cut = cut.moved(around.by);
            if let Some(outer) = around.cut {
                cut = cut.within(outer);
            }
            planes.push(Moved {
                by: [ACROSS, DOWN].map(|way| around.by[way] + (scroll[way] * scale).round()),
                cut: Some(cut),
            });
        }
        Positions {
            boxes,
            scrolls,
            planes,
            scale,
            hold,
        }
    }

    pub fn of(&self, plane: Plane) -> Moved {
        self.planes.get(plane.index()).copied().unwrap_or_default()
    }

    /// The point of a plane that is at a point of the page area, in CSS pixels.
    pub fn on(&self, plane: Plane, (x, y): (f32, f32)) -> (f32, f32) {
        let [right, down] = self.of(plane).by;
        (x + right / self.scale, y + down / self.scale)
    }

    /// The point in the contents of a box that is at a point of the box, in CSS pixels.
    pub fn inside(&self, number: usize, (x, y): (f32, f32)) -> (f32, f32) {
        let own = self.of(Plane::inside(number)).by;
        let around = self.boxes.get(number).map(|shown| self.of(shown.plane).by);
        let [right, down] = around.unwrap_or(own);
        (
            x + (own[ACROSS] - right) / self.scale,
            y + (own[DOWN] - down) / self.scale,
        )
    }

    /// Whether a plane shows at a point of the page area, in CSS pixels.
    pub fn shows(&self, plane: Plane, (x, y): (f32, f32)) -> bool {
        let (x, y) = (x * self.scale, y * self.scale);
        let cut = self.of(plane).cut;
        cut.is_none_or(|cut| cut.contains(x, y))
    }

    /// The part of the page area where the contents of a box are, also if something around
    /// it cuts that, in screen pixels.
    pub fn room_of(&self, number: usize) -> Option<Edges> {
        let shown = self.boxes.get(number)?;
        Some(shown.room().moved(self.of(shown.plane).by))
    }

    /// Whether a point of the page area, in CSS pixels, is on any of these boxes, even if
    /// something else is in front of it.
    pub fn is_on_box(&self, at: (f32, f32)) -> bool {
        self.boxes.iter().any(|shown| {
            let [right, down] = self.of(shown.plane).by.map(|by| by / self.scale);
            shown.whole.contains(at.0 + right, at.1 + down) && self.shows(shown.plane, at)
        })
    }

    /// Whether a point of the page area, in CSS pixels, is on a bar of a box or where they
    /// meet, and not in what they leave of it.
    pub fn is_on_bar(&self, number: usize, at: (f32, f32)) -> bool {
        self.boxes.get(number).is_some_and(|shown| {
            let [right, down] = self.of(shown.plane).by;
            let (x, y) = (at.0 * self.scale + right, at.1 * self.scale + down);
            let (outer, room) = (shown.outer_pixels(), shown.room());
            outer.contains(x, y) && (x >= room.right || y >= room.bottom)
        })
    }

    /// What there is to draw of the bars of a box, in the plane that the box is in.
    pub fn bars(&self, number: usize) -> impl Iterator<Item = BarPart> {
        let shown = self.boxes.get(number).zip(self.scrolls.get(number));
        let hold = self.hold.filter(|(held, _)| *held == number);
        let parts = shown.map(|(shown, &scroll)| {
            let outer = shown.outer_pixels();
            let parts = shown
                .bars
                .parts(shown.scrolled(scroll), hold.map(|(_, hold)| hold));
            parts.into_iter().map(move |part| BarPart {
                area: part.area.moved([-outer.left, -outer.top]),
                ..part
            })
        });
        parts.into_iter().flatten()
    }

    /// The boxes that scroll what is in a plane, the innermost first.
    pub fn around(&self, plane: Plane) -> impl Iterator<Item = usize> + use<'a> {
        let boxes = self.boxes;
        let next = move |&number: &usize| boxes.get(number)?.plane.scroll_box();
        std::iter::successors(plane.scroll_box(), next)
    }
}
