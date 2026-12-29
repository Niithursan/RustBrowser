//! Tables (CSS 2 section 17). Where that leaves something open, which is often, this does
//! what Chromium does.
//!
//! A table is laid out on its own, and so are its captions and cells, step by step
//! ([`Step`]):
//!
//! 1. [`Layout::table_start`] finds how wide the columns are ([`columns`]) from what was
//!    measured of the cells before. Then the captions and cells are laid out at those
//!    widths.
//! 2. [`Layout::table_rows`] finds how tall the rows are ([`rows`]).
//! 3. [`Layout::table_end`] puts everything in its place.
//!
//! A cell is laid out again only if something in it goes by its height and that is known
//! ([`Laid::goes_by_height`]). So a table in a table in a table takes no longer with every
//! level, and where it could, what is in a cell is taken over ([`Layout::kept`]) and
//! [`super::AGAIN`] is the limit, as for flex items.
//!
//! The box of a table holds its captions too, above and below what the page calls the
//! table: borders and background are only around the rest ([`TablePart::inset`]).
//! Rows, columns and groups have boxes that show nothing themselves. Each cell paints the
//! backgrounds of those it is in behind its own ([`TablePart::behind`]).

use super::{
    Alone, Ask, Behind, Cost, Known, Layout, Measures, Sizing, Walk, Whole, block_width,
    push_contents,
};
use crate::flow::table::{Cell, ColumnBox, Grid};
use crate::flow::{Content, FlowTree};
use crate::style::{
    AlignKeyword, BOTTOM, BackgroundImage, Border, BorderStyle, BoxSizing, Color, ComputedStyle,
    Size, TOP, TextAlign, VerticalAlign,
};
use borders::{Line, SharedBorders};
use columns::{Columns, Span, Wish};
use rows::{For, Group, Row};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

pub mod borders;
mod columns;
mod rows;

/// The tables of a page whose cells share their borders, by their place in the flow tree.
#[derive(Debug, Default)]
pub(super) struct AllCollapsed {
    /// Their borders.
    tables: HashMap<usize, Arc<Vec<Line>>>,
    /// How much room such borders take on each side of a table or a cell.
    pub edges: HashMap<usize, [f32; 4]>,
}

/// The next thing to do for the innermost table.
#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    /// Of the box of the flow tree at this place, whose box was just opened.
    Start(usize),
    /// A caption to lay out, by its place in [`Grid::captions`].
    Caption(usize),
    CloseCaption(usize),
    /// The same for a cell, by its place in [`Table::cells`].
    Cell(usize, Height),
    CloseCell(usize),
    Rows,
    End,
}

/// Whether it is known how tall the rows are that a cell is laid out in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Height {
    Open,
    Known,
}

/// A table that is being laid out. Its rows, columns and cells are in the order of its
/// [`Grid`].
pub(super) struct Table {
    /// In [`FlowTree::tables`].
    grid: usize,
    /// In [`Layout::boxes`].
    index: usize,
    /// Of its content box.
    width: f32,
    /// What the page says, or what it is made to be.
    height: Option<f64>,
    /// The least it is tall otherwise.
    min_height: f64,
    /// Between columns and between rows.
    gaps: [f64; 2],
    columns: Vec<Place>,
    cells: Vec<Laid>,
    rows: Vec<Row>,
    groups: Vec<Group>,
    /// Where the baseline of each row is that has cells standing on it.
    baselines: Vec<Option<f64>>,
    captions: Vec<Caption>,
    /// Of what was laid out before its cells.
    cost: Cost,
}

/// Where a column, or several that are the same, starts and ends, from the left edge of
/// the table's content box.
#[derive(Clone, Copy, Default)]
struct Place {
    start: f64,
    end: f64,
    /// Of all columns up to this one, so that a cell over many of them need not go through
    /// them: how wide they would be if all were shown, with a gap after each, and how many
    /// are not shown (`visibility: collapse`).
    whole: f64,
    gone: usize,
}

/// Where the rows and groups of a table start and end, from the top of its content box, and
/// where that ends.
struct Stacked {
    rows: Vec<(f64, f64)>,
    groups: Vec<(f64, f64)>,
    end: f64,
}

struct Caption {
    flow: usize,
    below: bool,
    alone: Option<Alone>,
    /// Its left edge from the table's, and its margins above and below.
    x: f32,
    margins: [f32; 2],
}

/// A cell. Lengths are of its border box.
struct Laid {
    sizing: Sizing,
    /// Of its content box.
    width: f32,
    align: Align,
    /// What the page says how tall it is.
    height: Option<f64>,
    /// Something in it goes by how tall it is, and that is known.
    goes_by_height: bool,
    /// How it came out the first time, and what it is now.
    first: Option<Alone>,
    now: Option<Alone>,
}

/// Where the contents of a cell go that is taller than they are.
#[derive(Clone, Copy, PartialEq)]
enum Align {
    Top,
    Middle,
    Bottom,
    Baseline,
}

impl Align {
    fn of(style: &ComputedStyle) -> Align {
        match style.vertical_align {
            VerticalAlign::Keyword(AlignKeyword::Top) => Align::Top,
            VerticalAlign::Keyword(AlignKeyword::Middle) => Align::Middle,
            VerticalAlign::Keyword(AlignKeyword::Bottom) => Align::Bottom,
            // Everything else is for text on a line.
            _ => Align::Baseline,
        }
    }
}

impl Laid {
    /// How tall it has to be.
    fn least(&self) -> f64 {
        self.contents().max(self.height.unwrap_or(0.0))
    }

    /// How tall its contents make it.
    fn contents(&self) -> f64 {
        self.first
            .map_or(0.0, |alone| columns::near_unit(alone.height))
    }

    /// Where its baseline is if its contents are at its top: its first line, or the end of
    /// its contents.
    fn baseline(&self) -> f64 {
        let Some(alone) = self.first else {
            return 0.0;
        };
        let bottom = alone.height - self.sizing.edge(BOTTOM);
        columns::near_unit(alone.first_baseline.unwrap_or(bottom))
    }
}

/// How wide the columns of a table are, and its gaps.
struct Widths {
    columns: Vec<Columns>,
    /// Between columns and between rows. A table without columns has none.
    gaps: [f64; 2],
    fixed: bool,
    /// What the borders and padding of its cell add to a percentage of each column.
    edges: Vec<f64>,
}

impl Widths {
    /// What the gaps take of the table's width, those at its sides included.
    fn between(&self) -> f64 {
        let columns: usize = self.columns.iter().map(|c| c.count).sum();
        if columns == 0 {
            0.0
        } else {
            self.gaps[0] * (columns + 1) as f64
        }
    }
}

impl Layout {
    /// Whether a box of the flow tree is a table.
    pub(super) fn is_table(&self, flow: usize) -> bool {
        self.tree.table(flow).is_some()
    }

    /// Whether the columns of a table do not go by what is in them.
    fn is_fixed(&self, flow: usize) -> bool {
        let style = self.style(flow);
        style.table.fixed && style.width != Size::Auto
    }

    /// Works out the borders of a table if its cells share them.
    pub(super) fn collapse_borders(&mut self, flow: usize) {
        let tree = Arc::clone(&self.tree);
        let style = self.style(flow);
        let Some(grid) = tree.table(flow).filter(|grid| grid.shares) else {
            return;
        };
        // Behind the last cell only columns with a width have something to put them
        // around.
        let fixed = self.is_fixed(flow);
        let wide = |column: &&ColumnBox| match &self.style(column.flow).width {
            Size::Px(width) | Size::Percent(width) => fixed || *width > 0.0,
            Size::Math(_) => true,
            Size::Auto => fixed && !grid.cells.is_empty(),
        };
        let cells = grid.cells.iter().map(|cell| cell.columns.end);
        let beside = grid.column_boxes.iter().filter(wide);
        let columns = cells.chain(beside.map(|column| column.columns.end)).max();
        let Some(columns) = columns else {
            self.collapsed.edges.insert(flow, [0.0; 4]);
            return;
        };
        let style_of = |flow: usize| self.style(flow);
        let shared = borders::collapse(grid, style, style_of, self.area.scale, columns);
        let cells = grid.cells.iter().map(|cell| cell.flow);
        let edges = &mut self.collapsed.edges;
        edges.extend(cells.zip(shared.cells.iter().copied()));
        edges.insert(flow, shared.table);
        self.collapsed.tables.insert(flow, shared.lines);
    }

    /// How wide the contents of a table have to be, and how wide they are when nothing in
    /// them wraps. What percentages add to that is noted in [`Layout::widest`] if only the
    /// table itself goes by it.
    pub(super) fn table_extremes(&mut self, flow: usize) -> (f32, f32) {
        let tree = Arc::clone(&self.tree);
        let Some(grid) = tree.table(flow) else {
            return (0.0, 0.0);
        };
        let widths = self.column_wishes(flow, grid);
        let (least, most) = columns::extremes(&widths.columns, !grid.nested);
        let between = widths.between();
        let edges = self.sizing(flow, None, None).horizontal;
        let least = ((least + between) as f32).max(self.widest_caption(grid) - edges);
        if grid.nested {
            let (_, widest) = columns::extremes(&widths.columns, true);
            if widest > most {
                self.widest.insert(flow, (widest + between) as f32);
            }
        }
        let mut most = ((most + between) as f32).max(least);
        // Chromium has nothing to go by then, and takes all the room there is.
        let style = self.style(flow);
        if style.table.fixed && style.width.has_percentage() {
            most = columns::WIDEST as f32;
        }
        (least, most)
    }

    /// How wide the captions of a table have to be.
    fn widest_caption(&self, grid: &Grid) -> f32 {
        let captions = grid.captions.iter();
        captions
            .map(|&caption| self.outer_extremes(caption).0)
            .fold(0.0, f32::max)
    }

    /// What the cells and column elements of a table ask of its columns.
    fn column_wishes(&self, flow: usize, grid: &Grid) -> Widths {
        let fixed = self.is_fixed(flow);
        let element = |flow: Option<usize>| flow.and_then(|flow| self.column_wish(flow));
        let mut widths = Widths {
            columns: Vec::with_capacity(grid.columns.len()),
            gaps: self.gaps(flow, grid),
            fixed,
            edges: vec![0.0; grid.columns.len()],
        };
        let mut said = Vec::with_capacity(grid.columns.len());
        for column in &grid.columns {
            // As Chromium has it, a column in a group goes by the group's width only when
            // that is no percentage and the table is not fixed.
            let wish = element(column.element).or_else(|| {
                let of_group = element(column.group)?;
                let goes = column.element.is_none() || (!fixed && of_group.set);
                goes.then_some(of_group)
            });
            widths.columns.push(Columns {
                count: match wish {
                    None if !fixed => usize::from(column.starts),
                    Some(wish) if !fixed && !wish.set && wish.percent.is_none() => {
                        usize::from(column.starts)
                    }
                    _ => column.count,
                },
                wish: wish.unwrap_or_default(),
            });
            said.push(wish.is_some());
        }
        if fixed {
            self.first_row_wishes(grid, &said, &mut widths);
        }
        // How many columns there are before each.
        let mut counts = vec![0; grid.columns.len() + 1];
        for (at, column) in grid.columns.iter().enumerate() {
            counts[at + 1] = counts[at] + column.count;
        }
        if widths.columns.iter().all(|columns| columns.count == 0) {
            widths.gaps = [0.0; 2];
        }
        if !fixed {
            let mut spans = self.cell_wishes(grid, &counts, &mut widths);
            columns::add_spans(&mut widths.columns, &mut spans, widths.gaps[0]);
            columns::limit_percent(&mut widths.columns);
        }
        widths
    }

