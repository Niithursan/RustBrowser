//! The scrollbars of the page area and of the boxes that scroll on their own: where they
//! are, how much room they leave, and how they look. They have one plain style, which pages
//! cannot change.

use crate::display::Edges;
use crate::layout::Area;
use crate::{Picture, Viewport};
use std::ops::Range;
use std::time::{Duration, Instant};

/// The two directions a page scrolls in, as places in a pair.
pub const ACROSS: usize = 0;
pub const DOWN: usize = 1;

const TRACK: [u8; 3] = [0xf0; 3];
/// At least three times as dark or light as the track and a white page beside it.
const THUMB: [u8; 3] = [0x80; 3];
/// While it is dragged.
const HELD: [u8; 3] = [0x60; 3];
/// How many times as long as it is wide the thumb is at least, to be easy to hit.
const SHORTEST: u32 = 2;
/// The part of the bar's width that is left free on each side of the thumb.
const MARGIN: u32 = 5;

/// How long the button is held beside the thumb until the page goes on, and how long until
/// each time after that.
pub const FIRST_WAIT: Duration = Duration::from_millis(250);
pub const NEXT_WAIT: Duration = Duration::from_millis(50);

/// What the main button holds after it went down on a scrollbar. Places are along the bar
/// in this direction, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    /// The thumb, this far from its start, with the pointer `at` a place.
    Thumb {
        way: usize,
        from_start: f32,
        at: f32,
    },
    /// The bar beside it: the page goes on a screen at a time until the thumb is `at` the
    /// pointer.
    Beside {
        way: usize,
        back: bool,
        at: f32,
        next: Instant,
    },
    /// A bar that does not scroll, or where the two meet.
    Nothing,
}

/// Which scrollbars a page has in its area, or a box in its own.
#[derive(Clone, Copy, Debug)]
pub struct Bars {
    viewport: Viewport,
    /// The one at the bottom, which scrolls across, and the one at the right.
    pub shown: [bool; 2],
}

/// How far a page is scrolled in one direction and how far it can be, in CSS pixels.
#[derive(Clone, Copy, Debug)]
pub struct Scrolled {
    pub to: f32,
    pub furthest: f32,
}

impl Bars {
    pub fn new(viewport: Viewport, shown: [bool; 2]) -> Bars {
        Bars { viewport, shown }
    }

    /// The width and height that the bars leave for the page, in screen pixels: at least
    /// one, even if a bar is wider than the area.
    pub fn pixels(&self) -> [u32; 2] {
        let Viewport { width, height, .. } = self.viewport;
        // A bar takes its width from the other direction.
        let beside = |side: u32, bar: bool| match bar {
            true => side.saturating_sub(self.viewport.scrollbar).max(1),
            false => side,
        };
        [
            beside(width, self.shown[DOWN]),
            beside(height, self.shown[ACROSS]),
        ]
    }

    /// The same in CSS pixels.
    pub fn room(&self) -> Area {
        let scale = self.viewport.scale;
        let [width, height] = self.pixels().map(|side| side as f32 / scale);
        Area {
            width,
            height,
            scale,
        }
    }

    /// How far a page or a box scrolls whose contents reach this far. What reaches out of its area by
    /// less than half a screen pixel is no reason to.
    pub fn furthest(&self, reach: [f32; 2]) -> [f32; 2] {
        let (area, pixels) = (self.room(), self.pixels());
        let of = |reach: f32, side: f32, pixels: u32| {
            let sticks_out = (reach * area.scale).round() > pixels as f32;
            if sticks_out { reach - side } else { 0.0 }
        };
        [
            of(reach[ACROSS], area.width, pixels[ACROSS]),
            of(reach[DOWN], area.height, pixels[DOWN]),
        ]
    }

    /// The bars that a page or a box needs whose contents reach this far beside these. Once there, a
    /// bar stays, but for the vertical one if it was only `tried`.
    pub fn needed(&self, reach: [f32; 2], tried: bool) -> [bool; 2] {
        if self.viewport.scrollbar == 0 {
            return self.shown;
        }
        let sticks_out = self.furthest(reach).map(|furthest| furthest > 0.0);
        if tried && !sticks_out[DOWN] {
            return [self.shown[ACROSS], false];
        }
        [ACROSS, DOWN].map(|way| self.shown[way] || sticks_out[way])
    }

    /// Where the thumb of the bar in this direction is along it, in screen pixels: none if
    /// the page does not scroll that way, or if there is no room to move it.
    pub fn thumb(&self, way: usize, scrolled: Scrolled) -> Option<Range<f32>> {
        let Scrolled { to, furthest } = scrolled;
        if !self.shown[way] || furthest <= 0.0 {
            return None;
        }
        let track = self.pixels()[way] as f32;
        let seen = track / self.viewport.scale;
        let shortest = (SHORTEST * self.viewport.scrollbar) as f32;
        let length = (track * seen / (seen + furthest)).max(shortest).round();
        if length >= track {
            return None;
        }
        let start = (track - length) * (to / furthest);
        Some(start..start + length)
    }

