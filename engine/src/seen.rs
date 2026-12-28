//! What a person sees of a page: where each word and picture is, whether it shows, and how
//! well it stands out. For comparing saved pages of real sites with the system engine,
//! whose side of it is measured by `saved-pages/src/layout.js`. What each value means is in
//! `saved-pages/src/recording.rs`; the two have to measure alike.

use crate::Page;
use crate::address::Base;
use crate::dom::{Document, Element, Namespace, NodeId};
use crate::font::{Face, Family, Fonts};
use crate::image::{self, Images};
use crate::layout::LayoutTree;
use crate::lines::{Piece, TextPiece};
use crate::lookup;
use crate::measure::Shape;
use crate::paint::{Clip, Painted, Part};
use crate::planes::{Plane, Unscrolled};
use crate::style::values::Color;
use crate::style::{Size, Styles, is_picture};
use skrifa::MetadataProvider;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// A page in one view. Every place is in CSS pixels from the page's top left corner.
#[derive(Clone, Debug, PartialEq)]
pub struct SeenPage {
    pub quirks: bool,
    /// The page area without its scrollbars, and the whole page.
    pub area: [f32; 2],
    pub page: [f32; 2],
    /// Every text node of the body that is not only white space, in the order of the HTML.
    pub texts: Vec<SeenText>,
    /// Every `<img>` that has a place, in the same order.
    pub pictures: Vec<SeenPicture>,
    /// The addresses of pictures for which the page gives no width, no height or neither,
    /// wherever it has them, also of those without a place.
    pub unsized_pictures: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeenText {
    /// The element it is in.
    pub element: String,
    /// The address, if it is in a link.
    pub link: Option<String>,
    /// It is in a `<footer>`.
    pub in_footer: bool,
    /// The size of its letters.
    pub size: f32,
    /// How its first visible word stands out from the colours behind it, from 1 to 21.
    pub contrast: Option<f32>,
    /// Whether there is a picture behind that word too.
    pub over_picture: bool,
    pub words: Vec<SeenWord>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeenWord {
    /// Empty for the further pieces of a word that is broken over lines.
    pub text: String,
    /// `None` if the word is nowhere, as under `display: none`.
    pub place: Option<SeenPlace>,
    pub boxes: EmptyBoxes,
}

/// Whether empty boxes stand for some of a word's letters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmptyBoxes {
    #[default]
    None,
    /// None of the page's fonts has the letter.
    NoFontHasIt,
    /// Another one has it.
    AnotherFontHasIt,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeenPlace {
    /// Left, top, width and height.
    pub at: [f32; 4],
    pub sight: Sight,
    /// How much of it something around it cuts off, from 0 to 1.
    pub cut: f32,
    /// How much of it is still cut off once the boxes around it are scrolled to it. Only
    /// known for text: for a picture it is the same as `cut`.
    pub cut_for_good: f32,
}

/// What a person sees at the middle of a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sight {
    Shown,
    /// `visibility: hidden`, nothing of its opacity is left, or it has no size.
    Invisible,
    /// Cut off by something around it.
    Cut,
    /// Something else is in front of it.
    Covered,
    /// Beside the page, where nobody can scroll to.
    Outside,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeenPicture {
    /// What its `src` names.
    pub address: String,
    pub alt: Option<String>,
    /// Its own size; `None` for one that is missing.
    pub own: Option<[f32; 2]>,
    pub place: SeenPlace,
}

impl Page {
    /// What a person sees of the page, however far down. `None` before there is anything
    /// to see, or without a viewport.
    pub fn seen(&mut self) -> Option<SeenPage> {
        if !self.shows() {
            return None;
        }
        self.lay_out();
        let drawing = self.drawing.as_ref()?;
        let room = drawing.bars.room();
        let area = [room.width, room.height];
        let page = [0, 1].map(|way| area[way] + drawing.furthest[way]);
        let unscrolled = Unscrolled::new(&drawing.tree.scroll_boxes, self.viewport?.scale);
        let look = Look::new(self, &drawing.tree, &unscrolled, page);
        let (texts, pictures) = look.all(&self.shapes_by_node()?);
        Some(SeenPage {
            quirks: self.document.in_quirks_mode(),
            area: area.map(rounded),
            page: page.map(rounded),
            texts,
            pictures,
            unsized_pictures: look.unsized_pictures(),
        })
    }
}

/// How tall the bands are by which surfaces are found at a point.
const BAND: f32 = 256.0;

/// Something with a colour or a picture that other things can be in front of or behind.
struct Surface {
    node: NodeId,
    /// Its place in the order of painting.
    order: usize,
    /// What shows of it.
    area: Clip,
    /// With the opacity of all that is around it.
    color: [f32; 4],
    has_picture: bool,
    /// Nobody sees what is behind it.
    hides: bool,
}

/// A piece of a text node on one line.
struct Fragment<'a> {
    piece: &'a TextPiece,
    left: f32,
    top: f32,
    clip: Option<Clip>,
    /// What it is on, and what cuts it there.
    plane: Plane,
    plane_clip: Option<Clip>,
    /// Its place in the order of painting, if it is painted.
    order: Option<usize>,
}

struct Look<'a> {
    document: &'a Document,
    styles: &'a Styles,
    fonts: &'a Fonts,
    images: &'a Images,
    base: &'a Base,
    unscrolled: &'a Unscrolled<'a>,
    page: [f32; 2],
    /// By text node, in the order of its text.
    fragments: HashMap<NodeId, Vec<Fragment<'a>>>,
    surfaces: Vec<Surface>,
    /// The surfaces in each [`BAND`] down the page, in the order they are painted.
    bands: Vec<Vec<usize>>,
    canvas: [f32; 4],
    canvas_has_picture: bool,
}

