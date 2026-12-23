//! Collapsed borders (CSS 2 section 17.6.2): cells beside each other share one border,
//! and the widest that anything there asks for is it.
//!
//! The lines of the grid are cut into edges, one for each column and one for each row,
//! and every box puts its borders on those around it. Which one an edge gets does not
//! depend on how wide anything is, so it is worked out once.

use super::super::snapped_borders;
use crate::flow::table::Grid;
use crate::style::{BOTTOM, Border, BorderStyle, ComputedStyle, LEFT, RIGHT, TOP};
use std::ops::Range;
use std::sync::Arc;

/// The borders of a table that are painted, and how much room they take in each box: half
/// of what is on each side.
#[derive(Debug, Default)]
pub(super) struct Collapsed {
    pub lines: Arc<Vec<Line>>,
    pub table: [f32; 4],
    pub cells: Vec<[f32; 4]>,
}

/// A border along a line of the grid.
#[derive(Clone, Copy, Debug)]
pub(super) struct Line {
    pub border: Border,
    pub across: bool,
    /// Which line of those that go the same way.
    pub at: u32,
    /// The lines that cross it where it starts and where it ends, and how far it goes
    /// past them.
    pub from: u32,
    pub to: u32,
    pub past: [f32; 2],
}

/// The borders of a table that is laid out: they are given their places when they are
/// painted, so that a page only holds them once.
#[derive(Clone, Debug, Default)]
pub struct SharedBorders {
    pub(super) lines: Arc<Vec<Line>>,
    /// Where the lines of the grid are, from the table's corner.
    pub(super) x: Box<[f32]>,
    pub(super) y: Box<[f32]>,
}

/// A border that cells of a table share, from the table's corner.
#[derive(Clone, Copy, Debug)]
pub struct SharedBorder {
    pub border: Border,
    /// It goes from left to right, and else down.
    pub across: bool,
    pub corner: (f32, f32),
    pub size: (f32, f32),
}

impl SharedBorders {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = SharedBorder> {
        self.lines.iter().filter_map(|line| self.placed(line))
    }

    fn placed(&self, line: &Line) -> Option<SharedBorder> {
        let (along, beside) = if line.across {
            (&self.x, &self.y)
        } else {
            (&self.y, &self.x)
        };
        let width = line.border.width;
        let from = along.get(line.from as usize)? - line.past[0];
        let length = along.get(line.to as usize)? + line.past[1] - from;
        let beside = beside.get(line.at as usize)? - width / 2.0;
        let turn = |along: f32, beside: f32| {
            if line.across {
                (along, beside)
            } else {
                (beside, along)
            }
        };
        Some(SharedBorder {
            border: line.border,
            across: line.across,
            corner: turn(from, beside),
            size: turn(length, width),
        })
    }
}

/// What an edge is: nothing, a border, or inside a cell.
type Edge = u32;
const NOTHING: Edge = 0;
const INSIDE: Edge = u32::MAX;

struct Edges {
    columns: usize,
    rows: usize,
    /// Those above each place and the last ones below, and those left of each place and
    /// the last one of each row.
    across: Vec<Edge>,
    down: Vec<Edge>,
    /// What an edge that is not [`NOTHING`] counts from one, four sides for each box. An
    /// earlier box comes before a later one.
    sides: Vec<[Border; 4]>,
}

/// Works out the borders of a table, whose first `columns` have something to put them
/// around.
pub(super) fn collapse<'s>(
    grid: &Grid,
    table: &ComputedStyle,
    style: impl Fn(usize) -> &'s ComputedStyle,
    scale: f32,
    columns: usize,
) -> Collapsed {
    let rows = grid.rows.len();
    let mut edges = Edges {
        columns,
        rows,
        across: vec![NOTHING; columns * (rows + 1)],
        down: vec![NOTHING; (columns + 1) * rows],
        sides: Vec::new(),
    };
    for cell in &grid.cells {
        edges.cover(&cell.columns, cell.rows.clone());
    }
    let mut add = |style: &ComputedStyle, columns: Range<usize>, rows: Range<usize>| {
        edges.add(snapped_borders(style, scale), columns, rows);
    };
    for cell in &grid.cells {
        add(style(cell.flow), cell.columns.clone(), cell.rows.clone());
    }
    for (at, row) in grid.rows.iter().enumerate() {
        add(style(row.flow), 0..columns, at..at + 1);
    }
    for group in &grid.groups {
        add(style(group.flow), 0..columns, group.rows.clone());
    }
    for group in [false, true] {
        for column in grid.column_boxes.iter().filter(|c| c.group == group) {
            if group {
                let end = column.columns.end.min(columns);
                add(style(column.flow), column.columns.start..end, 0..rows);
                continue;
            }
            // One element can stand for several.
            for at in column.columns.clone().take_while(|&at| at < columns) {
                add(style(column.flow), at..at + 1, 0..rows);
            }
        }
    }
    add(table, 0..columns, 0..rows);
    let half = |edge: f32| edge / 2.0;
    let cells = grid.cells.iter();
    let cells = cells.map(|cell| edges.around(&cell.columns, &cell.rows).map(half));
    Collapsed {
        cells: cells.collect(),
        table: edges.around(&(0..columns), &(0..rows)).map(half),
        lines: Arc::new(edges.lines()),
    }
}

