//! The grid of a table: which rows and columns each cell is in.
//!
//! It is made once a table is read, from its boxes in the flow tree, by the rules of
//! the HTML standard for forming a table: a cell goes in the first column of its row
//! that no cell from a row above reaches into. Rows are in the order they are shown in:
//! the first header group is at the top and the first footer group at the bottom.
//!
//! One cell can say that it spans 1,000 columns, so columns that nothing tells apart are
//! kept as one [`Column`] with a count. There are at most twice as many of those as there
//! are cells and column elements.

use super::{Content, FlowBox, Source};
use crate::css::selector::MissingPart;
use crate::dom::{Document, Namespace};
use crate::style::{Display, Styles};
use std::collections::BTreeMap;
use std::ops::Range;

/// The most columns and rows one cell spans, as the HTML standard says.
const MOST_COLUMNS: usize = 1000;
const MOST_ROWS: usize = 65_534;

/// A table's columns, rows and cells. Boxes are by their places in
/// [`super::FlowTree::boxes`].
#[derive(Debug, Default)]
pub struct Grid {
    pub captions: Vec<usize>,
    /// From left to right.
    pub columns: Vec<Column>,
    /// The boxes of columns and of groups of them, a group before what is in it.
    pub column_boxes: Vec<ColumnBox>,
    /// From top to bottom.
    pub groups: Vec<Group>,
    pub rows: Vec<Row>,
    /// Row by row, from left to right.
    pub cells: Vec<Cell>,
    /// It is in a cell of another table or in a flex container. How wide those make it
    /// does not depend on the percentages that its columns are of its width.
    pub nested: bool,
}

/// Columns side by side that nothing tells apart.
#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub count: usize,
    /// A cell starts in the first of them.
    pub starts: bool,
    /// What says how wide each is: the column element and the group around it.
    pub element: Option<usize>,
    pub group: Option<usize>,
}

#[derive(Debug)]
pub struct ColumnBox {
    pub flow: usize,
    /// In [`Grid::columns`].
    pub columns: Range<usize>,
    /// It is a group of columns.
    pub group: bool,
}

#[derive(Debug)]
pub struct Group {
    pub flow: usize,
    /// In [`Grid::rows`].
    pub rows: Range<usize>,
    /// It is neither a header nor a footer.
    pub body: bool,
}

#[derive(Debug)]
pub struct Row {
    pub flow: usize,
    pub group: usize,
    /// In [`Grid::cells`].
    pub cells: Range<usize>,
}

#[derive(Debug)]
pub struct Cell {
    pub flow: usize,
    pub row: usize,
    /// How many rows it spans, none past its group.
    pub rows: usize,
    /// In [`Grid::columns`].
    pub columns: Range<usize>,
}

/// What a box is to a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Nothing special: it goes in a cell, even when it is out of the flow.
    Content,
    Caption,
    Group,
    Column,
    Row,
    Cell,
}

impl Kind {
    pub fn of(display: Display) -> Kind {
        match display {
            Display::Caption => Kind::Caption,
            Display::ColumnGroup | Display::Column => Kind::Column,
            Display::Row => Kind::Row,
            Display::Cell => Kind::Cell,
            display if display.is_row_group() => Kind::Group,
            _ => Kind::Content,
        }
    }
}

/// The boxes that have to be made between a box and something of this `kind` in it, from
/// the outside in (CSS 2 section 17.2.1). `None` if it does not show there at all.
pub fn missing(holder: Display, kind: Kind) -> Option<&'static [MissingPart]> {
    use MissingPart::{Cell, Group, Row, Table};
    let whole = matches!(kind, Kind::Caption | Kind::Group | Kind::Column);
    Some(match holder {
        display if display.is_table() => match kind {
            Kind::Row => &[Group],
            Kind::Cell => &[Group, Row],
            Kind::Content => &[Group, Row, Cell],
            _ => &[],
        },
        display if display.is_row_group() => match kind {
            Kind::Row => &[],
            Kind::Cell => &[Row],
            Kind::Content => &[Row, Cell],
            _ => &[Row, Cell, Table],
        },
        Display::Row => match kind {
            Kind::Cell => &[],
            Kind::Content => &[Cell],
            Kind::Row => &[Cell, Table, Group],
            _ => &[Cell, Table],
        },
        Display::ColumnGroup if kind == Kind::Column => &[],
        Display::ColumnGroup | Display::Column => return None,
        _ if whole => &[Table],
        _ => match kind {
            Kind::Row => &[Table, Group],
            Kind::Cell => &[Table, Group, Row],
            _ => &[],
        },
    })
}

