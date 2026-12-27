//! The drawing list: simple steps in page positions, in screen pixels, that the
//! rasteriser turns into pixels. The scroll position is kept apart from it.
//!
//! Steps follow the painting order of CSS 2 appendix E, which
//! [`LayoutTree::painting`] gives.
//! Box edges are snapped to whole screen pixels here, so that backgrounds,
//! borders and pictures are sharp; border widths already are whole screen pixels.

use crate::controls::Mark;
use crate::corners::Rounded;
use crate::css::selector::PseudoElement;
use crate::dom::NodeId;
use crate::font::Face;
use crate::image::decoded::{self, Use};
use crate::image::{ImageId, Images, Side};
use crate::layout::{BlockBox, Canvas, LayoutTree};
use crate::lines::{Bullet, TextPiece};
use crate::paint::{Clip, Paint, Painted, Part, Place, RoundNumber};
use crate::planes::{Plane, ScrollBox};
use crate::selection;
use crate::style::{
    BOTTOM, BackgroundImage, Border, BorderStyle, BulletShape, CONTROL_LINE, Color, LEFT, RIGHT,
    Repeat, Size, TOP,
};
use crate::text::Glyph;
use round::{Round, RoundBox};
use skrifa::GlyphId;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

pub mod round;

#[derive(Debug)]
pub enum Step {
    /// Fill the whole picture, before anything else, with an opaque colour.
    Canvas(Color),
    /// Fill a rectangle whose edges are on whole pixels.
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Color,
    },
    /// Fill a polygon, smoothing its edges.
    Polygon {
        points: Vec<(f32, f32)>,
        color: Color,
    },
    /// Fill each dash or dot of a border side, one after the other.
    Pattern(Box<Pattern>),
    /// Fill a box with round corners, or its border.
    Round(Box<Round>),
    /// Draw letters from one node.
    #[cfg_attr(not(test), expect(dead_code, reason = "only tests read the range"))]
    Glyphs {
        node: NodeId,
        /// Set for text a pseudo-element generates; `range` is then in it.
        pseudo: Option<PseudoElement>,
        /// The bytes of the node's text these letters show.
        range: Range<usize>,
        face: Face,
        /// Font size in screen pixels.
        size: f32,
        color: Color,
        baseline: f32,
        glyphs: Glyphs,
    },
    /// Draw a picture.
    Picture {
        image: ImageId,
        /// Where it may show, on whole pixels.
        area: Edges,
        /// The whole pixels that one tile of it covers.
        tile: Edges,
        /// The ways it goes on past that tile.
        repeat: Repeat,
        /// The tile's place is in the page area, whatever scrolls.
        pinned: bool,
    },
    /// Draw the scrollbars of the box at this place in
    /// [`crate::layout::LayoutTree::scroll_boxes`], in its padding box.
    Bars {
        number: usize,
        area: Edges,
    },
    /// What holds for the steps after it, until the next one.
    Window(Window),
    /// Draw the steps until the matching [`Step::FadeEnd`] as one picture, and
    /// that only this opaque. `bounds` is around all they draw: what scrolls
    /// with the page, and what does not.
    Fade {
        opacity: f32,
        bounds: [Option<Edges>; 2],
    },
    FadeEnd,
}

/// Letters, which the layout shares. Where they go is worked out when they are
/// drawn, as most of a long page is not on the screen.
#[derive(Debug)]
pub struct Glyphs {
    /// In CSS pixels from `left`, `y` pointing up from the baseline.
    shapes: Arc<Vec<Glyph>>,
    /// [`TextPiece::letters`], and where the last one ends.
    letters: Arc<Vec<(usize, f32)>>,
    width: f32,
    /// In CSS pixels.
    left: f32,
    /// The top and bottom of the line, in CSS pixels.
    line: [f32; 2],
    /// In screen pixels.
    baseline: f32,
    scale: f32,
}

impl Glyphs {
    /// Each shape and where its left edge and baseline go, in screen pixels.
    pub fn placed(&self) -> impl Iterator<Item = (GlyphId, f32, f32)> {
        self.shapes.iter().map(|glyph| {
            let x = (self.left + glyph.x) * self.scale;
            (glyph.id, x, self.baseline - glyph.y * self.scale)
        })
    }

    /// The bytes of the node's text that the letters start at, from the first to past the last.
    pub fn bytes(&self) -> Option<Range<usize>> {
        let (first, last) = (self.letters.first()?, self.letters.last()?);
        Some(first.0..last.0 + 1)
    }

    /// The top and bottom of their line, in whole screen pixels.
    pub fn line(&self) -> [f32; 2] {
        self.line.map(|y| (y * self.scale).round())
    }

    /// Where the letters whose bytes are in `part` start and end, in whole screen pixels.
    pub fn extent(&self, part: &Range<usize>) -> Option<[f32; 2]> {
        let extent = selection::extent(&self.letters, self.width, part)?;
        Some(extent.map(|x| ((self.left + x) * self.scale).round()))
    }
}

/// Where steps may draw, and what they scroll with.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Window {
    /// On whole pixels. Nothing outside it is drawn.
    pub clip: Option<Edges>,
    /// The innermost of [`DrawingList::rounds`] that cuts it.
    pub round: Option<usize>,
    /// What positions are on.
    pub plane: Plane,
}

/// A shape with round corners that steps are cut to.
#[derive(Clone, Copy, Debug)]
pub struct RoundClip {
    pub shape: Rounded,
    /// What it scrolls with.
    pub plane: Plane,
    /// The one around it, which comes before it in [`DrawingList::rounds`].
    pub around: Option<usize>,
}

/// Collects the shapes with round corners that cut something.
struct Rounds<'a> {
    tree: &'a LayoutTree,
    /// Empty when no box has round corners.
    places: Vec<Place>,
    scale: f32,
    found: Vec<RoundClip>,
    /// The innermost shape that cuts what is in these boxes.
    of_box: HashMap<usize, Option<usize>>,
}

impl<'a> Rounds<'a> {
    fn new(tree: &'a LayoutTree, scale: f32) -> Self {
        let any = tree.boxes.iter().any(|block| block.corners.is_some());
        Rounds {
            tree,
            places: if any { tree.places() } else { Vec::new() },
            scale,
            found: Vec::new(),
            of_box: HashMap::new(),
        }
    }

    fn add(&mut self, shape: Rounded, plane: Plane, around: Option<usize>) -> Option<usize> {
        self.found.push(RoundClip {
            shape,
            plane,
            around,
        });
        Some(self.found.len() - 1)
    }

    /// The innermost shape for what the box at `round` cuts ([`Painted::round`]).
    fn cutting(&mut self, round: Option<RoundNumber>) -> Option<usize> {
        // The boxes that are not known yet, the innermost first.
        let (mut new, mut next) = (Vec::new(), round.map(RoundNumber::index));
        let mut around = loop {
            let Some(index) = next else {
                break None;
            };
            if let Some(&known) = self.of_box.get(&index) {
                break known;
            }
            new.push(index);
            let place = self.places.get(index);
            next = place.and_then(|place| place.round).map(RoundNumber::index);
        };
        for index in new.into_iter().rev() {
            let scale = self.scale;
            let shape = self.places.get(index).and_then(|place| {
                let edges = |clip| Edges::of(clip, scale);
                let shape = self.tree.cutting_shape(index, place, edges, scale)?;
                Some((shape, place.plane))
            });
            if let Some((shape, plane)) = shape {
                around = self.add(shape, plane, around);
            }
            self.of_box.insert(index, around);
        }
        around
    }

