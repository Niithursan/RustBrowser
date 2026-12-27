use crate::Viewport;
use crate::layout::LayoutTree;
use crate::layout::tests::laid_out_in;
use crate::paint::Part;

/// Pages with what Edge 159 makes of them on Windows 11. How they were measured is in
/// `engine/tests/edge-columns/README.md`.
const EDGE: &str = include_str!("../../../tests/edge-columns/cases.txt");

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

/// How long a page takes to lay out.
fn time(html: String) -> std::time::Duration {
    let started = std::time::Instant::now();
    page(&html);
    started.elapsed()
}

/// Pages that would take long if anything in a box were looked at again for each column,
/// for each box around it or for each break that is not allowed.
#[test]
fn the_time_for_columns_grows_with_the_page() {
    type Make = fn(usize) -> String;
    let pages: [(&str, usize, Make); 7] = [
        ("thousands of columns", 500, |n| {
            let lines = "<p>x</p>".repeat(n);
            format!("<div style='columns: 1px; column-gap: 0; height: 1px'>{lines}</div>")
        }),
        ("a break before each", 500, |n| {
            let lines = "<p style='break-before: column'>x</p>".repeat(n);
            format!("<div style='columns: 3'>{lines}</div>")
        }),
        ("no break anywhere", 500, |n| {
            let lines = "<p style='break-before: avoid'>x</p>".repeat(n);
            format!("<div style='columns: 3; height: 200px'>{lines}</div>")
        }),
        ("more orphans than lines", 500, |n| {
            let lines = "x<br>".repeat(n);
            format!("<div style='columns: 3; height: 200px; orphans: 99999999'>{lines}</div>")
        }),
        ("many boxes with columns", 200, |n| {
            "<div style='columns: 99999; height: 20px'>a<br>b<br>c</div>".repeat(n)
        }),
        ("boxes out of the flow in many parts", 500, |n| {
            let boxes = "<i style='position: absolute; right: 0'></i>".repeat(n);
            format!(
                "<div style='columns: 1px; column-gap: 0; height: 1px; column-fill: auto'>
                 <div style='position: relative'><div style='height: {}px'></div>{boxes}</div></div>",
                n * 10
            )
        }),
        ("columns in columns", 20, |n| {
            let inner = "<div style='columns: 2'>".repeat(40) + "word word" + &"</div>".repeat(40);
            format!("<div style='columns: 2'>{}</div>", inner.repeat(n))
        }),
    ];
    for (name, few, make) in pages {
        println!("{name}");
        crate::pace::grows_with(few, |n| time(make(n)));
    }
}

/// All boxes of a page together have no more columns and parts than the limits.
#[test]
fn columns_and_parts_have_a_limit() {
    let slices = |boxes: usize, around: usize, height: u32| {
        let inside = "<div>".repeat(around)
            + &format!("<div style='height: {height}px'></div>")
            + &"</div>".repeat(around);
        let one = format!(
            "<div style='columns: 1px; column-gap: 0; height: 1px; column-fill: auto'>{inside}</div>"
        );
        let (tree, _) = page(&one.repeat(boxes));
        tree.boxes
            .iter()
            .map(|block| block.parts().count())
            .sum::<usize>()
    };
    let few = 90_000..=super::MOST_COLUMNS + 300;
    let one = slices(1, 0, 90_000);
    assert!(few.contains(&one), "{one}");
    let taller = slices(1, 0, 9_000_000);
    assert!(few.contains(&taller), "{taller}");
    let many = slices(50, 0, 9_000_000);
    assert!(few.contains(&many), "{many}");
    let deep = slices(1, 200, 9_000);
    assert!(
        (150_000..=super::MOST_PARTS + 300).contains(&deep),
        "{deep}"
    );
}
