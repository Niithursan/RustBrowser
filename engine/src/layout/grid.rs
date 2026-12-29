//! Grid (CSS Grid Layout 1, with `gap` and the alignment of CSS Box Alignment 3).
//!
//! Every item is laid out on its own, as in a flex container, and the walk through the
//! tree goes step by step ([`Step`]):
//!
//! 1. [`Layout::grid_start`] puts the items in rows and columns ([`place`]) and gives
//!    the columns their widths ([`tracks`]), for which nothing has to be laid out: how
//!    wide contents are is measured before ([`Layout::extremes`]). Then every item is
//!    laid out as wide as its columns make it.
//! 2. [`Layout::grid_rows`] gives the rows their heights by how tall the items came out,
//!    and stretches what stretches.
//! 3. [`Layout::grid_end`] puts everything in its place.
//!
//! An item whose rows have set heights is laid out once. What keeps the others from
//! adding up is in [`super::item`].
//!
//! Where a pair stands for the two axes, columns come first. "Across" goes by them and
//! "down" by rows.

mod place;
mod tracks;

use super::item::{Body, Made, spread, within};
use super::{Alone, Cost, Frame, Layout, Out, Space, Walk};
use crate::bars::{ACROSS, DOWN};
use crate::controls::Shrinks;
use crate::flow::Content;
use crate::style::grid::{GridStyle, TrackList, Tracks};
use crate::style::{Align, Alignment, BOTTOM, LEFT, RIGHT, Size, TOP};
use place::{Explicit, Lines, Placed};
use std::collections::HashMap;
use std::sync::OnceLock;
use tracks::{Axis, Need, Room, Template};

/// The next thing to do for the innermost grid.
#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    /// Of the box of the flow tree at this place, whose box was just opened.
    Start(usize),
    Rows,
    End,
    /// An item to lay out, by its place in [`Grid::items`], and whether that is the size
    /// it keeps.
    Open(usize, bool),
    Close(usize),
}

/// A grid that is being laid out.
pub(super) struct Grid {
    flow: usize,
    explicit: [Explicit; 2],
    placed: Placed,
    /// Of its content box.
    width: f32,
    /// `None` when it is as tall as its contents.
    height: Option<f32>,
    limits: (f32, f32),
    columns: Axis,
    rows: Axis,
    items: Vec<Item>,
    /// The boxes out of the flow in it.
    outs: Vec<usize>,
    /// The cost of what was laid out before its items.
    cost: Cost,
}

struct Item {
    body: Body,
    lines: [Lines; 2],
    /// Where it goes in its area, across and down.
    align: [Alignment; 2],
    /// How wide its columns are, and how tall its rows if that is known.
    area: (f32, Option<f32>),
    /// How far its baseline moves it.
    pushed: f32,
}

impl Item {
    /// The baseline it stands on with others of its row: the last one, or the first.
    fn stands_on(&self) -> Option<bool> {
        if self.body.auto[TOP] || self.body.auto[BOTTOM] {
            return None;
        }
        match self.align[1].at {
            Align::Baseline => Some(false),
            Align::LastBaseline => Some(true),
            _ => None,
        }
    }

    /// The row whose baseline that is.
    fn shares_row(&self, last: bool) -> (u32, bool) {
        let [start, end] = self.lines[1];
        (if last { end } else { start }, last)
    }
}

/// How far the items that stand on one baseline reach above and below it.
type Baselines = HashMap<(u32, bool), (f32, f32)>;

/// A grid that is laid out, for the boxes out of the flow that go in its areas.
pub(super) struct Areas {
    explicit: [Explicit; 2],
    before: [u32; 2],
    axes: [Axis; 2],
    /// The content box's corner from that of the border box.
    corner: (f32, f32),
}

impl Areas {
    /// The left, top, right and bottom edges of the area that a box out of the flow
    /// asks for. Those of `padding` where it does not, or names a line that is not
    /// there.
    fn of(&self, style: &GridStyle, padding: [f32; 4]) -> [f32; 4] {
        let mut area = padding;
        for (axis, corner) in [self.corner.0, self.corner.1].into_iter().enumerate() {
            let lines = self.explicit[axis].lines(&style.lines[axis]);
            for (side, line) in lines.into_iter().enumerate() {
                let line = line.map(|line| line.saturating_add_unsigned(self.before[axis]));
                let line = line.and_then(|line| u32::try_from(line).ok());
                let axis_lines = &self.axes[axis];
                if let Some(line) = line.filter(|line| *line <= axis_lines.tracks()) {
                    area[axis + 2 * side] = corner + axis_lines.line(line, side == 1) as f32;
                }
            }
        }
        area
    }
}

/// What a grid without one of its own says.
fn no_grid() -> &'static GridStyle {
    static NONE: OnceLock<GridStyle> = OnceLock::new();
    NONE.get_or_init(GridStyle::default)
}

/// The room there is for tracks that are repeated as often as they fit.
#[derive(Clone, Copy)]
struct Fits {
    percent_of: Option<f64>,
    gap: f32,
    size: Option<f32>,
    min: f32,
    max: f32,
}

impl Fits {
    fn times(self, list: Option<&Tracks<TrackList>>) -> u32 {
        let room = match self.size {
            Some(size) => Some((size, false)),
            None if self.max.is_finite() => Some((self.max.max(self.min), false)),
            None => (self.min > 0.0).then_some((self.min, true)),
        };
        let (Some(list), Some((room, covers))) = (list, room) else {
            return 1;
        };
        let room = (f64::from(room), covers);
        tracks::times_to_fit(list, self.percent_of, self.gap.into(), room)
    }
}

/// Places the tracks in the room there is for them, which can put more between them.
fn distribute(axis: &mut Axis, room: f32, align: Alignment) {
    let free = (f64::from(room) - axis.total()) as f32;
    let (start, between) = spread(align, free, axis.open() as usize, false);
    axis.arrange(start.into(), between.into());
}

impl Layout {
    fn grid_style(&self, flow: usize) -> &GridStyle {
        self.style(flow).grid.as_deref().unwrap_or(no_grid())
    }

    /// The items of a grid, in order.
    fn grid_items(&self, flow: usize) -> impl Iterator<Item = usize> {
        let contents = self.tree.boxes.get(flow).map(|holder| &holder.contents);
        contents
            .into_iter()
            .flatten()
            .filter_map(|content| match content {
                Content::Block(item) => Some(*item),
                _ => None,
            })
    }

    /// Puts the items in their rows and columns.
    fn place_items(&self, flow: usize, fits: [Fits; 2]) -> ([Explicit; 2], Placed) {
        let style = self.grid_style(flow);
        let areas = style.areas.as_deref();
        let named = self
            .tree
            .boxes
            .get(flow)
            .is_some_and(|holder| holder.places_outs)
            || self
                .grid_items(flow)
                .any(|item| self.grid_style(item).is_placed());
        let explicit = [0, 1].map(|axis| {
            let list = style.template[axis].as_ref();
            let times = fits[axis].times(list);
            let list = list.map(|tracks| &*tracks.list);
            let mut explicit = Explicit::new(list, areas, axis, times);
            if named {
                explicit.name(list, areas, axis);
            }
            explicit
        });
        let places: Vec<_> = self
            .grid_items(flow)
            .map(|item| {
                let lines = &self.grid_style(item).lines;
                [0, 1].map(|axis: usize| explicit[axis].place(&lines[axis]))
            })
            .collect();
        let tracks = [explicit[0].tracks, explicit[1].tracks];
        let placed = place::place(&places, tracks, style.flow);
        (explicit, placed)
    }

    /// The rows or columns before anything in them counts.
    fn axis(
        &self,
        flow: usize,
        axis: usize,
        (explicit, placed): (&Explicit, &Placed),
        percent_of: Option<f64>,
        gap: f32,
    ) -> Axis {
        let style = self.grid_style(flow);
        let template = Template {
            explicit,
            list: style.template[axis].as_ref(),
            auto: style.auto[axis].as_ref(),
            before: placed.before[axis],
            tracks: placed.tracks[axis],
        };
        let lines = placed.areas.iter().map(move |area| area[axis]);
        Axis::new(template, lines, percent_of, gap.into())
    }

    /// What an item needs of its columns.
    /// `tall` is how tall its rows are, if that is known before.
    fn need_across(&self, container: usize, flow: usize, lines: Lines, tall: Option<f64>) -> Need {
        let style = self.style(flow);
        let (min, max) = self.outer_extremes(flow);
        let by_height = tall.and_then(|tall| self.width_for_height(container, flow, tall as f32));
        let (min, max) = by_height.map_or((min, max), |width| (width, width));
        let sizing = self.sizing(flow, None, None);
        let margin = |side: usize| style.margin[side].resolve(0.0);
        let around = margin(LEFT) + margin(RIGHT) + sizing.horizontal;
        let says = matches!(style.width, Size::Px(_));
        let automatic = !says && style.min_width == Size::Auto;
        let vanishes = self.can_vanish(flow, false);
        Need {
            lines,
            least: f64::from(if says { min } else { sizing.min_width + around }),
            automatic: automatic && !vanishes,
            min: min.into(),
            max: max.into(),
        }
    }