    /// Adds what the cells of the first row ask of the columns of a fixed table that
    /// nothing was `said` about.
    fn first_row_wishes(&self, grid: &Grid, said: &[bool], widths: &mut Widths) {
        let first_row = grid.rows.first().map_or(0..0, |row| row.cells.clone());
        for cell in &grid.cells[first_row] {
            let wish = self.cell_wish(cell.flow, true);
            if !wish.set && wish.percent.is_none() {
                continue;
            }
            let columns = cell.columns.clone();
            let count: usize = grid.columns[columns.clone()].iter().map(|c| c.count).sum();
            let gaps = widths.gaps[0] * (count as f64 - 1.0);
            let edges = self.sizing(cell.flow, None, None).horizontal;
            let content = self.style(cell.flow).box_sizing == BoxSizing::ContentBox;
            for at in columns.filter(|&at| !said[at]) {
                widths.columns[at].wish = Wish {
                    min: 0.0,
                    max: ((wish.max - gaps) / count as f64).max(0.0),
                    percent: wish.percent.map(|percent| percent / count as f64),
                    set: wish.set,
                };
                if content && count == 1 {
                    widths.edges[at] = f64::from(edges);
                }
            }
        }
        // They cannot be any narrower either.
        for column in &mut widths.columns {
            if column.wish.percent.is_none() && column.wish.set {
                column.wish.min = column.wish.max;
            }
        }
    }

    /// Adds what cells in one column ask of it, and returns what those over several do.
    /// `counts` is how many columns there are before each.
    fn cell_wishes(&self, grid: &Grid, counts: &[usize], widths: &mut Widths) -> Vec<Span> {
        // Those that ask for the same in the same columns count once.
        let mut spans: Vec<Span> = Vec::new();
        let mut known: HashMap<(usize, usize, bool, bool), usize> = HashMap::new();
        for cell in &grid.cells {
            let wish = self.cell_wish(cell.flow, false);
            let (from, to) = (cell.columns.start, cell.columns.end);
            let columns = counts[to] - counts[from];
            if columns == 1 {
                widths.columns[from].wish.add(wish);
                continue;
            }
            let kind = (from, to, wish.set, wish.percent.is_some());
            let at = *known.entry(kind).or_insert(spans.len());
            match spans.get_mut(at) {
                Some(span) => span.wish.add(wish),
                None => spans.push(Span {
                    from,
                    to,
                    columns,
                    wish,
                }),
            }
        }
        spans
    }

    fn gaps(&self, flow: usize, grid: &Grid) -> [f64; 2] {
        let table = self.style(flow).table;
        if table.collapses || grid.columns.is_empty() {
            return [0.0; 2];
        }
        table.spacing.map(f64::from)
    }

    /// What a column element or a group of them says about each column.
    fn column_wish(&self, flow: usize) -> Option<Wish> {
        let style = self.style(flow);
        let min = match style.min_width {
            Size::Px(least) => f64::from(least.max(0.0)),
            _ => 0.0,
        };
        let wish = Wish {
            min,
            max: min,
            ..Wish::default()
        };
        match style.width {
            // As Chromium has it, what is only partly a percentage says nothing here.
            Size::Auto | Size::Math(_) => (min > 0.0).then_some(wish),
            Size::Percent(percent) => Some(Wish {
                percent: Some(f64::from(percent.max(0.0))),
                ..wish
            }),
            Size::Px(width) => Some(Wish {
                max: f64::from(width).max(min),
                set: true,
                ..wish
            }),
        }
    }

    fn cell_wish(&self, flow: usize, fixed: bool) -> Wish {
        let sizing = self.sizing(flow, None, None);
        let (least, most) = self.extremes.get(flow).copied().unwrap_or_default();
        // As Chromium has it, text takes a whole number of units.
        let (least, most) = (columns::up_to_unit(least), columns::up_to_unit(most));
        let least = least.min(sizing.max_width);
        let min = if fixed {
            0.0
        } else if self.style(flow).min_width.has_percentage() {
            least
        } else {
            least.max(sizing.min_width)
        };
        let max = sizing.width.unwrap_or(most).min(sizing.max_width).max(min);
        let percent = match self.style(flow).width {
            Size::Percent(percent) => Some(f64::from(percent.max(0.0))),
            _ => None,
        };
        Wish {
            min: f64::from(min + sizing.horizontal),
            max: f64::from(max + sizing.horizontal),
            percent,
            set: sizing.width.is_some() && percent.is_none(),
        }
    }

    pub(super) fn table_step(&mut self, step: Step, walk: &mut Vec<Walk>) {
        let tree = Arc::clone(&self.tree);
        match step {
            Step::Start(flow) => {
                if let Some(grid) = tree.table(flow) {
                    self.table_start(flow, grid, walk);
                }
            }
            Step::Caption(at) => self.open_caption(at, walk),
            Step::CloseCaption(at) => {
                let alone = self.close_alone();
                let caption = self.tables.last_mut().and_then(|t| t.captions.get_mut(at));
                if let Some(caption) = caption {
                    caption.alone = alone;
                }
            }
            Step::Cell(at, height) => self.open_cell(&tree, at, height, walk),
            Step::CloseCell(at) => {
                if let Some(alone) = self.close_alone() {
                    self.cell_made(at, alone);
                }
            }
            Step::Rows | Step::End => {
                let Some(mut table) = self.tables.pop() else {
                    return;
                };
                let Some(grid) = tree.tables.get(table.grid) else {
                    return;
                };
                if matches!(step, Step::Rows) {
                    self.table_rows(&mut table, grid, walk);
                    self.tables.push(table);
                } else {
                    self.table_end(&table, grid);
                }
            }
        }
    }

    /// Makes the boxes of a table's groups, rows and columns, and finds how wide its
    /// columns are.
    fn table_start(&mut self, flow: usize, grid: &Grid, walk: &mut Vec<Walk>) {
        let Some(frame) = self.frames.last() else {
            return;
        };
        let (index, width) = (frame.box_index, frame.content_width);
        let height = frame.height.map(|height| f64::from(frame.clamp(height)));
        let min_height = f64::from(frame.min_height);
        // As Chromium has it, also where the percentage it says is one of nothing.
        let set_height = self.style(flow).height != Size::Auto;
        let widths = self.column_wishes(flow, grid);
        let gaps = widths.gaps;
        let (columns, lost) = self.place_columns(grid, &widths, f64::from(width));
        // It is still as wide as its captions have to be.
        let edges = self.boxes[index].width - width;
        let least = self
            .widest_caption(grid)
            .max(width - lost.max(0.0) as f32 + edges);
        self.boxes[index].width = least.min(width + edges);
        for column in &grid.column_boxes {
            self.add_part(column.flow, index, width);
        }
        for group in &grid.groups {
            let group_at = self.add_part(group.flow, index, width);
            for row in &grid.rows[group.rows.clone()] {
                self.add_part(row.flow, group_at, width);
            }
        }
        let cells = grid.cells.iter();
        let cells =
            cells.map(|cell| self.cell_to_lay_out(cell, &columns, (width, gaps[0]), set_height));
        let cells: Vec<Laid> = cells.collect();
        let captions = grid.captions.iter().map(|&flow| Caption {
            flow,
            below: self.style(flow).table.caption_below,
            alone: None,
            x: 0.0,
            margins: [0.0; 2],
        });
        let captions: Vec<Caption> = captions.collect();
        walk.push(Walk::Table(Step::Rows));
        walk.extend(
            (0..cells.len())
                .rev()
                .map(|at| Walk::Table(Step::Cell(at, Height::Open))),
        );
        walk.extend(
            (0..captions.len())
                .rev()
                .map(|at| Walk::Table(Step::Caption(at))),
        );
        let holder = self.tree.boxes.get(flow);
        self.tables.push(Table {
            grid: holder.and_then(|holder| holder.table).unwrap_or(0),
            index,
            width,
            height,
            min_height,
            gaps,
            columns,
            cells,
            rows: Vec::new(),
            groups: Vec::new(),
            baselines: Vec::new(),
            captions,
            cost: self.flow.cost,
        });
    }

    /// Finds where the columns of a table are, and how much of its width is lost to those
    /// that are not shown.
    fn place_columns(&self, grid: &Grid, widths: &Widths, width: f64) -> (Vec<Place>, f64) {
        let gaps = widths.gaps;
        let room = (width - widths.between()).max(0.0);
        let shared = if widths.fixed {
            columns::fixed(&widths.columns, &widths.edges, room)
        } else {
            columns::share(&widths.columns, room, true)
        };
        let mut places: Vec<Place> = Vec::with_capacity(shared.len());
        let (mut end, mut lost) = (0.0, 0.0);
        for (at, (column, width)) in grid.columns.iter().zip(shared).enumerate() {
            let count = widths.columns[at].count as f64;
            let gone = |flow: Option<usize>| flow.is_some_and(|f| self.style(f).table.gone);
            let gone = gone(column.element) || gone(column.group);
            let takes = count > 0.0 && !gone;
            let start = if takes {
                end + gaps[0]
            } else {
                end.max(gaps[0])
            };
            let across = count * width + (count - 1.0).max(0.0) * gaps[0];
            if takes {
                end = start + across;
            } else if count > 0.0 {
                lost += across + gaps[0];
            }
            let before = places.last().copied().unwrap_or_default();
            let counts = count > 0.0;
            places.push(Place {
                whole: before.whole + if counts { across + gaps[0] } else { 0.0 },
                gone: before.gone + usize::from(gone),
                start,
                end: if takes { end } else { start },
            });
        }
        if places.iter().all(|place| place.end <= place.start) {
            lost -= gaps[0];
        }
        (places, lost)
    }

    /// A cell of a table whose content box is this wide, with such a `gap` between its
    /// `columns`. `set_height` is whether the page says how tall the table is.
    fn cell_to_lay_out(
        &self,
        cell: &Cell,
        columns: &[Place],
        (width, gap): (f32, f64),
        set_height: bool,
    ) -> Laid {
        let style = self.style(cell.flow);
        let mut sizing = self.sizing(cell.flow, Some(width), None);
        // As Chromium has it, what a cell keeps free beside its contents goes by the
        // table without the gaps at its sides, and what it keeps free above and below
        // them by all of it.
        let inner = (width - 2.0 * gap as f32).max(0.0);
        sizing.take_sides(&self.sizing(cell.flow, Some(inner), None));
        let height = sizing.height.map(|height| {
            let edges = sizing.edge(TOP) + sizing.edge(BOTTOM);
            f64::from(height + edges)
        });
        sizing.height = None;
        (sizing.min_height, sizing.max_height) = (0.0, f32::INFINITY);
        // What is not shown still takes part in how tall the cell is.
        let [before, last] = around(columns, &cell.columns);
        let across = (last.whole - before.whole - gap).max(0.0) as f32;
        let holder = self.tree.boxes.get(cell.flow);
        let matters = holder.is_some_and(|holder| holder.height_matters);
        let goes_by_height = matters && (height.is_some() || set_height);
        sizing.finds_height = goes_by_height;
        Laid {
            width: (across - sizing.horizontal).max(0.0),
            sizing,
            align: Align::of(style),
            height,
            goes_by_height,
            first: None,
            now: None,
        }
    }

    /// Adds the box of a row, a column or a group, which gets its place in the end.
    fn add_part(&mut self, flow: usize, parent: usize, width: f32) -> usize {
        let no_border = Border {
            width: 0.0,
            style: BorderStyle::None,
            color: Color::BLACK,
        };
        let sizing = Sizing {
            border: [no_border; 4],
            padding: [0.0; 4],
            bars: [0.0; 2],
            horizontal: 0.0,
            width: None,
            min_width: 0.0,
            max_width: f32::INFINITY,
            height: None,
            definite: false,
            finds_height: false,
            passes_on: None,
            fills: None,
            min_height: 0.0,
            max_height: f32::INFINITY,
        };
        let index = self.add_box(flow, parent, &sizing, (0.0, false), 0.0, (width, None));
        if let Some(part) = self.boxes.get_mut(index) {
            part.table_part().shows_nothing = true;
        }
        index
    }

    fn open_caption(&mut self, at: usize, walk: &mut Vec<Walk>) {
        let Some(table) = self.tables.last() else {
            return;
        };
        let (Some(caption), Some(block)) = (table.captions.get(at), self.boxes.get(table.index))
        else {
            return;
        };
        let (flow, containing) = (caption.flow, (block.width, None));
        let sizing = self.block_sizing(flow, containing);
        let style = self.style(flow);
        let (width, x) = block_width(style, &sizing, containing.0, TextAlign::Start, None);
        let margins = [TOP, BOTTOM].map(|side| style.margin[side].resolve(containing.0));
        if let Some(caption) = self.tables.last_mut().and_then(|t| t.captions.get_mut(at)) {
            (caption.x, caption.margins) = (x, margins);
        }
        self.open_alone(&Ask {
            flow,
            sizing: &sizing,
            width,
            containing,
            again: false,
            repeats: false,
        });
        walk.push(Walk::Table(Step::CloseCaption(at)));
        push_contents(walk, &self.tree, flow);
    }

