use crate::Viewport;
use crate::layout::LayoutTree;
use crate::layout::tests::laid_out_in;
use crate::paint::Part;

/// Pages with what Edge 159 makes of them on Windows 11. How they were measured is in the
/// README beside the script that did it, `engine/tests/edge-columns`.
const EDGE: &str = include_str!("edge.txt");

const START: &str = "<!DOCTYPE html><style>body { margin: 0; font: 10px/20px 'Liberation Mono' }
    p, ul, ol { margin: 0; padding: 0 }</style>";

fn page(html: &str) -> (LayoutTree, Vec<(String, [f32; 4])>) {
    let area = Viewport {
        width: 800,
        height: 600,
        scale: 1.0,
        scrollbar: 15,
    };
    laid_out_in(&format!("{START}{html}"), area)
}

/// The parts of the box that is at `rect`.
fn parts(tree: &LayoutTree, rect: [f32; 4]) -> Vec<Vec<f32>> {
    let places = tree.places();
    let mut boxes = tree.boxes.iter().zip(places);
    let is_it = |of: [f32; 4]| of.iter().zip(rect).all(|(a, b)| a.to_bits() == b.to_bits());
    let found =
        boxes.find(|(block, place)| is_it([place.left, place.top, block.width, block.height]));
    let (block, place) = found.unwrap();
    let part = |part: super::Slice| {
        let top = place.top + part.y + part.from;
        vec![place.left + part.x, top, block.width, part.to - part.from]
    };
    block.parts().map(part).collect()
}

/// Where each piece of text is: its left edge and the top of its letters.
fn text(tree: &LayoutTree) -> Vec<Vec<f32>> {
    let painted = tree.painted();
    let text = painted.iter().filter_map(|item| match item.part {
        Part::Text(piece, _) if piece.bullet.is_none() => {
            Some(vec![item.left, item.top + piece.baseline - piece.ascent])
        }
        _ => None,
    });
    let mut text: Vec<Vec<f32>> = text.collect();
    text.sort_by(|a, b| a.partial_cmp(b).unwrap());
    text
}

fn is_near(got: &[Vec<f32>], wanted: &[Vec<f32>]) -> bool {
    got.len() == wanted.len()
        && got.iter().zip(wanted).all(|(got, wanted)| {
            got.len() == wanted.len() && got.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 0.06)
        })
}

#[test]
fn columns_are_where_edge_has_them() {
    let mut wrong = Vec::new();
    for case in EDGE.split("\n\n") {
        let mut lines = case.lines();
        let (Some(name), Some(html)) = (lines.next(), lines.next()) else {
            continue;
        };
        let (tree, boxes) = page(html);
        for line in lines {
            let (what, numbers) = line.split_once(' ').unwrap_or((line, ""));
            let numbers = numbers.split("; ").filter(|part| !part.is_empty());
            let wanted: Vec<Vec<f32>> = numbers
                .map(|part| part.split(' ').map(|n| n.parse().unwrap()).collect())
                .collect();
            let got = match what {
                "text" => text(&tree),
                "scroll" => {
                    let shown = &tree.scroll_boxes[0];
                    let [width, height] = shown.bars.pixels();
                    let [right, down] = shown.furthest;
                    vec![vec![width as f32 + right, height as f32 + down]]
                }
                id => {
                    let rect = boxes.iter().find(|(name, _)| name == id);
                    rect.map(|(_, rect)| parts(&tree, *rect))
                        .unwrap_or_default()
                }
            };
            if !is_near(&got, &wanted) {
                wrong.push(format!(
                    "{name}\n  {html}\n  {what}: {got:?}\n  Edge: {wanted:?}"
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