    /// The width of the margin box of a picture whose height its rows say.
    fn width_for_height(&self, container: usize, flow: usize, tall: f32) -> Option<f32> {
        let picture = self.picture(flow).filter(|picture| picture.has_shape())?;
        let (around, style) = (&self.style(container).flex, self.style(flow));
        let align = style.flex.align_self.or(around.align_items);
        let auto = |side: usize| style.margin[side] == Size::Auto;
        let stretches = align.at == Align::Stretch && !auto(TOP) && !auto(BOTTOM);
        let mut sizing = self.plain_sizing(flow, None, Some(tall));
        let margin = |side: usize| style.margin[side].resolve(0.0);
        match &style.height {
            _ if style.width != Size::Auto => return None,
            Size::Percent(_) | Size::Math(_) => {}
            Size::Auto if stretches => {
                let edges = sizing.edge(TOP) + sizing.edge(BOTTOM);
                let height = tall - margin(TOP) - margin(BOTTOM) - edges;
                sizing.height = Some(sizing.clamp_height(height).max(0.0));
            }
            _ => return None,
        }
        sizing.fit(picture);
        Some(sizing.width? + sizing.horizontal + margin(LEFT) + margin(RIGHT))
    }

    /// How wide a grid has to be, and how wide it is when nothing in it wraps.
    pub(super) fn grid_extremes(&self, flow: usize) -> (f32, f32) {
        let sizing = self.sizing(flow, None, None);
        let gap = self.style(flow).flex.column_gap.resolve(0.0);
        let across = Fits {
            percent_of: None,
            gap,
            // How narrow it can be does not go by the width it asks for.
            size: None,
            min: sizing.min_width,
            max: sizing.max_width,
        };
        let row_gap = self.style(flow).flex.row_gap.resolve(0.0);
        let down = Fits {
            percent_of: None,
            gap: row_gap,
            size: sizing.height.map(|height| sizing.clamp_height(height)),
            min: sizing.min_height,
            max: sizing.max_height,
        };
        let (explicit, placed) = self.place_items(flow, [across, down]);
        let mut columns = self.axis(flow, 0, (&explicit[0], &placed), None, gap);
        let rows = self.axis(flow, 1, (&explicit[1], &placed), None, row_gap);
        let items = self.grid_items(flow).zip(&placed.areas);
        let needs: Vec<Need> = items
            .map(|(item, area)| self.need_across(flow, item, area[0], rows.known(area[1])))
            .collect();
        columns.size(&needs, Room::Least, false);
        let least = columns.total() as f32;
        columns.size(&needs, Room::Any, false);
        (least, (columns.total() as f32).max(least))
    }

    pub(super) fn grid_step(&mut self, step: Step, walk: &mut Vec<Walk>) {
        match step {
            Step::Start(flow) => self.grid_start(flow, walk),
            Step::Open(at, keeps) => self.open_grid_item(at, keeps, walk),
            Step::Close(at) => {
                if let Some(alone) = self.close_alone() {
                    self.grid_item_made(at, alone, true);
                }
            }
            Step::Rows | Step::End => {
                let Some(mut grid) = self.grids.pop() else {
                    return;
                };
                if matches!(step, Step::Rows) {
                    self.grid_rows(&mut grid, walk);
                    self.grids.push(grid);
                } else {
                    self.grid_end(grid);
                }
            }
        }
    }

    fn grid_start(&mut self, flow: usize, walk: &mut Vec<Walk>) {
        let Some(frame) = self.frames.last() else {
            return;
        };
        let style = self.style(flow).flex.clone();
        let width = frame.content_width;
        let known_height = frame.definite_height;
        let column_gap = style.column_gap.resolve(width);
        let row_gap = style.row_gap.resolve(known_height.unwrap_or(0.0));
        let height = frame.height.map(|height| frame.clamp(height).max(0.0));
        let across = Fits {
            percent_of: Some(width.into()),
            gap: column_gap,
            size: Some(width),
            min: 0.0,
            max: f32::INFINITY,
        };
        let down = Fits {
            percent_of: known_height.map(f64::from),
            gap: row_gap,
            size: height,
            min: frame.min_height,
            max: frame.max_height,
        };
        let limits = (frame.min_height, frame.max_height);
        let (explicit, placed) = self.place_items(flow, [across, down]);
        let parts = (&explicit[0], &placed);
        let mut columns = self.axis(flow, 0, parts, across.percent_of, column_gap);
        let parts = (&explicit[1], &placed);
        let mut rows = self.axis(flow, 1, parts, down.percent_of, row_gap);
        let items: Vec<usize> = self.grid_items(flow).collect();
        let needs: Vec<Need> = if columns.goes_by_contents() {
            let areas = items.iter().zip(&placed.areas);
            areas
                .map(|(&item, area)| self.need_across(flow, item, area[0], rows.known(area[1])))
                .collect()
        } else {
            Vec::new()
        };
        let stretches = matches!(style.justify_content.at, Align::Normal | Align::Stretch);
        columns.size(&needs, Room::Known(width.into()), stretches);
        distribute(&mut columns, width, style.justify_content);
        rows.arrange(0.0, 0.0);
        let items = items.iter().zip(&placed.areas).map(|(&item, area)| {
            let wide = columns.area(area[0]).1;
            let tall = rows.known(area[1]).map(|tall| tall as f32);
            self.grid_item(flow, item, *area, (wide, tall))
        });
        let items = items.collect();
        let contents = self.tree.boxes.get(flow).map(|holder| &holder.contents);
        let outs = contents
            .into_iter()
            .flatten()
            .filter_map(|content| match content {
                Content::Out(out) => Some(*out),
                _ => None,
            });
        let mut grid = Grid {
            flow,
            explicit,
            width,
            height,
            limits,
            columns,
            rows,
            items,
            outs: outs.collect(),
            cost: self.flow.cost,
            placed,
        };
        self.make_grid_items(&mut grid, Step::Rows, walk);
        self.grids.push(grid);
    }

    /// An item before it is laid out, in an area whose width is known.
    fn grid_item(
        &self,
        container: usize,
        flow: usize,
        lines: [Lines; 2],
        area: (f32, Option<f32>),
    ) -> Item {
        let (style, around) = (&self.style(flow).flex, &self.style(container).flex);
        let mut align = [
            style.justify_self.or(around.justify_items),
            style.align_self.or(around.align_items),
        ];
        // What has a size of its own keeps it unless the page says to stretch it.
        let embedded = self
            .own(flow)
            .is_some_and(|own| own.shrinks == Shrinks::Never);
        let keeps = embedded || self.picture(flow).is_some();
        for align in &mut align {
            if align.at == Align::Normal {
                align.at = if keeps { Align::Start } else { Align::Stretch };
            }
        }
        // A box to tick stays square, in the middle of the room it would fill.
        if self.is_ticked(flow) {
            let style = self.style(flow);
            for (align, size) in align.iter_mut().zip([&style.width, &style.height]) {
                if align.at == Align::Stretch && *size == Size::Auto {
                    align.at = Align::Center;
                }
            }
        }
        let sizing = self.plain_sizing(flow, Some(area.0), area.1);
        let mut item = Item {
            body: self.item_body(flow, &sizing, area.0),
            lines,
            align,
            area,
            pushed: 0.0,
        };
        self.size_grid_item(&mut item);
        item
    }

    /// Gives an item the size that its area makes it.
    fn size_grid_item(&self, item: &mut Item) {
        let flow = item.body.flow;
        let style = self.style(flow);
        let auto = item.body.auto;
        let mut sizing = self.plain_sizing(flow, Some(item.area.0), item.area.1);
        item.body.passes_on = sizing.passes_on;
        let stretches = |axis: usize, size: &Size, sides: [usize; 2]| {
            let at = item.align[axis].at;
            at == Align::Stretch && *size == Size::Auto && !sides.iter().any(|&side| auto[side])
        };
        if stretches(0, &style.width, [LEFT, RIGHT]) {
            let width = item.area.0 - item.body.around(false);
            sizing.width = Some(sizing.clamp_width(width).max(0.0));
        }
        if stretches(1, &style.height, [TOP, BOTTOM])
            && let Some(area) = item.area.1
        {
            let height = area - item.body.around(true);
            sizing.height = Some(sizing.clamp_height(height).max(0.0));
        }
        if let Some(picture) = self.picture(flow) {
            sizing.fit(picture);
        }
        if self.own(flow).is_some() {
            let own = self.sizing(flow, None, None);
            let own_width = own.width.filter(|_| style.width == Size::Auto);
            let own_height = own.height.filter(|_| style.height == Size::Auto);
            sizing.width = sizing.width.or(own_width);
            sizing.height = sizing.height.or(own_height);
        }
        let free = item.area.0 - item.body.around(false);
        let width = sizing.width.unwrap_or_else(|| self.shrink(flow, free));
        item.body.width = sizing.clamp_width(width).max(0.0);
        let limits = (sizing.min_height, sizing.max_height);
        // Limits that were not known when its contents were laid out.
        let limited = style.min_height.has_percentage() || style.max_height.has_percentage();
        // In quirks mode those can go by the height of the area, which was not known either:
        // then the item is made again, with its limits.
        let holds =
            |made: &&Made| !item.body.height_matters || made.passes_on == item.body.passes_on;
        let made = item.body.made.as_ref().filter(|_| limited).filter(holds);
        let made = made.map(|made| made.alone.height - item.body.edges.1);
        let height = sizing.height.or(made);
        item.body.height = height.map(|height| within(height, limits));
    }

    /// Lays an item out at the size it has now, or takes that over.
    fn open_grid_item(&mut self, at: usize, keeps: bool, walk: &mut Vec<Walk>) {
        let Some(item) = self.grids.last().and_then(|grid| grid.items.get(at)) else {
            return;
        };
        let (body, area) = (item.body, item.area);
        let mut sizing = self.plain_sizing(body.flow, Some(area.0), area.1);
        sizing.height = body.height;
        let again = body.height_matters || area.1.is_none();
        let close = Walk::Grid(Step::Close(at));
        let made = self.open_item(&body, &sizing, area, (keeps, again), close, walk);
        if let Some((alone, whole)) = made {
            self.grid_item_made(at, alone, whole);
        }
    }

