//! The sizes and positions of elements as a script would read them (CSSOM
//! View's `offsetLeft`, `clientWidth` and so on), for the public tests that
//! state them in attributes. Nothing here runs a script.

use crate::Page;
use crate::css::{parser, selector};
use crate::dom::{Namespace, NodeId};
use crate::flow::Source;
use crate::lines::Piece;
use crate::paint::Clip;
use crate::planes::{ScrollBox, Unscrolled};
use crate::style::matching::{Context, Positions, Siblings};
use crate::style::{BOTTOM, LEFT, Position, RIGHT, TOP};
use std::collections::HashMap;

/// An element with its box's measures in CSS pixels, not rounded. All of them
/// are 0 for an element without a box.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measured {
    pub name: String,
    /// Its attributes whose names start with `data-`.
    pub data: Vec<(String, String)>,
    /// From the padding edge of its `offsetParent`, as browsers do: from the
    /// page's corner when that is a body without a position.
    pub offset_left: f32,
    pub offset_top: f32,
    /// The border box.
    pub width: f32,
    pub height: f32,
    /// The padding box without scrollbars, and how far it is inside the border box. All 0 for
    /// inline elements; the root element has the page area's size.
    pub client_left: f32,
    pub client_top: f32,
    pub client_width: f32,
    pub client_height: f32,
}

/// An element's border box on the page, all its parts together.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    /// The corner of its first part, which offsets are measured from.
    first: (f32, f32),
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    /// By side, with the left and top ones those of the first part.
    border: [f32; 4],
    inline: bool,
    /// What cuts its first part.
    pub clip: Option<Clip>,
}

impl Shape {
    /// Left, top, width and height.
    pub fn at(&self) -> [f32; 4] {
        let size = [self.right - self.left, self.bottom - self.top];
        [self.left, self.top, size[0], size[1]]
    }

    fn with(self, other: Shape) -> Shape {
        Shape {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
            ..self
        }
    }
}

impl Page {
    /// Measures what `checkLayout(selectors)` of web-platform-tests looks at:
    /// every element that matches `selectors` with all that is inside it, and
    /// the element around it. Those without a `data-` attribute are left out.
    /// `None` when the engine cannot read the selectors, or without a viewport.
    pub fn measure(&mut self, selectors: &str) -> Option<Vec<Measured>> {
        let selectors = selector::parse_list(&parser::component_values(selectors)).ok()?;
        self.lay_out();
        let shapes = self.shapes_by_node()?;
        let document = &self.document;
        let positions = Positions::build(document);
        let mut siblings = Siblings::default();
        let mut context = Context {
            document,
            positions: &positions,
            siblings: &mut siblings,
            quirks: document.in_quirks_mode(),
        };
        let order = document.in_order();
        let mut inside = vec![false; order.len()];
        let mut wanted = vec![false; order.len()];
        // The place in `order` of each open element, by its depth.
        let mut open: Vec<usize> = Vec::new();
        for (at, &(node, depth)) in order.iter().enumerate() {
            open.truncate(depth);
            let parent = open.last().copied();
            open.push(at);
            let matches = document.element(node).is_some()
                && selectors
                    .iter()
                    .any(|s| s.pseudo_element.is_none() && context.matches(s, node));
            inside[at] = matches || parent.is_some_and(|parent| inside[parent]);
            wanted[at] |= inside[at];
            if let Some(parent) = parent.filter(|_| matches) {
                wanted[parent] = true;
            }
        }
        let wanted = order.iter().zip(wanted).filter(|(_, wanted)| *wanted);
        Some(
            wanted
                .filter_map(|(&(node, _), _)| self.measured(node, &shapes))
                .collect(),
        )
    }