/// The number an attribute gives, by HTML's rules for integers, within these limits.
fn span(document: &Document, source: Source, name: &str, least: usize, most: usize) -> usize {
    let element = document.element(source.node);
    let element = element.filter(|e| e.namespace == Namespace::Html && source.pseudo.is_none());
    let Some(value) = element.and_then(|e| e.attribute(name)) else {
        return 1;
    };
    let value = value.trim_start_matches([' ', '\t', '\n', '\x0C', '\r']);
    let value = value.strip_prefix('+').unwrap_or(value);
    let end = value.find(|c: char| !c.is_ascii_digit());
    let digits = &value[..end.unwrap_or(value.len())];
    if digits.is_empty() {
        return 1;
    }
    // One too large to hold is past every limit.
    let number = digits.parse().unwrap_or(usize::MAX);
    if number < least { 1 } else { number.min(most) }
}

/// Which columns the cells of rows above still reach into.
#[derive(Default)]
struct Taken {
    /// From the first column to past the last one, and the row they are free again in.
    /// None lie over each other.
    parts: BTreeMap<usize, (usize, usize)>,
    /// The starts of those by that row. Some have changed since.
    until: BTreeMap<usize, Vec<usize>>,
    /// The columns between them that are free, by where they start. What is past
    /// `end` is free too.
    free: BTreeMap<usize, usize>,
    end: usize,
}

impl Taken {
    /// Frees what is free again from `row` on.
    fn go_to(&mut self, row: usize) {
        while let Some(entry) = self.until.first_entry() {
            if *entry.key() > row {
                break;
            }
            let (until, starts) = entry.remove_entry();
            for start in starts {
                if let Some(&(end, of)) = self.parts.get(&start)
                    && of == until
                {
                    self.parts.remove(&start);
                    self.release(start, end);
                }
            }
        }
    }

    fn release(&mut self, mut start: usize, mut end: usize) {
        if let Some((&before, &to)) = self.free.range(..start).next_back()
            && to == start
        {
            start = before;
        }
        if let Some(to) = self.free.remove(&end) {
            end = to;
        }
        if end == self.end {
            self.free.remove(&start);
            self.end = start;
        } else {
            self.free.insert(start, end);
        }
    }

    /// The first free column from `column` on.
    fn next(&self, column: usize) -> usize {
        if let Some((_, &to)) = self.free.range(..=column).next_back()
            && column < to
        {
            return column;
        }
        let after = self.free.range(column..).next();
        after.map_or(self.end.max(column), |(&start, _)| start)
    }

    /// Takes the columns from `start` to `end` until the row `until`, those that are
    /// taken already too.
    fn take(&mut self, start: usize, end: usize, until: usize) {
        self.cut(start);
        self.cut(end);
        let mut at = start;
        while at < end {
            let next = self.parts.range_mut(at..end).next();
            let Some((&from, (to, of))) = next else {
                self.put(at, end, until);
                break;
            };
            let to = *to;
            if *of < until {
                *of = until;
                self.until.entry(until).or_default().push(from);
            }
            if from > at {
                self.put(at, from, until);
            }
            at = to;
        }
    }

    /// Makes one of the taken parts end at `at`, and another start there.
    fn cut(&mut self, at: usize) {
        if let Some((_, part)) = self.parts.range_mut(..at).next_back()
            && part.0 > at
        {
            let (end, until) = *part;
            part.0 = at;
            self.parts.insert(at, (end, until));
            self.until.entry(until).or_default().push(at);
        }
    }

    /// Takes columns that are all free.
    fn put(&mut self, start: usize, end: usize, until: usize) {
        if let Some((&before, &to)) = self.free.range(..=start).next_back()
            && start < to
        {
            self.free.remove(&before);
            if before < start {
                self.free.insert(before, start);
            }
            if end < to {
                self.free.insert(end, to);
            }
        }
        if start > self.end {
            self.free.insert(self.end, start);
        }
        self.end = self.end.max(end);
        self.parts.insert(start, (end, until));
        self.until.entry(until).or_default().push(start);
    }
}

/// A cell whose columns are still counted one by one.
struct Placed {
    cell: Cell,
    start: usize,
    end: usize,
}

/// Columns that an element says something about.
struct Said {
    flow: usize,
    start: usize,
    end: usize,
    group: bool,
}