    /// Cuts the steps after `from` to `shape`, where `window` holds for those before and
    /// after them.
    fn cut(&mut self, steps: &mut Vec<Step>, from: usize, shape: Rounded, window: Window) {
        if steps.len() > from {
            let round = self.add(shape, window.plane, window.round);
            steps.insert(from, Step::Window(Window { round, ..window }));
            steps.push(Step::Window(window));
        }
    }
}

/// At most this many steps are drawn into one picture; the rest is cut off.
/// Each dash or dot of a border counts as one.
pub const MAX_STEPS: usize = 1_000_000;

#[derive(Debug, Default)]
pub struct DrawingList {
    /// At most [`MAX_STEPS`].
    pub steps: Vec<Step>,
    pub rounds: Vec<RoundClip>,
    /// Where its pictures are.
    pub pictures: Vec<Use>,
    /// The page needed more.
    pub cut_short: bool,
}

/// The corner and size of a rectangle on the page, in CSS pixels.
type Area = ((f32, f32), (f32, f32));

/// What backgrounds are drawn with.
struct Backgrounds<'a> {
    images: &'a Images,
    /// The page area, in CSS pixels, which `background-attachment: fixed` is
    /// placed in.
    page: (f32, f32),
    scale: f32,
}

impl Backgrounds<'_> {
    /// Draws what the rows, columns and groups that a cell is in show behind it.
    fn behind(&self, steps: &mut Vec<Step>, cell: &BlockBox, at: (f32, f32), outer: Edges) {
        for part in cell.table.iter().flat_map(|table| &table.behind) {
            fill_box(steps, outer, part.color);
            let corner = (at.0 + part.corner.0, at.1 + part.corner.1);
            self.draw(steps, &part.image, outer, (corner, part.size));
        }
    }

    /// Draws a box's background colour and picture and its border over them, between its
    /// edges or in its shape if it has round corners. The background comes with the corner
    /// and size of what its picture is placed in, and `window` is what holds here.
    fn draw_box(
        &self,
        steps: &mut Vec<Step>,
        (outer, shape): (Edges, Option<Rounded>),
        ((color, image), within): ((Color, &BackgroundImage), Area),
        border: &[Border; 4],
        (rounds, window): (&mut Rounds<'_>, Window),
    ) {
        let Some(outline) = shape else {
            fill_box(steps, outer, color);
            self.draw(steps, image, outer, within);
            borders(steps, outer, border, self.scale);
            return;
        };
        let shape = RoundBox::new(outline, border, self.scale);
        round::fill(steps, &shape, border, color);
        let from = steps.len();
        let background = round::background(&shape, border);
        // Out to whole pixels: where that is more than the shape, the border covers it.
        let Edges {
            left,
            top,
            right,
            bottom,
        } = background.edges;
        let area = Edges {
            left: left.floor(),
            top: top.floor(),
            right: right.ceil(),
            bottom: bottom.ceil(),
        };
        self.draw(steps, image, area, within);
        rounds.cut(steps, from, background, window);
        round::borders(steps, &shape, border);
    }

    /// Draws a background picture over `area`, placed in the box with this corner
    /// and size in CSS pixels (CSS 2 section 14.2.1).
    fn draw(
        &self,
        steps: &mut Vec<Step>,
        background: &BackgroundImage,
        area: Edges,
        (mut corner, mut size): Area,
    ) {
        let image = background.image;
        let own = image.and_then(|id| Some((id, self.images.size(id)?)));
        let Some((image, own)) = own else {
            return;
        };
        if area.right <= area.left || area.bottom <= area.top {
            return;
        }
        if background.fixed {
            (corner, size) = ((0.0, 0.0), self.page);
        }
        // At least a pixel, or it would never cover anything.
        let side = |own: u32| (own as f32 * self.scale).round().max(1.0);
        let (width, height) = (side(own.0), side(own.1));
        let place = |start: f32, length: f32, tile: f32, by: &Size| {
            let free = length * self.scale - tile;
            let by = match by {
                Size::Px(px) => px * self.scale,
                Size::Math(_) => by.resolve(free / self.scale) * self.scale,
                part => part.resolve(free),
            };
            (start * self.scale + by + 0.5).floor()
        };
        let [across, down] = &background.position;
        let left = place(corner.0, size.0, width, across);
        let top = place(corner.1, size.1, height, down);
        steps.push(Step::Picture {
            image,
            area,
            tile: Edges {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
            repeat: background.repeat,
            pinned: background.fixed,
        });
    }

    /// Draws what is behind the whole page.
    fn canvas(&self, steps: &mut Vec<Step>, tree: &LayoutTree) {
        let Canvas { color, image, root } = &tree.canvas;
        steps.push(Step::Canvas(over_white(*color)));
        if image.image.is_none() {
            return;
        }
        let (Some(root), Some(place)) = (tree.boxes.get(*root), tree.places().get(*root).copied())
        else {
            return;
        };
        let everywhere = Edges {
            left: f32::NEG_INFINITY,
            top: f32::NEG_INFINITY,
            right: f32::INFINITY,
            bottom: f32::INFINITY,
        };
        let within = padding_box(
            (place.left, place.top),
            (root.width, root.height),
            &root.border,
        );
        self.draw(steps, image, everywhere, within);
    }
}

/// Where the pictures are that these steps draw.
fn pictures(steps: &[Step], images: &Images) -> Vec<Use> {
    let mut window = Window::default();
    let mut found = Vec::new();
    for step in steps {
        match step {
            Step::Window(next) => window = *next,
            Step::Picture {
                image,
                area,
                tile,
                repeat,
                pinned,
            } => {
                let mut shown = window.clip.map_or(*area, |clip| area.within(clip));
                // A pinned one moves over the area while the page scrolls.
                if !pinned && !repeat.across {
                    shown = shown.within(Edges {
                        left: tile.left,
                        right: tile.right,
                        ..shown
                    });
                }
                if !pinned && !repeat.down {
                    shown = shown.within(Edges {
                        top: tile.top,
                        bottom: tile.bottom,
                        ..shown
                    });
                }
                let [across, down] = tile.sides(*repeat);
                if let Some(size) = images.size(*image)
                    && shown.left < shown.right
                    && shown.top < shown.bottom
                {
                    found.push(Use {
                        image: *image,
                        level: decoded::level(size, across.length, down.length),
                        sides: [across, down],
                        reach: [shown.left, shown.top, shown.right, shown.bottom],
                        plane: window.plane,
                    });
                }
            }
            _ => {}
        }
    }
    found
}

/// The corner and size of a box's padding box, from those of its border box.
fn padding_box(
    (left, top): (f32, f32),
    (width, height): (f32, f32),
    border: &[Border; 4],
) -> ((f32, f32), (f32, f32)) {
    let edge = |side: usize| border[side].width;
    (
        (left + edge(LEFT), top + edge(TOP)),
        (
            width - edge(LEFT) - edge(RIGHT),
            height - edge(TOP) - edge(BOTTOM),
        ),
    )
}

/// Turns a layout into drawing steps at `scale` screen pixels per CSS pixel.
/// It stops once there are more than may be drawn, so a page with countless
/// steps takes no more memory than one at the limit.
pub fn build(tree: &LayoutTree, images: &Images, scale: f32) -> DrawingList {
    let backgrounds = Backgrounds {
        images,
        page: tree.area,
        scale,
    };
    let painting = tree.painting();
    // At least most of them are a step, and growing means copying.
    let mut steps = Vec::with_capacity(painting.len().min(MAX_STEPS));
    backgrounds.canvas(&mut steps, tree);
    // How many steps there are, and how many of those in `steps` are counted.
    let (mut needed_steps, mut counted) = (0, 0);
    let mut window = Window::default();
    let mut rounds = Rounds::new(tree, scale);
    for paint in painting {
        needed_steps += steps[counted..].iter().map(Step::count).sum::<usize>();
        counted = steps.len();
        if needed_steps > MAX_STEPS {
            break;
        }
        let Painted {
            part,
            left,
            top,
            clip,
            round,
            plane,
            holder,
        } = match paint {
            Paint::Item(item) => item,
            Paint::Fade(opacity) => {
                steps.push(Step::Fade {
                    opacity,
                    bounds: [None; 2],
                });
                continue;
            }
            Paint::FadeEnd => {
                steps.push(Step::FadeEnd);
                continue;
            }
        };
        if !left.is_finite() || !top.is_finite() {
            continue;
        }
        let before = steps.len();
        let needed = Window {
            clip: clip.map(|clip| Edges::of(clip, scale)),
            round: rounds.cutting(round),
            plane,
        };
        let outer = |width: f32, height: f32| Edges {
            left: (left * scale).round(),
            top: (top * scale).round(),
            right: ((left + width) * scale).round(),
            bottom: ((top + height) * scale).round(),
        };
        match part {
            // What such a part shows its cells paint.
            Part::Block(block) if block.table.as_ref().is_some_and(|b| b.shows_nothing) => {}
            Part::Block(block) => {
                let table = block.table.as_deref();
                let inset = table.map_or([0.0; 4], |part| part.inset);
                let sharing = table.map_or([0.0; 4], |part| part.sharing);
                let [over, right, under, before] = inset;
                let outer = Edges {
                    left: ((left + before) * scale).round(),
                    top: ((top + over) * scale).round(),
                    right: ((left + block.width - right) * scale).round(),
                    bottom: ((top + block.height - under) * scale).round(),
                };
                if block.layer.is_none() {
                    backgrounds.behind(&mut steps, block, (left, top), outer);
                }
                let shape = block.rounded(outer, scale);
                let edge = |side: usize| inset[side] + block.border[side].width + sharing[side];
                let corner = (left + edge(LEFT), top + edge(TOP));
                let size = (
                    block.width - edge(LEFT) - edge(RIGHT),
                    block.height - edge(TOP) - edge(BOTTOM),
                );
                let background = (block.background, &block.background_image);
                backgrounds.draw_box(
                    &mut steps,
                    (outer, shape),
                    (background, (corner, size)),
                    &block.border,
                    (&mut rounds, needed),
                );
                if let Some((mark, color)) = block.mark {
                    draw_mark(&mut steps, mark, outer, color, scale);
                }
                if let Some(number) = tree.scroll_box_at(holder)
                    && let Some(shown) = tree.scroll_boxes.get(number)
                    && shown.bars.shown != [false; 2]
                {
                    let area = shown.outer_pixels();
                    let own = block
                        .corners
                        .as_ref()
                        .and_then(|_| RoundNumber::new(holder));
                    steps.push(Step::Window(Window {
                        clip: Some(needed.clip.map_or(area, |clip| area.within(clip))),
                        round: rounds.cutting(own.or(round)),
                        plane,
                    }));
                    steps.push(Step::Bars { number, area });
                    steps.push(Step::Window(needed));
                }
            }
            Part::Behind(cell) => {
                let outer = outer(cell.width, cell.height);
                backgrounds.behind(&mut steps, cell, (left, top), outer);
            }
            Part::Shared(table) => {
                for shared in table.table.iter().flat_map(|part| part.borders.iter()) {
                    let (x, y) = (left + shared.corner.0, top + shared.corner.1);
                    let area = Edges {
                        left: (x * scale).round(),
                        top: (y * scale).round(),
                        right: ((x + shared.size.0) * scale).round(),
                        bottom: ((y + shared.size.1) * scale).round(),
                    };
                    line_between(&mut steps, area, shared.border, shared.across);
                }
            }
            Part::Rules(block) => {
                let Some(rules) = block.rules() else {
                    continue;
                };
                for column in 0..rules.count.min(MAX_STEPS) {
                    let middle = left + rules.middle + column as f32 * rules.apart;
                    let half = rules.border.width / 2.0;
                    let area = Edges {
                        left: ((middle - half) * scale).round(),
                        top: ((top + rules.above) * scale).round(),
                        right: ((middle + half) * scale).round(),
                        bottom: ((top + block.height - rules.below) * scale).round(),
                    };
                    // As between the cells of a table that share their borders.
                    let style = match rules.border.style {
                        BorderStyle::Inset => BorderStyle::Ridge,
                        BorderStyle::Outset => BorderStyle::Groove,
                        style => style,
                    };
                    let border = Border {
                        style,
                        ..rules.border
                    };
                    line_between(&mut steps, area, border, false);
                }
            }
            Part::Inline(shape) => {
                let outer = outer(shape.width, shape.height);
                let ((_, y), (_, height)) =
                    padding_box((left, top), (shape.width, shape.height), &shape.border);
                let (x, width) = shape.background_area;
                let background = (shape.background, &shape.background_image);
                backgrounds.draw_box(
                    &mut steps,
                    (outer, shape.rounded(outer, scale)),
                    (background, ((left + x, y), (width, height))),
                    &shape.border,
                    (&mut rounds, needed),
                );
            }
            Part::Picture(picture) => {
                let tile = Edges::of(
                    Clip {
                        left: left + picture.left,
                        top: top + picture.top,
                        right: left + picture.right,
                        bottom: top + picture.bottom,
                    },
                    scale,
                );
                if let Some(image) = picture.image
                    && tile.right > tile.left
                    && tile.bottom > tile.top
                {
                    steps.push(Step::Picture {
                        image,
                        area: tile,
                        tile,
                        repeat: Repeat {
                            across: false,
                            down: false,
                        },
                        pinned: false,
                    });
                    let block = tree.boxes.get(holder);
                    let shape = block.and_then(|block| {
                        let by = [
                            picture.top,
                            block.width - picture.right,
                            block.height - picture.bottom,
                            picture.left,
                        ];
                        let shape = block.rounded(outer(block.width, block.height), scale)?;
                        Some(shape.inside(tile, by.map(|by| by * scale)))
                    });
                    if let Some(shape) = shape.filter(Rounded::is_round) {
                        rounds.cut(&mut steps, before, shape, needed);
                    }
                }
            }
            Part::Text(piece, height) => text(&mut steps, piece, (left, top), height, scale),
        }
        // Only when it draws something, and something else held before.
        if steps.len() > before && needed != window {
            steps.insert(before, Step::Window(needed));
            window = needed;
        }
    }
    let cut_short = cut(&mut steps, MAX_STEPS);
    measure_fades(&mut steps, &tree.scroll_boxes);
    DrawingList {
        pictures: pictures(&steps, images),
        steps,
        rounds: rounds.found,
        cut_short,
    }
}

/// Keeps the first `most` steps and returns whether there were more.
fn cut(steps: &mut Vec<Step>, most: usize) -> bool {
    let mut left = most;
    let past = steps.iter().position(|step| {
        let count = step.count();
        let fits = count <= left;
        if fits {
            left -= count;
        }
        !fits
    });
    let Some(at) = past else {
        return false;
    };
    let count = match &mut steps[at] {
        Step::Pattern(pattern) => Some(&mut pattern.count),
        Step::Round(round) => Some(&mut round.count),
        _ => None,
    };
    let mut kept = at;
    if let Some(count) = count.filter(|_| left > 0) {
        *count = left;
        kept += 1;
    }
    steps.truncate(kept);
    true
}

/// Works out how far what each [`Step::Fade`] holds reaches. One that is cut
/// short has no end; it holds what is there.
fn measure_fades(steps: &mut [Step], boxes: &[ScrollBox]) {
    // For each plane, whether it stays when the page scrolls, and what cuts all that is on
    // it: the outermost box around it that scrolls.
    let mut outermost: Vec<(bool, Option<Edges>)> = vec![(false, None), (true, None)];
    for shown in boxes {
        let around = outermost.get(shown.plane.index());
        let (fixed, around) = around.copied().unwrap_or_default();
        outermost.push((fixed, around.or_else(|| Some(shown.outer_pixels()))));
    }
    // The fades that are open, with what they hold so far.
    let mut open: Vec<(usize, [Option<Edges>; 2])> = Vec::new();
    let mut window = Window::default();
    for at in 0..steps.len() {
        let reach = match &steps[at] {
            Step::Window(next) => {
                window = *next;
                None
            }
            Step::Fade { .. } => {
                open.push((at, [None; 2]));
                None
            }
            Step::FadeEnd => {
                end_fade(steps, &mut open);
                None
            }
            step if !open.is_empty() => step.reach(),
            _ => None,
        };
        if let (Some(reach), Some((_, held))) = (reach, open.last_mut()) {
            let outermost = outermost.get(window.plane.index());
            let (fixed, outermost) = outermost.copied().unwrap_or_default();
            let cut =
                outermost.unwrap_or_else(|| window.clip.map_or(reach, |clip| reach.cut(clip)));
            let held = &mut held[usize::from(fixed)];
            *held = Edges::around(*held, Some(cut));
        }
    }
    while !open.is_empty() {
        end_fade(steps, &mut open);
    }
}

/// Gives the innermost open fade the reach of what it holds, which the one
/// around it then holds too.
fn end_fade(steps: &mut [Step], open: &mut Vec<(usize, [Option<Edges>; 2])>) {
    let Some((fade, held)) = open.pop() else {
        return;
    };
    if let Step::Fade { bounds, .. } = &mut steps[fade] {
        *bounds = held;
    }
    if let Some((_, around)) = open.last_mut() {
        for (around, held) in around.iter_mut().zip(held) {
            *around = Edges::around(*around, held);
        }
    }
}

/// Draws a box's background colour.
fn fill_box(steps: &mut Vec<Step>, outer: Edges, background: Color) {
    if background.a != 0 && outer.right > outer.left && outer.bottom > outer.top {
        steps.push(Step::Rect {
            x: outer.left,
            y: outer.top,
            width: outer.right - outer.left,
            height: outer.bottom - outer.top,
            color: background,
        });
    }
}

/// Draws a piece of text and the lines along it.
fn text(
    steps: &mut Vec<Step>,
    piece: &TextPiece,
    (left, top): (f32, f32),
    line_height: f32,
    scale: f32,
) {
    let baseline = ((top + piece.baseline) * scale).round();
    if let Some(bullet) = &piece.bullet {
        let corner = ((left * scale).round(), baseline - bullet.above * scale);
        draw_bullet(steps, bullet, corner, piece.color, scale);
        return;
    }
    let (from, to) = (
        (left * scale).round(),
        ((left + piece.width) * scale).round(),
    );
    let strokes = |steps: &mut Vec<Step>, over: bool| {
        let shown = piece.strokes.iter().filter(|stroke| {
            stroke.over == over && stroke.color.a != 0 && stroke.thickness > 0.0 && to > from
        });
        steps.extend(shown.map(|stroke| Step::Rect {
            x: from,
            y: baseline + (stroke.y * scale).round(),
            width: to - from,
            height: (stroke.thickness * scale).round(),
            color: stroke.color,
        }));
    };
    strokes(steps, false);
    steps.push(Step::Glyphs {
        node: piece.node,
        pseudo: piece.pseudo,
        range: piece.range.clone(),
        face: piece.face,
        size: piece.size * scale,
        color: piece.color,
        baseline,
        glyphs: Glyphs {
            shapes: piece.glyphs.clone(),
            letters: piece.letters.clone(),
            width: piece.width,
            left,
            line: [top, top + line_height],
            baseline,
            scale,
        },
    });
    strokes(steps, true);
}

/// Draws a list item's bullet in the square whose top-left corner is `corner`.
fn draw_bullet(
    steps: &mut Vec<Step>,
    bullet: &Bullet,
    corner: (f32, f32),
    color: Color,
    scale: f32,
) {
    let size = (bullet.size * scale).round();
    if size <= 0.0 || color.a == 0 {
        return;
    }
    let (x, y) = (corner.0.round(), corner.1.round());
    let radius = size / 2.0;
    let centre = (x + radius, y + radius);
    match bullet.shape {
        BulletShape::Square => steps.push(Step::Rect {
            x,
            y,
            width: size,
            height: size,
            color,
        }),
        // One screen pixel thick along the edge of the disc.
        BulletShape::Circle => steps.push(Step::Polygon {
            points: ring(centre, radius + 0.5, radius - 0.5),
            color,
        }),
        BulletShape::Disc => steps.push(Step::Polygon {
            points: circle_at(centre, radius),
            color,
        }),
    }
}

fn circle_at(centre: (f32, f32), radius: f32) -> Vec<(f32, f32)> {
    let around = |(x, y): (f32, f32)| (centre.0 + x, centre.1 + y);
    fine_circle(radius).into_iter().map(around).collect()
}

/// What is between two circles. The outside goes round one way and the inside
/// the other, joined by a line that is gone over twice.
fn ring(centre: (f32, f32), outside: f32, inside: f32) -> Vec<(f32, f32)> {
    let mut points = circle_at(centre, outside);
    let inside = circle_at(centre, inside);
    points.extend(points.first().copied());
    points.extend(inside.first());
    points.extend(inside.iter().rev());
    points
}

/// The colour of a box to tick that is on, as in Edge.
const TICKED: Color = Color {
    r: 0,
    g: 117,
    b: 255,
    a: 255,
};
/// Draws what a form control shows besides its text, in its border box.
fn draw_mark(steps: &mut Vec<Step>, mark: Mark, outer: Edges, color: Color, scale: f32) {
    let (width, height) = (outer.right - outer.left, outer.bottom - outer.top);
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let centre = (outer.left + width / 2.0, outer.top + height / 2.0);
    // Edge's shapes are for boxes of 13 pixels.
    let unit = width.min(height) / 13.0;
    let shape = |points: &[(f32, f32)], (x, y): (f32, f32), unit: f32| {
        let placed = points.iter().map(|&(a, b)| (x + a * unit, y + b * unit));
        placed.collect::<Vec<_>>()
    };
    let line = scale.round().max(1.0);
    match mark {
        Mark::Check { on } => {
            let color = if on { TICKED } else { CONTROL_LINE };
            fill_box(steps, outer, color);
            if on {
                let tick = [
                    (-4.6, 0.6),
                    (-3.2, -0.8),
                    (-1.1, 1.3),
                    (3.2, -4.0),
                    (4.7, -2.8),
                    (-1.0, 4.2),
                ];
                let points = shape(&tick, centre, unit);
                let color = Color::WHITE;
                steps.push(Step::Polygon { points, color });
            } else {
                fill_box(steps, outer.inset([line; 4]), Color::WHITE);
            }
        }
        Mark::Radio { on } => {
            let color = if on { TICKED } else { CONTROL_LINE };
            let radius = 6.5 * unit;
            let mut disc = |points, color| steps.push(Step::Polygon { points, color });
            disc(circle_at(centre, radius), Color::WHITE);
            disc(ring(centre, radius, (radius - line).max(0.0)), color);
            if on {
                disc(circle_at(centre, 3.5 * unit), color);
            }
        }
        Mark::Arrow if color.a != 0 => {
            let arrow = [
                (-4.4, -2.3),
                (-3.1, -3.6),
                (0.0, -0.5),
                (3.1, -3.6),
                (4.4, -2.3),
                (0.0, 2.1),
            ];
            let at = (outer.right - 9.0 * scale, centre.1);
            let points = shape(&arrow, at, scale);
            steps.push(Step::Polygon { points, color });
        }
        Mark::Arrow => {}
    }
}

/// `color` drawn over white, as the canvas sits on a white page.
pub fn over_white(color: Color) -> Color {
    let alpha = u32::from(color.a);
    let mix = |channel: u8| ((u32::from(channel) * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
    Color {
        r: mix(color.r),
        g: mix(color.g),
        b: mix(color.b),
        a: 255,
    }
}

impl Step {
    /// How many steps it counts as.
    fn count(&self) -> usize {
        match self {
            Step::Pattern(pattern) => pattern.count,
            Step::Round(round) => round.count,
            _ => 1,
        }
    }

    /// A rectangle around what it draws.
    fn reach(&self) -> Option<Edges> {
        let around = |points: &mut dyn Iterator<Item = (f32, f32)>, by: f32| {
            let points = points.map(|(x, y)| Edges {
                left: x - by,
                top: y - by,
                right: x + by,
                bottom: y + by,
            });
            points.map(Some).reduce(Edges::around).flatten()
        };
        match self {
            Step::Rect {
                x,
                y,
                width,
                height,
                ..
            } => Some(Edges {
                left: *x,
                top: *y,
                right: x + width,
                bottom: y + height,
            }),
            Step::Picture { area, .. } => Some(*area),
            Step::Round(round) => Some(round.reach()),
            Step::Bars { area, .. } => Some(*area),
            Step::Polygon { points, .. } => around(&mut points.iter().copied(), 0.0),
            Step::Pattern(pattern) => around(&mut pattern.shape.iter().copied(), 0.0),
            Step::Glyphs { size, glyphs, .. } => {
                let mut corners = glyphs.placed().map(|(_, x, y)| (x, y));
                around(&mut corners, GLYPH_REACH * size)
            }
            Step::Canvas(_) | Step::Window(_) | Step::Fade { .. } | Step::FadeEnd => None,
        }
    }
}

/// No letter reaches further than this many times its size from where it is
/// put.
pub const GLYPH_REACH: f32 = 4.0;

/// A rectangle by its edges, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edges {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Edges {
    pub fn contains(self, x: f32, y: f32) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }

    /// How a picture is scaled that fills them once.
    pub fn sides(self, repeat: Repeat) -> [Side; 2] {
        let side = |length: f32, repeats: bool| Side {
            length: length as u32,
            repeats,
        };
        let (width, height) = (self.right - self.left, self.bottom - self.top);
        [side(width, repeat.across), side(height, repeat.down)]
    }

    /// The part of them that is within others.
    pub fn within(self, others: Edges) -> Edges {
        Edges {
            left: self.left.max(others.left),
            top: self.top.max(others.top),
            right: self.right.min(others.right),
            bottom: self.bottom.min(others.bottom),
        }
    }

    /// Where they are once what they are in is scrolled `right` and `down`.
    pub fn moved(self, [right, down]: [f32; 2]) -> Edges {
        Edges {
            left: self.left - right,
            top: self.top - down,
            right: self.right - right,
            bottom: self.bottom - down,
        }
    }

    /// The whole screen pixels of a rectangle on the page.
    pub fn of(clip: Clip, scale: f32) -> Edges {
        Edges {
            left: (clip.left * scale).round(),
            top: (clip.top * scale).round(),
            right: (clip.right * scale).round(),
            bottom: (clip.bottom * scale).round(),
        }
    }

    /// The smallest rectangle around both.
    fn around(a: Option<Edges>, b: Option<Edges>) -> Option<Edges> {
        match (a, b) {
            (Some(a), Some(b)) => Some(Edges {
                left: a.left.min(b.left),
                top: a.top.min(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
            }),
            (one, other) => one.or(other),
        }
    }

    /// What is in both.
    fn cut(self, by: Edges) -> Edges {
        Edges {
            left: self.left.max(by.left),
            top: self.top.max(by.top),
            right: self.right.min(by.right),
            bottom: self.bottom.min(by.bottom),
        }
    }

    /// Moved in by `by` on each side, never past the opposite edge.
    pub fn inset(self, by: [f32; 4]) -> Edges {
        let left = (self.left + by[LEFT]).min(self.right);
        let top = (self.top + by[TOP]).min(self.bottom);
        Edges {
            left,
            top,
            right: (self.right - by[RIGHT]).max(left),
            bottom: (self.bottom - by[BOTTOM]).max(top),
        }
    }
}

/// How one end of a border side meets the next side.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Corner {
    /// Split along the diagonal from the outer corner to the inner one.
    Diagonal,
    /// This side covers the whole corner.
    Own,
    /// The next side covers it.
    Give,
}

/// The two sides that meet at each end of a side: (start, end), going left
/// to right or top to bottom.
fn neighbours(side: usize) -> (usize, usize) {
    match side {
        TOP | BOTTOM => (LEFT, RIGHT),
        _ => (TOP, BOTTOM),
    }
}

/// The band of `side` between `outer` and `inner`, as four points going
/// around it, with each end shaped by its corner.
fn band(side: usize, outer: Edges, inner: Edges, ends: (Corner, Corner)) -> [(f32, f32); 4] {
    // Along the side: where the outer and inner edges start and end.
    let (outer_start, outer_end, inner_start, inner_end) = match side {
        TOP | BOTTOM => (outer.left, outer.right, inner.left, inner.right),
        _ => (outer.top, outer.bottom, inner.top, inner.bottom),
    };
    let start = match ends.0 {
        Corner::Diagonal => (outer_start, inner_start),
        Corner::Own => (outer_start, outer_start),
        Corner::Give => (inner_start, inner_start),
    };
    let end = match ends.1 {
        Corner::Diagonal => (outer_end, inner_end),
        Corner::Own => (outer_end, outer_end),
        Corner::Give => (inner_end, inner_end),
    };
    // Across the side: the outer edge and the inner edge.
    let (outside, inside) = match side {
        TOP => (outer.top, inner.top),
        BOTTOM => (outer.bottom, inner.bottom),
        LEFT => (outer.left, inner.left),
        _ => (outer.right, inner.right),
    };
    match side {
        TOP | BOTTOM => [
            (start.0, outside),
            (end.0, outside),
            (end.1, inside),
            (start.1, inside),
        ],
        _ => [
            (outside, start.0),
            (outside, end.0),
            (inside, end.1),
            (inside, start.1),
        ],
    }
}

/// Draws one band: a rectangle when its ends are square, a polygon when not.
fn fill(steps: &mut Vec<Step>, points: [(f32, f32); 4], color: Color) {
    if color.a == 0 {
        return;
    }
    let xs = points.map(|p| p.0);
    let ys = points.map(|p| p.1);
    let (left, right) = (min(xs), max(xs));
    let (top, bottom) = (min(ys), max(ys));
    if right <= left || bottom <= top {
        return;
    }
    let square = points
        .iter()
        .all(|&(x, y)| (x == left || x == right) && (y == top || y == bottom));
    if square {
        steps.push(Step::Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
            color,
        });
    } else {
        steps.push(Step::Polygon {
            points: points.to_vec(),
            color,
        });
    }
}