    /// Where the boxes of every element are.
    pub(crate) fn shapes_by_node(&self) -> Option<HashMap<NodeId, Shape>> {
        let tree = &self.drawing.as_ref()?.tree;
        let unscrolled = Unscrolled::new(&tree.scroll_boxes, self.viewport?.scale);
        let mut shapes: HashMap<NodeId, Shape> = HashMap::new();
        let mut add = |node: NodeId, shape: Shape| {
            shapes
                .entry(node)
                .and_modify(|known| *known = known.with(shape))
                .or_insert(shape);
        };
        for (index, (block, place)) in tree.boxes.iter().zip(tree.places()).enumerate() {
            let inner_plane = tree.inner_plane(index, place.plane);
            let inner_clip = unscrolled.cut(inner_plane, place.inner_clip);
            if block.pseudo.is_none() {
                let (right, bottom) = block.extent();
                let highest = block.parts().map(|part| part.y + part.from);
                let shape = Shape {
                    first: (place.left, place.top),
                    left: place.left,
                    top: place.top + highest.fold(0.0, f32::min),
                    right: place.left + right,
                    bottom: place.top + bottom,
                    border: block.border.map(|side| side.width),
                    inline: false,
                    clip: unscrolled.cut(place.plane, place.clip),
                };
                add(block.node, shape);
            }
            for line in &block.lines {
                for piece in line.pieces.iter() {
                    let Piece::Inline(part) = piece else { continue };
                    if part.source.pseudo.is_some() {
                        continue;
                    }
                    let left = place.left + line.x + part.x;
                    let top = place.top + line.y + part.y;
                    let shape = Shape {
                        first: (left, top),
                        left,
                        top,
                        right: left + part.width,
                        bottom: top + part.height,
                        border: part.border.map(|side| side.width),
                        inline: true,
                        clip: inner_clip,
                    };
                    add(part.source.node, shape);
                }
            }
        }
        Some(shapes)
    }

    /// The room that the scrollbars of an element's box take on the right and at the bottom.
    fn bars_of(&self, node: NodeId) -> [f32; 2] {
        let boxes = self.drawing.iter().flat_map(|d| &d.tree.scroll_boxes);
        let mut own = boxes.filter(|shown| shown.source == Source { node, pseudo: None });
        own.next().map_or([0.0; 2], ScrollBox::right_and_bottom_bar)
    }

    fn measured(&self, node: NodeId, shapes: &HashMap<NodeId, Shape>) -> Option<Measured> {
        let element = self.document.element(node)?;
        let attributes = element.attributes.iter();
        let data: Vec<_> = attributes
            .filter(|a| a.namespace.is_none() && a.name.starts_with("data-"))
            .map(|a| (a.name.clone(), a.value.clone()))
            .collect();
        if data.is_empty() {
            return None;
        }
        let mut measured = Measured {
            name: element.name.clone(),
            data,
            ..Measured::default()
        };
        let Some(shape) = shapes.get(&node) else {
            return Some(measured);
        };
        measured.width = shape.right - shape.left;
        measured.height = shape.bottom - shape.top;
        if !element.is(Namespace::Html, "body") {
            let (left, top) = self.offset_origin(node, shapes);
            measured.offset_left = shape.first.0 - left;
            measured.offset_top = shape.first.1 - top;
        }
        if !shape.inline {
            let border = shape.border;
            measured.client_left = border[LEFT];
            measured.client_top = border[TOP];
            let [right, bottom] = self.bars_of(node);
            let width = measured.width - border[LEFT] - border[RIGHT] - right;
            let height = measured.height - border[TOP] - border[BOTTOM] - bottom;
            (measured.client_width, measured.client_height) = (width.max(0.0), height.max(0.0));
        }
        if let Some(viewport) = self.viewport.filter(|_| self.is_root(node)) {
            measured.client_width = viewport.width as f32 / viewport.scale;
            measured.client_height = viewport.height as f32 / viewport.scale;
        }
        Some(measured)
    }

    fn is_root(&self, node: NodeId) -> bool {
        self.parent(node) == Some(self.document.root)
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.document.nodes.get(node)?.parent
    }

    fn position(&self, node: NodeId) -> Position {
        let style = self.styles.of(node);
        style.map_or(Position::Static, |style| style.position)
    }

    /// The point an element's offsets are from: the padding edge of its
    /// `offsetParent`, or the page's corner without one.
    fn offset_origin(&self, node: NodeId, shapes: &HashMap<NodeId, Shape>) -> (f32, f32) {
        const CORNER: (f32, f32) = (0.0, 0.0);
        let position = self.position(node);
        if position == Position::Fixed {
            return CORNER;
        }
        let mut next = self.parent(node);
        while let Some(around) = next {
            next = self.parent(around);
            let Some(element) = self.document.element(around) else {
                continue;
            };
            let is = |name| element.is(Namespace::Html, name);
            let positioned = self.position(around) != Position::Static;
            // In front of the positioned case: browsers do not measure from a
            // body without a position, though it is the `offsetParent`.
            if is("body") && !positioned {
                return CORNER;
            }
            let table = position == Position::Static && ["td", "th", "table"].into_iter().any(is);
            if (positioned || table)
                && let Some(shape) = shapes.get(&around)
            {
                let (left, top) = shape.first;
                return (left + shape.border[LEFT], top + shape.border[TOP]);
            }
        }
        CORNER
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Resources, Viewport};

