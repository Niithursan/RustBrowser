//! The order things are painted in (CSS 2 appendix E), where each is on the
//! page, and what cuts it. Drawing and lookups share it.
//!
//! The walk uses a list of work, never recursion, because the page decides how
//! deep its tree is.

use std::num::NonZeroU32;

use crate::corners::Rounded;
use crate::display::Edges;
use crate::layout::{BlockBox, LayoutTree, PlacedPicture};
use crate::lines::{InlineBox, Piece, TextPiece};
use crate::planes::Plane;
use crate::style::{BOTTOM, LEFT, RIGHT, TOP};

/// A rectangle that cuts what is painted, in CSS pixels on the plane it is in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clip {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Clip {
    pub fn within(self, outer: Option<Clip>) -> Clip {
        outer.map_or(self, |outer| Clip {
            left: self.left.max(outer.left),
            top: self.top.max(outer.top),
            right: self.right.min(outer.right),
            bottom: self.bottom.min(outer.bottom),
        })
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }
}

impl From<Clip> for Edges {
    fn from(clip: Clip) -> Edges {
        Edges {
            left: clip.left,
            top: clip.top,
            right: clip.right,
            bottom: clip.bottom,
        }
    }
}

/// At most this many boxes with round corners cut the same thing, the innermost ones.
/// Those around them cut it to a rectangle.
pub const MOST_ROUND: usize = 16;

/// The number in [`LayoutTree::boxes`] of a box with round corners. It is small, because
/// everything painted has one: larger ones made listing what is drawn slower.
/// The first box is the viewport's, which has no corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundNumber(NonZeroU32);

impl RoundNumber {
    pub fn new(index: usize) -> Option<Self> {
        u32::try_from(index)
            .ok()
            .and_then(NonZeroU32::new)
            .map(Self)
    }

    pub fn index(self) -> usize {
        self.0.get() as usize
    }
}

/// Where a box is, and what cuts it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    /// On its `plane`.
    pub left: f32,
    pub top: f32,
    /// What cuts the box itself, and what cuts its contents, as far as it is on the same
    /// plane: a box that scrolls cuts its contents itself.
    pub clip: Option<Clip>,
    pub inner_clip: Option<Clip>,
    /// The innermost box with round corners that cut the box itself, and its contents.
    pub round: Option<RoundNumber>,
    pub inner_round: Option<RoundNumber>,
    /// What it scrolls with. Its contents do too, unless it scrolls them itself
    /// ([`LayoutTree::inner_plane`]).
    pub plane: Plane,
}

impl Place {
    /// Something of the box that is there, in its corner.
    fn painted<'a>(&self, index: usize, part: Part<'a>) -> Painted<'a> {
        Painted {
            part,
            left: self.left,
            top: self.top,
            clip: self.clip,
            round: self.round,
            plane: self.plane,
            holder: index,
        }
    }
}

/// Something to paint, and where its top-left corner is.
#[derive(Debug)]
pub struct Painted<'a> {
    pub part: Part<'a>,
    pub left: f32,
    pub top: f32,
    pub clip: Option<Clip>,
    /// The innermost box whose round corners cut it, for [`LayoutTree::cutting_shape`].
    pub round: Option<RoundNumber>,
    /// What it scrolls with.
    pub plane: Plane,
    /// The box it belongs to, or whose line it is on, in [`LayoutTree::boxes`].
    pub holder: usize,
}