/// Makes the grid of the table whose box is at `table`.
pub fn grid(
    boxes: &[FlowBox],
    styles: &Styles,
    document: &Document,
    table: usize,
    nested: bool,
) -> Grid {
    let style = |flow: usize| boxes.get(flow).and_then(|b| b.source.style(styles));
    let display = |flow: usize| style(flow).map_or(Display::None, |style| style.display);
    // Whatever is no part of a table is in a cell.
    let contents = |flow: usize| {
        let contents = boxes.get(flow).map_or(&[][..], |b| &b.contents);
        contents.iter().filter_map(|content| match content {
            Content::Block(flow) => Some(*flow),
            Content::Lines(_) | Content::Float(_) | Content::Out(_) => None,
        })
    };
    let mut grid = Grid {
        nested,
        ..Grid::default()
    };
    let (mut head, mut foot, mut bodies) = (None, None, Vec::new());
    let mut said = Vec::new();
    let mut columns = 0;
    for flow in contents(table) {
        match display(flow) {
            Display::Caption => grid.captions.push(flow),
            Display::HeaderGroup if head.is_none() => head = Some(flow),
            Display::FooterGroup if foot.is_none() => foot = Some(flow),
            display if display.is_row_group() => bodies.push(flow),
            Display::ColumnGroup => {
                let start = columns;
                let at = said.len();
                let group = Said {
                    flow,
                    start,
                    end: start,
                    group: true,
                };
                said.push(group);
                for column in contents(flow) {
                    let end = columns + column_span(boxes, document, column);
                    said.push(Said {
                        flow: column,
                        start: columns,
                        end,
                        group: false,
                    });
                    columns = end;
                }
                if columns == start {
                    columns += column_span(boxes, document, flow);
                }
                said[at].end = columns;
            }
            Display::Column => {
                let end = columns + column_span(boxes, document, flow);
                said.push(Said {
                    flow,
                    start: columns,
                    end,
                    group: false,
                });
                columns = end;
            }
            _ => {}
        }
    }
    let mut cells: Vec<Placed> = Vec::new();
    for group in head.into_iter().chain(bodies).chain(foot) {
        let first = grid.rows.len();
        let rows: Vec<usize> = contents(group).collect();
        let last = first + rows.len();
        let mut taken = Taken::default();
        for flow in rows {
            let row = grid.rows.len();
            let from = cells.len();
            taken.go_to(row);
            let mut column = 0;
            for cell in contents(flow) {
                let Some(source) = boxes.get(cell).map(|b| b.source) else {
                    continue;
                };
                let across = span(document, source, "colspan", 1, MOST_COLUMNS);
                // None at all means all that are left.
                let down = match span(document, source, "rowspan", 0, MOST_ROWS) {
                    0 => last - row,
                    down => down.min(last - row),
                };
                let start = taken.next(column);
                let end = start + across;
                taken.take(start, end, row + down);
                columns = columns.max(end);
                column = end;
                cells.push(Placed {
                    cell: Cell {
                        flow: cell,
                        row,
                        rows: down,
                        columns: 0..0,
                    },
                    start,
                    end,
                });
            }
            grid.rows.push(Row {
                flow,
                group: grid.groups.len(),
                cells: from..cells.len(),
            });
        }
        grid.groups.push(Group {
            flow: group,
            rows: first..last,
            body: Some(group) != head && Some(group) != foot,
        });
    }
    // Columns are told apart where something starts or ends.
    let mut edges: Vec<usize> = Vec::with_capacity(2 * (cells.len() + said.len()) + 2);
    edges.extend([0, columns]);
    edges.extend(cells.iter().flat_map(|cell| [cell.start, cell.end]));
    edges.extend(said.iter().flat_map(|said| [said.start, said.end]));
    edges.sort_unstable();
    edges.dedup();
    let place = |edge: usize| edges.binary_search(&edge).unwrap_or(0);
    grid.columns = edges
        .windows(2)
        .map(|pair| Column {
            count: pair[1] - pair[0],
            starts: false,
            element: None,
            group: None,
        })
        .collect();
    for said in &said {
        let range = place(said.start)..place(said.end);
        for column in &mut grid.columns[range.clone()] {
            let by = if said.group {
                &mut column.group
            } else {
                &mut column.element
            };
            *by = Some(said.flow);
        }
        grid.column_boxes.push(ColumnBox {
            flow: said.flow,
            columns: range,
            group: said.group,
        });
    }
    grid.cells = cells
        .into_iter()
        .map(|placed| {
            let columns = place(placed.start)..place(placed.end);
            if let Some(first) = grid.columns.get_mut(columns.start) {
                first.starts = true;
            }
            Cell {
                columns,
                ..placed.cell
            }
        })
        .collect();
    grid
}

fn column_span(boxes: &[FlowBox], document: &Document, flow: usize) -> usize {
    let source = boxes.get(flow).map(|b| b.source);
    source.map_or(1, |source| span(document, source, "span", 1, MOST_COLUMNS))
}