impl<'a> Look<'a> {
    fn new(
        page: &'a Page,
        tree: &'a LayoutTree,
        unscrolled: &'a Unscrolled<'a>,
        size: [f32; 2],
    ) -> Look<'a> {
        let mut look = Look {
            document: &page.document,
            styles: &page.styles,
            fonts: &page.fonts,
            images: &page.images,
            base: &page.base,
            unscrolled,
            page: size,
            fragments: HashMap::new(),
            surfaces: Vec::new(),
            bands: Vec::new(),
            canvas: channels(tree.canvas.color, 1.0),
            canvas_has_picture: tree.canvas.image.image.is_some(),
        };
        let mut opacities = HashMap::new();
        let mut painted_at = HashMap::new();
        for (order, mut item) in tree.painted().into_iter().enumerate() {
            item.clip = unscrolled.cut(item.plane, item.clip);
            if let Part::Text(piece, _) = item.part {
                painted_at.insert(std::ptr::from_ref(piece), order);
            } else {
                look.add_surfaces(order, &item, &mut opacities);
            }
        }
        for (number, surface) in look.surfaces.iter().enumerate() {
            let band = |y: f32| (y.max(0.0) / BAND) as usize;
            let last = band(surface.area.bottom.min(size[1]));
            if look.bands.len() <= last {
                look.bands.resize_with(last + 1, Vec::new);
            }
            for band in look
                .bands
                .iter_mut()
                .take(last + 1)
                .skip(band(surface.area.top))
            {
                band.push(number);
            }
        }
        for (index, (block, place)) in tree.boxes.iter().zip(tree.places()).enumerate() {
            let inner_plane = tree.inner_plane(index, place.plane);
            let clip = unscrolled.cut(inner_plane, place.inner_clip);
            for line in &block.lines {
                for piece in line.pieces.iter() {
                    let Piece::Text(piece) = piece else { continue };
                    if piece.pseudo.is_some() {
                        continue;
                    }
                    let fragment = Fragment {
                        piece,
                        left: place.left + line.x + piece.x,
                        top: place.top + line.y + piece.baseline - piece.ascent,
                        clip,
                        plane: inner_plane,
                        plane_clip: place.inner_clip,
                        order: painted_at.get(&std::ptr::from_ref(piece)).copied(),
                    };
                    look.fragments.entry(piece.node).or_default().push(fragment);
                }
            }
        }
        for fragments in look.fragments.values_mut() {
            fragments.sort_by_key(|fragment| fragment.piece.range.start);
        }
        look
    }

    fn add_surfaces(
        &mut self,
        order: usize,
        item: &Painted<'_>,
        opacities: &mut HashMap<NodeId, f32>,
    ) {
        let mut add = |node: NodeId,
                       corner: (f32, f32),
                       size: (f32, f32),
                       color: Color,
                       picture: bool,
                       all: bool| {
            let opacity = self.opacity(node, opacities);
            let color = channels(color, opacity);
            if color[3] <= 0.0 && !picture {
                return;
            }
            let (left, top) = (item.left + corner.0, item.top + corner.1);
            let mut area = Clip {
                left,
                top,
                right: left + size.0,
                bottom: top + size.1,
            };
            if let Some(clip) = item.clip {
                area.left = area.left.max(clip.left);
                area.top = area.top.max(clip.top);
                area.right = area.right.min(clip.right);
                area.bottom = area.bottom.min(clip.bottom);
            }
            self.surfaces.push(Surface {
                node,
                order,
                area,
                color,
                has_picture: picture,
                hides: opacity >= 0.5 && (all || color[3] >= 0.5 * opacity),
            });
        };
        match item.part {
            Part::Block(block) | Part::Behind(block) => {
                let behind = block.table.iter().flat_map(|table| &table.behind);
                for part in behind {
                    let has_picture = part.image.image.is_some();
                    let node = block.node;
                    add(node, part.corner, part.size, part.color, has_picture, false);
                }
                let shows = !block
                    .table
                    .as_ref()
                    .is_some_and(|table| table.shows_nothing);
                if shows && matches!(item.part, Part::Block(_)) {
                    let size = (block.width, block.height);
                    let has_picture = block.background_image.image.is_some();
                    let node = block.node;
                    add(node, (0.0, 0.0), size, block.background, has_picture, false);
                }
            }
            Part::Inline(part) => {
                let size = (part.width, part.height);
                let has_picture = part.background_image.image.is_some();
                let node = part.source.node;
                add(node, (0.0, 0.0), size, part.background, has_picture, false);
            }
            Part::Picture(picture) => {
                let corner = (picture.left, picture.top);
                let size = (picture.right - picture.left, picture.bottom - picture.top);
                let shows = picture.image.is_some();
                add(picture.node, corner, size, Color::TRANSPARENT, shows, shows);
            }
            Part::Shared(_) | Part::Rules(_) | Part::Text(..) => {}
        }
    }

    /// How much is left of an element's opacity with that of all around it.
    fn opacity(&self, node: NodeId, known: &mut HashMap<NodeId, f32>) -> f32 {
        let mut above = Vec::new();
        let mut next = Some(node);
        let mut opacity = 1.0;
        while let Some(node) = next {
            if let Some(&found) = known.get(&node) {
                opacity = found;
                break;
            }
            above.push(node);
            next = self.parent(node);
        }
        for node in above.into_iter().rev() {
            let own = self.document.element(node).and(self.styles.of(node));
            opacity *= own.map_or(1.0, |style| style.opacity);
            known.insert(node, opacity);
        }
        opacity
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.document.nodes.get(node)?.parent
    }

    fn all(&self, shapes: &HashMap<NodeId, Shape>) -> (Vec<SeenText>, Vec<SeenPicture>) {
        let (mut texts, mut pictures) = (Vec::new(), Vec::new());
        let mut opacities = HashMap::new();
        // Nothing before the body is read, and nothing in elements that only hold data.
        const UNREAD: [&str; 6] = ["script", "style", "template", "textarea", "option", "title"];
        for (node, _) in self.document.in_order() {
            if let Some(element) = self.document.element(node) {
                if is_picture(element)
                    && let Some(shape) = shapes.get(&node)
                {
                    let opacity = self.opacity(node, &mut opacities);
                    pictures.push(SeenPicture {
                        address: self.picture_address(node, element),
                        alt: element.attribute("alt").map(str::to_owned),
                        own: match self.images.of_element(node) {
                            image::Seen::Picture(_, (width, height)) => {
                                Some([width as f32, height as f32])
                            }
                            _ => None,
                        },
                        place: self.picture_place(node, shape, opacity),
                    });
                }
                continue;
            }
            let Some(text) = self.document.text(node) else {
                continue;
            };
            let Some(parent) = self.parent(node) else {
                continue;
            };
            let Some(element) = self.document.element(parent) else {
                continue;
            };
            let is_unread = |name| element.is(Namespace::Html, name);
            if UNREAD.into_iter().any(is_unread)
                || !self.document.nodes.is_within(node, "body")
                || text.chars().all(is_space)
            {
                continue;
            }
            let opacity = self.opacity(parent, &mut opacities);
            let link = lookup::link(self.document, node).map(|(_, written)| {
                let address = self.base.resolve(written);
                address.map_or(written.to_owned(), |a| a.as_str().to_owned())
            });
            let mut seen = SeenText {
                element: element.name.clone(),
                link,
                in_footer: self.document.nodes.is_within(node, "footer"),
                size: self.styles.of(parent).map_or(0.0, |style| style.font_size),
                contrast: None,
                over_picture: false,
                words: Vec::new(),
            };
            for word in words(text) {
                self.add_word(node, text, word, opacity, &mut seen);
            }
            texts.push(seen);
        }
        (texts, pictures)
    }

    /// Adds a word, with an entry for each line it is on.
    fn add_word(
        &self,
        node: NodeId,
        text: &str,
        word: Range<usize>,
        opacity: f32,
        seen: &mut SeenText,
    ) {
        let fragments = self.fragments.get(&node).map_or(&[][..], Vec::as_slice);
        // The pieces that end before the word come first.
        let from = fragments.partition_point(|f| f.piece.range.end <= word.start);
        let mut pieces: Vec<([f32; 4], &Fragment<'_>)> = Vec::new();
        let mut boxes = EmptyBoxes::None;
        for fragment in &fragments[from..] {
            let piece = fragment.piece;
            if piece.range.start >= word.end {
                break;
            }
            let edge = |byte: usize| {
                let mut letters = piece.letters.edges();
                let letter = letters.find(|(at, _)| *at >= byte);
                letter.map_or(piece.width, |(_, x)| x)
            };
            let (start, end) = (edge(word.start), edge(word.end));
            let at = [
                fragment.left + start,
                fragment.top,
                end - start,
                piece.ascent + piece.descent,
            ];
            let shown = word.start.max(piece.range.start)..word.end.min(piece.range.end);
            boxes = boxes.or(self.empty_boxes(text.get(shown).unwrap_or_default(), piece.face));
            match pieces.last_mut() {
                // A word can have several pieces on a line, as for letters of two scripts.
                Some((last, _)) if last[1] == at[1] && (last[0] + last[2] - at[0]).abs() < 0.5 => {
                    last[2] += at[2];
                }
                _ => pieces.push((at, fragment)),
            }
        }
        let written = &text[word];
        if pieces.is_empty() {
            seen.words.push(SeenWord {
                text: written.to_owned(),
                place: None,
                boxes: EmptyBoxes::None,
            });
        }
        for (number, (at, fragment)) in pieces.into_iter().enumerate() {
            let (sight, below) = match fragment.order {
                Some(order) if opacity > 0.0 && at[2] > 0.0 && at[3] > 0.0 => {
                    self.sight(at, fragment.clip, order, node)
                }
                _ => (Sight::Invisible, Vec::new()),
            };
            if sight == Sight::Shown && seen.contrast.is_none() {
                let own = channels(fragment.piece.color, opacity);
                self.stand_out(own, &below, seen);
            }
            seen.words.push(SeenWord {
                text: if number == 0 {
                    written.to_owned()
                } else {
                    String::new()
                },
                place: Some(SeenPlace {
                    at: at.map(rounded),
                    sight,
                    cut: cut(at, fragment.clip),
                    cut_for_good: self.cut_for_good(at, fragment),
                }),
                boxes,
            });
        }
    }

    /// Whether the middle of a place shows, and the surfaces behind it, the nearest first.
    fn sight(
        &self,
        at: [f32; 4],
        clip: Option<Clip>,
        order: usize,
        node: NodeId,
    ) -> (Sight, Vec<&Surface>) {
        let (x, y) = (at[0] + at[2] / 2.0, at[1] + at[3] / 2.0);
        if x < 0.0 || y < 0.0 || x >= self.page[0] || y >= self.page[1] {
            return (Sight::Outside, Vec::new());
        }
        if clip.is_some_and(|clip| !clip.contains(x, y)) {
            return (Sight::Cut, Vec::new());
        }
        let band = self.bands.get((y / BAND) as usize);
        let there = band.into_iter().flatten().rev();
        let there = there.filter_map(|&number| self.surfaces.get(number));
        let (above, below): (Vec<&Surface>, Vec<&Surface>) = there
            .filter(|surface| surface.area.contains(x, y))
            .partition(|surface| surface.order > order);
        let around = self
            .document
            .text(node)
            .and(self.parent(node))
            .unwrap_or(node);
        let in_front = |surface: &&Surface| surface.hides && !self.is_in(surface.node, around);
        if above.iter().any(in_front) {
            return (Sight::Covered, below);
        }
        (Sight::Shown, below)
    }

    fn is_in(&self, node: NodeId, around: NodeId) -> bool {
        let up = std::iter::successors(Some(node), |&node| self.parent(node));
        up.into_iter().any(|node| node == around)
    }

    fn picture_place(&self, node: NodeId, shape: &Shape, opacity: f32) -> SeenPlace {
        let at = shape.at();
        let style = self.styles.of(node);
        let is_visible = style.is_some_and(|style| style.visible) && opacity > 0.0;
        let own = self.surfaces.iter().rfind(|surface| surface.node == node);
        let sight = if !is_visible || at[2] <= 0.0 || at[3] <= 0.0 {
            Sight::Invisible
        } else {
            self.sight(
                at,
                shape.clip,
                own.map_or(usize::MAX, |own| own.order),
                node,
            )
            .0
        };
        SeenPlace {
            at: at.map(rounded),
            sight,
            cut: cut(at, shape.clip),
            cut_for_good: cut(at, shape.clip),
        }
    }

    fn cut_for_good(&self, at: [f32; 4], fragment: &Fragment<'_>) -> f32 {
        let (plane, clip) = (fragment.plane, fragment.plane_clip);
        let area = Clip {
            left: at[0],
            top: at[1],
            right: at[0] + at[2],
            bottom: at[1] + at[3],
        };
        let shown = self.unscrolled.shown_by_scrolling(plane, clip, area);
        share_gone(at, shown)
    }

    fn unsized_pictures(&self) -> Vec<String> {
        let (mut without, mut with) = (Vec::new(), HashSet::new());
        for (node, _) in self.document.in_order() {
            let element = self.document.element(node);
            let Some(element) = element.filter(|element| is_picture(element)) else {
                continue;
            };
            let address = self.picture_address(node, element);
            let style = self.styles.of(node);
            if style.is_some_and(|s| s.width != Size::Auto && s.height != Size::Auto) {
                with.insert(address);
            } else {
                without.push(address);
            }
        }
        without.retain(|address| !with.contains(address));
        without
    }

    fn picture_address(&self, node: NodeId, element: &Element) -> String {
        let written = self.styles.picture_address(self.document, node, element);
        let written = written.unwrap_or_default();
        let address = self.base.resolve(written);
        address.map_or(written.to_owned(), |a| a.as_str().to_owned())
    }

    /// Finds how text of this colour stands out from what is behind it.
    fn stand_out(&self, own: [f32; 4], below: &[&Surface], seen: &mut SeenText) {
        let mut back = [0.0; 4];
        let canvas = (self.canvas, self.canvas_has_picture);
        let surfaces = below.iter().map(|s| (s.color, s.has_picture));
        for (color, has_picture) in surfaces.chain([canvas]) {
            if back[3] >= 0.999 {
                break;
            }
            seen.over_picture |= has_picture;
            back = over(back, color);
        }
        let back = over(back, [255.0, 255.0, 255.0, 1.0]);
        let [front, back] = [light(over(own, back)), light(back)];
        seen.contrast = Some(rounded((front.max(back) + 0.05) / (front.min(back) + 0.05)));
    }

    fn empty_boxes(&self, letters: &str, face: Face) -> EmptyBoxes {
        // Every font has the letters of ASCII, and these show nothing by themselves.
        let shows_nothing = |c: char| {
            matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{feff}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}')
        };
        let has = |face: Face, letter: char| {
            let font = self.fonts.outlines(face);
            font.is_some_and(|font| font.charmap().map(letter).is_some())
        };
        let mut found = EmptyBoxes::None;
        for letter in letters
            .chars()
            .filter(|&c| !c.is_ascii() && !shows_nothing(c))
        {
            if has(face, letter) {
                continue;
            }
            let mut families = [Family::Serif, Family::Sans, Family::Mono].into_iter();
            let elsewhere = families.any(|family| has(Face { family, ..face }, letter));
            found = found.or(if elsewhere {
                EmptyBoxes::AnotherFontHasIt
            } else {
                EmptyBoxes::NoFontHasIt
            });
        }
        found
    }
}