fn min(values: [f32; 4]) -> f32 {
    values.into_iter().fold(f32::INFINITY, f32::min)
}

fn max(values: [f32; 4]) -> f32 {
    values.into_iter().fold(f32::NEG_INFINITY, f32::max)
}

/// The colour a side drawn as one colour shows: `inset` and `outset` shade
/// it. `None` for styles drawn in parts.
fn plain_color(border: &Border, side: usize) -> Option<Color> {
    match border.style {
        BorderStyle::Solid => Some(border.color),
        BorderStyle::Inset | BorderStyle::Outset => Some(shade(border.color, side, border.style)),
        _ => None,
    }
}

/// The largest `f32` below 256, which Chromium scales shaded colours by.
const JUST_UNDER_256: f32 = f32::from_bits(256f32.to_bits() - 1);

/// The colour of `side` drawn `inset` or `outset`: the top and left of an
/// inset border are darker, the bottom and right lighter, and the other way
/// round for outset, as Chromium draws them.
fn shade(color: Color, side: usize, style: BorderStyle) -> Color {
    let darken = matches!(side, TOP | LEFT) == (style == BorderStyle::Inset);
    let distance = |a: Color, b: [u8; 3]| {
        let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).pow(2);
        d(a.r, b[0]) + d(a.g, b[1]) + d(a.b, b[2])
    };
    let rgb = [color.r, color.g, color.b].map(|c| f32::from(c) / 255.0);
    let largest = rgb[0].max(rgb[1]).max(rgb[2]);
    let scaled = |multiplier: f32| {
        let [r, g, b] =
            rgb.map(|c| (c * multiplier * JUST_UNDER_256).floor().clamp(0.0, 255.0) as u8);
        Color {
            r,
            g,
            b,
            a: color.a,
        }
    };
    let grey = Color {
        r: 0x54,
        g: 0x54,
        b: 0x54,
        a: color.a,
    };
    if darken {
        if distance(color, [0, 0, 0]) <= distance(color, [0x20; 3]) {
            return color;
        }
        if largest == 0.0 {
            return grey;
        }
        scaled(((largest - 0.33) / largest).max(0.0))
    } else {
        if distance(color, [255; 3]) <= distance(color, [0xEB; 3]) {
            return color;
        }
        if largest == 0.0 {
            return grey;
        }
        scaled((largest + 0.33).min(1.0) / largest)
    }
}

