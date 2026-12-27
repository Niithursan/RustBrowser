//! Where a page goes by itself: to the section that an address names, or back to where it
//! was left.
//!
//! The section is the one the HTML standard finds ("find a potential indicated element"):
//! the first element with the ID, else the first `<a>` with the name, for the fragment as it
//! is written and then for what its codes stand for. It counts also when it does not show,
//! and then the page stays where it is, as in Edge.

use crate::Drawing;
use crate::bars::DOWN;
use crate::dom::{Document, Namespace, NodeId};
use crate::image::data;
use crate::lines::Piece;
use crate::planes::Plane;
use crate::style::{Display, Position, Styles};

/// Where a page goes by itself: as long as it loads and the person does not scroll.
#[derive(Clone, Debug)]
pub enum Goal {
    /// Where it was left, once it is that long.
    Position([f32; 2]),
    /// What this fragment names, as written in the address, once it is there.
    Section(String),
}

impl Goal {
    /// The section that an address names, if any.
    pub fn section(address: &str) -> Option<Goal> {
        let (_, fragment) = address.split_once('#')?;
        (!fragment.is_empty()).then(|| Goal::Section(fragment.to_owned()))
    }

    /// The same for a page that is there already, which goes to its top without one.
    pub fn section_or_top(address: &str) -> Goal {
        Goal::section(address).unwrap_or(Goal::Position([0.0; 2]))
    }

    pub fn is_position(&self) -> bool {
        matches!(self, Goal::Position(_))
    }

    /// Where it is, if it is there yet in what is drawn of the page. `across` is how far
    /// the page is scrolled sideways.
    pub fn reached(
        &self,
        drawing: &Drawing,
        document: &Document,
        styles: &Styles,
        across: f32,
    ) -> Option<Reached> {
        let furthest = drawing.furthest;
        let page = |to| Reached {
            page: Some(to),
            boxes: Vec::new(),
        };
        let fragment = match self {
            // Sideways as far as it goes: the page may never be as wide again.
            Goal::Position(to) => {
                return (to[DOWN] <= furthest[DOWN]).then(|| page(Target::both(*to)));
            }
            Goal::Section(fragment) => fragment,
        };
        let order = document.in_order();
        let Some(found) = named(document, &order, fragment) else {
            let is_top = percent_decoded(fragment).eq_ignore_ascii_case("top");
            return is_top.then(|| page(Target::both([0.0; 2])));
        };
        let mut spot = Spot::of(drawing, (document, styles), &order, found)?;
        let (node, _) = order[found];
        spot.top -= styles.of(node).map_or(0.0, |style| style.scroll_margin);
        Some(drawing.bring_into_view(&spot, across))
    }
}

/// How a goal is reached.
pub struct Reached {
    /// `None` if the page itself does not scroll for it.
    pub page: Option<Target>,
    /// How far boxes on the page are scrolled, by their place in
    /// [`crate::layout::LayoutTree::scroll_boxes`].
    pub boxes: Vec<(usize, [f32; 2])>,
}

/// Where to scroll to.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    /// `None` stays where it is sideways, or goes back to where it was.
    pub x: Option<f32>,
    pub y: f32,
}

impl Target {
    pub fn both([x, y]: [f32; 2]) -> Target {
        Target { x: Some(x), y }
    }

    pub fn down(y: f32) -> Target {
        Target { x: None, y }
    }
}

/// Where something starts on its plane, and how wide it is.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub plane: Plane,
}

