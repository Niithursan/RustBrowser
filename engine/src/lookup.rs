//! "What is here?": the node and character position at a point of the page.
//! Links use it now; text selection, carets and screen readers can reuse it.

use crate::dom::{Document, Namespace, NodeId};
use crate::font::{self, Fonts};
use crate::layout::{LayoutTree, TextPiece};
use crate::style::Styles;
use crate::{Hit, layout};

/// What is at (`x`, `y`) on the page, in CSS pixels from its top-left corner:
/// the topmost text there, or else the topmost box, or else the root element.
/// Text is painted over every box, so it wins over boxes that come after it.
pub fn at(
    tree: &LayoutTree,
    document: &Document,
    styles: &Styles,
    fonts: &Fonts,
    x: f32,
    y: f32,
) -> Option<Hit> {
    let mut text = None;
    let mut inside = None;
    // In painting order, so the last one found is on top: (box, its parent's
    // top-left corner on the page).
    let mut stack = vec![(0usize, 0.0f32, 0.0f32)];
    while let Some((index, parent_x, parent_y)) = stack.pop() {
        let Some(block) = tree.boxes.get(index) else {
            continue;
        };
        let (left, top) = (parent_x + block.x, parent_y + block.y);
        // The first box is the viewport, not an element's.
        if index > 0
            && (left..left + block.width).contains(&x)
            && (top..top + block.height).contains(&y)
        {
            inside = Some(Hit {
                node: block.node,
                offset: None,
            });
        }
        for line in &block.lines {
            let baseline = top + line.y + line.baseline;
            for piece in &line.pieces {
                let from = left + line.x + piece.x;
                if !(from..from + piece.width).contains(&x) {
                    continue;
                }
                let Some(face) = fonts.face(piece.family) else {
                    continue;
                };
                let metrics = font::line_metrics(&face, piece.size);
                if !(baseline - metrics.ascent..baseline + metrics.descent).contains(&y) {
                    continue;
                }
                text = Some(Hit {
                    node: piece.node,
                    // Generated text is in no node.
                    offset: match piece.pseudo {
                        None => position(document, styles, piece, x - from),
                        Some(_) => None,
                    },
                });
            }
        }
        stack.extend(block.children.iter().rev().map(|&child| (child, left, top)));
    }
    text.or(inside).or_else(|| {
        let node = layout::root_and_body(document).0?;
        Some(Hit { node, offset: None })
    })
}

/// The position between two characters of the piece's text nearest to `x`,
/// which is from the piece's left edge, as a byte position in the node's text.
fn position(document: &Document, styles: &Styles, piece: &TextPiece, x: f32) -> Option<usize> {
    let (text, _) = layout::word_text(document, styles, piece.node, piece.pseudo)?;
    let text = text.get(piece.range.clone())?;
    // One glyph for each character, and one for each run of white space.
    let mut in_space = false;
    let starts = text.char_indices().filter_map(|(at, c)| {
        let continues = std::mem::replace(&mut in_space, c.is_whitespace()) && in_space;
        (!continues).then_some(at)
    });
    let edges = piece.glyphs.iter().map(|&(_, at)| at).chain([piece.width]);
    let nearest = starts
        .chain([text.len()])
        .zip(edges)
        .min_by(|(_, a), (_, b)| (a - x).abs().total_cmp(&(b - x).abs()))?;
    Some(piece.range.start + nearest.0)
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

#[cfg(test)]
mod tests {
    use crate::{Fonts, Hit, Page, Resources, Viewport};
    use std::path::Path;

    fn file(path: &str) -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
    }

    fn page(html: &[u8], scale: u32) -> Page {
        let resources = Resources {
            fonts: Fonts {
                serif: file("fonts/LiberationSerif-Regular.ttf"),
                sans: file("fonts/LiberationSans-Regular.ttf"),
                mono: file("fonts/LiberationMono-Regular.ttf"),
            },
            style_sheets: vec![],
        };
        let mut page = Page::load(html, "rust-browser:test/x", resources);
        assert!(page.set_viewport(Viewport {
            width: 1200 * scale,
            height: 820 * scale,
            scale: scale as f32,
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