/// Draws a box's four border sides around `outer`.
fn borders(steps: &mut Vec<Step>, outer: Edges, border: &[Border; 4], scale: f32) {
    let widths = border.map(|b| (b.width * scale).round());
    if widths.iter().all(|&w| w <= 0.0) {
        return;
    }
    let inner = outer.inset(widths);
    // Where two sides drawn in the same plain colour meet, the top or bottom
    // covers the corner, so that no seam shows along the diagonal.
    let same = |a: usize, b: usize| {
        widths[a] > 0.0
            && widths[b] > 0.0
            && plain_color(&border[a], a).is_some()
            && plain_color(&border[a], a) == plain_color(&border[b], b)
    };
    for side in [TOP, RIGHT, BOTTOM, LEFT] {
        if widths[side] <= 0.0 || border[side].color.a == 0 {
            continue;
        }
        let (first, last) = neighbours(side);
        let horizontal = matches!(side, TOP | BOTTOM);
        let corner = |other: usize| match (same(side, other), horizontal) {
            (false, _) => Corner::Diagonal,
            (true, true) => Corner::Own,
            (true, false) => Corner::Give,
        };
        let ends = (corner(first), corner(last));
        let color = border[side].color;
        let width = widths[side];
        match border[side].style {
            BorderStyle::None | BorderStyle::Hidden => {}
            BorderStyle::Solid | BorderStyle::Inset | BorderStyle::Outset => {
                let color = plain_color(&border[side], side).unwrap_or(color);
                fill(steps, band(side, outer, inner, ends), color);
            }
            BorderStyle::Double if width >= 3.0 => {
                // Two lines of a third each, the rest a gap between them.
                let thirds = widths.map(|w| ((w + 1.0) / 3.0).floor());
                let gap_out = outer.inset(thirds);
                let gap_in = inner.inset(thirds.map(|t| -t));
                fill(steps, band(side, outer, gap_out, ends), color);
                fill(steps, band(side, gap_in, inner, ends), color);
            }
            BorderStyle::Double => fill(steps, band(side, outer, inner, ends), color),
            // Too thin to split in halves: one line in the plain colour, as
            // Chromium draws it.
            BorderStyle::Groove | BorderStyle::Ridge if width < 2.0 => {
                fill(steps, band(side, outer, inner, ends), color);
            }
            BorderStyle::Groove | BorderStyle::Ridge => {
                // The outer half sunk and the inner raised, or the other way
                // round.
                let (out_style, in_style) = if border[side].style == BorderStyle::Groove {
                    (BorderStyle::Inset, BorderStyle::Outset)
                } else {
                    (BorderStyle::Outset, BorderStyle::Inset)
                };
                let middle = outer.inset(widths.map(|w| (w / 2.0).floor()));
                fill(
                    steps,
                    band(side, outer, middle, ends),
                    shade(color, side, out_style),
                );
                fill(
                    steps,
                    band(side, middle, inner, ends),
                    shade(color, side, in_style),
                );
            }
            BorderStyle::Dashed | BorderStyle::Dotted => {
                let shape = band(side, outer, inner, (Corner::Diagonal, Corner::Diagonal));
                let style = border[side].style;
                let drawn = Border {
                    width,
                    style,
                    color,
                };
                pattern(steps, side, outer, drawn, shape, false);
            }
        }
    }
}