    /// Lays a cell out at the width of its columns, and at the height of its rows if that is
    /// known, or takes that over.
    fn open_cell(&mut self, tree: &FlowTree, at: usize, height: Height, walk: &mut Vec<Walk>) {
        let known = height == Height::Known;
        let Some(table) = self.tables.last() else {
            return;
        };
        let (Some(grid), Some(laid)) = (tree.tables.get(table.grid), table.cells.get(at)) else {
            return;
        };
        let Some(cell) = grid.cells.get(at) else {
            return;
        };
        let (flow, width) = (cell.flow, laid.width);
        let containing = (table.width, None);
        let sizing = laid.sizing.clone();
        let ask = Ask {
            flow,
            sizing: &sizing,
            width,
            containing,
            again: laid.goes_by_height,
            repeats: known,
        };
        match self.known(flow, &Measures::new(&sizing, width)) {
            Some(Known::Whole(Whole(alone))) => {
                self.shifts[alone.index] = self.shift(flow, self.style(flow), containing);
                self.cell_made(at, alone);
            }
            // Its boxes are only needed at the height it has in the end.
            Some(Known::Size(alone)) if ask.again && !known => self.cell_made(at, alone),
            _ => {
                self.open_alone(&ask);
                walk.push(Walk::Table(Step::CloseCell(at)));
                push_contents(walk, &self.tree, flow);
            }
        }
    }

    fn cell_made(&mut self, at: usize, alone: Alone) {
        if let Some(cell) = self.tables.last_mut().and_then(|t| t.cells.get_mut(at)) {
            cell.first.get_or_insert(alone);
            cell.now = Some(alone);
        }
    }

    /// Finds how tall the rows are, and lays those cells out again where that matters.
    fn table_rows(&mut self, table: &mut Table, grid: &Grid, walk: &mut Vec<Walk>) {
        let gap = table.gaps[1];
        for row in &grid.rows {
            let (made, baseline) = self.row(table, grid, row.flow, row.cells.clone());
            table.rows.push(made);
            table.baselines.push(baseline);
        }
        let mut spanning: Vec<usize> = (0..grid.cells.len())
            .filter(|&at| grid.cells[at].rows.len() > 1)
            .collect();
        spanning.sort_by_key(|&at| grid.cells[at].rows.len());
        let spanning = spanning.into_iter().map(|at| {
            let cell = &grid.cells[at];
            (cell.rows.clone(), table.cells[at].least())
        });
        let spanning: Vec<_> = spanning.collect();
        rows::grow_under(&mut table.rows, &spanning, gap);
        for group in &grid.groups {
            let rows = &mut table.rows[group.rows.clone()];
            let mut left = 100.0f64;
            for percent in rows.iter_mut().filter_map(|row| row.percent.as_mut()) {
                *percent = percent.min(left);
                left -= *percent;
            }
            let (set, percent) = match self.style(group.flow).height {
                Size::Px(height) => (Some(f64::from(height.max(0.0))), None),
                Size::Percent(percent) => (None, Some(f64::from(percent.max(0.0)))),
                Size::Auto | Size::Math(_) => (None, None),
            };
            if let Some(height) = set {
                rows::grow(rows, height, gap, For::Group);
            }
            let height = if group.rows.is_empty() {
                set.unwrap_or(0.0)
            } else {
                rows::height(&table.rows, group.rows.clone(), gap)
            };
            table.groups.push(Group {
                height,
                percent,
                set: set.is_some(),
                body: group.body,
            });
        }
        let wanted = table.height.unwrap_or(0.0).max(table.min_height);
        let shown = grid.groups.iter().filter(|group| !group.rows.is_empty());
        let gaps = gap * (shown.count().max(1) + 1) as f64;
        let groups = &mut table.groups;
        if wanted > 0.0 && !groups.is_empty() {
            let percentages = table.height.is_some();
            if !percentages {
                groups.iter_mut().for_each(|group| group.percent = None);
            }
            rows::grow_groups(groups, wanted - gaps);
            for (group, made) in grid.groups.iter().zip(groups) {
                let rows = &mut table.rows[group.rows.clone()];
                rows::grow(rows, made.height, gap, For::Group);
            }
        }
        walk.push(Walk::Table(Step::End));
        if !table.cells.iter().any(|cell| cell.goes_by_height) {
            return;
        }
        // How far down each row starts, without the gap above the first one.
        let mut tops = vec![0.0; table.rows.len() + 1];
        for (at, row) in table.rows.iter().enumerate() {
            tops[at + 1] = tops[at] + row.height + gap;
        }
        let height = |at: usize| {
            let rows = &grid.cells[at].rows;
            tops[rows.end] - tops[rows.start] - gap
        };
        let goes = |&at: &usize| {
            let cell = &table.cells[at];
            let repeats = cell.first.map_or(0, |first| first.cost.boxes);
            // As Chromium has it, what is in a cell only goes by how tall it is if that is
            // not just as tall as its contents make it.
            let told = cell.height.is_some() || height(at) > cell.least() + columns::UNIT / 2.0;
            cell.goes_by_height && told && self.may_repeat(repeats)
        };
        let again: Vec<usize> = (0..table.cells.len()).filter(goes).collect();
        for &at in again.iter().rev() {
            let height = height(at);
            let sizing = &mut table.cells[at].sizing;
            let edges = sizing.edge(TOP) + sizing.edge(BOTTOM);
            sizing.height = Some((height as f32 - edges).max(0.0));
            sizing.finds_height = false;
            walk.push(Walk::Table(Step::Cell(at, Height::Known)));
        }
    }

    /// How tall a row is by itself, and where the baseline of its cells is.
    fn row(
        &self,
        table: &Table,
        grid: &Grid,
        flow: usize,
        cells: Range<usize>,
    ) -> (Row, Option<f64>) {
        let mut row = Row::default();
        // How far cells reach above and below the baseline they stand on.
        let (mut above, mut below) = (None, f64::NEG_INFINITY);
        for at in cells {
            let (cell, laid) = (&grid.cells[at], &table.cells[at]);
            let least = laid.least();
            let baseline = laid.baseline();
            // One with nothing in it has none.
            let aligned = laid.align == Align::Baseline && !self.is_empty(cell.flow);
            if aligned {
                above = Some(above.unwrap_or(0.0f64).max(baseline));
            }
            if cell.rows.len() > 1 {
                row.spans = true;
                continue;
            }
            if aligned {
                below = below.max(laid.contents() - baseline);
            }
            row.height = row.height.max(least);
            row.set |= laid.height.is_some();
            if let Size::Percent(percent) = self.style(cell.flow).height {
                row.percent = Some(row.percent.unwrap_or(0.0).max(f64::from(percent)));
            }
        }
        if let Some(above) = above {
            // Cells that span more rows only have it reach down to the baseline.
            let below = if below.is_finite() { below } else { 0.0 };
            row.height = row.height.max(above + below);
        }
        match self.style(flow).height {
            Size::Px(height) => {
                row.height = row.height.max(f64::from(height));
                row.set = true;
            }
            Size::Percent(percent) => {
                row.percent = Some(row.percent.unwrap_or(0.0).max(f64::from(percent)));
            }
            Size::Auto | Size::Math(_) => {}
        }
        row.set |= row.percent.is_some();
        (row, above)
    }

    /// Puts everything in its place, and notes where the boxes out of the flow would stand.
    fn table_end(&mut self, table: &Table, grid: &Grid) {
        let Some(frame) = self.frames.last() else {
            return;
        };
        let (parent, flow, left) = (frame.box_index, frame.flow, frame.content_left);
        let edges = (frame.above, frame.below);
        let beside = self.sizing(frame.flow, None, None).horizontal;
        let captions = |below: bool| {
            let captions = table.captions.iter().filter(move |c| c.below == below);
            let height = |c: &Caption| c.alone.map_or(0.0, |alone| alone.height);
            let outer = move |c: &Caption| c.margins[0] + height(c) + c.margins[1];
            captions.map(outer).sum::<f32>()
        };
        let (over, under) = (captions(false), captions(true));
        let top = over + edges.0;
        let gap = table.gaps[1];
        let Stacked { rows, groups, end } = self.stack_rows(table, grid);
        let columns_end = table.columns.iter().map(|c| c.end).fold(0.0, f64::max);
        let first_column = table.gaps[0].min(columns_end);
        let at = |x: f64, y: f64| (left + x as f32, top + y as f32);
        let mut children = Vec::new();
        let (mut above, mut below) = (0.0, top + end as f32 + edges.1);
        if grid.rows.is_empty() {
            let height = table.height.unwrap_or(0.0).max(table.min_height);
            below = top + height.max(end) as f32 + edges.1;
        }
        let grid_bottom = below;
        for caption in &table.captions {
            let y = if caption.below {
                &mut below
            } else {
                &mut above
            };
            children.extend(self.place_caption(caption, y));
        }
        let inner = (end - 2.0 * gap).max(0.0);
        for column in &grid.column_boxes {
            let across = across(&table.columns, &column.columns);
            if let Some(index) = self.box_at(column.flow) {
                let corner = at(across.start, gap.min(end));
                self.boxes[index].place(corner, across.end - across.start, inner);
                children.push(index);
            }
        }
        // The captions may need more than the columns.
        let width = f64::from(self.boxes[parent].width - beside) - 2.0 * table.gaps[0];
        for (group, (start, end)) in grid.groups.iter().zip(&groups) {
            let Some(index) = self.box_at(group.flow) else {
                continue;
            };
            self.boxes[index].place(at(first_column, *start), width, end - start);
            children.push(index);
            for (row, (start, end)) in grid.rows[group.rows.clone()]
                .iter()
                .zip(&rows[group.rows.clone()])
            {
                let Some(row_index) = self.box_at(row.flow) else {
                    continue;
                };
                self.boxes[row_index].place(at(first_column, *start), width, end - start);
                self.boxes[index].children.push(row_index);
                self.boxes[row_index].children =
                    self.place_cells(table, grid, row.cells.clone(), &rows, at);
            }
        }
        self.boxes[parent].children = children;
        self.boxes[parent].table_part().inset = [over, 0.0, under, 0.0];
        let shared = self.collapsed.tables.get(&flow).map(Arc::clone);
        if let Some(lines) = shared.filter(|_| self.boxes[parent].visible) {
            let columns = table.columns.iter().map(|column| column.end);
            let x = std::iter::once(0.0).chain(columns).map(|x| at(x, 0.0).0);
            let rows = rows.iter().map(|row| row.1);
            let y = std::iter::once(0.0).chain(rows).map(|y| at(0.0, y).1);
            let (x, y) = (x.collect(), y.collect());
            self.boxes[parent].table_part().borders = SharedBorders { lines, x, y };
        }
        let height = grid_bottom + under - edges.1;
        if let Some(frame) = self.frames.last_mut() {
            // It is as tall as this in the end, whatever the page says.
            (frame.height, frame.min_height, frame.max_height) = (None, 0.0, f32::INFINITY);
        }
        let baseline = first_baseline(table, grid, rows.first());
        self.flow.first_baseline = baseline.map(|baseline| top + baseline as f32);
        self.flow.cursor = height;
        // Each cell counts once, however often it was laid out.
        self.flow.cost = table.cost;
        let captions = table.captions.iter().filter_map(|caption| caption.alone);
        for alone in table
            .cells
            .iter()
            .filter_map(|cell| cell.now)
            .chain(captions)
        {
            self.flow.cost.add(alone.cost);
        }
        self.drop_kept();
    }

    /// Finds where the rows and groups of a table are.
    fn stack_rows(&self, table: &Table, grid: &Grid) -> Stacked {
        let gap = table.gaps[1];
        let mut rows = Vec::with_capacity(grid.rows.len());
        let mut groups = Vec::with_capacity(grid.groups.len());
        let mut y = 0.0;
        let gone = |flow: usize| self.style(flow).table.gone;
        for (group, made) in grid.groups.iter().zip(&table.groups) {
            // One without rows is only as tall as the page says.
            if group.rows.is_empty() {
                groups.push((y, y + made.height));
                y += made.height;
                continue;
            }
            let start = y + gap;
            let mut at = start;
            let mut end = start;
            for row in group.rows.clone() {
                let height = table.rows.get(row).map_or(0.0, |row| row.height);
                if gone(grid.rows[row].flow) {
                    rows.push((end, end));
                    continue;
                }
                end = at + height;
                rows.push((at, end));
                at = end + gap;
            }
            groups.push((start, end));
            y = end;
        }
        let end = if grid.groups.is_empty() { 0.0 } else { y + gap };
        Stacked { rows, groups, end }
    }