impl Spot {
    /// Where the element at this place of `order`, the page's nodes, shows. One without
    /// anything to show, such as an empty anchor, is where the next thing on the page is.
    /// `None` if it is not on the page at all.
    fn of(
        drawing: &Drawing,
        (document, styles): (&Document, &Styles),
        order: &[(NodeId, usize)],
        found: usize,
    ) -> Option<Spot> {
        let &(node, _) = order.get(found)?;
        // Nodes before it stay without a place.
        let mut places = vec![usize::MAX; order.iter().map(|(n, _)| n.index() + 1).max()?];
        for (at, (node, _)) in order.iter().enumerate().skip(found) {
            places[node.index()] = at;
        }
        let place_of = |node: NodeId| places.get(node.index()).copied().unwrap_or(usize::MAX);
        // Whether each, or something around it that comes after what is looked for, is out
        // of the flow. What is around it comes before it.
        let mut is_apart = vec![false; order.len()];
        for (at, &(node, _)) in order.iter().enumerate().skip(found) {
            let parent = document.nodes.get(node).and_then(|node| node.parent);
            let position = styles.of(node).map(|style| style.position);
            is_apart[at] = matches!(position, Some(Position::Absolute | Position::Fixed))
                || parent.is_some_and(|parent| is_apart.get(place_of(parent)) == Some(&true));
        }
        let mut nearest = (usize::MAX, None);
        let mut look = |node: NodeId, spot: Spot| {
            let at = place_of(node);
            if at < nearest.0 && (at == found || !is_apart[at]) {
                nearest = (at, Some(spot));
            }
        };
        let tree = &drawing.tree;
        for (index, (block, place)) in tree.boxes.iter().zip(tree.places()).enumerate() {
            if block.pseudo.is_none() {
                let spot = Spot {
                    left: place.left,
                    // As in Edge, one in several columns counts with all its parts.
                    top: place.top + block.highest(),
                    width: block.extent().0,
                    plane: place.plane,
                };
                look(block.node, spot);
            }
            for line in &block.lines {
                for piece in line.pieces.iter() {
                    let (node, x, y, width) = match piece {
                        Piece::Inline(part) if part.source.pseudo.is_none() => {
                            (part.source.node, part.x, part.y, part.width)
                        }
                        Piece::Text(text) if text.pseudo.is_none() => {
                            (text.node, text.x, text.baseline - text.ascent, text.width)
                        }
                        _ => continue,
                    };
                    let spot = Spot {
                        left: place.left + line.x + x,
                        top: place.top + line.y + y,
                        width,
                        plane: tree.inner_plane(index, place.plane),
                    };
                    look(node, spot);
                }
            }
        }
        match nearest {
            (at, spot) if at == found => spot,
            (_, next) => {
                let is_empty = matches!(
                    styles.of(node)?.display,
                    Display::Inline | Display::Column | Display::ColumnGroup
                );
                let shows = is_empty && is_on_page(document, styles, node);
                // After everything on the page is its end.
                let end = Spot {
                    left: 0.0,
                    top: f32::INFINITY,
                    width: 0.0,
                    plane: Plane::PAGE,
                };
                // What comes next does not say where it is sideways.
                shows.then(|| next.map_or(end, |next| Spot { width: 0.0, ..next }))
            }
        }
    }
}

/// Whether nothing around an element keeps it off the page: hidden, or a list of choices,
/// which shows them in its own way.
fn is_on_page(document: &Document, styles: &Styles, node: NodeId) -> bool {
    let parent = |node: &NodeId| document.nodes.get(*node)?.parent;
    std::iter::successors(parent(&node), parent).all(|around| {
        let Some(element) = document.element(around) else {
            return true;
        };
        let shows = styles
            .of(around)
            .is_some_and(|s| s.display != Display::None);
        shows && !element.is(Namespace::Html, "select")
    })
}

/// Where something of this width has to be scrolled to sideways to be seen, by the rules of
/// `scrollIntoView` for "nearest": not at all if it fills the room already.
pub fn scrolled_into_view(start: f32, width: f32, scrolled: f32, room: f32) -> f32 {
    let end = start + width;
    let (before, after) = (start < scrolled, end > scrolled + room);
    match (before, after) {
        (false, false) | (true, true) => scrolled,
        (true, false) if width <= room => start,
        (false, true) if width > room => start,
        _ => end - room,
    }
}

/// The place in `order` of the element that a fragment names.
fn named(document: &Document, order: &[(NodeId, usize)], fragment: &str) -> Option<usize> {
    let first = |wanted: &str| {
        let mut anchor = None;
        for (at, &(node, _)) in order.iter().enumerate() {
            let Some(element) = document.element(node) else {
                continue;
            };
            if element.attribute("id") == Some(wanted) {
                return Some(at);
            }
            if anchor.is_none()
                && element.is(Namespace::Html, "a")
                && element.attribute("name") == Some(wanted)
            {
                anchor = Some(at);
            }
        }
        anchor
    };
    first(fragment).or_else(|| {
        let decoded = percent_decoded(fragment);
        (decoded != fragment).then(|| first(&decoded))?
    })
}

/// What a part of an address stands for once its `%` codes are read. What is no text then
/// has replacement characters in it.
fn percent_decoded(part: &str) -> String {
    let bytes: Vec<u8> = data::percent_decoded(part.bytes()).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_in_a_section_name_are_read() {
        assert_eq!(percent_decoded("hello%20world"), "hello world");
        assert_eq!(percent_decoded("%C3%A9"), "\u{e9}");
        assert_eq!(percent_decoded("a%FFb"), "a\u{fffd}b");
        for as_written in ["%ZZ", "%", "%4"] {
            assert_eq!(percent_decoded(as_written), as_written);
        }
    }
}