/// Draws a border that cells of a table share, or a line between columns. It has no corners.
fn line_between(steps: &mut Vec<Step>, area: Edges, border: Border, across: bool) {
    let Border { style, color, .. } = border;
    if color.a == 0 || area.right <= area.left || area.bottom <= area.top {
        return;
    }
    let side = if across { TOP } else { LEFT };
    let width = if across {
        area.bottom - area.top
    } else {
        area.right - area.left
    };
    // A part of it, by how far that is from its two edges.
    let part = |near: f32, far: f32| {
        area.inset(if across {
            [near, 0.0, far, 0.0]
        } else {
            [0.0, far, 0.0, near]
        })
    };
    let halves = |steps: &mut Vec<Step>, near: BorderStyle, far: BorderStyle| {
        let half = (width / 2.0).ceil();
        fill_box(steps, part(0.0, width - half), shade(color, side, near));
        fill_box(steps, part(half, 0.0), shade(color, side, far));
    };
    match style {
        BorderStyle::Double if width >= 3.0 => {
            let third = ((width + 1.0) / 3.0).floor();
            fill_box(steps, part(0.0, width - third), color);
            fill_box(steps, part(width - third, 0.0), color);
        }
        BorderStyle::Dashed | BorderStyle::Dotted => {
            let shape = [
                (area.left, area.top),
                (area.right, area.top),
                (area.right, area.bottom),
                (area.left, area.bottom),
            ];
            let drawn = Border {
                width,
                style,
                color,
            };
            pattern(steps, side, area, drawn, shape, true);
        }
        BorderStyle::Groove if width >= 2.0 => {
            halves(steps, BorderStyle::Inset, BorderStyle::Outset);
        }
        BorderStyle::Ridge if width >= 2.0 => {
            halves(steps, BorderStyle::Outset, BorderStyle::Inset);
        }
        _ => fill_box(steps, area, color),
    }
}