impl Edges {
    /// Where the edge above a row is, and the one left of a column.
    fn above(&self, row: usize, column: usize) -> usize {
        row * self.columns + column
    }

    fn left(&self, row: usize, column: usize) -> usize {
        row * (self.columns + 1) + column
    }

    fn cover(&mut self, columns: &Range<usize>, rows: Range<usize>) {
        for row in rows.clone() {
            for column in columns.clone() {
                if row > rows.start {
                    let at = self.above(row, column);
                    self.across[at] = INSIDE;
                }
                if column > columns.start {
                    let at = self.left(row, column);
                    self.down[at] = INSIDE;
                }
            }
        }
    }

    /// Puts the borders of a box on the edges around it, where they win.
    fn add(&mut self, borders: [Border; 4], columns: Range<usize>, rows: Range<usize>) {
        let shows = |side: &Border| side.width > 0.0 || side.style == BorderStyle::Hidden;
        if columns.is_empty() || rows.is_empty() || !borders.iter().any(shows) {
            return;
        }
        // Between two cells there is no inside and outside.
        let borders = borders.map(|side| Border {
            style: match side.style {
                BorderStyle::Outset => BorderStyle::Groove,
                BorderStyle::Inset => BorderStyle::Ridge,
                other => other,
            },
            ..side
        });
        let first = (self.sides.len() * 4 + 1) as Edge;
        self.sides.push(borders);
        for (side, row) in [(TOP, rows.start), (BOTTOM, rows.end)] {
            for column in columns.clone().filter(|_| shows(&borders[side])) {
                let at = self.above(row, column);
                if self.wins(&borders[side], self.across[at]) {
                    self.across[at] = first + side as Edge;
                }
            }
        }
        for (side, column) in [(LEFT, columns.start), (RIGHT, columns.end)] {
            for row in rows.clone().filter(|_| shows(&borders[side])) {
                let at = self.left(row, column);
                if self.wins(&borders[side], self.down[at]) {
                    self.down[at] = first + side as Edge;
                }
            }
        }
    }

    fn border(&self, edge: Edge) -> Option<&Border> {
        if edge == INSIDE {
            return None;
        }
        let at = (edge as usize).checked_sub(1)?;
        self.sides.get(at / 4)?.get(at % 4)
    }

    /// Whether a border takes an edge from what an earlier box put there.
    fn wins(&self, new: &Border, edge: Edge) -> bool {
        if edge == INSIDE {
            return false;
        }
        let Some(old) = self.border(edge) else {
            return true;
        };
        if old.style == BorderStyle::Hidden || new.style == BorderStyle::Hidden {
            return old.style != BorderStyle::Hidden;
        }
        (new.width, rank(new.style)) > (old.width, rank(old.style))
    }

    fn width(&self, edge: Edge) -> f32 {
        self.border(edge).map_or(0.0, |border| border.width)
    }

    /// The widest border on each side of these places.
    fn around(&self, columns: &Range<usize>, rows: &Range<usize>) -> [f32; 4] {
        let mut widest = [0.0f32; 4];
        if self.columns == 0 || self.rows == 0 {
            return widest;
        }
        for (side, row) in [(TOP, rows.start), (BOTTOM, rows.end)] {
            let edges = &self.across[self.above(row, columns.start)..self.above(row, columns.end)];
            widest[side] = edges.iter().fold(0.0, |w, &edge| w.max(self.width(edge)));
        }
        for (side, column) in [(LEFT, columns.start), (RIGHT, columns.end)] {
            let edges = rows.clone().map(|row| self.down[self.left(row, column)]);
            widest[side] = edges.fold(0.0, |w, edge| w.max(self.width(edge)));
        }
        widest
    }