    /// What `measure` gives for a page at 800x600, by the value of `data-n`.
    fn measure(html: &str, selectors: &str) -> Option<Vec<(String, Measured)>> {
        let resources = Resources {
            fonts: crate::font::shipped(),
            ..Resources::default()
        };
        let html = format!("<!DOCTYPE html>{html}");
        let mut page = Page::load(html.as_bytes(), "test:/x", resources);
        page.set_viewport(Viewport {
            width: 800,
            height: 600,
            scale: 1.0,
            scrollbar: 15,
        });
        let measured = page.measure(selectors)?.into_iter();
        Some(measured.map(|m| (m.data[0].1.clone(), m)).collect())
    }

    fn one(html: &str) -> Measured {
        let mut all = measure(html, "[data-n]").unwrap();
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0).1
    }

    fn offset(html: &str) -> (f32, f32) {
        let m = one(html);
        (m.offset_left, m.offset_top)
    }

    #[test]
    fn a_box_has_its_border_and_padding_sizes() {
        let m = one(
            "<div data-n style='width: 50.5px; height: 20px; padding: 1px 2px; \
             border: 3px solid; border-left-width: 5px'></div>",
        );
        assert_eq!((m.width, m.height), (62.5, 28.0));
        assert_eq!((m.client_left, m.client_top), (5.0, 3.0));
        assert_eq!((m.client_width, m.client_height), (54.5, 22.0));
        let hidden = one("<p data-n style='display: none; width: 9px'>x");
        assert_eq!((hidden.width, hidden.offset_left), (0.0, 0.0));
        let root = measure("<html data-n>x", "html").unwrap().remove(0).1;
        assert_eq!((root.client_width, root.client_height), (800.0, 600.0));
    }

    #[test]
    fn scrollbars_are_no_part_of_the_client_size() {
        let size = |overflow: &str| {
            let style = "width: 100px; height: 60px; border: 2px solid; padding: 1px";
            let m = one(&format!("<div data-n style='{style}; {overflow}'>x</div>"));
            assert_eq!((m.width, m.height), (106.0, 66.0));
            (m.client_width, m.client_height)
        };
        assert_eq!(size("overflow: auto"), (102.0, 62.0));
        assert_eq!(size("overflow: scroll"), (87.0, 47.0));
        assert_eq!(size("overflow: hidden scroll"), (87.0, 62.0));
    }

    #[test]
    fn offsets_are_from_the_offset_parent() {
        let inner = "<div style='padding: 7px'><div data-n>x</div></div>";
        // A body without a position is passed over, its margin counted.
        assert_eq!(offset(inner), (15.0, 15.0));
        let around = |style: &str| format!("<div style='{style}'>{inner}</div>");
        assert_eq!(offset(&around("border: 2px solid")), (17.0, 17.0));
        let positioned = around("border: 2px solid; padding: 3px; position: relative");
        assert_eq!(offset(&positioned), (10.0, 10.0));
        let body = "<body style='position: relative; margin: 9px; border: 1px solid'>";
        assert_eq!(offset(&format!("{body}{inner}")), (7.0, 7.0));
        assert_eq!(
            offset(&around("position: relative").replace(
                "data-n",
                "data-n style='position: fixed; left: 4px; top: 5px'"
            )),
            (4.0, 5.0)
        );
    }

    #[test]
    fn an_inline_element_has_all_its_lines() {
        let m = one(
            "<div style='width: 100px; line-height: 20px; position: relative'>\
             <i style='display: inline-block; width: 60px'></i>\
             <span data-n><i style='display: inline-block; width: 30px'></i> \
             <i style='display: inline-block; width: 70px'></i></span></div>",
        );
        // It starts beside the first box and goes on below it.
        assert_eq!((m.offset_left, m.width), (60.0, 90.0));
        assert!(m.height > 30.0, "{m:?}");
        assert_eq!((m.client_width, m.client_height), (0.0, 0.0));
    }

    #[test]
    fn the_matched_elements_their_contents_and_parents_are_measured() {
        let html = "<main data-n=0><div data-n=1><p class=a data-n=2><b data-n=3>x</b></p>\
                    <p data-n=4></p></div></main>";
        let names = |selectors: &str| {
            let found = measure(html, selectors)?;
            Some(found.into_iter().map(|(n, _)| n).collect::<String>())
        };
        assert_eq!(names(".a").as_deref(), Some("123"));
        assert_eq!(names("b, main").as_deref(), Some("01234"));
        assert_eq!(names(".none").as_deref(), Some(""));
        assert_eq!(names("p:no-such-thing"), None);
        assert_eq!(names("p >"), None);
    }
}