/// The gap between dashes that fits whole dashes along `length`, with a dash
/// at each end, closest to `gap`. Chromium chooses it the same way.
fn best_gap(length: f32, dash: f32, gap: f32) -> f32 {
    let fewer = ((length + gap) / (dash + gap)).floor();
    let more = fewer + 1.0;
    let fewer_gap = (length - fewer * dash) / (fewer - 1.0);
    let more_gap = (length - more * dash) / (more - 1.0);
    if more_gap <= 0.0 || (fewer_gap - gap).abs() < (more_gap - gap).abs() {
        fewer_gap
    } else {
        more_gap
    }
}

/// Most dashes or dots drawn along one side; a longer side is drawn solid.
const MAX_DASHES: f32 = 2000.0;

/// Draws a dashed or dotted side: dashes or dots along it, cut to its band. `border` is
/// as wide as that is in screen pixels, and `shared` is whether cells of a table share it.
fn pattern(
    steps: &mut Vec<Step>,
    side: usize,
    outer: Edges,
    border: Border,
    shape: [(f32, f32); 4],
    shared: bool,
) {
    let Border {
        width,
        style,
        color,
    } = border;
    let horizontal = matches!(side, TOP | BOTTOM);
    let (start, length) = if horizontal {
        (outer.left, outer.right - outer.left)
    } else {
        (outer.top, outer.bottom - outer.top)
    };
    // Across the side: where the band lies.
    let (across_start, across_end) = match side {
        TOP => (outer.top, outer.top + width),
        BOTTOM => (outer.bottom - width, outer.bottom),
        LEFT => (outer.left, outer.left + width),
        _ => (outer.right - width, outer.right),
    };
    // One that cells share is made of whole pixels, and a dot of three is square then.
    let round_dots = style == BorderStyle::Dotted && width >= if shared { 4.0 } else { 3.0 };
    let (mut dash, mut gap) = match style {
        BorderStyle::Dotted => (width, width),
        _ if width >= 3.0 => (2.0 * width, width),
        _ => (3.0 * width, 2.0 * width),
    };
    let solid = match style {
        BorderStyle::Dotted if shared => length < 2.0 * dash,
        _ if shared => length <= 2.0 * dash,
        _ => length <= 2.0 * dash + gap,
    };
    if solid || length / (dash + gap) > MAX_DASHES {
        fill(steps, shape, color);
        return;
    }
    if shared && style == BorderStyle::Dashed && length <= 2.0 * dash + gap {
        // Two, shorter than they are elsewhere.
        let less = length / (2.0 * dash + gap);
        (dash, gap) = (dash * less, gap * less);
    } else {
        gap = best_gap(length, dash, gap);
    }
    if !gap.is_finite() || gap < 0.0 {
        fill(steps, shape, color);
        return;
    }
    let mut pattern = Pattern {
        horizontal,
        round: round_dots,
        whole: shared,
        start,
        end: start + length - 0.01,
        dash,
        pitch: dash + gap,
        across: (across_start, across_end),
        shape,
        color,
        count: usize::MAX,
    };
    pattern.count = pattern.starts().count();
    steps.push(Step::Pattern(Box::new(pattern)));
}

