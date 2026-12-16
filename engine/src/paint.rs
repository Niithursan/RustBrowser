//! The order things are painted in (CSS 2 appendix E), where each is on the
//! page, and what cuts it. Drawing and lookups share it.
//!
//! The walk uses a list of work, never recursion, because the page decides how
//! deep its tree is.

use crate::layout::{BlockBox, LayoutTree, PlacedPicture};
use crate::lines::{InlineBox, Piece, TextPiece};
use crate::style::{BOTTOM, LEFT, RIGHT, TOP};

/// A rectangle that cuts what is painted, in CSS pixels on the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Clip {
    fn within(self, outer: Option<Clip>) -> Clip {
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

/// Where a box is, and what cuts it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    /// On the page, or in the page area when it is `fixed`.
    pub left: f32,
    pub top: f32,
    /// What cuts the box itself, and what cuts its contents.
    pub clip: Option<Clip>,
    pub inner_clip: Option<Clip>,
    /// It stays where it is when the page scrolls.
    pub fixed: bool,
}

/// Something to paint, and where its top-left corner is.
#[derive(Debug)]
pub struct Painted<'a> {
    pub part: Part<'a>,
    pub left: f32,
    pub top: f32,
    pub clip: Option<Clip>,
    /// Its position is in the page area: it does not scroll.
    pub fixed: bool,
}