    fn grid_item_made(&mut self, at: usize, alone: Alone, whole: bool) {
        let item = |grid: &Grid| grid.items.get(at).map(|item| item.body);
        let Some(mut body) = self.grids.last().and_then(item) else {
            return;
        };
        self.item_made(&mut body, alone, whole);
        let grid = self.grids.last_mut();
        if let Some(item) = grid.and_then(|grid| grid.items.get_mut(at)) {
            item.body = body;
        }
    }

    /// Lays out those items that need it, and then takes the next step.
    fn make_grid_items(&self, grid: &mut Grid, next: Step, walk: &mut Vec<Walk>) {
        walk.push(Walk::Grid(next));
        let settled = matches!(next, Step::End);
        for at in (0..grid.items.len()).rev() {
            let item = &mut grid.items[at];
            let keeps = settled || item.area.1.is_some();
            if self.has_to_be_made(&mut item.body, settled) {
                walk.push(Walk::Grid(Step::Open(at, keeps)));
            }
        }
    }

    /// What an item needs of its rows. `more` is how far others on its baseline push it
    /// away from the edge.
    fn need_down(&self, item: &Item) -> Need {
        let more = item.pushed;
        let style = self.style(item.body.flow);
        let around = item.body.around(true) + more;
        let height = item.body.outer(true) + item.body.margins(true) + more;
        let says = matches!(style.height, Size::Px(_));
        let automatic = !says && style.min_height == Size::Auto;
        let vanishes = self.can_vanish(item.body.flow, true);
        let least = match style.min_height {
            _ if says || self.is_table(item.body.flow) => height,
            Size::Px(_) | Size::Math(_) => {
                let sizing = self.plain_sizing(item.body.flow, Some(item.area.0), None);
                sizing.min_height + around
            }
            _ => around,
        };
        Need {
            lines: item.lines[1],
            least: least.into(),
            automatic: automatic && !vanishes,
            min: height.into(),
            max: height.into(),
        }
    }

    /// Gives the rows their heights.
    fn grid_rows(&mut self, grid: &mut Grid, walk: &mut Vec<Walk>) {
        let style = self.style(grid.flow).flex.clone();
        for item in &mut grid.items {
            // A row cannot go by a bottom that goes by how tall the row is.
            let style = self.style(item.body.flow);
            let mut heights = [&style.height, &style.min_height, &style.max_height].into_iter();
            if item.area.1.is_none()
                && let Some(last) = item.stands_on()
                && !item.body.has_baseline(last)
                && heights.any(Size::has_percentage)
            {
                item.align[1].at = if last { Align::End } else { Align::Start };
            }
        }
        grid.push();
        let needs: Vec<Need> = if grid.rows.goes_by_contents() {
            grid.items.iter().map(|item| self.need_down(item)).collect()
        } else {
            Vec::new()
        };
        let stretches = matches!(style.align_content.at, Align::Normal | Align::Stretch);
        let room = grid
            .height
            .map_or(Room::Any, |height| Room::Known(height.into()));
        grid.rows.size(&needs, room, stretches);
        let height = grid.height.unwrap_or_else(|| {
            let total = grid.rows.total() as f32;
            let height = within(total, grid.limits);
            // Percentages of a height that comes from the contents are of what came out.
            let frame = self.frames.last();
            let known = frame.is_some_and(|frame| frame.definite_height.is_some());
            let by_height =
                style.row_gap.has_percentage() || self.grid_style(grid.flow).goes_by_height();
            if by_height && !known {
                let gap = style.row_gap.resolve(height);
                let parts = (&grid.explicit[1], &grid.placed);
                grid.rows = self.axis(grid.flow, 1, parts, Some(height.into()), gap);
            }
            // Flexible rows share out the height that they made.
            if (by_height && !known) || height != total || grid.rows.is_flexible() {
                grid.rows
                    .size(&needs, Room::Known(height.into()), stretches);
            }
            height
        });
        grid.height = Some(height);
        distribute(&mut grid.rows, height, style.align_content);
        for item in &mut grid.items {
            item.area.1 = Some(grid.rows.area(item.lines[1]).1);
            self.size_grid_item(item);
        }
        self.make_grid_items(grid, Step::End, walk);
    }

    /// Puts the items in their places, and notes where the boxes out of the flow would
    /// stand.
    fn grid_end(&mut self, mut grid: Grid) {
        let Some(frame) = self.frames.last() else {
            return;
        };
        let (parent, left, top) = (frame.box_index, frame.content_left, frame.above);
        let height = grid.height.unwrap_or(0.0);
        let style = self.style(grid.flow).flex.clone();
        grid.push();
        let mut tops = vec![0.0; grid.items.len()];
        for (item, item_top) in grid.items.iter().zip(&mut tops) {
            let Some(made) = item.body.made else {
                continue;
            };
            let (across, wide) = grid.columns.area(item.lines[0]);
            let (down, tall) = grid.rows.area(item.lines[1]);
            let x = left + across + item.along(false, wide);
            let y = match item.stands_on() {
                None => item.along(true, tall),
                Some(last) => {
                    let pushed = item.pushed;
                    let margin = item.body.margin[TOP];
                    if last {
                        let outer = item.body.outer(true) + item.body.margin[BOTTOM];
                        tall - pushed - outer
                    } else {
                        pushed + margin
                    }
                }
            };
            let y = top + down + y;
            // How tall its area is may not have been known before.
            let (flow, index) = (item.body.flow, made.alone.index);
            self.shifts[index] = self.shift(flow, self.style(flow), (wide, Some(tall)));
            if let Some(block) = self.boxes.get_mut(made.alone.index) {
                (block.x, block.y) = (x, y);
                block.width = item.body.width + item.body.edges.0;
                block.height = made.alone.height;
            }
            self.boxes[parent].children.push(made.alone.index);
            *item_top = y;
        }
        let end = |axis: &Axis| axis.line(axis.tracks(), true) as f32;
        self.tracks_end = Some([left + end(&grid.columns), top + end(&grid.rows)]);
        self.flow.first_baseline = grid.baseline(false, &tops);
        self.flow.baseline = grid.baseline(true, &tops);
        self.flow.cursor = top + height;
        // Each item counts once, however often it was laid out.
        self.flow.cost = grid.cost;
        for made in grid.items.iter().filter_map(|item| item.body.made) {
            self.flow.cost.add(made.alone.cost);
        }

        let padding = self
            .frames
            .last()
            .map(|frame| self.padding_box(frame, height));
        let padding = padding.unwrap_or_default();
        let content = [left, top, left + grid.width, top + height];
        let outs = std::mem::take(&mut grid.outs);
        let flow = grid.flow;
        let areas = Areas {
            explicit: grid.explicit,
            before: grid.placed.before,
            axes: [grid.columns, grid.rows],
            corner: (left, top),
        };
        for out in outs {
            // The room it stands in is the area it goes in only if this grid contains it.
            let inside = matches!(
                self.tree.boxes.get(out).map(|holder| holder.containing),
                Some(crate::flow::Containing::Box(containing)) if containing == flow
            );
            let room = if inside {
                areas.of(self.grid_style(out), padding)
            } else {
                content
            };
            let own = &self.style(out).flex;
            let align = [
                (own.justify_self, style.justify_items),
                (own.align_self, style.align_items),
            ];
            let space = |axis: usize| {
                let (own, around) = align[axis];
                let align = own.or(around);
                Space {
                    length: (room[axis + 2] - room[axis]).max(0.0),
                    share: spread(align, 1.0, 1, false).0,
                    safe: align.safe,
                }
            };
            self.note_out(Out {
                flow: out,
                parent,
                x: room[0],
                y: room[1],
                room: [space(0), space(1)],
            });
        }
        if self
            .tree
            .boxes
            .get(flow)
            .is_some_and(|holder| holder.places_outs)
        {
            self.grid_areas.insert(flow, areas);
        }
        self.drop_kept();
    }

    /// The edges of the padding box around contents that are so tall.
    fn padding_box(&self, frame: &Frame, height: f32) -> [f32; 4] {
        let Some(block) = self.boxes.get(frame.box_index) else {
            return [0.0; 4];
        };
        let border = |side: usize| block.border[side].width;
        let bars = self.bar_room(frame.flow);
        [
            border(LEFT),
            border(TOP),
            block.width - border(RIGHT) - bars[DOWN],
            frame.above + height + frame.below - border(BOTTOM) - bars[ACROSS],
        ]
    }

    /// The edges of the area in a grid that contains a box out of the flow, if the box
    /// says which. `padding` are those of the grid's padding box.
    pub(super) fn grid_area(&self, grid: usize, out: usize, padding: [f32; 4]) -> [f32; 4] {
        match self.grid_areas.get(&grid) {
            Some(areas) => areas.of(self.grid_style(out), padding),
            None => padding,
        }
    }
}

impl Item {
    /// How far its border box is from the start of its area, which is so long.
    fn along(&self, down: bool, length: f32) -> f32 {
        let (first, second) = if down { (TOP, BOTTOM) } else { (LEFT, RIGHT) };
        let free = length - self.body.outer(down) - self.body.margins(down);
        // Margins that are `auto` take all there is before anything is aligned.
        let before = match (self.body.auto[first], self.body.auto[second]) {
            (true, true) => free.max(0.0) / 2.0,
            (true, false) => free.max(0.0),
            (false, true) => 0.0,
            (false, false) => spread(self.align[usize::from(down)], free, 1, false).0,
        };
        before + self.body.margin[first]
    }
}

impl Grid {
    fn baselines(&self) -> Baselines {
        let mut baselines = Baselines::new();
        for item in &self.items {
            if let Some(last) = item.stands_on() {
                let (above, below) = item.body.beside_baseline(last);
                let reach = baselines
                    .entry(item.shares_row(last))
                    .or_insert((above, below));
                *reach = (reach.0.max(above), reach.1.max(below));
            }
        }
        baselines
    }