/// The dashes or dots of one border side. They are made when they are drawn, as
/// most of a long page's borders are not on the screen.
#[derive(Debug)]
pub struct Pattern {
    /// Along the top or bottom, and else down the left or right.
    horizontal: bool,
    round: bool,
    /// Each starts at a whole pixel.
    whole: bool,
    /// Along the side: where the first one starts, what none starts past, how
    /// long each one is and how far apart they start.
    start: f32,
    end: f32,
    dash: f32,
    pitch: f32,
    /// The side's outer and inner edge, the smaller first.
    across: (f32, f32),
    /// The band they are cut to.
    shape: [(f32, f32); 4],
    pub color: Color,
    /// At most this many of them are drawn.
    count: usize,
}

impl Pattern {
    /// Where each one starts along the side.
    fn starts(&self) -> impl Iterator<Item = f32> {
        let next = |&at: &f32| {
            let next = at + self.pitch;
            // It can be so far out that the next one is in the same place.
            (next > at).then_some(next)
        };
        std::iter::successors(Some(self.start), next)
            .take_while(|&at| at < self.end)
            .take(self.count)
    }

    /// Gives `draw` the outline of each one that may show inside `shown`.
    pub fn outlines(&self, shown: Edges, mut draw: impl FnMut(&[(f32, f32)])) {
        let (along, across) = if self.horizontal {
            ((shown.left, shown.right), (shown.top, shown.bottom))
        } else {
            ((shown.top, shown.bottom), (shown.left, shown.right))
        };
        // A pixel more on each side, for what rounding does.
        if self.across.1 + 1.0 < across.0 || self.across.0 - 1.0 > across.1 {
            return;
        }
        let place = |(along, across): (f32, f32)| {
            if self.horizontal {
                (along, across)
            } else {
                (across, along)
            }
        };
        let radius = self.dash / 2.0;
        let circle = if self.round {
            circle(radius)
        } else {
            Vec::new()
        };
        let mut dot = Vec::with_capacity(circle.len());
        for at in self.starts() {
            let at = if self.whole { at.round() } else { at };
            if at + self.dash + 1.0 < along.0 || at - 1.0 > along.1 {
                continue;
            }
            let end = at + self.dash;
            let dash = [
                (at, self.across.0),
                (end, self.across.0),
                (end, self.across.1),
                (at, self.across.1),
            ]
            .map(place);
            let outline = if self.round {
                let centre = (at + radius, self.across.0 + radius);
                let around = |&(x, y): &(f32, f32)| place((centre.0 + x, centre.1 + y));
                dot.clear();
                dot.extend(circle.iter().map(around));
                &dot[..]
            } else {
                &dash
            };
            // Only those at the ends of the side reach out of its band.
            if inside(outline, &self.shape) {
                draw(outline);
                continue;
            }
            let outline = clip(outline, &self.shape);
            if outline.len() >= 3 {
                draw(&outline);
            }
        }
    }
}

/// Points around a circle of `radius` centred on the origin, from `sqrt`
/// alone so that every system finds the same ones.
fn circle(radius: f32) -> Vec<(f32, f32)> {
    let count = 16;
    let mut top = Vec::with_capacity(count + 1);
    for i in 0..=count {
        let x = -radius + 2.0 * radius * i as f32 / count as f32;
        let y = (radius * radius - x * x).max(0.0).sqrt();
        top.push((x, y));
    }
    let bottom: Vec<(f32, f32)> = top[1..count].iter().rev().map(|&(x, y)| (x, -y)).collect();
    top.into_iter().chain(bottom).collect()
}