    /// Puts a caption below `y`, which is then below the caption. Returns its box.
    fn place_caption(&mut self, caption: &Caption, y: &mut f32) -> Option<usize> {
        let alone = caption.alone?;
        *y += caption.margins[0];
        if let Some(block) = self.boxes.get_mut(alone.index) {
            (block.x, block.y) = (caption.x, *y);
        }
        *y += alone.height + caption.margins[1];
        Some(alone.index)
    }

    /// Puts the cells of a row in their places, and returns their boxes. `rows` is where
    /// each row starts and ends, and `at` gives a place in the box of the table.
    fn place_cells(
        &mut self,
        table: &Table,
        grid: &Grid,
        cells: Range<usize>,
        rows: &[(f64, f64)],
        at: impl Fn(f64, f64) -> (f32, f32),
    ) -> Vec<usize> {
        let mut children = Vec::with_capacity(cells.len());
        for which in cells {
            let (cell, laid) = (&grid.cells[which], &table.cells[which]);
            let Some(now) = laid.now else {
                continue;
            };
            let column = grid.columns.get(cell.columns.start);
            let row = &grid.rows[cell.rows.start];
            let behind = [
                column.and_then(|column| column.group),
                column.and_then(|column| column.element),
                grid.groups.get(row.group).map(|group| group.flow),
                Some(row.flow),
            ];
            let behind = behind.map(|flow| self.box_at(flow?));
            let parent = behind[3].unwrap_or(table.index);
            // Painted after the borders the table shares out, so not over them.
            let layer = |index: usize| self.boxes.get(index).is_some_and(|b| b.layer.is_some());
            let above = [Some(now.index), behind[2], behind[3]]
                .into_iter()
                .flatten()
                .any(layer);
            let start = rows[cell.rows.start].0;
            let height = (rows[cell.rows.end - 1].1.max(start) - start) as f32;
            let height = if self.style(row.flow).table.gone {
                0.0
            } else {
                height
            };
            let across = across(&table.columns, &cell.columns);
            let corner = at(across.start, start);
            let free = height - now.contents;
            let down = match laid.align {
                Align::Top => 0.0,
                Align::Middle => free / 2.0,
                Align::Bottom => free,
                Align::Baseline if self.is_empty(cell.flow) => 0.0,
                Align::Baseline => {
                    let baseline = table.baselines.get(cell.rows.start).copied().flatten();
                    (baseline.unwrap_or(0.0) - laid.baseline()) as f32
                }
            };
            let down = down.max(0.0);
            if down > 0.0 || self.centred.contains_key(&now.index) {
                self.centred.insert(now.index, down);
            }
            let [before, last] = around(&table.columns, &cell.columns);
            let gone = last.gone - before.gone;
            let style = self.style(cell.flow).table;
            let hidden = style.hides_empty && !style.collapses && self.is_empty(cell.flow);
            let behind = self.behind_cell(behind, corner);
            let shared = self.collapsed.edges.get(&cell.flow).copied();
            let Some(block) = self.boxes.get_mut(now.index) else {
                continue;
            };
            block.parent = parent;
            (block.x, block.y) = corner;
            block.width = (across.end - across.start) as f32;
            block.height = height;
            if let Some(shared) = shared.filter(|_| above) {
                let part = block.table_part();
                (part.inset, part.sharing) = (shared, [0.0; 4]);
            }
            if !behind.is_empty() {
                block.table_part().behind = behind;
            }
            block.clips |= gone > 0;
            block.visible &= gone < cell.columns.len();
            if hidden {
                block.background = Color::TRANSPARENT;
                block.background_image = BackgroundImage::NONE;
                block
                    .border
                    .iter_mut()
                    .for_each(|side| side.color = Color::TRANSPARENT);
            }
            children.push(now.index);
        }
        children
    }

    /// What the boxes of rows, columns and groups show behind the cell at this corner.
    fn behind_cell(&self, parts: [Option<usize>; 4], corner: (f32, f32)) -> Box<[Behind]> {
        let parts = parts.into_iter().filter_map(|part| {
            let part = self.boxes.get(part?)?;
            let shows = part.background.a != 0 || part.background_image.image.is_some();
            shows.then_some(Behind {
                color: part.background,
                image: part.background_image.clone(),
                corner: (part.x - corner.0, part.y - corner.1),
                size: (part.width, part.height),
            })
        });
        parts.collect()
    }

    /// Whether there is nothing in a cell.
    fn is_empty(&self, flow: usize) -> bool {
        let holder = self.tree.boxes.get(flow);
        let out = |content: &Content| matches!(content, Content::Out(_));
        holder.is_some_and(|holder| holder.contents.iter().all(out))
    }
}

/// Where the first baseline of a table is, from the top of its content box: of its first
/// row, or at the end of the lowest contents that could be there.
fn first_baseline(table: &Table, grid: &Grid, first: Option<&(f64, f64)>) -> Option<f64> {
    let (row, &(start, end)) = grid.rows.first().zip(first)?;
    let edges = table.cells[row.cells.clone()].iter();
    let edges = edges.map(|cell| f64::from(cell.sizing.edge(BOTTOM)));
    let height = end - start;
    let lowest = (height - edges.fold(height, f64::min)).max(0.0);
    let baseline = table.baselines.first().copied().flatten();
    Some(start + baseline.unwrap_or(lowest))
}

/// The column before the first of several, and the last of them.
fn around(places: &[Place], columns: &Range<usize>) -> [Place; 2] {
    let at = |end: usize| end.checked_sub(1).and_then(|at| places.get(at));
    [columns.start, columns.end].map(|end| at(end).copied().unwrap_or_default())
}

/// Where several columns are together. None ends further left than the one before it.
fn across(places: &[Place], columns: &Range<usize>) -> Range<f64> {
    let start = places.get(columns.start).map_or(0.0, |first| first.start);
    let [_, last] = around(places, columns);
    start..last.end.max(start)
}

#[cfg(test)]
mod tests {
    use crate::layout::tests::{assert_quirks_rects, assert_rects, rect};

    #[test]
    fn old_attributes_size_a_table_and_its_cells() {
        for (attributes, table, cell) in [
            ("border", [0.0, 0.0, 18.0, 28.0], [3.0, 3.0, 12.0, 22.0]),
            ("border=2", [0.0, 0.0, 20.0, 30.0], [4.0, 4.0, 12.0, 22.0]),
            ("border=0", [0.0, 0.0, 14.0, 24.0], [2.0, 2.0, 10.0, 20.0]),
            (
                "cellpadding=5",
                [0.0, 0.0, 22.0, 32.0],
                [2.0, 2.0, 18.0, 28.0],
            ),
            (
                "cellpadding=0 cellspacing=7",
                [0.0, 0.0, 22.0, 32.0],
                [7.0, 7.0, 8.0, 18.0],
            ),
            ("rules=all", [0.0, 0.0, 10.0, 20.0], [0.0, 0.0, 10.0, 20.0]),
            (
                "border=1 rules=all",
                [0.0, 0.0, 12.0, 22.0],
                [0.5, 0.5, 11.0, 21.0],
            ),
            (
                "frame=void border=1",
                [0.0, 0.0, 16.0, 26.0],
                [2.0, 2.0, 12.0, 22.0],
            ),
            (
                "width=50%",
                [0.0, 0.0, 400.0, 24.0],
                [2.0, 2.0, 396.0, 20.0],
            ),
            (
                "width=200px height=100",
                [0.0, 0.0, 200.0, 100.0],
                [2.0, 2.0, 196.0, 96.0],
            ),
            (
                "align=center width=100",
                [350.0, 0.0, 100.0, 24.0],
                [352.0, 2.0, 96.0, 20.0],
            ),
            (
                "align=right",
                [786.0, 0.0, 14.0, 24.0],
                [788.0, 2.0, 10.0, 20.0],
            ),
        ] {
            let page = format!("<table id=t {attributes}><tr><td id=d>x</table>");
            assert_rects(&page, &[("t", table), ("d", cell)]);
        }
    }

    #[test]
    fn a_group_of_columns_with_a_width_gives_it_to_each() {
        assert_rects(
            "<table cellspacing=0 cellpadding=0><col width=100><col width=50>\
             <colgroup width=70></colgroup><tr><td id=a>x<td id=b>x<td id=c>x</table>",
            &[
                ("a", [0.0, 0.0, 100.0, 18.0]),
                ("b", [100.0, 0.0, 50.0, 18.0]),
                ("c", [150.0, 0.0, 70.0, 18.0]),
            ],
        );
    }

    #[test]
    fn a_form_between_the_parts_of_a_table_takes_no_room() {
        assert_rects(
            "<table id=t cellspacing=0 cellpadding=0><form><tr><form><td id=d>x</table>",
            &[("t", [0.0, 0.0, 8.0, 18.0]), ("d", [0.0, 0.0, 8.0, 18.0])],
        );
        // Elsewhere quirks mode leaves room below one.
        assert_quirks_rects(
            "<form>x</form><div id=x class=t>",
            &[("x", [0.0, 34.0, 10.0, 10.0])],
        );
    }