    /// What the main button holds that goes down at this screen pixel of the area; `None`
    /// if that is on the page and not on a bar.
    pub fn hold(&self, at: [f32; 2], scrolled: [Scrolled; 2]) -> Option<Hold> {
        let pixels = self.pixels().map(|side| side as f32);
        // Each bar is beyond the page in the other direction than it scrolls in.
        let beyond = [(ACROSS, DOWN), (DOWN, ACROSS)]
            .map(|(way, bar)| self.shown[bar] && at[way] >= pixels[way]);
        let way = match beyond {
            [false, false] => return None,
            [true, true] => return Some(Hold::Nothing),
            // Right of the page is the bar that scrolls down.
            [true, false] => DOWN,
            [false, true] => ACROSS,
        };
        let Some(thumb) = self.thumb(way, scrolled[way]) else {
            return Some(Hold::Nothing);
        };
        let at = at[way];
        // As it is drawn.
        let is_on_thumb = (thumb.start.round()..thumb.end.round()).contains(&at);
        Some(if is_on_thumb {
            Hold::Thumb {
                way,
                from_start: at - thumb.start,
                at,
            }
        } else {
            Hold::Beside {
                way,
                back: at < thumb.start,
                at,
                next: Instant::now(),
            }
        })
    }

    /// How far the page is scrolled when the thumb starts at this place along its bar.
    pub fn scroll_for(&self, way: usize, start: f32, scrolled: Scrolled) -> Option<f32> {
        let thumb = self.thumb(way, scrolled)?;
        let free = self.pixels()[way] as f32 - (thumb.end - thumb.start);
        Some(start.clamp(0.0, free) * scrolled.furthest / free)
    }

    /// Screen pixels in a CSS pixel.
    pub fn scale(&self) -> f32 {
        self.viewport.scale
    }

    /// Everything there is to draw of the bars, each over the one before, in whole screen
    /// pixels from the corner of the area.
    pub fn parts(&self, scrolled: [Scrolled; 2], hold: Option<Hold>) -> Vec<BarPart> {
        let [width, height] = self.pixels().map(|side| side as f32);
        let whole = [self.viewport.width as f32, self.viewport.height as f32];
        let mut parts = Vec::new();
        let mut add = |[across, down]: [Range<f32>; 2], color: [u8; 3]| {
            let area = Edges {
                left: across.start,
                top: down.start,
                right: across.end,
                bottom: down.end,
            };
            if area.left < area.right && area.top < area.bottom {
                parts.push(BarPart { area, color });
            }
        };
        if self.shown[DOWN] {
            add([width..whole[0], 0.0..whole[1]], TRACK);
        }
        if self.shown[ACROSS] {
            add([0.0..whole[0], height..whole[1]], TRACK);
        }
        let margin = (self.viewport.scrollbar / MARGIN) as f32;
        let inside = |from: f32, to: f32| from + margin..to - margin;
        for way in [ACROSS, DOWN] {
            let Some(thumb) = self.thumb(way, scrolled[way]) else {
                continue;
            };
            let along = thumb.start.round()..thumb.end.round();
            let area = match way {
                ACROSS => [along, inside(height, whole[1])],
                _ => [inside(width, whole[0]), along],
            };
            let is_held = matches!(hold, Some(Hold::Thumb { way: held, .. }) if held == way);
            add(area, if is_held { HELD } else { THUMB });
        }
        parts
    }

    /// Draws the page's bars over what the picture shows there.
    pub fn draw(&self, scrolled: [Scrolled; 2], hold: Option<Hold>, picture: &mut Picture) {
        for BarPart { area, color } in self.parts(scrolled, hold) {
            let columns = area.left as u32..area.right as u32;
            fill(
                picture,
                [columns, area.top as u32..area.bottom as u32],
                color,
            );
        }
    }
}

/// A rectangle of a scrollbar, on whole screen pixels.
#[derive(Clone, Copy, Debug)]
pub struct BarPart {
    pub area: Edges,
    pub color: [u8; 3],
}

/// Fills the pixels in these columns and rows, as far as the picture has them.
fn fill(picture: &mut Picture, [columns, rows]: [Range<u32>; 2], [r, g, b]: [u8; 3]) {
    let width = picture.width as usize;
    let (pixels, _) = picture.pixels.as_chunks_mut::<4>();
    let lines = pixels.chunks_exact_mut(width.max(1));
    for line in lines.take(rows.end as usize).skip(rows.start as usize) {
        if let Some(line) = line.get_mut(columns.start as usize..columns.end as usize) {
            line.fill([r, g, b, 255]);
        }
    }
}