impl EmptyBoxes {
    /// The worse of the two.
    fn or(self, other: EmptyBoxes) -> EmptyBoxes {
        match (self, other) {
            (EmptyBoxes::AnotherFontHasIt, _) | (_, EmptyBoxes::None) => self,
            _ => other,
        }
    }
}

/// To hundredths, as the system engine's side is.
fn rounded(value: f32) -> f32 {
    (value * 100.0).round() / 100.0
}

/// How much of a place is outside of what cuts it. Round corners cut nothing here.
fn cut(at: [f32; 4], clip: Option<Clip>) -> f32 {
    let Some(clip) = clip.filter(|_| at[2] > 0.0 && at[3] > 0.0) else {
        return 0.0;
    };
    let shown = Clip {
        left: at[0].max(clip.left),
        top: at[1].max(clip.top),
        right: (at[0] + at[2]).min(clip.right),
        bottom: (at[1] + at[3]).min(clip.bottom),
    };
    share_gone(at, shown)
}

/// How much smaller the part of a place that shows is.
fn share_gone(at: [f32; 4], shown: Clip) -> f32 {
    if at[2] <= 0.0 || at[3] <= 0.0 {
        return 0.0;
    }
    let (across, down) = (shown.right - shown.left, shown.bottom - shown.top);
    rounded(1.0 - across.max(0.0) * down.max(0.0) / (at[2] * at[3]))
}