#[derive(Debug)]
pub enum Part<'a> {
    Block(&'a BlockBox),
    Inline(&'a InlineBox),
    /// From the left edge of its piece and the top of its line.
    Text(&'a TextPiece),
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
}

enum Work {
    Layer(usize),
    /// A float or an inline block: painted whole, but for the layers in it.
    Box(usize),
    /// What is in a box whose background is painted.
    Inside(usize),
    /// What is in an inline layer.
    Held(usize),
    Piece(PieceAt),
    Picture(usize),
    FadeEnd,
}

impl LayoutTree {
    /// Where every box is. A box comes after the one it is placed in.
    pub fn places(&self) -> Vec<Place> {
        let mut places: Vec<Place> = Vec::with_capacity(self.boxes.len());
        for block in &self.boxes {
            let around = places.get(block.parent).copied().unwrap_or_default();
            let (left, top) = (around.left + block.x, around.top + block.y);
            let clip = around.inner_clip;
            let edge = |side: usize| block.border[side].width;
            let inner_clip = if block.clips {
                let padding_box = Clip {
                    left: left + edge(LEFT),
                    top: top + edge(TOP),
                    right: left + block.width - edge(RIGHT),
                    bottom: top + block.height - edge(BOTTOM),
                };
                Some(padding_box.within(clip))
            } else {
                clip
            };
            places.push(Place {
                left,
                top,
                clip,
                inner_clip,
                fixed: around.fixed || block.fixed,
            });
        }
        places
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

    /// What is in a box, in the order of the page, each with the layer of the
    /// inline element it is in, if that paints on its own. What is a layer
    /// itself is left out.
    fn contents(&self, index: usize) -> Vec<(Found, Option<usize>)> {
        let Some(block) = self.boxes.get(index) else {
            return Vec::new();
        };
        let mut contents = Vec::new();
        if block.picture.is_some() {
            contents.push((Found::Picture(index), None));
        }
        let mut lines = block.lines.iter().enumerate().peekable();
        for at in 0..=block.children.len() {
            while let Some((line, on)) = lines.next_if(|(_, line)| line.after <= at) {
                let pieces = on.pieces.iter().enumerate();
                contents
                    .extend(pieces.map(|(at, piece)| {
                        (Found::Piece((index, line, at)), self.layer_of(piece))
                    }));
            }
            if let Some(&child) = block.children.get(at)
                && let Some(inner) = self.boxes.get(child)
                && inner.layer.is_none()
            {
                contents.push((Found::Box(child), inner.inside));
            }
        }
        contents
    }

    /// What each inline layer holds.
    fn held(&self) -> Vec<Vec<Found>> {
        let mut held = vec![Vec::new(); self.layers.len()];
        if self.layers.len() < 2 {
            return held;
        }
        for index in 0..self.boxes.len() {
            for (found, layer) in self.contents(index) {
                if let Some(held) = layer.and_then(|at| held.get_mut(at)) {
                    held.push(found);
                }
            }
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
            // Those with the same `z-index` stay in the order of the page.
            context.sort_by_key(|&layer| self.layers[layer].z);
        }
        ordered
    }

    /// Everything that shows in the order it is painted, with the groups that
    /// are painted as one.
    pub fn painting(&self) -> Vec<Paint<'_>> {
        let places = self.places();
        let (mut held, mut ordered) = (self.held(), self.ordered());
        let mut painting = Vec::new();
        let mut work = vec![Work::Layer(0)];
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
                    let inside = match layer.root {
                        Some(root) => {
                            self.paint_box(root, &places, &mut painting);
                            let mut inside = root;
                            // The page's own box is the viewport: the root
                            // element's is behind all that is in it too.
                            if index == 0
                                && let [Found::Box(element)] = self.painted_with(root)[..]
                                && !self.boxes[element].floats
                            {
                                self.paint_box(element, &places, &mut painting);
                                inside = element;
                            }
                            Work::Inside(inside)
                        }
                        None => Work::Held(index),
                    };
                    // Only a stacking context has any.
                    let inner = std::mem::take(ordered);
                    let split = inner.partition_point(|&layer| self.layers[layer].z < 0);
                    let (under, over) = inner.split_at(split);
                    work.extend(over.iter().rev().map(|&layer| Work::Layer(layer)));
                    work.push(inside);
                    work.extend(under.iter().rev().map(|&layer| Work::Layer(layer)));
                }
                Work::Box(index) => {
                    self.paint_box(index, &places, &mut painting);
                    work.push(Work::Inside(index));
                }
                Work::Inside(index) => {
                    let inside = self.painted_with(index);
                    self.paint_inside(inside, &places, &mut painting, &mut work);
                }
                Work::Held(layer) => {
                    let inside = held.get_mut(layer).map(std::mem::take).unwrap_or_default();
                    self.paint_inside(inside, &places, &mut painting, &mut work);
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

    /// What a box holds that no layer inside it paints.
    fn painted_with(&self, index: usize) -> Vec<Found> {
        let contents = self.contents(index).into_iter();
        contents
            .filter_map(|(found, layer)| layer.is_none().then_some(found))
            .collect()
    }

    /// Paints the backgrounds and borders of the blocks, and leaves the floats
    /// and then the pictures and what is on the lines to be painted over them.
    fn paint_inside<'a>(
        &'a self,
        mut inside: Vec<Found>,
        places: &[Place],
        painting: &mut Vec<Paint<'a>>,
        work: &mut Vec<Work>,
    ) {
        let (mut floats, mut over) = (Vec::new(), Vec::new());
        // To look at next, the last one first.
        inside.reverse();
        while let Some(found) = inside.pop() {
            match found {
                Found::Piece(at) => over.push(Work::Piece(at)),
                Found::Picture(index) => over.push(Work::Picture(index)),
                Found::Box(index) if self.boxes.get(index).is_some_and(|b| b.floats) => {
                    floats.push(index);
                }
                Found::Box(index) => {
                    self.paint_box(index, places, painting);
                    inside.extend(self.painted_with(index).into_iter().rev());
                }
            }
        }
        work.extend(over.into_iter().rev());
        work.extend(floats.into_iter().rev().map(Work::Box));
    }

    fn paint_box<'a>(&'a self, index: usize, places: &[Place], painting: &mut Vec<Paint<'a>>) {
        let part = self.boxes.get(index).map(Part::Block);
        painting.extend(part.and_then(|part| self.of_box(index, part, places)));
    }

    /// Something of a box that is painted at its corner, if the box shows.
    fn of_box<'a>(&self, index: usize, part: Part<'a>, places: &[Place]) -> Option<Paint<'a>> {
        let place = places.get(index)?;
        self.boxes
            .get(index)?
            .visible
            .then_some(Paint::Item(Painted {
                part,
                left: place.left,
                top: place.top,
                clip: place.clip,
                fixed: place.fixed,
            }))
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
            Some(Piece::Text(text)) if text.visible => (Part::Text(text), x + text.x, y),
            _ => return,
        };
        painting.push(Paint::Item(Painted {
            part,
            left,
            top,
            clip: place.inner_clip,
            fixed: place.fixed,
        }));
    }
}