/// 64 points evenly around a circle of `radius` centred on the origin, from
/// `sqrt` alone like [`circle`], whose few points would show in a bullet.
fn fine_circle(radius: f32) -> Vec<(f32, f32)> {
    let mut points = vec![(1.0f32, 0.0f32), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    for _ in 0..4 {
        let next = points.iter().cycle().skip(1);
        // Between two points, the one on the circle halfway.
        let halved = points.iter().zip(next).flat_map(|(&a, b)| {
            let (x, y) = (a.0 + b.0, a.1 + b.1);
            let length = (x * x + y * y).sqrt();
            [a, (x / length, y / length)]
        });
        points = halved.collect();
    }
    let sized = |(x, y): (f32, f32)| (x * radius, y * radius);
    points.into_iter().map(sized).collect()
}

/// Which way round `shape` goes, which decides which side of an edge is in.
fn orientation(shape: &[(f32, f32); 4]) -> f32 {
    let area: f32 = (0..4)
        .map(|i| {
            let (a, b) = (shape[i], shape[(i + 1) % 4]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum();
    if area < 0.0 { -1.0 } else { 1.0 }
}

/// How far in `p` is from the edge from `a` to `b`, less than 0 being out.
fn depth(orientation: f32, (a, b): ((f32, f32), (f32, f32)), p: (f32, f32)) -> f32 {
    orientation * ((b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0))
}

/// Whether [`clip`] would leave `subject` as it is.
fn inside(subject: &[(f32, f32)], shape: &[(f32, f32); 4]) -> bool {
    let orientation = orientation(shape);
    (0..4).all(|i| {
        let edge = (shape[i], shape[(i + 1) % 4]);
        let within = |&p: &(f32, f32)| depth(orientation, edge, p) >= 0.0;
        edge.0 == edge.1 || subject.iter().all(within)
    })
}

/// The part of the polygon `subject` inside the convex polygon `shape`
/// (Sutherland and Hodgman).
fn clip(subject: &[(f32, f32)], shape: &[(f32, f32); 4]) -> Vec<(f32, f32)> {
    let orientation = orientation(shape);
    let mut out = subject.to_vec();
    for i in 0..4 {
        let (a, b) = (shape[i], shape[(i + 1) % 4]);
        if a == b {
            continue;
        }
        let side = |p: (f32, f32)| depth(orientation, (a, b), p);
        let input = std::mem::take(&mut out);
        for (j, &current) in input.iter().enumerate() {
            let previous = input[(j + input.len() - 1) % input.len()];
            let (now, before) = (side(current), side(previous));
            if now >= 0.0 {
                if before < 0.0 {
                    out.push(cross(previous, current, before, now));
                }
                out.push(current);
            } else if before >= 0.0 {
                out.push(cross(previous, current, before, now));
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// Where the segment from `p` to `q` crosses an edge, given their signed
/// distances from it.
fn cross(p: (f32, f32), q: (f32, f32), dp: f32, dq: f32) -> (f32, f32) {
    let t = dp / (dp - dq);
    (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };

    fn solid(width: f32, color: Color) -> Border {
        Border {
            width,
            style: BorderStyle::Solid,
            color,
        }
    }

    fn outer() -> Edges {
        Edges {
            left: 10.0,
            top: 10.0,
            right: 110.0,
            bottom: 60.0,
        }
    }

    #[test]
    fn a_border_of_one_colour_is_four_rectangles() {
        let mut steps = Vec::new();
        borders(&mut steps, outer(), &[solid(2.0, RED); 4], 1.0);
        assert_eq!(steps.len(), 4);
        assert!(steps.iter().all(|s| matches!(s, Step::Rect { .. })));
        // The top covers both corners, the sides only what is between.
        let Step::Rect { width, .. } = steps[0] else {
            panic!()
        };
        assert_eq!(width, 100.0);
        let Step::Rect { height, .. } = steps[1] else {
            panic!()
        };
        assert_eq!(height, 46.0);
    }

    #[test]
    fn sides_of_different_colours_meet_on_the_diagonal() {
        let mut steps = Vec::new();
        let mut sides = [solid(4.0, RED); 4];
        sides[LEFT].color = Color::BLACK;
        borders(&mut steps, outer(), &sides, 1.0);
        let polygons = steps
            .iter()
            .filter(|s| matches!(s, Step::Polygon { .. }))
            .count();
        // The top, bottom and left each have a diagonal end.
        assert_eq!(polygons, 3);
    }

    #[test]
    fn inset_and_outset_shade_like_chromium() {
        let grey = Color {
            r: 128,
            g: 128,
            b: 128,
            a: 255,
        };
        assert_eq!(shade(Color::BLACK, TOP, BorderStyle::Inset), Color::BLACK);
        assert_eq!(
            shade(Color::BLACK, BOTTOM, BorderStyle::Inset),
            Color {
                r: 0x54,
                g: 0x54,
                b: 0x54,
                a: 255
            }
        );
        let dark = shade(grey, TOP, BorderStyle::Inset);
        let light = shade(grey, BOTTOM, BorderStyle::Inset);
        assert!(dark.r < grey.r && light.r > grey.r, "{dark:?} {light:?}");
        assert_eq!(shade(grey, TOP, BorderStyle::Outset), light);
    }

    #[test]
    fn dashes_fit_whole_with_one_at_each_end() {
        let gap = best_gap(100.0, 6.0, 3.0);
        let count = (100.0 + gap) / (6.0 + gap);
        assert!((count - count.round()).abs() < 1e-4, "{count}");
        let mut steps = Vec::new();
        let mut sides = [solid(0.0, RED); 4];
        sides[TOP] = Border {
            width: 3.0,
            style: BorderStyle::Dashed,
            color: RED,
        };
        borders(&mut steps, outer(), &sides, 1.0);
        let first = steps.first().unwrap();
        let Step::Pattern(pattern) = first else {
            panic!("{first:?}")
        };
        let mut points = Vec::new();
        pattern.outlines(outer(), |outline| points.extend_from_slice(outline));
        assert!(points.iter().any(|&(x, _)| x == 10.0));
    }

    #[test]
    fn a_groove_too_thin_to_split_is_drawn_in_its_own_colour() {
        let colors = |width: f32| {
            let mut steps = Vec::new();
            let groove = Border {
                width,
                style: BorderStyle::Groove,
                color: RED,
            };
            borders(&mut steps, outer(), &[groove; 4], 1.0);
            steps
                .iter()
                .filter_map(|s| match s {
                    Step::Rect { color, .. } | Step::Polygon { color, .. } => Some(*color),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(colors(1.0).iter().all(|&c| c == RED));
        assert!(colors(2.0).iter().any(|&c| c != RED));
    }

    #[test]
    fn clipping_keeps_what_is_inside() {
        let shape = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let cut = clip(&[(5.0, 5.0), (15.0, 5.0), (15.0, 8.0), (5.0, 8.0)], &shape);
        let xs: Vec<f32> = cut.iter().map(|p| p.0).collect();
        assert!(xs.iter().all(|&x| (5.0..=10.0).contains(&x)), "{cut:?}");
        assert!(clip(&[(20.0, 20.0), (30.0, 20.0), (30.0, 30.0)], &shape).is_empty());
    }

    #[test]
    fn transparent_canvases_are_white() {
        assert_eq!(over_white(Color::TRANSPARENT), Color::WHITE);
        assert_eq!(over_white(RED), RED);
    }
}