#[derive(Debug)]
pub enum Part<'a> {
    Block(&'a BlockBox),
    /// What rows, columns and groups show behind this cell, which is a layer: it is
    /// painted with them.
    Behind(&'a BlockBox),
    /// The borders that the cells of this table share.
    Shared(&'a BlockBox),
    /// The lines between the columns of a box, from its corner.
    Rules(&'a BlockBox),
    Inline(&'a InlineBox),
    /// From the left edge of its piece and the top of its line, whose height comes with it.
    Text(&'a TextPiece, f32),
    /// What a box shows. The corner is the box's.
    Picture(&'a PlacedPicture),
}

#[derive(Debug)]
pub enum Paint<'a> {
    Item(Painted<'a>),
    /// Everything until the matching [`Paint::FadeEnd`] is painted as one
    /// picture, this opaque.
    Fade(f32),
    FadeEnd,
}

/// A piece of a line, by box, line and place.
type PieceAt = (usize, usize, usize);

/// Something in a box.
#[derive(Clone, Copy)]
enum Found {
    Box(usize),
    Piece(PieceAt),
    /// The picture that this box shows.
    Picture(usize),
    /// What is behind this cell of a table.
    Behind(usize),
    /// The borders that the cells of this table share.
    Shared(usize),
}

enum Work {
    Layer(usize),
    /// A float, a flex or grid item or an inline block: painted whole, but for the layers in it.
    Box(usize),
    /// What is in a box whose background is painted.
    Inside(usize),
    /// What is in an inline layer.
    Held(usize),
    Piece(PieceAt),
    Picture(usize),
    FadeEnd,
}

/// How far inside its edges a box cuts what is in it, by side.
fn cut_inside(block: &BlockBox) -> [f32; 4] {
    let own = block.border.map(|side| side.width);
    match &block.table {
        Some(part) if block.corners.is_some() => {
            [0, 1, 2, 3].map(|side| own[side].max(part.own_border[side]))
        }
        _ => own,
    }
}

impl LayoutTree {
    /// Where every box is. A box comes after the one it is placed in.
    pub fn places(&self) -> Vec<Place> {
        let mut places: Vec<Place> = Vec::with_capacity(self.boxes.len());
        for block in &self.boxes {
            let around = places.get(block.parent).copied().unwrap_or_default();
            let plane = if block.fixed {
                Plane::FIXED
            } else {
                self.inner_plane(block.parent, around.plane)
            };
            let (left, top) = (around.left + block.x, around.top + block.y);
            let clip = around.inner_clip;
            let edges = cut_inside(block);
            let mut inner_round = around.inner_round;
            let inner_clip = if block.clips {
                // As Chromium has it, a table with a caption is cut around both.
                let inset = block.table.as_ref().map_or([0.0; 4], |part| part.inset);
                let whole = inset.iter().any(|&inset| inset > 0.0);
                let edge = |side: usize| if whole { 0.0 } else { edges[side] };
                if block.corners.is_some() && !whole && !block.is_divided() {
                    inner_round = RoundNumber::new(places.len());
                }
                let padding_box = Clip {
                    left: left + edge(LEFT),
                    top: top + edge(TOP),
                    right: left + block.width - edge(RIGHT),
                    bottom: top + block.height - edge(BOTTOM),
                };
                // `overflow: clip` lets a box be divided: what is in it is in any of its parts.
                let padding_box = if block.is_divided() {
                    let (right, bottom) = block.extent();
                    Clip {
                        top: top + block.highest(),
                        right: left + right - edge(RIGHT),
                        bottom: top + bottom,
                        ..padding_box
                    }
                } else {
                    padding_box
                };
                let scrolls = self.scroll_box_at(places.len()).is_some();
                (!scrolls).then(|| padding_box.within(clip))
            } else {
                clip
            };
            places.push(Place {
                left,
                top,
                clip,
                inner_clip,
                round: around.inner_round,
                inner_round,
                plane,
            });
        }
        places
    }

    /// The place in [`LayoutTree::scroll_boxes`] of the box at `index`, if it scrolls.
    pub fn scroll_box_at(&self, index: usize) -> Option<usize> {
        // Hardly any box does.
        self.boxes.get(index).filter(|block| block.clips)?;
        let boxes = &self.scroll_boxes;
        boxes
            .binary_search_by_key(&index, |scrolls| scrolls.index)
            .ok()
    }

    /// The plane of what is in the box at `index`, which is on `plane` itself.
    pub fn inner_plane(&self, index: usize, plane: Plane) -> Plane {
        self.scroll_box_at(index).map_or(plane, Plane::inside)
    }

    /// The shape that the box at `index` cuts its contents to: that of its padding box.
    /// `edges` gives those of a rectangle on the page, `scale` times as large. `None` if
    /// that shape is a rectangle.
    pub fn cutting_shape(
        &self,
        index: usize,
        place: &Place,
        edges: impl Fn(Clip) -> Edges,
        scale: f32,
    ) -> Option<Rounded> {
        let block = self.boxes.get(index)?;
        let outer = edges(Clip {
            left: place.left,
            top: place.top,
            right: place.left + block.width,
            bottom: place.top + block.height,
        });
        let border = cut_inside(block).map(|width| width * scale);
        let inner = block.rounded(outer, scale)?.inset(border);
        inner.is_round().then_some(inner)
    }

    /// Everything that shows, in the order it is painted.
    pub fn painted(&self) -> Vec<Painted<'_>> {
        let items = self.painting().into_iter().filter_map(|paint| match paint {
            Paint::Item(item) => Some(item),
            Paint::Fade(_) | Paint::FadeEnd => None,
        });
        items.collect()
    }

    /// The layer a piece is painted with; `None` for its block container's.
    fn layer_of(&self, piece: &Piece) -> Option<usize> {
        match piece {
            Piece::Inline(shape) => shape.layer,
            Piece::Text(text) => text.layer,
            Piece::Block { index, .. } => self.boxes.get(*index)?.inside,
        }
    }

    /// Gives `find` what is in a box, in the order of the page, each with the
    /// layer of the inline element it is in, if that paints on its own. What is a
    /// layer itself is left out, but for what is behind a cell.
    fn contents(&self, index: usize, mut find: impl FnMut(Found, Option<usize>)) {
        let Some(block) = self.boxes.get(index) else {
            return;
        };
        if block.picture.is_some() {
            find(Found::Picture(index), None);
        }
        let mut lines = block.lines.iter().enumerate().peekable();
        for at in 0..=block.children.len() {
            while let Some((line, on)) = lines.next_if(|(_, line)| line.after <= at) {
                for (at, piece) in on.pieces.iter().enumerate() {
                    find(Found::Piece((index, line, at)), self.layer_of(piece));
                }
            }
            if let Some(&child) = block.children.get(at)
                && let Some(inner) = self.boxes.get(child)
            {
                if inner.layer.is_none() {
                    find(Found::Box(child), inner.inside);
                } else if inner.table.as_ref().is_some_and(|t| !t.behind.is_empty()) {
                    find(Found::Behind(child), inner.inside);
                }
            }
        }
    }

    /// What each inline layer holds.
    fn held(&self) -> Vec<Vec<Found>> {
        let mut held = vec![Vec::new(); self.layers.len()];
        if self.layers.len() < 2 {
            return held;
        }
        for index in 0..self.boxes.len() {
            self.contents(index, |found, layer| {
                if let Some(held) = layer.and_then(|at| held.get_mut(at)) {
                    held.push(found);
                }
            });
        }
        held
    }

    /// The layers each stacking context orders, lowest first.
    fn ordered(&self) -> Vec<Vec<usize>> {
        let mut ordered: Vec<Vec<usize>> = vec![Vec::new(); self.layers.len()];
        for (index, layer) in self.layers.iter().enumerate().skip(1) {
            if let Some(context) = ordered.get_mut(layer.context) {
                context.push(index);
            }
        }
        for context in &mut ordered {
            // Those with the same `z-index` are in the order of the page, as far as
            // `order` left it.
            context.sort_by_key(|&layer| (self.layers[layer].z, self.layers[layer].rank));
        }
        ordered
    }

    /// Everything that shows in the order it is painted, with the groups that
    /// are painted as one.
    pub fn painting(&self) -> Vec<Paint<'_>> {
        let places = self.places();
        let (mut held, mut ordered) = (self.held(), self.ordered());
        // Room for a box and a text in each, as growing means copying.
        let mut painting = Vec::with_capacity(2 * self.boxes.len());
        let mut work = vec![Work::Layer(0)];
        // Used again for each box, as a page has many small ones.
        let (mut inside, mut floats) = (Vec::new(), Vec::new());
        while let Some(next) = work.pop() {
            match next {
                Work::FadeEnd => painting.push(Paint::FadeEnd),
                Work::Layer(index) => {
                    let (Some(layer), Some(ordered)) =
                        (self.layers.get(index), ordered.get_mut(index))
                    else {
                        continue;
                    };
                    if layer.opacity < 1.0 {
                        painting.push(Paint::Fade(layer.opacity));
                        work.push(Work::FadeEnd);
                    }
                    let own = match layer.root {
                        Some(root) => {
                            self.paint_box(root, &places, &mut painting);
                            let mut around = root;
                            // The page's own box is the viewport: the root
                            // element's is behind all that is in it too.
                            if index == 0 {
                                self.painted_with(root, &mut inside);
                                if let [Found::Box(element)] = inside[..]
                                    && !self.boxes[element].floats
                                {
                                    self.paint_box(element, &places, &mut painting);
                                    around = element;
                                }
                                inside.clear();
                            }
                            Work::Inside(around)
                        }
                        None => Work::Held(index),
                    };
                    // Only a stacking context has any.
                    let inner = std::mem::take(ordered);
                    let split = inner.partition_point(|&layer| self.layers[layer].z < 0);
                    let (under, over) = inner.split_at(split);
                    work.extend(over.iter().rev().map(|&layer| Work::Layer(layer)));
                    work.push(own);
                    work.extend(under.iter().rev().map(|&layer| Work::Layer(layer)));
                }
                Work::Box(index) => {
                    self.paint_box(index, &places, &mut painting);
                    work.push(Work::Inside(index));
                }
                Work::Inside(index) => {
                    self.shared_borders(index, &mut inside);
                    self.painted_with(index, &mut inside);
                    self.paint_inside(
                        (&mut inside, &mut floats),
                        &places,
                        &mut painting,
                        &mut work,
                    );
                }
                Work::Held(layer) => {
                    let mut held = held.get_mut(layer).map(std::mem::take).unwrap_or_default();
                    // To look at next, the last one first.
                    held.reverse();
                    self.paint_inside((&mut held, &mut floats), &places, &mut painting, &mut work);
                }
                Work::Piece(at) => self.paint_piece(at, &places, &mut painting, &mut work),
                Work::Picture(index) => {
                    let picture = self.boxes.get(index).and_then(|b| b.picture.as_ref());
                    let part = picture.map(Part::Picture);
                    painting.extend(part.and_then(|part| self.of_box(index, part, &places)));
                }
            }
        }
        painting
    }

    /// Adds the borders that the cells of a table share, which are over the backgrounds in
    /// it.
    fn shared_borders(&self, index: usize, inside: &mut Vec<Found>) {
        let table = self.boxes.get(index).and_then(|b| b.table.as_ref());
        if table.is_some_and(|table| !table.borders.is_empty()) {
            inside.push(Found::Shared(index));
        }
    }

    /// Adds what a box holds that no layer inside it paints, the first one last.
    fn painted_with(&self, index: usize, inside: &mut Vec<Found>) {
        let from = inside.len();
        self.contents(index, |found, layer| {
            if layer.is_none() {
                inside.push(found);
            }
        });
        inside[from..].reverse();
    }

    /// Paints the backgrounds and borders of the blocks `inside`, the last one
    /// first, and leaves the floats and then the pictures and what is on the lines
    /// to be painted over them. Both lists are empty in the end.
    fn paint_inside<'a>(
        &'a self,
        (inside, floats): (&mut Vec<Found>, &mut Vec<Work>),
        places: &[Place],
        painting: &mut Vec<Paint<'a>>,
        work: &mut Vec<Work>,
    ) {
        let from = work.len();
        while let Some(found) = inside.pop() {
            match found {
                Found::Piece(at) => work.push(Work::Piece(at)),
                Found::Picture(index) => work.push(Work::Picture(index)),
                Found::Behind(index) => {
                    let part = self.boxes.get(index).map(Part::Behind);
                    painting.extend(part.and_then(|part| self.of_box(index, part, places)));
                }
                Found::Shared(index) => {
                    let part = self.boxes.get(index).map(Part::Shared);
                    let paint = part.and_then(|part| self.of_box(index, part, places));
                    let place = places.get(index);
                    // As in Edge, a table cuts them like its contents, but only if it has
                    // round corners.
                    let cut = place
                        .filter(|place| place.inner_round.map(RoundNumber::index) == Some(index));
                    painting.extend(paint.map(|paint| match (paint, cut) {
                        // A table never scrolls.
                        (Paint::Item(item), Some(place)) => Paint::Item(Painted {
                            clip: place.inner_clip,
                            round: place.inner_round,
                            ..item
                        }),
                        (paint, _) => paint,
                    }));
                }
                Found::Box(index) if self.boxes.get(index).is_some_and(|b| b.floats) => {
                    floats.push(Work::Box(index));
                }
                // A flex or grid item paints as an inline block does.
                Found::Box(index) if self.boxes.get(index).is_some_and(|b| b.item) => {
                    work.push(Work::Box(index));
                }
                Found::Box(index) => {
                    self.paint_box(index, places, painting);
                    self.shared_borders(index, inside);
                    self.painted_with(index, inside);
                }
            }
        }
        work[from..].reverse();
        work.extend(floats.drain(..).rev());
    }

    fn paint_box<'a>(&'a self, index: usize, places: &[Place], painting: &mut Vec<Paint<'a>>) {
        let (Some(block), Some(place)) = (self.boxes.get(index), places.get(index)) else {
            return;
        };
        if !block.visible {
            return;
        }
        let painted = |part: Part<'a>| place.painted(index, part);
        if block.is_divided() {
            // All of it is painted in each column, cut to the part that is there.
            painting.extend(block.parts().map(|slice| {
                let whole = painted(Part::Block(block));
                let (left, top) = (whole.left + slice.x, whole.top + slice.y);
                let part = Clip {
                    left: f32::NEG_INFINITY,
                    top: top + slice.from,
                    right: f32::INFINITY,
                    bottom: top + slice.to,
                };
                Paint::Item(Painted {
                    left,
                    top,
                    clip: Some(part.within(whole.clip)),
                    ..whole
                })
            }));
        } else {
            painting.push(Paint::Item(painted(Part::Block(block))));
        }
        if block.rules().is_some() {
            // They scroll with what is in the box, and are cut like that.
            painting.push(Paint::Item(Painted {
                clip: place.inner_clip,
                round: place.inner_round,
                plane: self.inner_plane(index, place.plane),
                ..painted(Part::Rules(block))
            }));
        }
    }

    /// Something of a box that is painted at its corner, if the box shows.
    fn of_box<'a>(&self, index: usize, part: Part<'a>, places: &[Place]) -> Option<Paint<'a>> {
        let place = places.get(index)?;
        self.boxes
            .get(index)?
            .visible
            .then(|| Paint::Item(place.painted(index, part)))
    }

    fn paint_piece<'a>(
        &'a self,
        (index, line, at): PieceAt,
        places: &[Place],
        painting: &mut Vec<Paint<'a>>,
        work: &mut Vec<Work>,
    ) {
        let (Some(block), Some(place)) = (self.boxes.get(index), places.get(index)) else {
            return;
        };
        let Some(line) = block.lines.get(line) else {
            return;
        };
        let (x, y) = (place.left + line.x, place.top + line.y);
        let (part, left, top) = match line.pieces.get(at) {
            Some(Piece::Block { index, .. }) => {
                // One that is a layer is painted in its turn.
                if self.boxes.get(*index).is_some_and(|b| b.layer.is_none()) {
                    work.push(Work::Box(*index));
                }
                return;
            }
            Some(Piece::Inline(shape)) if shape.visible => {
                (Part::Inline(shape), x + shape.x, y + shape.y)
            }
            Some(Piece::Text(text)) if text.visible => {
                (Part::Text(text, line.height), x + text.x, y)
            }
            _ => return,
        };
        painting.push(Paint::Item(Painted {
            part,
            left,
            top,
            clip: place.inner_clip,
            round: place.inner_round,
            plane: self.inner_plane(index, place.plane),
            holder: index,
        }));
    }
}