    /// Works out [`Item::pushed`] of every item, from what it is like now.
    fn push(&mut self) {
        let baselines = self.baselines();
        let pushed = self.items.iter().map(|item| self.pushed(&baselines, item));
        let pushed: Vec<f32> = pushed.collect();
        for (item, pushed) in self.items.iter_mut().zip(pushed) {
            item.pushed = pushed;
        }
    }

    /// How far the others on its baseline push an item from the top of its area, or from
    /// the bottom if it stands on the last one.
    fn pushed(&self, baselines: &Baselines, item: &Item) -> f32 {
        let Some(last) = item.stands_on() else {
            return 0.0;
        };
        let (above, below) = item.body.beside_baseline(last);
        let reach = baselines.get(&item.shares_row(last));
        reach.map_or(0.0, |reach| {
            if last {
                reach.1 - below
            } else {
                reach.0 - above
            }
        })
    }

    /// The first or last baseline of the grid, with the tops of its items: that of an
    /// item in the first or last row that stands on one, or else of the first or last
    /// item there.
    fn baseline(&self, last: bool, tops: &[f32]) -> Option<f32> {
        let row = |item: &Item| item.shares_row(last).0;
        let rows = self.items.iter().map(row);
        let end = if last { rows.max() } else { rows.min() }?;
        let there = || {
            let items = self.items.iter().enumerate();
            items.filter(|(_, item)| row(item) == end)
        };
        let stands = there().find(|(_, item)| item.stands_on() == Some(last));
        let (at, item) = stands.or_else(|| {
            let column = |(at, item): &(usize, &Item)| (item.lines[0][0], *at);
            if last {
                there().max_by_key(column)
            } else {
                there().min_by_key(column)
            }
        })?;
        Some(tops.get(at)? + item.body.baseline(last))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::assert_rects;

    /// A grid with these styles and contents. What is in it is 5 pixels tall unless it
    /// says otherwise.
    fn grid(style: &str, contents: &str) -> String {
        format!(
            "<style>#g > * {{ height: 5px }}</style><div id=g style=\"display: grid; {style}\">{contents}</div>"
        )
    }

    /// A page, and where Edge has its elements with an ID.
    type Expected = (&'static str, &'static [(&'static str, [f32; 4])]);

    #[test]
    fn columns_share_the_room_by_their_sizes() {
        let cells = "<div id=a></div><div id=b></div><div id=c></div><div id=d></div>";
        assert_rects(
            &grid(
                "width: 300px; grid-template-columns: 50px 1fr 2fr; gap: 10px 5px",
                cells,
            ),
            &[
                ("a", [0.0, 0.0, 50.0, 5.0]),
                ("b", [55.0, 0.0, 80.0, 5.0]),
                ("c", [140.0, 0.0, 160.0, 5.0]),
                ("d", [0.0, 15.0, 50.0, 5.0]),
                ("g", [0.0, 0.0, 300.0, 20.0]),
            ],
        );
        // Less than a whole one leaves room.
        assert_rects(
            &grid("width: 300px; grid-template-columns: .25fr .25fr", cells),
            &[("a", [0.0, 0.0, 75.0, 5.0]), ("b", [75.0, 0.0, 75.0, 5.0])],
        );
        // `auto` tracks get the same on top of their contents.
        assert_rects(
            &grid(
                "width: 300px; grid-template-columns: auto auto",
                "<div id=a><i style='width: 20px'></i></div><div id=b><i style='width: 80px'></i></div>\
                 <div id=c><i></i></div>",
            ),
            &[
                ("a", [0.0, 0.0, 160.0, 5.0]),
                ("b", [160.0, 0.0, 140.0, 5.0]),
            ],
        );
    }

    #[test]
    fn a_flexible_track_is_not_narrower_than_what_is_in_it() {
        let page = |columns: &str, style: &str| {
            grid(
                &format!("width: 60px; grid-template-columns: {columns}"),
                &format!("<div id=a style='{style}'><i></i></div><div id=b></div>"),
            )
        };
        let (tight, even) = (
            [("a", [0.0, 0.0, 100.0, 5.0]), ("b", [100.0, 0.0, 0.0, 5.0])],
            [("a", [0.0, 0.0, 30.0, 5.0]), ("b", [30.0, 0.0, 30.0, 5.0])],
        );
        assert_rects(&page("1fr 1fr", ""), &tight);
        assert_rects(&page("minmax(0, 1fr) minmax(0, 1fr)", ""), &even);
        assert_rects(&page("1fr 1fr", "overflow: hidden"), &even);
        let fixed = [("a", [0.0, 0.0, 40.0, 5.0]), ("b", [40.0, 0.0, 20.0, 5.0])];
        assert_rects(&page("minmax(auto, 40px) auto", ""), &fixed);
    }

    #[test]
    fn a_grid_as_wide_as_its_contents() {
        assert_rects(
            &grid(
                "float: left; grid-template-columns: 1fr 2fr",
                "<div id=a><i style='width: 30px'></i></div><div id=b><i style='width: 40px'></i></div>",
            ),
            &[("a", [0.0, 0.0, 30.0, 5.0]), ("b", [30.0, 0.0, 60.0, 5.0])],
        );
        assert_rects(
            &grid(
                "float: left; grid-template-columns: auto auto 20px",
                "<div id=a style='grid-column: 1 / 4'><i></i></div><div id=b style='width: 10px'></div>\
                 <div id=c style='width: 30px'></div>",
            ),
            &[
                ("a", [0.0, 0.0, 100.0, 5.0]),
                ("b", [0.0, 5.0, 10.0, 5.0]),
                ("c", [30.0, 5.0, 30.0, 5.0]),
            ],
        );
        assert_rects(
            &grid(
                "float: left; grid-template-columns: auto 1fr; gap: 4px",
                "<div id=a style='grid-column: span 2; width: 100px'></div>\
                 <div id=b style='width: 10px'></div><div id=c style='width: 10px'></div>",
            ),
            &[
                ("a", [0.0, 0.0, 100.0, 5.0]),
                ("b", [0.0, 9.0, 10.0, 5.0]),
                ("c", [14.0, 9.0, 10.0, 5.0]),
            ],
        );
    }

    #[test]
    fn items_go_to_the_next_place_that_is_free() {
        let cells = "<div id=a style='grid-column: span 2'></div><div id=b style='grid-column: span 2'></div>\
                     <div id=c></div><div id=d></div><div id=e style='grid-column: 1'></div><div id=f></div>";
        let columns = "width: 300px; grid-template-columns: repeat(3, 20px);";
        assert_rects(
            &grid(columns, cells),
            &[
                ("a", [0.0, 0.0, 40.0, 5.0]),
                ("b", [0.0, 5.0, 40.0, 5.0]),
                ("c", [40.0, 5.0, 20.0, 5.0]),
                ("d", [0.0, 10.0, 20.0, 5.0]),
                ("e", [0.0, 15.0, 20.0, 5.0]),
                ("f", [20.0, 15.0, 20.0, 5.0]),
            ],
        );
        assert_rects(
            &grid(&format!("{columns} grid-auto-flow: dense"), cells),
            &[
                ("b", [0.0, 5.0, 40.0, 5.0]),
                ("c", [40.0, 0.0, 20.0, 5.0]),
                ("d", [40.0, 5.0, 20.0, 5.0]),
                ("e", [0.0, 10.0, 20.0, 5.0]),
                ("f", [20.0, 10.0, 20.0, 5.0]),
            ],
        );
        // Those bound to a row come first, and make as many columns as they need.
        assert_rects(
            &grid(
                columns,
                "<div id=a style='grid-row: 1'></div><div id=b style='grid-row: 1'></div>\
                 <div id=c style='grid-row: 1; grid-column: 1'></div><div id=d></div>\
                 <div id=e style='grid-row: 1; grid-column: span 2'></div>",
            ),
            &[
                ("a", [20.0, 0.0, 20.0, 5.0]),
                ("b", [40.0, 0.0, 20.0, 5.0]),
                ("c", [0.0, 0.0, 20.0, 5.0]),
                ("d", [0.0, 5.0, 20.0, 5.0]),
                ("e", [60.0, 0.0, 240.0, 5.0]),
            ],
        );
    }

    #[test]
    fn a_grid_can_fill_columns_first() {
        assert_rects(
            "<div style='display: grid; width: 300px; grid-auto-flow: column; \
             grid-template-rows: repeat(3, 5px); grid-auto-columns: 20px'>\
             <div id=a style='grid-row: span 2'></div><div id=b style='grid-row: span 2'></div>\
             <div id=c></div><div id=d></div><div id=e style='grid-row: 1'></div><div id=f></div></div>",
            &[
                ("a", [0.0, 0.0, 20.0, 10.0]),
                ("b", [20.0, 0.0, 20.0, 10.0]),
                ("c", [20.0, 10.0, 20.0, 5.0]),
                ("d", [40.0, 0.0, 20.0, 5.0]),
                ("e", [60.0, 0.0, 20.0, 5.0]),
                ("f", [60.0, 5.0, 20.0, 5.0]),
            ],
        );
    }

    #[test]
    fn lines_go_by_number_name_and_span() {
        assert_rects(
            "<div id=g style='display: grid; width: 300px; grid-auto-columns: 7px; grid-auto-rows: 5px; \
             grid-template-columns: [a] 10px [b] 20px [a] 30px [c]'>\
             <div id=a style='grid-column: a 2'></div><div id=b style='grid-column: b / c'></div>\
             <div id=c style='grid-column: zz'></div><div id=d style='grid-column: span a / c'></div>\
             <div id=e style='grid-column: a / span a 2'></div><div id=f style='grid-column: -1 / -3'></div>\
             <div id=h style='grid-column: 3 / 3'></div></div>",
            &[
                ("a", [30.0, 0.0, 30.0, 5.0]),
                ("b", [10.0, 5.0, 50.0, 5.0]),
                ("c", [67.0, 5.0, 7.0, 5.0]),
                ("d", [30.0, 10.0, 30.0, 5.0]),
                ("e", [0.0, 15.0, 67.0, 5.0]),
                ("f", [10.0, 20.0, 50.0, 5.0]),
                ("h", [30.0, 25.0, 30.0, 5.0]),
            ],
        );
        // Lines before the first one, and `grid-auto-columns` counted back from there.
        assert_rects(
            "<div id=g style='display: grid; width: 300px; grid-template-columns: 10px 20px; \
             grid-auto-columns: 5px 7px; grid-auto-rows: 5px'><div id=a style='grid-column: -5'></div>\
             <div id=b style='grid-column: 1'></div><div id=c style='grid-column: 5'></div></div>",
            &[
                ("a", [0.0, 0.0, 5.0, 5.0]),
                ("b", [12.0, 0.0, 10.0, 5.0]),
                ("c", [54.0, 0.0, 5.0, 5.0]),
            ],
        );
    }

    #[test]
    fn areas_place_items_by_name() {
        assert_rects(
            "<div id=g style=\"display: grid; width: 300px; \
             grid-template: 'h h' 10px 'n m' 20px / 60px 1fr\"><div id=m style='grid-area: m'></div>\
             <div id=n style='grid-area: n'></div><div id=h style='grid-area: h'></div></div>",
            &[
                ("m", [60.0, 10.0, 240.0, 20.0]),
                ("n", [0.0, 10.0, 60.0, 20.0]),
                ("h", [0.0, 0.0, 300.0, 10.0]),
                ("g", [0.0, 0.0, 300.0, 30.0]),
            ],
        );
    }

    #[test]
    fn tracks_repeat_as_often_as_they_fit() {
        let two = "<div id=a></div><div id=b></div>";
        let fit =
            "width: 330px; gap: 10px; grid-template-columns: repeat(auto-fit, minmax(100px, 1fr))";
        assert_rects(
            &grid(fit, two),
            &[
                ("a", [0.0, 0.0, 160.0, 5.0]),
                ("b", [170.0, 0.0, 160.0, 5.0]),
            ],
        );
        let fill =
            "width: 320px; gap: 10px; grid-template-columns: repeat(auto-fill, minmax(90px, 1fr))";
        assert_rects(
            &grid(fill, two),
            &[
                ("a", [0.0, 0.0, 100.0, 5.0]),
                ("b", [110.0, 0.0, 100.0, 5.0]),
            ],
        );
        for (style, width) in [
            ("min-width: 250px", 320.0),
            ("max-width: 250px", 210.0),
            ("", 100.0),
        ] {
            let style = format!(
                "float: left; gap: 10px; grid-template-columns: repeat(auto-fill, 100px); {style}"
            );
            let height = if width == 100.0 { 20.0 } else { 5.0 };
            assert_rects(&grid(&style, two), &[("g", [0.0, 0.0, width, height])]);
        }
        // Empty ones that only fit are gone, with their gaps.
        assert_rects(
            &grid(
                "width: 150px; grid-template-columns: repeat(auto-fit, 40px); justify-content: end; gap: 6px",
                "<div id=a style='grid-column: 1'></div><div id=b style='grid-column: 3'></div>",
            ),
            &[
                ("a", [64.0, 0.0, 40.0, 5.0]),
                ("b", [110.0, 0.0, 40.0, 5.0]),
            ],
        );
        assert_rects(
            "<div id=g style='display: grid; min-height: 90px; grid-auto-flow: column; \
             grid-template-rows: repeat(auto-fill, 40px)'><b></b><b></b><b></b><div id=d></div></div>",
            &[
                ("g", [0.0, 0.0, 800.0, 120.0]),
                ("d", [400.0, 0.0, 400.0, 40.0]),
            ],
        );
    }

    #[test]
    fn rows_are_as_tall_as_their_contents_or_share_a_height() {
        let two = "<div id=a><div style='height: 18px'></div></div><div id=b><div style='height: 18px'></div></div>";
        for (style, first, second, whole) in [
            ("grid-template-rows: 1fr 2fr", 18.0, 36.0, 54.0),
            (
                "grid-template-rows: 1fr 2fr; min-height: 90px",
                30.0,
                60.0,
                90.0,
            ),
            (
                "grid-template-rows: 1fr 2fr; max-height: 15px",
                18.0,
                18.0,
                15.0,
            ),
            ("min-height: 90px", 45.0, 45.0, 90.0),
            ("height: 90px", 45.0, 45.0, 90.0),
        ] {
            assert_rects(
                &format!("<div id=g style='display: grid; width: 100px; {style}'>{two}</div>"),
                &[
                    ("a", [0.0, 0.0, 100.0, first]),
                    ("b", [0.0, first, 100.0, second]),
                    ("g", [0.0, 0.0, 100.0, whole]),
                ],
            );
        }
        // Percentages are of the height that comes out without them.
        assert_rects(
            "<div id=g style='display: grid; width: 100px; grid-template-rows: 50% 20px; row-gap: 10%'>\
             <div id=a><div style='height: 40px'></div></div><div id=b></div></div>",
            &[
                ("g", [0.0, 0.0, 100.0, 60.0]),
                ("a", [0.0, 0.0, 100.0, 30.0]),
                ("b", [0.0, 36.0, 100.0, 20.0]),
            ],
        );
    }

    #[test]
    fn tracks_are_aligned_in_the_grid() {
        for (align, a, b, c) in [
            ("justify-content: end", (50.0, 0.0), 75.0, 15.0),
            ("justify-content: center", (25.0, 0.0), 50.0, 15.0),
            ("justify-content: space-between", (0.0, 0.0), 75.0, 15.0),
            ("justify-content: space-around", (12.5, 0.0), 62.5, 15.0),
            ("align-content: center", (0.0, 15.0), 25.0, 30.0),
            ("align-content: space-between", (0.0, 0.0), 25.0, 45.0),
            (
                "align-content: end; justify-content: start",
                (0.0, 30.0),
                25.0,
                45.0,
            ),
        ] {
            assert_rects(
                &format!(
                    "<div style='display: grid; width: 100px; height: 60px; gap: 5px; \
                     grid-template: 10px 15px / 20px auto; {align}'><div id=a></div>\
                     <div id=b style='width: 25px'></div><div id=c></div></div>"
                ),
                &[
                    ("a", [a.0, a.1, 20.0, 10.0]),
                    ("b", [b, a.1, 25.0, 10.0]),
                    ("c", [a.0, c, 20.0, 15.0]),
                ],
            );
        }
    }

    #[test]
    fn items_are_aligned_in_their_area() {
        for (style, rect) in [
            ("", [0.0, 0.0, 60.0, 30.0]),
            (
                "justify-self: center; align-self: end",
                [25.0, 20.0, 10.0, 10.0],
            ),
            (
                "justify-self: right; align-self: center",
                [50.0, 10.0, 10.0, 10.0],
            ),
            ("margin: auto", [25.0, 10.0, 10.0, 10.0]),
            ("margin-left: auto", [50.0, 0.0, 10.0, 30.0]),
            ("margin: 3px 4px 5px 6px", [6.0, 3.0, 50.0, 22.0]),
            (
                "width: 80px; justify-self: center; height: 40px; align-self: safe center",
                [-10.0, 0.0, 80.0, 40.0],
            ),
            ("width: 50%; height: 50%", [0.0, 0.0, 30.0, 15.0]),
            ("max-width: 20px; min-height: 45px", [0.0, 0.0, 20.0, 45.0]),
        ] {
            assert_rects(
                &format!(
                    "<div style='display: grid; grid-template: 30px / 60px; width: 60px'>\
                     <div id=a style='{style}'><b class=t style='display: block'></b></div></div>"
                ),
                &[("a", rect)],
            );
        }
    }

    #[test]
    fn baselines_of_a_row_are_on_one_line() {
        let font = "font: 10px/20px Liberation Mono";
        assert_rects(
            &format!(
                "<div id=g style='display: grid; width: 300px; grid-template-columns: 1fr 1fr 1fr; \
                 align-items: last baseline; {font}'><div id=a>x</div><div id=b>x<br>x</div>\
                 <div id=c style='padding-bottom: 7px'>x</div></div>"
            ),
            &[
                ("g", [0.0, 0.0, 300.0, 47.0]),
                ("a", [0.0, 20.0, 100.0, 20.0]),
                ("b", [100.0, 0.0, 100.0, 40.0]),
                ("c", [200.0, 20.0, 100.0, 27.0]),
            ],
        );
        assert_rects(
            &format!(
                "<div id=g style='display: grid; width: 300px; grid-template-columns: 1fr 1fr; \
                 align-items: baseline; {font}'><div id=a style='grid-row: span 2; padding-top: 12px'>\
                 x<br>x<br>x</div><div id=b>x</div><div id=c>x</div></div>"
            ),
            &[
                ("g", [0.0, 0.0, 300.0, 72.0]),
                ("a", [0.0, 0.0, 150.0, 72.0]),
                ("b", [150.0, 12.0, 150.0, 20.0]),
                ("c", [150.0, 42.0, 150.0, 20.0]),
            ],
        );
    }

    #[test]
    fn boxes_out_of_the_flow_go_in_the_area_they_name() {
        let grid = |style: &str| {
            format!(
                "<div style='display: grid; position: relative; width: 280px; height: 80px; padding: 10px; \
                 grid-template: 30px 40px / 50px 60px'><div id=a class=a style='width: 10px; height: 10px; {style}'>\
                 </div></div>"
            )
        };
        for (style, rect) in [
            ("", [0.0, 0.0, 10.0, 10.0]),
            ("grid-area: 2 / 2", [60.0, 40.0, 10.0, 10.0]),
            (
                "grid-area: 2 / 2; top: 0; left: 0; right: 0; bottom: 0; width: auto; height: auto",
                [60.0, 40.0, 240.0, 60.0],
            ),
            ("grid-column: 9; left: 1px", [1.0, 0.0, 10.0, 10.0]),
            (
                "justify-self: end; align-self: center",
                [290.0, 45.0, 10.0, 10.0],
            ),
        ] {
            assert_rects(&grid(style), &[("a", rect)]);
        }
        // One further inside goes by the lines too, and one that another box contains
        // stands in the content box.
        assert_rects(
            "<div style='display: grid; position: relative; width: 100px; grid-template: 20px 30px / 30px 40px'>\
             <div><div id=a class=a style='left: 0; top: 0; width: 5px; height: 5px; grid-area: 2 / 2'></div></div></div>",
            &[("a", [30.0, 20.0, 5.0, 5.0])],
        );
        assert_rects(
            "<div style='position: relative; width: 200px'><div style='display: grid; width: 100px; height: 50px; \
             padding: 10px; grid-template: 20px / 30px'><div id=a class=a style='width: 5px; height: 5px; \
             grid-column: 1; justify-self: end'></div></div></div>",
            &[("a", [105.0, 10.0, 5.0, 5.0])],
        );
    }

    #[test]
    fn spread_tracks_count_what_is_between_them() {
        let pages: [Expected; 2] = [
            (
                "<div style='display: grid; width: 290px; grid-template-columns: repeat(4, \
                 20px); justify-content: space-between'><b id=a style='grid-column: 1 / \
                 3'></b><b id=b style='grid-column: 2 / 5; height: 5px'></b><b id=c \
                 style='width: 100%; grid-column: span 2'></b></div>",
                &[
                    ("a", [0.0, 0.0, 110.0, 0.0]),
                    ("b", [90.0, 0.0, 200.0, 5.0]),
                    ("c", [0.0, 5.0, 110.0, 0.0]),
                ],
            ),
            (
                "<div style='display: grid; height: 100px; grid-template-rows: 20px 20px; \
                 align-content: space-evenly'><b id=a style='grid-row: 1 / 3'></b><b id=b \
                 style='height: 50%'></b></div>",
                &[
                    ("a", [0.0, 15.0, 800.0, 55.0]),
                    ("b", [0.0, 85.0, 800.0, 0.0]),
                ],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn rows_before_the_first_line_stand_alone_without_explicit_ones() {
        let pages: [Expected; 4] = [
            (
                "<div id=g style='display: grid; grid-auto-rows: 10px'><b id=a \
                 style='grid-row: span 1 / -3'></b></div>",
                &[
                    ("g", [0.0, 0.0, 800.0, 10.0]),
                    ("a", [0.0, 0.0, 800.0, 10.0]),
                ],
            ),
            (
                "<div id=g style='display: grid; grid-auto-rows: 10px'><b id=a \
                 style='grid-row: -4'></b><b id=b style='grid-row: 1'></b></div>",
                &[
                    ("g", [0.0, 0.0, 800.0, 40.0]),
                    ("a", [0.0, 0.0, 800.0, 10.0]),
                    ("b", [0.0, 30.0, 800.0, 10.0]),
                ],
            ),
            (
                "<div id=g style='display: grid; grid-auto-rows: 10px; grid-template-rows: \
                 20px'><b id=a style='grid-row: span 1 / -3'></b></div>",
                &[
                    ("g", [0.0, 0.0, 800.0, 40.0]),
                    ("a", [0.0, 0.0, 800.0, 10.0]),
                ],
            ),
            (
                "<div id=g style='display: grid; width: 300px; grid-auto-columns: 40px'><b \
                 id=a style='grid-column: auto / -2'></b><b id=b></b><b id=c \
                 class=t></b></div>",
                &[
                    ("g", [0.0, 0.0, 300.0, 10.0]),
                    ("a", [0.0, 0.0, 40.0, 0.0]),
                    ("b", [40.0, 0.0, 40.0, 0.0]),
                    ("c", [0.0, 0.0, 10.0, 10.0]),
                ],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn flexible_rows_share_the_height_that_they_made() {
        let pages: [Expected; 4] = [
            (
                "<div id=g style='display: grid; grid-template-rows: repeat(2, minmax(0, \
                 0.4fr))'><b id=a style='grid-row: 2; height: 100px'></b></div>",
                &[
                    ("g", [0.0, 0.0, 800.0, 80.0]),
                    ("a", [0.0, 32.0, 800.0, 100.0]),
                ],
            ),
            (
                "<div id=g style='display: grid; grid-auto-rows: 0.5fr'><b id=a \
                 style='overflow: hidden'><i style='height: 15px'></i></b></div>",
                &[("g", [0.0, 0.0, 800.0, 9.0]), ("a", [0.0, 0.0, 800.0, 4.5])],
            ),
            (
                "<div id=g style='display: grid; grid-template-rows: 2fr max-content \
                 0.5fr'><b id=a style='grid-row: span 2 / 4'><b class=t style='display: \
                 block'></b></b></div>",
                &[
                    ("g", [0.0, 0.0, 800.0, 25.0]),
                    ("a", [0.0, 20.0, 800.0, 5.0]),
                ],
            ),
            (
                "<div id=g style='display: inline-grid; grid-auto-columns: 0.5fr'><b id=a \
                 style='min-width: 0'><b style='display: block; width: 60px; height: \
                 5px'></b></b></div>",
                &[("g", [0.0, 9.0, 30.0, 5.0]), ("a", [0.0, 9.0, 15.0, 5.0])],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn items_over_several_tracks_make_them_grow_up_to_their_limits() {
        let pages: [Expected; 4] = [
            (
                "<div style='display: grid; grid-template-columns: 20px 20px; \
                 grid-template-rows: auto auto'><b id=a style='padding: 5px; grid-row: span \
                 2'></b><b id=b></b></div>",
                &[("a", [0.0, 0.0, 20.0, 10.0]), ("b", [20.0, 0.0, 20.0, 0.0])],
            ),
            (
                "<div style='display: grid; grid-template-columns: 20px 20px; \
                 grid-template-rows: auto fit-content(2px)'><b id=a style='padding: 5px; \
                 grid-row: span 2'></b><b id=b style='height: 3px'></b><b id=c></b></div>",
                &[
                    ("a", [0.0, 0.0, 20.0, 10.0]),
                    ("b", [20.0, 0.0, 20.0, 3.0]),
                    ("c", [20.0, 6.5, 20.0, 3.5]),
                ],
            ),
            (
                "<div style='width: 90px'><div id=g style='float: left; display: grid; \
                 grid-template-columns: repeat(2, fit-content(30%)); column-gap: 5px'><b \
                 id=a style='width: 100%; grid-column: span 2'><i style='width: \
                 40px'></i><i style='width: 40px'></i></b><b id=b></b><b \
                 id=c></b></div></div>",
                &[
                    ("g", [0.0, 0.0, 80.0, 36.0]),
                    ("a", [0.0, 0.0, 53.0, 36.0]),
                    ("b", [0.0, 36.0, 24.0, 0.0]),
                    ("c", [29.0, 36.0, 24.0, 0.0]),
                ],
            ),
            (
                "<div id=g style='display: grid; grid-template-columns: 30px 30px'><b id=a \
                 style='height: 16px; grid-column: 2; grid-row: span 3'></b><b id=b \
                 style='overflow: hidden; border: 2px solid'><b class=t style='display: \
                 block'></b></b></div>",
                &[
                    ("g", [0.0, 0.0, 800.0, 22.0]),
                    ("a", [30.0, 0.0, 30.0, 16.0]),
                    ("b", [0.0, 4.0, 30.0, 14.0]),
                ],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn smallest_and_largest_heights_go_by_the_row() {
        let pages: [Expected; 2] = [
            (
                "<div id=g style='display: grid; justify-items: start'><b id=a \
                 style='max-height: 20%; align-self: end; width: 10px'><i style='height: \
                 40px'></i></b></div>",
                &[
                    ("g", [0.0, 0.0, 800.0, 40.0]),
                    ("a", [0.0, 32.0, 10.0, 8.0]),
                ],
            ),
            (
                "<div id=g style='display: grid; width: 800px'><b id=a style='min-height: \
                 30px; padding: 5%; box-sizing: border-box'></b></div>",
                &[
                    ("g", [0.0, 0.0, 800.0, 80.0]),
                    ("a", [0.0, 0.0, 800.0, 80.0]),
                ],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn offsets_in_percent_are_of_the_area() {
        let pages: [Expected; 1] = [(
            "<div style='display: grid; width: 300px; grid-template-columns: 100px \
                 100px; grid-template-rows: auto'><b id=a style='position: relative; left: \
                 10%; top: 50%; height: 40px'></b><b id=b style='position: relative; right: \
                 10%; bottom: 25%; height: 20px'></b></div>",
            &[
                ("a", [10.0, 20.0, 100.0, 40.0]),
                ("b", [90.0, -10.0, 100.0, 20.0]),
            ],
        )];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn items_without_a_line_that_go_by_their_row_stand_on_no_baseline() {
        let pages: [Expected; 3] = [
            (
                "<div style='display: grid; width: 200px; grid-template-columns: 100px \
                 100px; align-items: baseline; font: 10px/20px Courier New'><b id=a>x</b><b \
                 id=b style='height: 50%'></b></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 20.0]),
                    ("b", [100.0, 0.0, 100.0, 10.0]),
                ],
            ),
            (
                "<div style='display: grid; width: 200px; grid-template-columns: 100px \
                 100px; align-items: baseline'><b id=a></b><b id=b style='height: 50%'><i \
                 style='height: 8px; vertical-align: baseline'></i></b></div>",
                &[
                    ("a", [0.0, 14.0, 100.0, 0.0]),
                    ("b", [100.0, 0.0, 100.0, 9.0]),
                ],
            ),
            (
                "<div style='display: grid; width: 200px; grid-template-columns: 100px \
                 100px; align-items: baseline'><b id=a></b><b id=b style='max-height: 20%; \
                 padding: 5px'></b></div>",
                &[
                    ("a", [0.0, 0.0, 100.0, 0.0]),
                    ("b", [100.0, 0.0, 100.0, 10.0]),
                ],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn pictures_in_a_grid_keep_their_size_unless_they_are_stretched() {
        // 40 by 20 pixels.
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAACgAAAAUCAAAAADaLSBnAAAAFElEQVR4nGNwIBIwjCocVTiqEAQAZfTIAQpzOyEAAAAASUVORK5CYII=";
        let pages: [Expected; 12] = [
            (
                "<div style='display: grid; grid-template-columns: 100px; \
                 grid-template-rows: 60px'><img id=x src=PNG style=''></div>",
                &[("x", [0.0, 0.0, 40.0, 20.0])],
            ),
            (
                "<div style='display: grid; grid-template-columns: 100px; \
                 grid-template-rows: 60px'><img id=x src=PNG style='justify-self: \
                 stretch'></div>",
                &[("x", [0.0, 0.0, 100.0, 50.0])],
            ),
            (
                "<div style='display: grid; grid-template-columns: 100px; \
                 grid-template-rows: 60px'><img id=x src=PNG style='align-self: \
                 stretch'></div>",
                &[("x", [0.0, 0.0, 120.0, 60.0])],
            ),
            (
                "<div style='display: grid; grid-template-columns: 100px; \
                 grid-template-rows: 60px'><img id=x src=PNG style='place-self: \
                 stretch'></div>",
                &[("x", [0.0, 0.0, 100.0, 60.0])],
            ),
            (
                "<div style='display: grid; grid-template-columns: 100px; \
                 grid-template-rows: 60px'><img id=x src=PNG style='place-self: center \
                 end'></div>",
                &[("x", [60.0, 20.0, 40.0, 20.0])],
            ),
            (
                "<div style='display: grid; grid-template-columns: 100px; \
                 grid-template-rows: 60px'><img id=x src=PNG style='width: 50%'></div>",
                &[("x", [0.0, 0.0, 50.0, 25.0])],
            ),
            (
                "<div style='display: grid; grid-template-columns: 100px; \
                 grid-template-rows: 60px'><img id=x src=PNG style='height: 50px'></div>",
                &[("x", [0.0, 0.0, 100.0, 50.0])],
            ),
            (
                "<div style='display: grid; grid-template-columns: 100px; \
                 grid-template-rows: 60px'><img id=x src=PNG style='height: 100%'></div>",
                &[("x", [0.0, 0.0, 120.0, 60.0])],
            ),
            (
                "<div style='display: grid; width: 200px; grid-template-columns: auto \
                 auto'><img id=x src=PNG><b id=y></b></div>",
                &[
                    ("x", [0.0, 0.0, 40.0, 20.0]),
                    ("y", [120.0, 0.0, 80.0, 20.0]),
                ],
            ),
            (
                "<div style='display: grid; width: 30px; grid-template-columns: 1fr'><img \
                 id=x src=PNG></div>",
                &[("x", [0.0, 0.0, 40.0, 20.0])],
            ),
            (
                "<div style='display: inline-grid; grid-template-rows: 100px'><img id=x \
                 src=PNG style='align-self: stretch'></div>",
                &[("x", [0.0, 0.0, 200.0, 100.0])],
            ),
            (
                "<div style='display: grid; width: 30px; grid-template-columns: 1fr'><img \
                 id=x src=PNG style='max-width: 100%'></div>",
                &[("x", [0.0, 0.0, 30.0, 15.0])],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(&page.replace("PNG", png), rects);
        }
    }

    #[test]
    fn controls_fill_their_area_but_pages_do_not() {
        let pages: [Expected; 1] = [(
            "<div style='display: grid; grid-template-columns: 150px 150px; \
                 grid-auto-rows: 60px'><button id=a></button><input id=b><table id=c><td \
                 class=t></table><select id=d></select><hr id=e><iframe \
                 id=f></iframe></div>",
            &[
                ("a", [0.0, 0.0, 150.0, 60.0]),
                ("b", [150.0, 0.0, 150.0, 60.0]),
                ("c", [0.0, 60.0, 150.0, 60.0]),
                ("d", [150.0, 60.0, 150.0, 60.0]),
                ("e", [74.0, 128.0, 2.0, 44.0]),
                ("f", [150.0, 120.0, 304.0, 154.0]),
            ],
        )];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    /// A grid with one item, which is `lines` in rows and in columns.
    fn one_item(template: &str, lines: &str) -> [[f32; 4]; 2] {
        let page = format!(
            "<!DOCTYPE html><style>body {{ margin: 0 }}</style><div id=g style='display: \
             inline-grid; grid-auto-rows: 1px; grid-auto-columns: 1px; vertical-align: top; \
             grid-template: {template} / {template}'><b id=a style='grid-row: {lines}; grid-column: {lines}'>\
             </b></div>"
        );
        let (_, found) = crate::layout::tests::laid_out(&page, 1.0);
        ["g", "a"].map(|id| found.iter().find(|(name, _)| name == id).unwrap().1)
    }

    #[test]
    fn a_grid_has_at_most_ten_thousand_rows_and_columns() {
        for (template, lines, first, length) in [
            ("none", "9999", 9998.0, 9999.0),
            ("none", "10000", 9999.0, 10_000.0),
            // What goes past the last one goes in it.
            ("none", "10001", 9999.0, 10_000.0),
            ("none", "2000000000", 9999.0, 10_000.0),
            ("none", "9999 / span 2", 9998.0, 10_000.0),
            ("repeat(9999, 1px)", "-2", 9998.0, 9999.0),
            ("repeat(10000, 1px)", "-2", 9999.0, 10_000.0),
            ("repeat(10001, 1px)", "-2", 9999.0, 10_000.0),
            ("repeat(5001, 1px 1px)", "-2", 9999.0, 10_000.0),
            ("repeat(9999, 1px)", "10000", 9999.0, 10_000.0),
            ("repeat(9999, 1px)", "10001", 9999.0, 10_000.0),
            ("repeat(9999, 1px)", "x", 9999.0, 10_000.0),
            // Before the first line there is no more room than that either.
            ("none", "-10001", 0.0, 1.0),
            ("repeat(9999, 1px)", "-10001", 0.0, 10_000.0),
            ("repeat(10000, 1px)", "-10002", 0.0, 10_000.0),
        ] {
            let [grid, item] = one_item(template, lines);
            assert_eq!(grid, [0.0, 0.0, length, length], "{template}, {lines}");
            assert_eq!([item[0], item[1]], [first, first], "{template}, {lines}");
        }
        let [_, all] = one_item("none", "span 20000");
        assert_eq!([all[2], all[3]], [10_000.0; 2]);
    }

    #[test]
    fn items_past_the_last_row_or_column_go_in_the_last_one() {
        for (flow, axis) in [("row", 1), ("column", 0), ("row dense", 1)] {
            let html = format!(
                "<!DOCTYPE html><style>body, p {{ margin: 0 }}</style><div style='display: grid; \
                 grid-auto-flow: {flow}; grid-auto-rows: 1px; grid-auto-columns: 1px'>{}</div>",
                (0..10_003)
                    .map(|at| format!("<p id=p{at}></p>"))
                    .collect::<String>()
            );
            let (_, found) = crate::layout::tests::laid_out(&html, 1.0);
            let starts: Vec<f32> = found.iter().map(|(_, rect)| rect[axis]).collect();
            let last = &starts[9_998..];
            assert_eq!(
                last,
                [9_998.0, 9_999.0, 9_999.0, 9_999.0, 9_999.0],
                "{flow}"
            );
        }
    }

    #[test]
    fn tracks_past_their_part_give_an_item_no_room_to_share() {
        let pages: [Expected; 2] = [
            (
                "<div id=g style='float: left; display: grid; grid-template-columns: 1fr \
                 0.3fr'><b></b><b id=a><i style='width: 20px'></i><i style='width: \
                 20px'></i><i style='width: 20px'></i></b></div>",
                &[
                    ("g", [0.0, 0.0, 40.0, 54.0]),
                    ("a", [20.0, 0.0, 20.0, 54.0]),
                ],
            ),
            (
                "<div id=g style='float: left; display: grid; grid-template-columns: 1fr \
                 0.5fr'><b></b><b id=a><i style='width: 20px'></i><i style='width: \
                 20px'></i><i style='width: 20px'></i></b></div>",
                &[
                    ("g", [0.0, 0.0, 90.0, 54.0]),
                    ("a", [60.0, 0.0, 30.0, 54.0]),
                ],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn aligned_boxes_out_of_the_flow_stay_in_the_grid_not_in_their_area() {
        let pages: [Expected; 1] = [(
            "<div style='display: grid; position: relative; width: 200px; \
                 grid-template: 30px 30px 30px / 60px 60px 60px'><b id=a style='position: \
                 absolute; grid-area: 1 / 1 / span 1; align-self: end; top: 0; bottom: 0; \
                 width: 9px; height: 50px'></b><b id=b style='position: absolute; \
                 grid-area: 2 / 1 / span 1; align-self: end; top: 0; bottom: 0; width: 9px; \
                 height: 50px'></b><b id=c style='position: absolute; grid-area: 3 / 1 / \
                 span 1; align-self: start; top: 0; bottom: 0; width: 9px; height: \
                 50px'></b><b id=d style='position: absolute; grid-area: 2 / 1 / span 1; \
                 align-self: start; top: 0; bottom: 0; width: 9px; height: 120px'></b><b \
                 id=e style='position: absolute; grid-area: 2 / 1 / span 1; align-self: \
                 safe end; top: 0; bottom: 0; width: 9px; height: 50px'></b><b id=f \
                 style='position: absolute; grid-area: 1 / 1 / span 1; align-self: unsafe \
                 end; top: 0; bottom: 0; width: 9px; height: 50px'></b></div>",
            &[
                ("a", [0.0, 0.0, 9.0, 50.0]),
                ("b", [0.0, 10.0, 9.0, 50.0]),
                ("c", [0.0, 40.0, 9.0, 50.0]),
                ("d", [0.0, 0.0, 9.0, 120.0]),
                ("e", [0.0, 30.0, 9.0, 50.0]),
                ("f", [0.0, -20.0, 9.0, 50.0]),
            ],
        )];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn names_that_come_again_in_a_repetition_are_counted_in_order() {
        let pages: [Expected; 3] = [
            (
                "<div style='display: grid; grid-template-columns: repeat(3, [a] 10px [a] \
                 20px); width: 100px'><b id=a style='grid-column: a 3'></b><b id=b \
                 style='grid-column: a 4'></b><b id=c style='grid-column: a -1'></b><b id=d \
                 style='grid-column: a -3'></b><b id=e style='grid-column: span a 2 / \
                 5'></b><b id=f style='grid-column: a 2 / span a 2'></b></div>",
                &[
                    ("a", [30.0, 0.0, 10.0, 0.0]),
                    ("b", [40.0, 0.0, 20.0, 0.0]),
                    ("c", [70.0, 0.0, 20.0, 0.0]),
                    ("d", [40.0, 0.0, 20.0, 0.0]),
                    ("e", [30.0, 0.0, 30.0, 0.0]),
                    ("f", [10.0, 0.0, 30.0, 0.0]),
                ],
            ),
            (
                "<div style='display: grid; grid-template-columns: repeat(2, [a] 10px [a]); \
                 width: 100px'><b id=a style='grid-column: a 1'></b><b id=b \
                 style='grid-column: a 2'></b><b id=c style='grid-column: a 3'></b><b id=d \
                 style='grid-column: a -1'></b><b id=e style='grid-column: a -2'></b></div>",
                &[
                    ("a", [0.0, 0.0, 10.0, 0.0]),
                    ("b", [10.0, 0.0, 10.0, 0.0]),
                    ("c", [20.0, 0.0, 80.0, 0.0]),
                    ("d", [20.0, 0.0, 80.0, 0.0]),
                    ("e", [10.0, 0.0, 10.0, 0.0]),
                ],
            ),
            (
                "<div style='display: grid; grid-template-columns: [a] 5px repeat(3, [a] \
                 10px [a] 20px [b a]) [a]; width: 100px'><b id=a style='grid-column: a \
                 4'></b><b id=b style='grid-column: a -2'></b><b id=c style='grid-column: b \
                 2'></b></div>",
                &[
                    ("a", [35.0, 0.0, 10.0, 0.0]),
                    ("b", [75.0, 0.0, 20.0, 0.0]),
                    ("c", [65.0, 0.0, 10.0, 0.0]),
                ],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn tall_items_in_rows_of_a_pixel_fill_the_columns() {
        let pages: [Expected; 3] = [
            (
                "<div style='display: grid; grid-template-columns: repeat(4, 10px); \
                 grid-auto-rows: 1px; width: 100px'><b id=i0 style='grid-row: span \
                 300'></b><b id=i1 style='grid-row: span 350'></b><b id=i2 style='grid-row: \
                 span 400'></b><b id=i3 style='grid-row: span 300'></b><b id=i4 \
                 style='grid-row: span 350'></b><b id=i5 style='grid-row: span 400'></b><b \
                 id=i6 style='grid-row: span 300'></b><b id=i7 style='grid-row: span \
                 350'></b><b id=i8 style='grid-row: span 400'></b><b id=i9 style='grid-row: \
                 span 300'></b><b id=i10 style='grid-row: span 350'></b><b id=i11 \
                 style='grid-row: span 400'></b></div>",
                &[
                    ("i0", [0.0, 0.0, 10.0, 300.0]),
                    ("i1", [10.0, 0.0, 10.0, 350.0]),
                    ("i2", [20.0, 0.0, 10.0, 400.0]),
                    ("i3", [30.0, 0.0, 10.0, 300.0]),
                    ("i4", [0.0, 300.0, 10.0, 350.0]),
                    ("i5", [30.0, 300.0, 10.0, 400.0]),
                    ("i6", [10.0, 350.0, 10.0, 300.0]),
                    ("i7", [20.0, 400.0, 10.0, 350.0]),
                    ("i8", [0.0, 650.0, 10.0, 400.0]),
                    ("i9", [10.0, 650.0, 10.0, 300.0]),
                    ("i10", [30.0, 700.0, 10.0, 350.0]),
                    ("i11", [20.0, 750.0, 10.0, 400.0]),
                ],
            ),
            (
                "<div style='display: grid; grid-auto-flow: dense; grid-template-columns: \
                 repeat(3, 10px); grid-auto-rows: 1px; width: 100px'><b id=i0 \
                 style='grid-row: span 200; grid-column: span 1'></b><b id=i1 \
                 style='grid-row: span 90; grid-column: span 1'></b><b id=i2 \
                 style='grid-row: span 350; grid-column: span 1'></b><b id=i3 \
                 style='grid-row: span 40; grid-column: span 2'></b><b id=i4 \
                 style='grid-row: span 120; grid-column: span 1'></b><b id=i5 \
                 style='grid-row: span 260; grid-column: span 1'></b><b id=i6 \
                 style='grid-row: span 200; grid-column: span 1'></b><b id=i7 \
                 style='grid-row: span 90; grid-column: span 1'></b><b id=i8 \
                 style='grid-row: span 350; grid-column: span 2'></b><b id=i9 \
                 style='grid-row: span 40; grid-column: span 1'></b><b id=i10 \
                 style='grid-row: span 120; grid-column: span 1'></b><b id=i11 \
                 style='grid-row: span 260; grid-column: span 1'></b></div>",
                &[
                    ("i0", [0.0, 0.0, 10.0, 200.0]),
                    ("i1", [10.0, 0.0, 10.0, 90.0]),
                    ("i2", [20.0, 0.0, 10.0, 350.0]),
                    ("i3", [0.0, 200.0, 20.0, 40.0]),
                    ("i4", [0.0, 240.0, 10.0, 120.0]),
                    ("i5", [10.0, 240.0, 10.0, 260.0]),
                    ("i6", [20.0, 350.0, 10.0, 200.0]),
                    ("i7", [10.0, 90.0, 10.0, 90.0]),
                    ("i8", [0.0, 500.0, 20.0, 350.0]),
                    ("i9", [0.0, 360.0, 10.0, 40.0]),
                    ("i10", [20.0, 550.0, 10.0, 120.0]),
                    ("i11", [20.0, 670.0, 10.0, 260.0]),
                ],
            ),
            (
                "<div style='display: grid; grid-template-columns: repeat(4, 10px); \
                 grid-auto-rows: 1px; width: 100px'><b id=x style='grid-area: 1 / 1 / span \
                 9999'></b><b id=y style='grid-area: 1 / 3 / span 9999'></b><b id=i0 \
                 style='height: 1px'></b><b id=i1 style='height: 1px'></b><b id=i2 \
                 style='height: 1px'></b><b id=i3 style='height: 1px'></b></div>",
                &[
                    ("x", [0.0, 0.0, 10.0, 9999.0]),
                    ("y", [20.0, 0.0, 10.0, 9999.0]),
                    ("i0", [10.0, 0.0, 10.0, 1.0]),
                    ("i1", [30.0, 0.0, 10.0, 1.0]),
                    ("i2", [10.0, 1.0, 10.0, 1.0]),
                    ("i3", [30.0, 1.0, 10.0, 1.0]),
                ],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }

    #[test]
    fn columns_as_narrow_and_as_wide_as_their_contents() {
        let pages: [Expected; 2] = [
            (
                "<div style='display: grid; grid-template-columns: min-content max-content \
                 1fr; width: 300px'><b id=a><i style='width: 20px'></i><i style='width: \
                 30px'></i></b><b id=b><i style='width: 20px'></i><i style='width: \
                 30px'></i></b><b id=c></b></div>",
                &[
                    ("a", [0.0, 0.0, 30.0, 36.0]),
                    ("b", [30.0, 0.0, 50.0, 36.0]),
                    ("c", [80.0, 0.0, 220.0, 36.0]),
                ],
            ),
            (
                "<div style='display: grid; grid-template-columns: minmax(min-content, \
                 25px) minmax(10px, max-content) min-content; width: 60px'><b id=a><i \
                 style='width: 20px'></i><i style='width: 30px'></i></b><b id=b><i \
                 style='width: 20px'></i><i style='width: 30px'></i></b><b id=c \
                 style='grid-column: 2 / span 2'><i style='width: 70px'></i></b></div>",
                &[
                    ("a", [0.0, 0.0, 30.0, 36.0]),
                    ("b", [30.0, 0.0, 10.0, 36.0]),
                    ("c", [30.0, 36.0, 70.0, 18.0]),
                ],
            ),
        ];
        for (page, rects) in pages {
            assert_rects(page, rects);
        }
    }
}