    /// The edges that meet where two lines cross: above, right, below and left of there.
    fn crossing(&self, row: usize, column: usize) -> [Edge; 4] {
        let across = |at: Option<usize>| at.map_or(NOTHING, |at| self.across[self.above(row, at)]);
        let down = |at: Option<usize>| at.map_or(NOTHING, |at| self.down[self.left(at, column)]);
        [
            down(row.checked_sub(1)),
            across((column < self.columns).then_some(column)),
            down((row < self.rows).then_some(row)),
            across(column.checked_sub(1)),
        ]
    }

    /// How far a line goes past where it meets others, and whether it goes through: the
    /// strongest takes the corner, and those of the same box share it.
    fn end(&self, edge: Edge, across: bool, (row, column): (usize, usize)) -> (f32, bool) {
        let meeting = self.crossing(row, column);
        let strength = |edge: Edge| {
            let border = self.border(edge).filter(|border| border.width > 0.0)?;
            let earlier = std::cmp::Reverse((edge - 1) / 4);
            Some((border.width, rank(border.style), earlier))
        };
        let through = !meeting
            .iter()
            .any(|&other| strength(other) > strength(edge));
        let crossing = if across { [0, 2] } else { [1, 3] };
        let width = crossing.map(|at| self.width(meeting[at]));
        let half = width[0].max(width[1]) / 2.0;
        (if through { half } else { -half }, through)
    }

    /// The borders to paint, in the order Chromium paints them.
    fn lines(&self) -> Vec<Line> {
        let mut lines: Vec<Line> = Vec::new();
        // Whether the line that comes to a place from above goes on, and which it is.
        let mut above: Vec<Option<(Edge, usize)>> = vec![None; self.columns + 1];
        for row in 0..=self.rows {
            let mut before = None;
            for (column, above) in above.iter_mut().enumerate() {
                if row < self.rows {
                    let edge = self.down[self.left(row, column)];
                    let (from, to) = ((row, column), (row + 1, column));
                    let last = above.take();
                    *above = self.go_on(&mut lines, last, edge, false, (from, to));
                }
                if column < self.columns {
                    let edge = self.across[self.above(row, column)];
                    let (from, to) = ((row, column), (row, column + 1));
                    before = self.go_on(&mut lines, before.take(), edge, true, (from, to));
                }
            }
        }
        lines.shrink_to_fit();
        lines
    }

    /// Adds an edge to the line before it, `last`, if that is the same border and nothing
    /// cuts it there. Returns the line it is on if that may go on in turn.
    fn go_on(
        &self,
        lines: &mut Vec<Line>,
        last: Option<(Edge, usize)>,
        edge: Edge,
        across: bool,
        (from, to): ((usize, usize), (usize, usize)),
    ) -> Option<(Edge, usize)> {
        let border = *self.border(edge).filter(|border| border.width > 0.0)?;
        let (before, _) = self.end(edge, across, from);
        let (after, through) = self.end(edge, across, to);
        let along = |(row, column): (usize, usize)| if across { column } else { row } as u32;
        let index = match last {
            Some((same, index)) if same == edge => {
                let line = lines.get_mut(index)?;
                (line.to, line.past[1]) = (along(to), after);
                index
            }
            _ => {
                lines.push(Line {
                    border,
                    across,
                    at: if across { from.0 } else { from.1 } as u32,
                    from: along(from),
                    to: along(to),
                    past: [before, after],
                });
                lines.len() - 1
            }
        };
        through.then_some((edge, index))
    }
}

/// Which style wins between borders of the same width.
fn rank(style: BorderStyle) -> u8 {
    match style {
        BorderStyle::None | BorderStyle::Hidden => 0,
        BorderStyle::Inset => 1,
        BorderStyle::Groove => 2,
        BorderStyle::Outset => 3,
        BorderStyle::Ridge => 4,
        BorderStyle::Dotted => 5,
        BorderStyle::Dashed => 6,
        BorderStyle::Solid => 7,
        BorderStyle::Double => 8,
    }
}