    #[test]
    fn columns_are_as_wide_as_their_widest_cell_and_rows_as_tall_as_their_tallest() {
        assert_rects(
            "<table id=t>\
             <tr id=r><td id=a><div style='width: 30px; height: 10px'></div><td id=b><div style='width: 50px; height: 20px'></div>\
             <tr id=s><td id=c><div style='width: 40px; height: 10px'></div><td id=d><div style='width: 20px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 100.0, 40.0]),
                ("r", [2.0, 2.0, 96.0, 22.0]),
                ("a", [2.0, 2.0, 42.0, 22.0]),
                ("b", [46.0, 2.0, 52.0, 22.0]),
                ("s", [2.0, 26.0, 96.0, 12.0]),
                ("c", [2.0, 26.0, 42.0, 12.0]),
                ("d", [46.0, 26.0, 52.0, 12.0]),
            ],
        );
        // Without the styles that HTML gives a table.
        assert_rects(
            "<div id=t style='display: table'><div id=r style='display: table-row'><div id=a style='display: table-cell'><div style='width: 30px; height: 10px'></div></div><div id=b style='display: table-cell'><div style='width: 50px; height: 20px'></div></div></div></div>",
            &[
                ("t", [0.0, 0.0, 80.0, 20.0]),
                ("r", [0.0, 0.0, 80.0, 20.0]),
                ("a", [0.0, 0.0, 30.0, 20.0]),
                ("b", [30.0, 0.0, 50.0, 20.0]),
            ],
        );
    }

    #[test]
    fn a_table_with_a_width_shares_it_out_by_how_wide_the_columns_are() {
        assert_rects(
            "<table id=t style='width: 196px'>\
             <tr><td id=a><div style='width: 28px; height: 10px'></div><td id=b><div style='width: 58px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 196.0, 16.0]),
                ("a", [2.0, 2.0, 63.328125, 12.0]),
                ("b", [67.328125, 2.0, 126.671875, 12.0]),
            ],
        );
        // Never narrower than what is in it.
        assert_rects(
            "<table id=t style='width: 20px'>\
             <tr><td id=a><div style='width: 28px; height: 10px'></div><td id=b><div style='width: 58px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 96.0, 16.0]),
                ("a", [2.0, 2.0, 30.0, 12.0]),
                ("b", [34.0, 2.0, 60.0, 12.0]),
            ],
        );
    }

    #[test]
    fn widths_that_the_page_says_come_before_the_rest() {
        assert_rects(
            "<table id=t style='width: 300px'>\
             <tr><td id=a style='width: 50px'><div style='width: 20px; height: 10px'></div><td id=b style='width: 20%'><div style='width: 20px; height: 10px'></div><td id=c><div style='width: 20px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 300.0, 16.0]),
                ("a", [2.0, 2.0, 52.0, 12.0]),
                ("b", [56.0, 2.0, 58.390625, 12.0]),
                ("c", [116.390625, 2.0, 181.60938, 12.0]),
            ],
        );
        // A percentage makes a table without a width as wide as that part of it needs.
        assert_rects(
            "<table id=t>\
             <tr><td id=a style='width: 20%'><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 20px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 116.0, 16.0]),
                ("a", [2.0, 2.0, 22.0, 12.0]),
                ("b", [26.0, 2.0, 88.0, 12.0]),
            ],
        );
        // Only columns with a width get what is left over then.
        assert_rects(
            "<table id=t style='width: 300px'>\
             <tr><td id=a style='width: 50px'><div style='width: 20px; height: 10px'></div><td id=b style='width: 30px'><div style='width: 20px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 300.0, 16.0]),
                ("a", [2.0, 2.0, 182.0, 12.0]),
                ("b", [186.0, 2.0, 112.0, 12.0]),
            ],
        );
        // A minimum counts for columns too, a maximum does not.
        assert_rects(
            "<table id=t><col style='min-width: 50px'><col style='max-width: 5px'>\
             <tr><td id=a><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 20px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 78.0, 16.0]),
                ("a", [2.0, 2.0, 50.0, 12.0]),
                ("b", [54.0, 2.0, 22.0, 12.0]),
            ],
        );
        // More than all of it is all of it.
        assert_rects(
            "<table id=t style='width: 300px'>\
             <tr><td id=a style='width: 80%'><div style='width: 20px; height: 10px'></div><td id=b style='width: 80%'><div style='width: 20px; height: 10px'></div><td id=c><div style='width: 20px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 300.0, 16.0]),
                ("a", [2.0, 2.0, 214.82812, 12.0]),
                ("b", [218.82812, 2.0, 55.171875, 12.0]),
                ("c", [276.0, 2.0, 22.0, 12.0]),
            ],
        );
    }

    #[test]
    fn column_elements_say_how_wide_their_columns_are() {
        assert_rects(
            "<table id=t><colgroup id=g><col id=m style='width: 40px'><col id=n style='width: 60px'></colgroup>\
             <tr id=r><td id=a><div style='width: 10px; height: 10px'></div><td id=b><div style='width: 10px; height: 10px'></div><td id=c><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 120.0, 16.0]),
                ("g", [2.0, 2.0, 102.0, 12.0]),
                ("m", [2.0, 2.0, 40.0, 12.0]),
                ("n", [44.0, 2.0, 60.0, 12.0]),
                ("r", [2.0, 2.0, 116.0, 12.0]),
                ("a", [2.0, 2.0, 40.0, 12.0]),
                ("b", [44.0, 2.0, 60.0, 12.0]),
                ("c", [106.0, 2.0, 12.0, 12.0]),
            ],
        );
        // One can stand for several, and so can a group.
        assert_rects(
            "<table id=t><col id=m span=2 style='width: 40px'><colgroup id=g span=2 style='width: 30px'></colgroup>\
             <tr><td id=a><div style='width: 10px; height: 10px'></div><td id=b><div style='width: 10px; height: 10px'></div><td id=c><div style='width: 10px; height: 10px'></div><td id=d><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 150.0, 16.0]),
                ("m", [2.0, 2.0, 82.0, 12.0]),
                ("g", [86.0, 2.0, 62.0, 12.0]),
                ("a", [2.0, 2.0, 40.0, 12.0]),
                ("b", [44.0, 2.0, 40.0, 12.0]),
                ("c", [86.0, 2.0, 30.0, 12.0]),
                ("d", [118.0, 2.0, 30.0, 12.0]),
            ],
        );
        // A column that no cell is in is only there if it has a width.
        assert_rects(
            "<table id=t><col><col><col style='width: 40px'>\
             <tr><td id=a><div style='width: 10px; height: 10px'></div></table>",
            &[("t", [0.0, 0.0, 58.0, 16.0]), ("a", [2.0, 2.0, 12.0, 12.0])],
        );
        // A percentage of the group is not one of each of its columns.
        assert_rects(
            "<table id=t><colgroup style='width: 60%'><col></colgroup>\
             <tr><td id=a><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 20px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 50.0, 16.0]),
                ("a", [2.0, 2.0, 22.0, 12.0]),
                ("b", [26.0, 2.0, 22.0, 12.0]),
            ],
        );
    }

    #[test]
    fn fixed_tables_go_by_their_first_row() {
        assert_rects(
            "<table id=t style='table-layout: fixed; width: 300px'>\
             <tr><td id=a style='width: 50px'><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 20px; height: 10px'></div><td id=c><div style='width: 20px; height: 10px'></div>\
             <tr><td id=d><div style='width: 200px; height: 10px'></div><td id=e><td id=f></table>",
            &[
                ("t", [0.0, 0.0, 300.0, 30.0]),
                ("a", [2.0, 2.0, 52.0, 12.0]),
                ("b", [56.0, 2.0, 120.0, 12.0]),
                ("c", [178.0, 2.0, 120.0, 12.0]),
                ("d", [2.0, 16.0, 52.0, 12.0]),
                ("e", [56.0, 16.0, 120.0, 12.0]),
                ("f", [178.0, 16.0, 120.0, 12.0]),
            ],
        );
        // Column elements come first.
        assert_rects(
            "<table id=t style='table-layout: fixed; width: 300px'><col style='width: 40px'>\
             <tr><td id=a style='width: 90px'><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 20px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 300.0, 16.0]),
                ("a", [2.0, 2.0, 40.0, 12.0]),
                ("b", [44.0, 2.0, 254.0, 12.0]),
            ],
        );
        // A width over several columns is shared out evenly.
        assert_rects(
            "<table id=t style='table-layout: fixed; width: 300px'>\
             <tr><td id=a colspan=2 style='width: 100px'><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 20px; height: 10px'></div>\
             <tr><td id=c><td id=d><td id=e></table>",
            &[
                ("t", [0.0, 0.0, 300.0, 20.0]),
                ("a", [2.0, 2.0, 102.0, 12.0]),
                ("b", [106.0, 2.0, 192.0, 12.0]),
                ("c", [2.0, 16.0, 50.0, 2.0]),
                ("d", [54.0, 16.0, 50.0, 2.0]),
                ("e", [106.0, 16.0, 192.0, 2.0]),
            ],
        );
        // Percentages past the whole shrink together, with what their cells keep free.
        assert_rects(
            "<table id=t style='table-layout: fixed; width: 300px'>\
             <tr><td id=a colspan=2 style='width: 60%; padding: 0 10px'><td id=b style='width: 60%; padding: 0 10px'><td id=c style='width: 20%; padding: 0 10px'></table>",
            &[
                ("t", [0.0, 0.0, 300.0, 4.0]),
                ("a", [2.0, 2.0, 111.21875, 0.0]),
                ("b", [115.21875, 2.0, 126.796875, 0.0]),
                ("c", [244.01562, 2.0, 53.984375, 0.0]),
            ],
        );
        // Without a width of its own the table is not fixed.
        assert_rects(
            "<table id=t style='table-layout: fixed'>\
             <tr><td id=a style='width: 50px'><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 80px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 140.0, 16.0]),
                ("a", [2.0, 2.0, 52.0, 12.0]),
                ("b", [56.0, 2.0, 82.0, 12.0]),
            ],
        );
    }

    #[test]
    fn cells_over_several_columns_widen_them() {
        assert_rects(
            "<table id=t>\
             <tr><td id=a><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 40px; height: 10px'></div>\
             <tr><td id=c colspan=2><div style='width: 200px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 206.0, 30.0]),
                ("a", [2.0, 2.0, 68.75, 12.0]),
                ("b", [72.75, 2.0, 131.25, 12.0]),
                ("c", [2.0, 16.0, 202.0, 12.0]),
            ],
        );
        // Those without a width first.
        assert_rects(
            "<table id=t>\
             <tr><td id=a style='width: 50px'><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 40px; height: 10px'></div>\
             <tr><td id=c colspan=2><div style='width: 200px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 206.0, 30.0]),
                ("a", [2.0, 2.0, 52.0, 12.0]),
                ("b", [56.0, 2.0, 148.0, 12.0]),
                ("c", [2.0, 16.0, 202.0, 12.0]),
            ],
        );
        // A percentage is shared by the columns without one.
        assert_rects(
            "<table id=t style='width: 400px'>\
             <tr><td id=a style='width: 10%'><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 20px; height: 10px'></div><td id=c><div style='width: 20px; height: 10px'></div>\
             <tr><td id=d colspan=2 style='width: 50%'><div style='width: 20px; height: 10px'></div><td id=e></table>",
            &[
                ("t", [0.0, 0.0, 400.0, 30.0]),
                ("a", [2.0, 2.0, 39.1875, 12.0]),
                ("b", [43.1875, 2.0, 156.79688, 12.0]),
                ("c", [201.98438, 2.0, 196.01562, 12.0]),
                ("d", [2.0, 16.0, 197.98438, 12.0]),
                ("e", [201.98438, 16.0, 196.01562, 12.0]),
            ],
        );
        // Columns that no cell starts in are not there.
        assert_rects(
            "<table id=t>\
             <tr><td id=a colspan=5><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 20px; height: 10px'></div>\
             <tr><td id=c colspan=5><div style='width: 60px; height: 10px'></div><td id=d></table>",
            &[
                ("t", [0.0, 0.0, 90.0, 30.0]),
                ("a", [2.0, 2.0, 62.0, 12.0]),
                ("b", [66.0, 2.0, 22.0, 12.0]),
                ("c", [2.0, 16.0, 62.0, 12.0]),
                ("d", [66.0, 16.0, 22.0, 12.0]),
            ],
        );
        // Each cell goes to the next free column.
        assert_rects(
            "<table id=t>\
             <tr><td id=a rowspan=2><div style='width: 20px; height: 10px'></div><td id=b><div style='width: 20px; height: 10px'></div><td id=c><div style='width: 20px; height: 10px'></div>\
             <tr><td id=d><div style='width: 20px; height: 10px'></div><td id=e><div style='width: 20px; height: 10px'></div><td id=f><div style='width: 20px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 98.0, 30.0]),
                ("a", [2.0, 2.0, 22.0, 26.0]),
                ("b", [26.0, 2.0, 22.0, 12.0]),
                ("c", [50.0, 2.0, 22.0, 12.0]),
                ("d", [26.0, 16.0, 22.0, 12.0]),
                ("e", [50.0, 16.0, 22.0, 12.0]),
                ("f", [74.0, 16.0, 22.0, 12.0]),
            ],
        );
    }

    #[test]
    fn cells_over_several_rows_make_them_taller() {
        assert_rects(
            "<table id=t>\
             <tr id=r><td id=a rowspan=2><div style='width: 10px; height: 100px'></div><td id=b><div style='width: 10px; height: 20px'></div>\
             <tr id=s><td id=c><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 30.0, 106.0]),
                ("r", [2.0, 2.0, 26.0, 64.703125]),
                ("a", [2.0, 2.0, 12.0, 102.0]),
                ("b", [16.0, 2.0, 12.0, 64.703125]),
                ("s", [2.0, 68.703125, 26.0, 35.296875]),
                ("c", [16.0, 68.703125, 12.0, 35.296875]),
            ],
        );
        // Rows with a height only if all have one.
        assert_rects(
            "<table id=t>\
             <tr id=r style='height: 30px'><td id=a rowspan=2><div style='width: 10px; height: 100px'></div><td id=b><div style='width: 10px; height: 20px'></div>\
             <tr id=s><td id=c><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 30.0, 106.0]),
                ("r", [2.0, 2.0, 26.0, 30.0]),
                ("a", [2.0, 2.0, 12.0, 102.0]),
                ("b", [16.0, 2.0, 12.0, 30.0]),
                ("s", [2.0, 34.0, 26.0, 70.0]),
                ("c", [16.0, 34.0, 12.0, 70.0]),
            ],
        );
        // No number means all rows that are left in the group.
        assert_rects(
            "<table id=t>\
             <tbody id=g>\
             <tr id=r><td id=a rowspan=0><div style='width: 10px; height: 10px'></div><td id=b><div style='width: 10px; height: 20px'></div>\
             <tr id=s><td id=c><div style='width: 10px; height: 10px'></div>\
             <tbody id=h>\
             <tr id=u><td id=d><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 30.0, 54.0]),
                ("g", [2.0, 2.0, 26.0, 36.0]),
                ("r", [2.0, 2.0, 26.0, 22.0]),
                ("a", [2.0, 2.0, 12.0, 36.0]),
                ("b", [16.0, 2.0, 12.0, 22.0]),
                ("s", [2.0, 26.0, 26.0, 12.0]),
                ("c", [16.0, 26.0, 12.0, 12.0]),
                ("h", [2.0, 40.0, 26.0, 12.0]),
                ("u", [2.0, 40.0, 26.0, 12.0]),
                ("d", [2.0, 40.0, 12.0, 12.0]),
            ],
        );
        // No cell leaves its group.
        assert_rects(
            "<table id=t>\
             <tbody id=g>\
             <tr id=r><td id=a rowspan=9><div style='width: 10px; height: 90px'></div><td id=b><div style='width: 10px; height: 20px'></div>\
             <tbody id=h>\
             <tr id=u><td id=d><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 30.0, 110.0]),
                ("g", [2.0, 2.0, 26.0, 92.0]),
                ("r", [2.0, 2.0, 26.0, 92.0]),
                ("a", [2.0, 2.0, 12.0, 92.0]),
                ("b", [16.0, 2.0, 12.0, 92.0]),
                ("h", [2.0, 96.0, 26.0, 12.0]),
                ("u", [2.0, 96.0, 26.0, 12.0]),
                ("d", [2.0, 96.0, 12.0, 12.0]),
            ],
        );
        // A row without anything in it stays flat.
        assert_rects(
            "<table id=t>\
             <tr id=r><td id=a rowspan=3><div style='width: 10px; height: 100px'></div><td id=b><div style='width: 10px; height: 20px'></div>\
             <tr id=s>\
             <tr id=u><td id=c><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 30.0, 106.0]),
                ("r", [2.0, 2.0, 26.0, 63.40625]),
                ("a", [2.0, 2.0, 12.0, 102.0]),
                ("b", [16.0, 2.0, 12.0, 63.40625]),
                ("s", [2.0, 67.40625, 26.0, 0.0]),
                ("u", [2.0, 69.40625, 26.0, 34.59375]),
                ("c", [16.0, 69.40625, 12.0, 34.59375]),
            ],
        );
    }

    #[test]
    fn a_height_is_shared_by_the_body_rows() {
        assert_rects(
            "<table id=t style='height: 200px'><thead id=g>\
             <tr><td id=a><div style='width: 10px; height: 10px'></div>\
             <tbody id=h>\
             <tr><td id=b><div style='width: 10px; height: 10px'></div>\
             <tr><td id=c><div style='width: 10px; height: 30px'></div><tfoot id=i>\
             <tr><td id=d><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 16.0, 200.0]),
                ("g", [2.0, 2.0, 12.0, 12.0]),
                ("a", [2.0, 2.0, 12.0, 12.0]),
                ("h", [2.0, 16.0, 12.0, 168.0]),
                ("b", [2.0, 16.0, 12.0, 45.265625]),
                ("c", [2.0, 63.265625, 12.0, 120.734375]),
                ("i", [2.0, 186.0, 12.0, 12.0]),
                ("d", [2.0, 186.0, 12.0, 12.0]),
            ],
        );
        // Rows without a height get it first.
        assert_rects(
            "<table id=t style='height: 200px'>\
             <tr style='height: 20px'><td id=a><div style='width: 10px; height: 10px'></div>\
             <tr><td id=b><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 16.0, 200.0]),
                ("a", [2.0, 2.0, 12.0, 20.0]),
                ("b", [2.0, 24.0, 12.0, 174.0]),
            ],
        );
        // A percentage is one of the table.
        assert_rects(
            "<table id=t style='height: 200px'>\
             <tr style='height: 50%'><td id=a><div style='width: 10px; height: 10px'></div>\
             <tr><td id=b><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 16.0, 200.0]),
                ("a", [2.0, 2.0, 12.0, 98.0]),
                ("b", [2.0, 102.0, 12.0, 96.0]),
            ],
        );
        // Without a height of the table it is nothing.
        assert_rects(
            "<table id=t>\
             <tr style='height: 50%'><td id=a><div style='width: 10px; height: 10px'></div>\
             <tr><td id=b><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 16.0, 30.0]),
                ("a", [2.0, 2.0, 12.0, 12.0]),
                ("b", [2.0, 16.0, 12.0, 12.0]),
            ],
        );
        // A second header group is like a body.
        assert_rects(
            "<table id=t style='height: 100px'><thead id=g>\
             <tr><td id=a><div style='width: 10px; height: 10px'></div><thead id=h>\
             <tr><td id=b><div style='width: 10px; height: 10px'></div></table>",
            &[
                ("t", [0.0, 0.0, 16.0, 100.0]),
                ("g", [2.0, 2.0, 12.0, 12.0]),
                ("a", [2.0, 2.0, 12.0, 12.0]),
                ("h", [2.0, 16.0, 12.0, 82.0]),
                ("b", [2.0, 16.0, 12.0, 82.0]),
            ],
        );
    }

    #[test]
    fn header_groups_come_first_and_footer_groups_last() {
        assert_rects(
            "<table id=t><tfoot id=g>\
             <tr><td id=a><div style='width: 10px; height: 10px'></div>\
             <tbody id=h>\
             <tr><td id=b><div style='width: 10px; height: 20px'></div><thead id=i>\
             <tr><td id=c><div style='width: 10px; height: 30px'></div></table>",
            &[
                ("t", [0.0, 0.0, 16.0, 74.0]),
                ("g", [2.0, 60.0, 12.0, 12.0]),
                ("a", [2.0, 60.0, 12.0, 12.0]),
                ("h", [2.0, 36.0, 12.0, 22.0]),
                ("b", [2.0, 36.0, 12.0, 22.0]),
                ("i", [2.0, 2.0, 12.0, 32.0]),
                ("c", [2.0, 2.0, 12.0, 32.0]),
            ],
        );
    }

    #[test]
    fn cells_put_their_contents_where_vertical_align_says() {
        assert_rects(
            "<table id=t>\
             <tr><td id=a><div id=i class=t></div><td id=b style='vertical-align: top'><div id=j class=t></div><td id=c style='vertical-align: bottom'><div id=k class=t></div><td id=d><div style='width: 10px; height: 60px'></div></table>",
            &[
                ("t", [0.0, 0.0, 58.0, 66.0]),
                ("a", [2.0, 2.0, 12.0, 62.0]),
                ("i", [3.0, 28.0, 10.0, 10.0]),
                ("b", [16.0, 2.0, 12.0, 62.0]),
                ("j", [17.0, 3.0, 10.0, 10.0]),
                ("c", [30.0, 2.0, 12.0, 62.0]),
                ("k", [31.0, 53.0, 10.0, 10.0]),
                ("d", [44.0, 2.0, 12.0, 62.0]),
            ],
        );
        // On the baseline of the row the first lines stand on each other.
        assert_rects(
            "<table id=t>\
             <tr style='vertical-align: baseline'><td id=a style='padding-top: 30px'><i id=i></i><td id=b><i id=j></i><td id=c><div id=k class=t></div></table>",
            &[
                ("t", [0.0, 0.0, 224.0, 53.0]),
                ("a", [2.0, 2.0, 102.0, 49.0]),
                ("i", [3.0, 32.0, 100.0, 10.0]),
                ("b", [106.0, 2.0, 102.0, 49.0]),
                ("j", [107.0, 32.0, 100.0, 10.0]),
                ("c", [210.0, 2.0, 12.0, 49.0]),
                ("k", [211.0, 36.0, 10.0, 10.0]),
            ],
        );
        // Nothing in it is no baseline.
        assert_rects(
            "<table id=t>\
             <tr style='vertical-align: baseline'><td id=a style='padding-top: 30px'><i></i><td id=b style='padding: 2px 0 20px'></table>",
            &[
                ("t", [0.0, 0.0, 108.0, 53.0]),
                ("a", [2.0, 2.0, 102.0, 49.0]),
                ("b", [106.0, 2.0, 0.0, 49.0]),
            ],
        );
    }

    #[test]
    fn percentages_in_a_cell_are_of_its_height_once_that_is_known() {
        assert_rects(
            "<table id=t>\
             <tr><td id=a style='height: 80px'><div id=i style='width: 10px; height: 50%'></div><td id=b><div style='width: 10px; height: 20px'></div></table>",
            &[
                ("t", [0.0, 0.0, 30.0, 86.0]),
                ("a", [2.0, 2.0, 12.0, 82.0]),
                ("i", [3.0, 23.0, 10.0, 40.0]),
                ("b", [16.0, 2.0, 12.0, 82.0]),
            ],
        );
        // In a table with a height too.
        assert_rects(
            "<table id=t style='height: 80px'>\
             <tr><td id=a><div id=i style='width: 10px; height: 100%'></div><td id=b><div style='width: 10px; height: 20px'></div></table>",
            &[
                ("t", [0.0, 0.0, 30.0, 80.0]),
                ("a", [2.0, 2.0, 12.0, 76.0]),
                ("i", [3.0, 3.0, 10.0, 74.0]),
                ("b", [16.0, 2.0, 12.0, 76.0]),
            ],
        );
        // Elsewhere they are nothing.
        assert_rects(
            "<table id=t>\
             <tr><td id=a><div id=i style='width: 10px; height: 50%'></div><td id=b><div style='width: 10px; height: 20px'></div></table>",
            &[
                ("t", [0.0, 0.0, 30.0, 26.0]),
                ("a", [2.0, 2.0, 12.0, 22.0]),
                ("i", [3.0, 13.0, 10.0, 0.0]),
                ("b", [16.0, 2.0, 12.0, 22.0]),
            ],
        );
        // Beside its contents a cell keeps free a part of the table without the gaps at its sides, above them one of all of it.
        assert_rects(
            "<table id=t style='width: 200px; border-spacing: 20px'>\
             <tr><td id=a style='padding: 10%'><div id=i class=t></div><td id=b></table>",
            &[
                ("t", [0.0, 0.0, 200.0, 90.0]),
                ("a", [20.0, 20.0, 116.65625, 50.0]),
                ("i", [36.0, 40.0, 10.0, 10.0]),
                ("b", [156.65625, 20.0, 23.34375, 50.0]),
            ],
        );
        // The table only has to ask for a height, even for a percentage of nothing.
        assert_rects(
            "<table id=t style='height: 50%'><tr><td id=a><div class=s></div><td id=b>\
             <div id=c style='width: 15px; height: 50%'></div></table>",
            &[
                ("t", [0.0, 0.0, 85.0, 26.0]),
                ("a", [2.0, 2.0, 62.0, 22.0]),
                ("b", [66.0, 2.0, 17.0, 22.0]),
                ("c", [67.0, 8.0, 15.0, 10.0]),
            ],
        );
        // They are not of a height that only comes from what is in the cell.
        let page = |cell: &str| {
            format!(
                "<table style='height: 100%'><tr><td id=a{cell}>\
                 <div id=b style='width: 10px; height: 50%'>\
                 <div style='width: 10px; height: 100px'></div></div></table>"
            )
        };
        let cell = ("a", [2.0, 2.0, 12.0, 102.0]);
        let whole = ("b", [3.0, 3.0, 10.0, 100.0]);
        assert_rects(&page(""), &[cell, whole]);
        let half = ("b", [3.0, 28.0, 10.0, 50.0]);
        assert_rects(&page(" style='height: 1px'"), &[cell, half]);
    }

    #[test]
    fn border_spacing_is_around_every_cell() {
        assert_rects(
            "<table id=t style='border-spacing: 10px 5px; border: 3px solid; padding: 4px'>\
             <tr id=r><td id=a><div class=s></div><td id=b><div class=s></div>\
             <tr id=s><td id=c><div class=s></div><td id=d><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 168.0, 73.0]),
                ("r", [17.0, 12.0, 134.0, 22.0]),
                ("a", [17.0, 12.0, 62.0, 22.0]),
                ("b", [89.0, 12.0, 62.0, 22.0]),
                ("s", [17.0, 39.0, 134.0, 22.0]),
                ("c", [17.0, 39.0, 62.0, 22.0]),
                ("d", [89.0, 39.0, 62.0, 22.0]),
            ],
        );
        // Rows without cells have some above them too.
        assert_rects(
            "<table id=t>\
             <tr id=r><td id=a><div class=s></div>\
             <tr id=s>\
             <tr id=u><td id=b><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 66.0, 52.0]),
                ("r", [2.0, 2.0, 62.0, 22.0]),
                ("a", [2.0, 2.0, 62.0, 22.0]),
                ("s", [2.0, 26.0, 62.0, 0.0]),
                ("u", [2.0, 28.0, 62.0, 22.0]),
                ("b", [2.0, 28.0, 62.0, 22.0]),
            ],
        );
        // A table without anything takes what its own edges do.
        assert_rects(
            "<table id=t style='border: 3px solid; padding: 4px'></table>",
            &[("t", [0.0, 0.0, 14.0, 14.0])],
        );
    }

    #[test]
    fn captions_are_above_or_below_the_borders() {
        assert_rects(
            "<table id=t style='border: 5px solid'><caption id=u><div class=t></div></caption>\
             <tr><td id=a><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 76.0, 46.0]),
                ("u", [0.0, 0.0, 76.0, 10.0]),
                ("a", [7.0, 17.0, 62.0, 22.0]),
            ],
        );
        assert_rects(
            "<table id=t style='border: 5px solid; caption-side: bottom'><caption id=u style='margin: 3px 4px'><div class=t></div></caption>\
             <caption id=v style='caption-side: top'><div class=t></div></caption>\
             <tr><td id=a><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 76.0, 62.0]),
                ("u", [4.0, 49.0, 68.0, 10.0]),
                ("v", [0.0, 0.0, 76.0, 10.0]),
                ("a", [7.0, 17.0, 62.0, 22.0]),
            ],
        );
        // A wide one widens the table.
        assert_rects(
            "<table id=t><caption id=u><div class=s></div></caption>\
             <tr><td id=a><div class=t></div></table>",
            &[
                ("t", [0.0, 0.0, 60.0, 36.0]),
                ("u", [0.0, 0.0, 60.0, 20.0]),
                ("a", [2.0, 22.0, 56.0, 12.0]),
            ],
        );
        // A height is one of the rest.
        assert_rects(
            "<table id=t style='height: 50px'><caption id=u><div class=t></div></caption>\
             <tr><td id=a><div class=t></div></table>",
            &[
                ("t", [0.0, 0.0, 16.0, 60.0]),
                ("u", [0.0, 0.0, 16.0, 10.0]),
                ("a", [2.0, 12.0, 12.0, 46.0]),
            ],
        );
    }

    #[test]
    fn missing_parts_are_made_up() {
        assert_rects(
            "<div id=t style='display: table'><div id=a class=s></div></div>",
            &[("t", [0.0, 0.0, 60.0, 20.0]), ("a", [0.0, 0.0, 60.0, 20.0])],
        );
        assert_rects(
            "<div id=w><div id=a style='display: table-cell'><div class=s></div></div><div id=b style='display: table-cell'><div class=t></div></div></div>",
            &[
                ("w", [0.0, 0.0, 800.0, 20.0]),
                ("a", [0.0, 0.0, 60.0, 20.0]),
                ("b", [60.0, 0.0, 10.0, 20.0]),
            ],
        );
        // Anything else ends the row.
        assert_rects(
            "<div id=t style='display: table'><div id=a style='display: table-cell'><div class=t></div></div><div id=b class=s></div><div id=r style='display: table-row'><div id=c style='display: table-cell'><div class=t></div></div></div></div>",
            &[
                ("t", [0.0, 0.0, 70.0, 30.0]),
                ("a", [0.0, 0.0, 10.0, 20.0]),
                ("b", [10.0, 0.0, 60.0, 20.0]),
                ("r", [0.0, 20.0, 70.0, 10.0]),
                ("c", [0.0, 20.0, 10.0, 10.0]),
            ],
        );
        // A table in a line stays there.
        assert_rects(
            "<div id=w><i></i><span id=a style='display: table-cell'><i></i></span></div>",
            &[
                ("w", [0.0, 0.0, 800.0, 36.0]),
                ("a", [0.0, 18.0, 100.0, 18.0]),
            ],
        );
        // A row in a cell gets a table of its own.
        assert_rects(
            "<table id=t>\
             <tr><td id=a><div id=r style='display: table-row'><div id=b style='display: table-cell'><div class=s></div></div></div></table>",
            &[
                ("t", [0.0, 0.0, 70.0, 30.0]),
                ("a", [2.0, 2.0, 66.0, 26.0]),
                ("r", [5.0, 5.0, 60.0, 20.0]),
                ("b", [5.0, 5.0, 60.0, 20.0]),
            ],
        );
    }

    #[test]
    fn tables_are_as_wide_as_their_contents() {
        assert_rects(
            "<div id=w style='width: 200px'><table id=t style='margin: 0 auto'>\
             <tr><td id=a><div class=s></div></table></div>",
            &[
                ("w", [0.0, 0.0, 200.0, 26.0]),
                ("t", [67.0, 0.0, 66.0, 26.0]),
                ("a", [69.0, 2.0, 62.0, 22.0]),
            ],
        );
        // A minimum and a maximum count, but no maximum cuts what is in it.
        assert_rects(
            "<table id=t style='min-width: 100px'>\
             <tr><td id=a><div class=s></div></table><table id=u style='max-width: 20px'>\
             <tr><td id=b><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 100.0, 26.0]),
                ("a", [2.0, 2.0, 96.0, 22.0]),
                ("u", [0.0, 26.0, 66.0, 26.0]),
                ("b", [2.0, 28.0, 62.0, 22.0]),
            ],
        );
        // Beside a float it goes below if it is too wide.
        assert_rects(
            "<div id=w style='width: 100px'><div class='l s'></div><table id=t>\
             <tr><td id=a><div class=t></div></table><table id=u>\
             <tr><td id=b><div class=s></div></table></div>",
            &[
                ("w", [0.0, 0.0, 100.0, 46.0]),
                ("t", [60.0, 0.0, 16.0, 16.0]),
                ("a", [62.0, 2.0, 12.0, 12.0]),
                ("u", [0.0, 20.0, 66.0, 26.0]),
                ("b", [2.0, 22.0, 62.0, 22.0]),
            ],
        );
        // A width is one with the border.
        assert_rects(
            "<table id=t style='width: 150px; border: 10px solid'>\
             <tr><td id=a><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 150.0, 46.0]),
                ("a", [12.0, 12.0, 126.0, 22.0]),
            ],
        );
        // Out of the flow, an offset below nothing gives it no more room.
        assert_rects(
            "<div id=w style='position: relative; width: 100px; height: 50px'><table id=t style='position: absolute; left: -50px'>\
             <tr><td id=a><i></i><i></i></table></div>",
            &[
                ("w", [0.0, 0.0, 100.0, 50.0]),
                ("t", [-50.0, 0.0, 106.0, 42.0]),
                ("a", [-48.0, 2.0, 102.0, 38.0]),
            ],
        );
        // Nothing stretches it, so its margins can centre it.
        assert_rects(
            "<div id=w style='position: relative; width: 100px; height: 60px'><table id=t style='position: absolute; left: 0; right: 0; top: 0; bottom: 0; margin: auto'>\
             <tr><td id=a><div class=t></div></table></div>",
            &[
                ("w", [0.0, 0.0, 100.0, 60.0]),
                ("t", [42.0, 22.0, 16.0, 16.0]),
                ("a", [44.0, 24.0, 12.0, 12.0]),
            ],
        );
    }

    #[test]
    fn collapsed_borders_take_half_of_each_side() {
        assert_rects(
            "<table id=t style='border-collapse: collapse'>\
             <tr><td id=a style='border: 4px solid'><div class=s></div><td id=b><div class=s></div>\
             <tr><td id=c><div class=s></div><td id=d style='border: 10px solid'><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 146.0, 66.0]),
                ("a", [2.0, 2.0, 67.0, 27.0]),
                ("b", [69.0, 2.0, 72.0, 27.0]),
                ("c", [2.0, 29.0, 67.0, 32.0]),
                ("d", [69.0, 29.0, 72.0, 32.0]),
            ],
        );
        // Padding and gaps are not used.
        assert_rects(
            "<table id=t style='border-collapse: collapse; border: 6px solid; padding: 20px; border-spacing: 9px'>\
             <tr><td id=a><div class=s></div><td id=b><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 136.0, 34.0]),
                ("a", [3.0, 3.0, 65.0, 28.0]),
                ("b", [68.0, 3.0, 65.0, 28.0]),
            ],
        );
        // The strongest takes the place of both.
        assert_rects(
            "<table id=t style='border-collapse: collapse'>\
             <tr style='border: 8px solid'><td id=a style='border: 2px solid'><div class=s></div><td id=b style='border: 4px double'><div class=s></div>\
             <tr><td id=c><div class=s></div><td id=d><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 144.0, 60.0]),
                ("a", [4.0, 4.0, 68.0, 30.0]),
                ("b", [72.0, 4.0, 68.0, 30.0]),
                ("c", [4.0, 34.0, 68.0, 26.0]),
                ("d", [72.0, 34.0, 68.0, 26.0]),
            ],
        );
        // Hidden is stronger than any width.
        assert_rects(
            "<table id=t style='border-collapse: collapse'>\
             <tr><td id=a style='border: 8px solid'><div class=s></div><td id=b style='border: 1px hidden'><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 132.0, 38.0]),
                ("a", [4.0, 4.0, 66.0, 30.0]),
                ("b", [70.0, 4.0, 62.0, 30.0]),
            ],
        );
        // Of columns and row groups too.
        assert_rects(
            "<table id=t style='border-collapse: collapse'><colgroup style='border: 6px solid'><col></colgroup>\
             <tbody style='border: 2px solid'>\
             <tr><td id=a><div class=s></div><td id=b><div class=s></div>\
             <tr><td id=c><div class=s></div><td id=d><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 138.0, 56.0]),
                ("a", [3.0, 3.0, 68.0, 25.0]),
                ("b", [71.0, 3.0, 66.0, 25.0]),
                ("c", [3.0, 28.0, 68.0, 25.0]),
                ("d", [71.0, 28.0, 66.0, 25.0]),
            ],
        );
    }

    #[test]
    fn rows_and_columns_that_are_not_shown_take_no_room() {
        assert_rects(
            "<table id=t>\
             <tr><td id=a><div class=s></div>\
             <tr id=r style='visibility: collapse'><td id=b><div style='width: 100px; height: 10px'></div>\
             <tr><td id=c><div class=s></div></table>",
            &[
                ("t", [0.0, 0.0, 106.0, 50.0]),
                ("a", [2.0, 2.0, 102.0, 22.0]),
                ("r", [2.0, 24.0, 102.0, 0.0]),
                ("b", [2.0, 24.0, 102.0, 0.0]),
                ("c", [2.0, 26.0, 102.0, 22.0]),
            ],
        );
        assert_rects(
            "<table id=t><col><col style='visibility: collapse'><col>\
             <tr><td id=a><div class=s></div><td id=b><div class=s></div><td id=c><div class=s></div>\
             <tr><td id=d colspan=3><div class=t></div></table>",
            &[
                ("t", [0.0, 0.0, 130.0, 40.0]),
                ("a", [2.0, 2.0, 62.0, 22.0]),
                ("b", [64.0, 2.0, 0.0, 22.0]),
                ("c", [66.0, 2.0, 62.0, 22.0]),
                ("d", [2.0, 26.0, 126.0, 12.0]),
            ],
        );
    }

    #[test]
    fn inline_tables_stand_on_the_baseline_of_their_first_row() {
        assert_rects(
            "<div id=w><i></i><table id=t style='display: inline-table'>\
             <tr><td id=a><div class=s></div>\
             <tr><td id=b><div class=s></div></table></div>",
            &[
                ("w", [0.0, 0.0, 800.0, 50.0]),
                ("t", [100.0, 0.0, 66.0, 50.0]),
                ("a", [102.0, 2.0, 62.0, 22.0]),
                ("b", [102.0, 26.0, 62.0, 22.0]),
            ],
        );
        assert_rects(
            "<div id=w><i style='vertical-align: baseline'></i><table id=t style='display: inline-table'>\
             <tr style='vertical-align: baseline'><td id=a style='padding: 7px'><i style='vertical-align: baseline'></i>\
             <tr><td id=b><div class=s></div></table></div>",
            &[
                ("w", [0.0, 0.0, 800.0, 60.0]),
                ("t", [100.0, 0.0, 118.0, 60.0]),
                ("a", [102.0, 2.0, 114.0, 32.0]),
                ("b", [102.0, 36.0, 114.0, 22.0]),
            ],
        );
    }

    #[test]
    fn a_cell_spans_at_most_1000_columns() {
        let page = |span: &str| {
            format!(
                "<table style='table-layout: fixed; width: 5000px; border-spacing: 1px'>\
                 <tr><td colspan={span}><td id=a>\
                 <tr><td colspan=999><td id=b><td id=c><td id=d></table>"
            )
        };
        let rest = [
            ("b", [4980.3906, 4.0, 3.984375, 2.0]),
            ("c", [4985.375, 4.0, 3.984375, 2.0]),
            ("d", [4990.3594, 4.0, 8.640625, 2.0]),
        ];
        // The cell after it is where that many columns end.
        for (span, left) in [
            ("999", 4980.3906),
            ("1000", 4985.375),
            ("1001", 4985.375),
            ("4000000000", 4985.375),
        ] {
            let first = ("a", [left, 1.0, 3.984375, 2.0]);
            assert_rects(&page(span), &[first, rest[0], rest[1], rest[2]]);
        }
    }

    #[test]
    fn a_cell_spans_at_most_65534_rows() {
        let page = |span: &str| {
            let last = |id: &str| format!("<tr><td id={id}><div class=t></div>");
            format!(
                "<table style='border-spacing: 0'><tr><td rowspan={span}><div class=s></div><td>\
                 {}{}{}{}</table>",
                "<tr>".repeat(65_532),
                last("a"),
                last("b"),
                last("c")
            )
        };
        // The last row it is in starts beside it.
        assert_rects(
            &page("65533"),
            &[
                ("a", [0.0, 22.0, 62.0, 12.0]),
                ("b", [0.0, 34.0, 62.0, 12.0]),
                ("c", [0.0, 46.0, 62.0, 12.0]),
            ],
        );
        for span in ["65534", "65535", "4000000000"] {
            assert_rects(
                &page(span),
                &[
                    ("a", [62.0, 3.140625, 12.0, 18.859375]),
                    ("b", [0.0, 22.0, 62.0, 12.0]),
                    ("c", [0.0, 34.0, 62.0, 12.0]),
                ],
            );
        }
    }

    #[test]
    fn borders_that_are_too_much_work_to_share_stand_beside_each_other() {
        // The first table takes a step for each of its 1,024 cells and for each place in
        // its grid. With 1,023 rows that is all that a page has, and with 1,022 there is
        // enough for the second table.
        let page = |rows: usize| {
            format!(
                "<style>td {{ border: 4px solid; padding: 0 }}\
                 table {{ border-collapse: collapse; position: absolute; top: 0 }}</style>\
                 <table><tr><td id=a><td>{}{}</table>\
                 <table><tr><td id=b></table>",
                "<td>".repeat(1022),
                "<tr>".repeat(rows - 1)
            )
        };
        let shared = [2.0, 2.0, 4.0, 4.0];
        let apart = [0.0, 0.0, 8.0, 8.0];
        assert_rects(&page(1022), &[("a", shared), ("b", shared)]);
        assert_rects(&page(1023), &[("a", shared), ("b", apart)]);
        assert_rects(&page(1024), &[("a", apart), ("b", shared)]);
    }

    #[test]
    fn tables_as_flex_items_are_never_smaller_than_their_contents() {
        assert_rects(
            "<div id=c style='display: flex'><table id=t style='width: 20px'><tr><td id=a>\
             <div style='width: 60px; height: 50px'></div></table><div id=n class=t></div>\
             </div>",
            &[
                ("c", [0.0, 0.0, 800.0, 56.0]),
                ("t", [0.0, 0.0, 66.0, 56.0]),
                ("a", [2.0, 2.0, 62.0, 52.0]),
                ("n", [66.0, 0.0, 10.0, 10.0]),
            ],
        );
        // A maximum changes nothing about that.
        assert_rects(
            "<div id=c style='display: flex'>\
             <table id=t style='max-width: 20px; max-height: 10px'><tr><td id=a>\
             <div style='width: 60px; height: 50px'></div></table><div id=n class=t></div>\
             </div>",
            &[
                ("c", [0.0, 0.0, 800.0, 56.0]),
                ("t", [0.0, 0.0, 66.0, 56.0]),
                ("a", [2.0, 2.0, 62.0, 52.0]),
                ("n", [66.0, 0.0, 10.0, 10.0]),
            ],
        );
        // Nor does the container go by the width that the page says.
        assert_rects(
            "<div id=c style='display: inline-flex'>\
             <table id=t style='width: 20px'><tr><td id=a>\
             <div style='width: 60px; height: 50px'></div></table><div id=n class=t></div>\
             </div>",
            &[
                ("c", [0.0, 0.0, 76.0, 56.0]),
                ("t", [0.0, 0.0, 66.0, 56.0]),
                ("a", [2.0, 2.0, 62.0, 52.0]),
                ("n", [66.0, 0.0, 10.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=c style='display: flex; flex-direction: column'>\
             <table id=t style='height: 10px'><tr><td id=a>\
             <div style='width: 60px; height: 50px'></div></table><div id=n class=t></div>\
             </div>",
            &[
                ("c", [0.0, 0.0, 800.0, 66.0]),
                ("t", [0.0, 0.0, 800.0, 56.0]),
                ("a", [2.0, 2.0, 796.0, 52.0]),
                ("n", [0.0, 56.0, 10.0, 10.0]),
            ],
        );
        assert_rects(
            "<div id=c style='display: flex; align-items: center; height: 80px'>\
             <table id=t style='height: 10px'><tr><td id=a>\
             <div style='width: 60px; height: 50px'></div></table><div id=n class=t></div>\
             </div>",
            &[
                ("c", [0.0, 0.0, 800.0, 80.0]),
                ("t", [0.0, 12.0, 66.0, 56.0]),
                ("a", [2.0, 14.0, 62.0, 52.0]),
                ("n", [66.0, 35.0, 10.0, 10.0]),
            ],
        );
    }

    #[test]
    fn only_the_elements_that_html_says_span_columns_and_rows() {
        assert_rects(
            "<div style='display: table'>\
             <div style='display: table-column; width: 30px' span=2></div>\
             <div style='display: table-row'>\
             <div id=a colspan=2 rowspan=2 style='display: table-cell'><div class=t></div>\
             </div><div id=b style='display: table-cell'><div class=t></div></div></div>\
             <div style='display: table-row'><div id=c style='display: table-cell'>\
             <div class=t></div></div></div></div>",
            &[
                ("a", [0.0, 0.0, 30.0, 10.0]),
                ("b", [30.0, 0.0, 10.0, 10.0]),
                ("c", [0.0, 10.0, 30.0, 10.0]),
            ],
        );
    }

    #[test]
    fn fixed_columns_are_as_wide_as_their_minimum() {
        assert_rects(
            "<table id=t style='table-layout: fixed; width: 300px'>\
             <col style='width: 20%; min-width: 80px'><col style='min-width: 240px'><tr>\
             <td id=a><div class=t></div><td id=b><div class=t></div></table>",
            &[
                ("t", [0.0, 0.0, 326.0, 16.0]),
                ("a", [2.0, 2.0, 80.0, 12.0]),
                ("b", [84.0, 2.0, 240.0, 12.0]),
            ],
        );
    }

    #[test]
    fn collapsed_borders_of_columns_past_the_last_cell_need_a_width() {
        assert_rects(
            "<table id=t style='border-collapse: collapse'><col>\
             <col style='width: 50px; border: 5px solid'><tr><td id=a><div class=s></div>\
             </table>",
            &[
                ("t", [0.0, 0.0, 117.0, 27.0]),
                ("a", [0.0, 2.5, 64.5, 22.0]),
            ],
        );
        assert_rects(
            "<table id=t style='border-collapse: collapse'><col>\
             <col style='border: 5px solid'><tr><td id=a><div class=s></div></table>",
            &[("t", [0.0, 0.0, 62.0, 22.0]), ("a", [0.0, 0.0, 62.0, 22.0])],
        );
    }

    #[test]
    fn the_height_of_a_cell_is_of_its_border_box_in_quirks_mode() {
        assert_quirks_rects(
            "<table id=t><tr>\
             <td id=a style='box-sizing: content-box; padding: 5px; height: 40px'>\
             <div class=t></div></table>",
            &[("t", [0.0, 0.0, 24.0, 44.0]), ("a", [2.0, 2.0, 20.0, 40.0])],
        );
        // Its width is not.
        assert_quirks_rects(
            "<div id=a style='display: table-cell; border: 3px solid; width: 40px; height: 40px'>\
             <div class=t></div></div>",
            &[("a", [0.0, 0.0, 46.0, 40.0])],
        );
    }

    #[test]
    fn cells_leave_the_usual_margins_out_at_their_edges_in_quirks_mode() {
        assert_quirks_rects(
            "<table><tr><td id=a><p id=b style='height: 10px'></p>\
             <p id=c style='height: 10px'></p></table>",
            &[
                ("a", [2.0, 2.0, 2.0, 38.0]),
                ("b", [3.0, 3.0, 0.0, 10.0]),
                ("c", [3.0, 29.0, 0.0, 10.0]),
            ],
        );
        // Those of a list are left out above it, but not below it.
        assert_quirks_rects(
            "<table><tr><td id=a><div><ul id=b style='height: 10px'></ul></div></table>",
            &[("a", [2.0, 2.0, 42.0, 28.0]), ("b", [3.0, 3.0, 40.0, 10.0])],
        );
        // Those that the page sets are not left out.
        assert_quirks_rects(
            "<table><tr><td id=a><p id=b style='height: 10px; margin-top: 7px'></p></table>",
            &[("a", [2.0, 2.0, 2.0, 19.0]), ("b", [3.0, 10.0, 0.0, 10.0])],
        );
        // One with nothing in it has only one margin.
        assert_quirks_rects(
            "<table><tr><td id=a><ul id=b></ul><div class=t></div></table>",
            &[("a", [2.0, 2.0, 42.0, 12.0]), ("b", [3.0, 3.0, 40.0, 0.0])],
        );
        assert_quirks_rects(
            "<table><tr><td id=a><div class='l t'></div>\
             <p id=b style='height: 10px; clear: left'></p></table>",
            &[
                ("a", [2.0, 2.0, 12.0, 22.0]),
                ("b", [3.0, 13.0, 10.0, 10.0]),
            ],
        );
    }

    #[test]
    fn the_body_leaves_the_usual_margins_out_above_it_in_quirks_mode() {
        assert_quirks_rects(
            "<p id=a style='height: 10px'></p><p id=b style='height: 10px'></p>",
            &[
                ("a", [0.0, 0.0, 800.0, 10.0]),
                ("b", [0.0, 26.0, 800.0, 10.0]),
            ],
        );
        // Other boxes do not.
        assert_quirks_rects(
            "<div id=a style='display: inline-block'><p id=b style='height: 10px'></p>\
             </div>",
            &[("a", [0.0, 0.0, 0.0, 42.0]), ("b", [0.0, 16.0, 0.0, 10.0])],
        );
    }

    #[test]
    fn cells_over_too_many_rows_make_only_the_last_one_taller() {
        // Each cell goes down to the last row and needs two pixels more than the rows
        // have. With 2,895 rows that is not more than 4,194,304 steps.
        let page = |rows: usize| {
            let row = |at: usize| {
                let cell = |id: &str| {
                    let height = 3 * (rows - at);
                    format!("<td{id} rowspan=0 style='padding: 0; height: {height}px'>")
                };
                let id = if at + 1 == rows { " id=a" } else { "" };
                format!("<tr style='height: 1px'>{}", cell(id))
            };
            let rows: String = (0..rows).map(row).collect();
            format!("<!DOCTYPE html><table style='border-spacing: 0'>{rows}</table>")
        };
        let last = |rows: usize| rect(&page(rows), "a")[3];
        let (within, past) = (last(2895), last(2896));
        assert!(past > within + 1.0, "{within}, {past}");
    }
}