fn is_space(letter: char) -> bool {
    matches!(letter, ' ' | '\t' | '\n' | '\r' | '\u{c}')
}

/// Where the words of a text are.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> {
    let mut parts = text.split(is_space);
    let mut at = 0;
    std::iter::from_fn(move || {
        let part = parts.next()?;
        let start = at;
        at += part.len() + 1;
        Some(start..start + part.len())
    })
    .filter(|word| !word.is_empty())
}

fn channels(color: Color, opacity: f32) -> [f32; 4] {
    let Color { r, g, b, a } = color;
    [
        f32::from(r),
        f32::from(g),
        f32::from(b),
        f32::from(a) / 255.0 * opacity,
    ]
}

fn over(front: [f32; 4], back: [f32; 4]) -> [f32; 4] {
    let rest = back[3] * (1.0 - front[3]);
    let alpha = front[3] + rest;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let mix = |i: usize| (front[i] * front[3] + back[i] * rest) / alpha;
    [mix(0), mix(1), mix(2), alpha]
}

/// The relative luminance of WCAG.
fn light([r, g, b, _]: [f32; 4]) -> f32 {
    let part = |value: f32| {
        let share = value / 255.0;
        if share <= 0.040_45 {
            share / 12.92
        } else {
            ((share + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
}

#[cfg(test)]
mod tests;
