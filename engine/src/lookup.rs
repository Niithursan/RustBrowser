//! "What is here?": the node and character position at a point of the page.
//! Links use it now; text selection, carets and screen readers can reuse it.

use crate::corners::Rounded;
use crate::css::selector::PseudoElement;
use crate::display::Edges;
use crate::dom::{Document, Namespace, NodeId};
use crate::layout::LayoutTree;
use crate::lines::TextPiece;
use crate::paint::{MOST_ROUND, Painted, Part, RoundNumber};
use crate::planes::{Plane, Positions};
use crate::{Hit, layout};
use std::cmp::Ordering;
use std::collections::HashSet;

/// What is at a point, and which part of it when it is text that the node only
/// generates.
pub struct Found {
    pub hit: Hit,
    pub pseudo: Option<PseudoElement>,
    /// The box it is or is in, in [`LayoutTree::boxes`].
    pub holder: usize,
    /// What the wheel scrolls there: the innermost box that scrolls and is or holds it, or
    /// else what that is on.
    pub plane: Plane,
    /// It is a scrollbar of that box, by its place in [`LayoutTree::scroll_boxes`].
    pub bar: Option<usize>,
}

/// What is at (`x`, `y`) in the page area, in CSS pixels from its top-left
/// corner, when everything is at these positions: the text or box painted last there, or
/// else the root element.
pub fn at(
    tree: &LayoutTree,
    document: &Document,
    in_area: (f32, f32),
    positions: &Positions<'_>,
) -> Option<Found> {
    let mut found = None;
    let rounds = tree.boxes.iter().any(|block| block.corners.is_some());
    let places = if rounds { tree.places() } else { Vec::new() };
    // Whether the round corners of the boxes around something leave this point.
    let left_by = |round: Option<RoundNumber>| {
        let around = |number: &RoundNumber| places.get(number.index())?.round;
        let boxes = std::iter::successors(round, around).take(MOST_ROUND);
        let mut shapes = boxes.map(RoundNumber::index).filter_map(|index| {
            let place = places.get(index)?;
            let shape = tree.cutting_shape(index, place, Edges::from, 1.0)?;
            Some((shape, positions.on(place.plane, in_area)))
        });
        shapes.all(|(shape, (x, y))| shape.contains(x, y))
    };
    for item in tree.painted() {
        let Painted {
            part,
            left,
            top,
            clip,
            round,
            plane,
            holder,
        } = item;
        let (x, y) = positions.on(plane, in_area);
        if clip.is_some_and(|clip| !clip.contains(x, y)) || !positions.shows(plane, in_area) {
            continue;
        }
        let within = |width: f32, height: f32| {
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        };
        let edges = |width: f32, height: f32| Edges {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        // No round corner of its own leaves the point out.
        let shows = |shape: Option<Rounded>| shape.is_none_or(|shape| shape.contains(x, y));
        let hit = match part {
            // The viewport's box is no element's.
            Part::Block(block) => (block.node != document.root
                && within(block.width, block.height)
                && shows(block.rounded(edges(block.width, block.height), 1.0)))
            .then_some((block.node, None, None)),
            Part::Inline(shape) => (within(shape.width, shape.height)
                && shows(shape.rounded(edges(shape.width, shape.height), 1.0)))
            .then_some((shape.source.node, None, None)),
            // They are part of the table and its cells, or of the box with the columns.
            Part::Behind(_) | Part::Shared(_) | Part::Rules(_) => None,
            // Its box is there too, but other boxes can be painted in between.
            Part::Picture(picture) => {
                let across = left + picture.left..left + picture.right;
                let down = top + picture.top..top + picture.bottom;
                let shape = || {
                    let block = tree.boxes.get(holder)?;
                    block.rounded(edges(block.width, block.height), 1.0)
                };
                (across.contains(&x) && down.contains(&y) && shows(shape())).then_some((
                    picture.node,
                    None,
                    None,
                ))
            }
            Part::Text(piece, _) => {
                let baseline = top + piece.baseline;
                let down = baseline - piece.ascent..baseline + piece.descent;
                // Generated text is in no node.
                let offset = || match piece.pseudo {
                    None => position(piece, x - left),
                    Some(_) => None,
                };
                ((left..left + piece.width).contains(&x) && down.contains(&y))
                    .then(|| (piece.node, offset(), piece.pseudo))
            }
        };
        if let Some((node, offset, pseudo)) = hit
            && left_by(round)
        {
            // What is in a box that scrolls is on another plane than the box.
            let own = tree.scroll_box_at(holder);
            let own = own.filter(|&number| Plane::inside(number) != plane);
            found = Some(Found {
                hit: Hit { node, offset },
                pseudo,
                holder,
                plane: own.map_or(plane, Plane::inside),
                bar: own.filter(|&number| positions.is_on_bar(number, in_area)),
            });
        }
    }
    found.or_else(|| {
        let node = layout::root_and_body(document).0?;
        Some(Found {
            hit: Hit { node, offset: None },
            pseudo: None,
            holder: 0,
            plane: Plane::PAGE,
            bar: None,
        })
    })
}

/// A place in the page's text and how far below the top of the page area its line
/// starts, in CSS pixels.
#[derive(Debug)]
pub struct HeldText {
    node: NodeId,
    /// The byte of the node's text.
    at: usize,
    below: f32,
}

impl HeldText {
    /// The node, and the byte of its text.
    pub fn place(&self) -> (NodeId, usize) {
        (self.node, self.at)
    }

    /// The scroll position at which the text is where it was, in this layout. `None` if
    /// the text is not in it.
    pub fn scroll_position(&self, tree: &LayoutTree) -> Option<f32> {
        let after = |piece: &TextPiece| piece.node == self.node && piece.range.end > self.at;
        texts(tree)
            .filter(|(piece, _)| after(piece))
            .min_by_key(|(piece, _)| piece.range.start)
            .map(|(_, top)| top - self.below)
    }
}

/// The text that stays in place when `before`, scrolled `scroll` down in a page area of
/// this `height`, becomes `after`: what is `held` already or else the text at the top, and
/// if `after` does not have that, the nearest text to the top that it has, one in sight if
/// there is any. With it comes its [`HeldText::scroll_position`] in `after`.
pub fn stay(
    held: Option<HeldText>,
    before: &LayoutTree,
    scroll: f32,
    height: f32,
    after: &LayoutTree,
) -> Option<(HeldText, f32)> {
    let at_top = held.or_else(|| text_at_top(before, scroll));
    if let Some(at_top) = at_top
        && let Some(at) = at_top.scroll_position(after)
    {
        return Some((at_top, at));
    }
    let there: HashSet<NodeId> = texts(after).map(|(piece, _)| piece.node).collect();
    let (piece, top) = texts(before)
        .filter(|(piece, _)| there.contains(&piece.node))
        .min_by(|(_, a), (_, b)| {
            let [a, b] = [a, b].map(|top| top - scroll);
            let out_of_sight = |below: f32| !(0.0..height).contains(&below);
            let sight = out_of_sight(a).cmp(&out_of_sight(b));
            sight.then(a.abs().total_cmp(&b.abs()))
        })?;
    let nearest = HeldText {
        node: piece.node,
        at: piece.range.start,
        below: top - scroll,
    };
    let at = nearest.scroll_position(after).unwrap_or(scroll);
    Some((nearest, at))
}

/// The text at the top of a page scrolled `scroll` down. A line cut by the edge gives
/// way to the next one, but not to text further down: what is between them, such as a
/// picture, can change its height. Where no line is cut, it is the nearest text.
pub fn text_at_top(tree: &LayoutTree, scroll: f32) -> Option<HeldText> {
    let height = |piece: &TextPiece| piece.ascent + piece.descent;
    let (mut above, mut next) = (None, None);
    for text in texts(tree) {
        // Of texts at the same height the one painted first.
        let (nearest, nearer) = if text.1 < scroll {
            (&mut above, Ordering::Greater)
        } else {
            (&mut next, Ordering::Less)
        };
        if nearest.is_none_or(|(_, top)| text.1.total_cmp(&top) == nearer) {
            *nearest = Some(text);
        }
    }
    let (piece, top) = match (above, next) {
        (Some((piece, top)), Some(next)) => {
            // How far the text above ends from the edge; less than nothing if it is cut.
            let gone = scroll - (top + height(piece));
            let first = next.1 - scroll;
            let next_line = gone < 0.0 && first < height(piece) - gone;
            if next_line || first < gone {
                next
            } else {
                (piece, top)
            }
        }
        (above, next) => next.or(above)?,
    };
    Some(HeldText {
        node: piece.node,
        at: piece.range.start,
        below: top - scroll,
    })
}

/// The page's own text that scrolls with it, and not in a box, and can be seen, with each
/// piece's top on the page.
fn texts(tree: &LayoutTree) -> impl Iterator<Item = (&TextPiece, f32)> {
    tree.painted().into_iter().filter_map(|item| {
        let Part::Text(piece, _) = item.part else {
            return None;
        };
        let top = item.top + piece.baseline - piece.ascent;
        let bottom = item.top + piece.baseline + piece.descent;
        let (left, right) = (item.left, item.left + piece.width);
        let cut_away = item.clip.is_some_and(|clip| {
            clip.right <= left || clip.left >= right || clip.bottom <= top || clip.top >= bottom
        });
        let own = item.plane == Plane::PAGE && piece.pseudo.is_none();
        (own && right > 0.0 && !cut_away).then_some((piece, top))
    })
}

/// The position between two letters of the piece nearest to `x`, which is from
/// the piece's left edge, as a byte position in the node's text.
pub fn position(piece: &TextPiece, x: f32) -> Option<usize> {
    let edges = piece.letters.iter().copied();
    edges
        .chain([(piece.range.end, piece.width)])
        .min_by(|(_, a), (_, b)| (a - x).abs().total_cmp(&(b - x).abs()))
        .map(|(at, _)| at)
}

/// The link `node` is in: the nearest `<a>` with an address, `node` included.
pub fn link(document: &Document, node: NodeId) -> Option<(NodeId, &str)> {
    let mut next = Some(node);
    while let Some(id) = next {
        if let Some(element) = document.element(id)
            && element.is(Namespace::Html, "a")
            && let Some(address) = element.attribute("href")
        {
            return Some((id, address));
        }
        next = document.nodes.get(id)?.parent;
    }
    None
}

/// Whether the page wants this link opened in a window of its own: its `target`, or that of
/// the first `<base>` with one, names any other than this. There are no others with names.
pub fn wants_window(document: &Document, link: NodeId) -> bool {
    let target = |id: NodeId, name: &str| {
        let element = document.element(id)?;
        let is_named = element.is(Namespace::Html, name);
        element.attribute("target").filter(|_| is_named)
    };
    if document
        .element(link)
        .is_none_or(|element| !element.is(Namespace::Html, "a"))
    {
        return false;
    }
    let of_page = || {
        let mut nodes = document.in_order().into_iter();
        nodes.find_map(|(id, _)| target(id, "base"))
    };
    target(link, "a").or_else(of_page).is_some_and(|target| {
        let this = ["", "_self", "_parent", "_top"];
        !this.iter().any(|name| name.eq_ignore_ascii_case(target))
    })
}

#[cfg(test)]
mod tests {
    use crate::{Hit, Page, Resources, Viewport};
    use std::path::Path;

    fn file(path: &str) -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
    }

    fn page(html: &[u8], scale: u32) -> Page {
        let resources = Resources {
            fonts: crate::font::shipped(),
            style_sheets: vec![],
            images: vec![],
        };
        let mut page = Page::load(html, "rust-browser:test/x", resources);
        assert!(page.set_viewport(Viewport {
            width: 1200 * scale,
            height: 820 * scale,
            scale: scale as f32,
            scrollbar: 0
        }));
        page
    }

    /// What a hit is, for reading: the start of the text and the position in
    /// it, or the element's name.
    fn describe(page: &mut Page, x: f32, y: f32) -> (String, Option<usize>) {
        let Some(Hit { node, offset }) = page.lookup(x, y) else {
            return ("nothing".into(), None);
        };
        let what = match page.document.text(node) {
            Some(text) => text.chars().take(12).collect(),
            None => page.document.element_name(node).unwrap_or("?").to_owned(),
        };
        (what, offset)
    }

    /// The first y down the column at `x` where the lookup finds `text`.
    fn top_of(page: &mut Page, x: f32, text: &str) -> f32 {
        (0..820)
            .map(|y| y as f32)
            .find(|&y| describe(page, x, y).0 == text)
            .unwrap_or_else(|| panic!("no {text:?}"))
    }

    #[test]
    fn the_start_page_gives_its_nodes_and_character_positions() {
        for scale in [1, 2] {
            let mut page = page(&file("pages/start.html"), scale);
            // The heading starts at the body's margins, 48 and 32 pixels in.
            assert_eq!(
                describe(&mut page, 48.5, 45.0),
                ("Own engine t".into(), Some(0))
            );
            assert_eq!(describe(&mut page, 47.0, 45.0).0, "html");
            assert_eq!(describe(&mut page, 800.0, 45.0), ("h1".into(), None));
            // "Boxes" in 18px Arial, at 48 + 6 + 16: B is 12.0 wide and o 10.0.
            let y = top_of(&mut page, 75.0, "Boxes") + 4.0;
            for (x, position) in [
                (70.1, 0),
                (75.5, 0),
                (76.5, 1),
                (86.5, 1),
                (87.5, 2),
                (97.5, 3),
            ] {
                assert_eq!(
                    describe(&mut page, x, y),
                    ("Boxes".into(), Some(position)),
                    "{x}"
                );
            }
            // Beside it in its box, on the box's border, and outside the box.
            assert_eq!(describe(&mut page, 400.0, y), ("div".into(), None));
            assert_eq!(describe(&mut page, 50.0, y), ("div".into(), None));
            assert_eq!(describe(&mut page, 1000.0, y), ("html".into(), None));
        }
    }

    #[test]
    fn the_other_test_pages_give_their_headings() {
        for (name, heading) in [("boxes", "Boxes"), ("rules", "Rules")] {
            let mut page = page(&file(&format!("pages/{name}.html")), 1);
            let found = (0..200).any(|y| {
                (0..100)
                    .any(|x| describe(&mut page, x as f32, y as f32) == (heading.into(), Some(2)))
            });
            assert!(found, "{name}");
        }
    }

    const PLAIN: &str =
        "<!DOCTYPE html><style>body { margin: 0; font-family: monospace; font-size: 10px }</style>";

    /// Liberation Mono is 0.6 of its size wide: 6 pixels a letter here.
    fn plain(contents: &str) -> Page {
        page(format!("{PLAIN}{contents}").as_bytes(), 1)
    }

    #[test]
    fn positions_count_bytes_and_all_the_white_space_drawn_as_one_space() {
        let mut page = plain("é \n  b");
        assert_eq!(describe(&mut page, 1.0, 5.0).1, Some(0));
        assert_eq!(describe(&mut page, 5.0, 5.0).1, Some(2));
        assert_eq!(describe(&mut page, 11.0, 5.0).1, Some(6));
        assert_eq!(describe(&mut page, 17.0, 5.0).1, Some(7));
        assert_eq!(describe(&mut page, 19.0, 5.0).0, "body");
    }

    #[test]
    fn each_line_of_a_text_continues_its_positions() {
        let mut page = plain("<p style='margin: 0; width: 30px'>abcd efgh");
        assert_eq!(describe(&mut page, 1.0, 5.0).1, Some(0));
        assert_eq!(describe(&mut page, 1.0, 17.0).1, Some(5));
        assert_eq!(describe(&mut page, 23.0, 17.0).1, Some(9));
    }

    #[test]
    fn generated_text_belongs_to_its_element() {
        let mut page = plain("<style>p::before { content: 'ab' }</style><p style='margin: 0'>cd");
        assert_eq!(describe(&mut page, 1.0, 5.0), ("p".into(), None));
        assert_eq!(describe(&mut page, 13.0, 5.0), ("cd".into(), Some(0)));
    }

    #[test]
    fn text_in_a_flex_container_belongs_to_its_node() {
        let mut page = plain(
            "<style>div::before { content: 'xy' }</style>\
             <div style='display: flex; gap: 6px'> ab <b>cd</b> ef</div>",
        );
        assert_eq!(describe(&mut page, 1.0, 5.0), ("div".into(), None));
        assert_eq!(describe(&mut page, 19.0, 5.0), (" ab ".into(), Some(1)));
        assert_eq!(describe(&mut page, 37.0, 5.0), ("cd".into(), Some(0)));
        assert_eq!(describe(&mut page, 55.0, 5.0), (" ef".into(), Some(1)));
    }

    #[test]
    fn the_box_painted_last_is_on_top_and_text_is_over_boxes() {
        let mut page = plain(
            "<div style='height: 40px'>text</div><section style='margin-top: -40px; height: 40px'></section>",
        );
        assert_eq!(describe(&mut page, 100.0, 5.0).0, "section");
        assert_eq!(describe(&mut page, 1.0, 5.0).0, "text");
    }

    #[test]
    fn nothing_is_outside_the_page_area() {
        let mut page = plain("x");
        for (x, y) in [
            (-1.0, 5.0),
            (5.0, -1.0),
            (1200.0, 5.0),
            (5.0, 820.0),
            (f32::NAN, 5.0),
            (5.0, f32::INFINITY),
        ] {
            assert_eq!(page.lookup(x, y), None, "{x}, {y}");
        }
        assert_eq!(describe(&mut page, 1199.0, 819.0).0, "html");
    }
}
