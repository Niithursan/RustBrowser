//! Block layout with the CSS 2 box model: block boxes stacked down the page
//! with their widths, heights, margins, borders and padding, vertical margins
//! collapsing where CSS 2 says they do, and their paragraphs broken into lines
//! ([`crate::lines`]). Inline blocks are laid out on their own first and then
//! put on their line.
//!
//! Layout is its own tree. Each box refers to the node it came from by number and
//! never owns it; its position is relative to its parent box, and a finished
//! layout is never edited. The walk uses an explicit stack, never recursion,
//! because the page decides how deep its tree is.
//!
//! While the walk runs, positions are kept on the page, because a box's top
//! is not known until margins that may collapse through it are settled; they
//! are made relative to the parent box once the whole page is laid out. What is
//! inside an inline block has positions from that block's own corner instead.

use crate::css::selector::PseudoElement;
use crate::dom::{Document, Namespace, NodeId};
use crate::flow::{Content, FlowTree, Paragraph, Token};
use crate::font::Fonts;
use crate::lines::{self, InlineBlock, InlineBox, Line, Piece, Setup, TextPiece};
use crate::style::{
    BOTTOM, Border, BoxSizing, Color, ComputedStyle, Display, LEFT, RIGHT, Size, Styles, TOP,
};

/// Lengths are in CSS pixels.
#[derive(Debug)]
pub struct BlockBox {
    pub node: NodeId,
    /// Set for a box an element's `::before` or `::after` makes.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "room for selection and screen readers; nothing reads it yet"
        )
    )]
    pub pseudo: Option<PseudoElement>,
    /// The border box, relative to the parent's border box.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// By side, with widths a whole number of screen pixels.
    pub border: [Border; 4],
    pub background: Color,
    /// Its block boxes, as indexes into [`LayoutTree::boxes`]. Inline blocks
    /// are on its lines.
    pub children: Vec<usize>,
    pub lines: Vec<Line>,
}

#[derive(Debug)]
pub struct LayoutTree {
    /// The first box is the page's root box: the viewport.
    pub boxes: Vec<BlockBox>,
    /// The canvas behind everything: the root element's background, or the
    /// body's when the root has none. Transparent when neither has one.
    pub canvas: Color,
    /// How far down the page its contents reach, the margins at its end and
    /// anything sticking out of its box included.
    pub height: f32,
}

/// Something to paint, and where on the page its top-left corner is.
#[derive(Debug)]
pub struct Painted<'a> {
    pub part: Part<'a>,
    pub left: f32,
    pub top: f32,
}

#[derive(Debug)]
pub enum Part<'a> {
    Block(&'a BlockBox),
    Inline(&'a InlineBox),
    /// From the left edge of its piece and the top of its line.
    Text(&'a TextPiece),
}

impl LayoutTree {
    /// Everything on the page in the order CSS 2 appendix E paints it: the
    /// backgrounds and borders of the block boxes, then what is on their lines,
    /// where an inline block paints all of its own contents in its place.
    pub fn painted(&self) -> Vec<Painted<'_>> {
        enum Work<'a> {
            /// A box and the page position its own is relative to.
            Group(usize, f32, f32),
            One(Painted<'a>),
        }
        let mut painted = Vec::new();
        let mut work = vec![Work::Group(0, 0.0, 0.0)];
        while let Some(next) = work.pop() {
            let first = match next {
                Work::One(one) => {
                    painted.push(one);
                    continue;
                }
                Work::Group(index, left, top) => (index, left, top),
            };
            let mut on_lines = Vec::new();
            let mut blocks = vec![first];
            while let Some((index, left, top)) = blocks.pop() {
                let Some(block) = self.boxes.get(index) else {
                    continue;
                };
                let (left, top) = (left + block.x, top + block.y);
                painted.push(Painted {
                    part: Part::Block(block),
                    left,
                    top,
                });
                for line in &block.lines {
                    let (x, y) = (left + line.x, top + line.y);
                    on_lines.extend(line.pieces.iter().map(|piece| match piece {
                        Piece::Block { index, .. } => Work::Group(*index, left, top),
                        Piece::Inline(shape) => Work::One(Painted {
                            part: Part::Inline(shape),
                            left: x + shape.x,
                            top: y + shape.y,
                        }),
                        Piece::Text(text) => Work::One(Painted {
                            part: Part::Text(text),
                            left: x + text.x,
                            top: y,
                        }),
                    }));
                }
                blocks.extend(block.children.iter().rev().map(|&child| (child, left, top)));
            }
            work.extend(on_lines.into_iter().rev());
        }
        painted
    }
}

/// The size of the area the page is laid out in, and how many screen pixels
/// make a CSS pixel, which border widths snap to.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

/// Vertical margins waiting to be placed: they collapse into the largest
/// positive one plus the most negative one.
#[derive(Clone, Copy, Debug, Default)]
struct Margins {
    positive: f32,
    negative: f32,
}

impl Margins {
    fn add(&mut self, margin: f32) {
        self.positive = self.positive.max(margin);
        self.negative = self.negative.min(margin);
    }

    fn total(self) -> f32 {
        self.positive + self.negative
    }
}

/// One open block container.
struct Frame {
    box_index: usize,
    /// In the flow tree.
    flow: usize,
    /// The top of the border box on the page, once known. Until then, the
    /// box's top margin is among the margins waiting to be placed.
    top: Option<f32>,
    /// The content box's left edge on the page, and its width.
    content_left: f32,
    content_width: f32,
    /// The content box's height when it is known before the contents, for
    /// percentages.
    definite_height: Option<f32>,
    /// Starts a block formatting context: no margin collapses through its
    /// edges.
    contains_margins: bool,
    /// The border and padding above and below the content.
    above: f32,
    below: f32,
    /// The content height `height` asks for, and the limits.
    height: Option<f32>,
    min_height: f32,
    max_height: f32,
    margin_bottom: f32,
}

/// Where the walk is in a flow of blocks: the page's, or an inline block's.
#[derive(Default)]
struct Flow {
    /// The bottom of what was placed last.
    cursor: f32,
    /// Margins after it that are not placed yet.
    pending: Margins,
    /// Where the last line's baseline is.
    baseline: Option<f32>,
}

/// One step of the walk through the flow tree.
#[derive(Clone, Copy)]
enum Walk {
    /// A block box, by its place in the flow tree.
    Open(usize),
    Close,
    /// A paragraph, by its box and its place there: its inline blocks first.
    Paragraph(usize, usize),
    /// The paragraph's lines, once those are laid out.
    Lines(usize, usize),
    /// An inline block on its own.
    OpenInline(usize),
    CloseInline(usize),
}

/// The root element and the `<body>` that is its child, if any.
pub fn root_and_body(document: &Document) -> (Option<NodeId>, Option<NodeId>) {
    let root = document
        .nodes
        .children(document.root)
        .find(|&id| document.element(id).is_some());
    let body = root.and_then(|root| {
        document.nodes.children(root).find(|&id| {
            document
                .element(id)
                .is_some_and(|e| e.is(Namespace::Html, "body"))
        })
    });
    (root, body)
}

/// Lays the page out in `area`. `flow` is the page's boxes and text in order,
/// as [`crate::flow::build`] read them.
pub fn layout(
    document: &Document,
    styles: &Styles,
    flow: &FlowTree,
    fonts: &Fonts,
    area: Area,
) -> LayoutTree {
    let no_border = Border {
        width: 0.0,
        style: crate::style::BorderStyle::None,
        color: Color::BLACK,
    };
    // The canvas takes the root's background, or the body's: the element it
    // came from then paints none of its own.
    let (root, body) = root_and_body(document);
    let background = |id: Option<NodeId>| {
        id.and_then(|id| styles.of(id))
            .filter(|s| s.display != Display::None)
            .map_or(Color::TRANSPARENT, |s| s.background)
    };
    let (canvas, propagated) = if background(root).a != 0 {
        (background(root), root)
    } else if root.is_some_and(|r| {
        document
            .element(r)
            .is_some_and(|e| e.is(Namespace::Html, "html"))
    }) && background(body).a != 0
    {
        (background(body), body)
    } else {
        (Color::TRANSPARENT, None)
    };
    let inline_blocks = if flow.has_inline_blocks {
        vec![None; flow.boxes.len()]
    } else {
        Vec::new()
    };
    let mut layout = Layout {
        boxes: vec![BlockBox {
            node: document.root,
            pseudo: None,
            x: 0.0,
            y: 0.0,
            width: area.width,
            height: 0.0,
            border: [no_border; 4],
            background: Color::TRANSPARENT,
            children: Vec::new(),
            lines: Vec::new(),
        }],
        frames: vec![Frame {
            box_index: 0,
            flow: 0,
            top: Some(0.0),
            content_left: 0.0,
            content_width: area.width,
            definite_height: Some(area.height),
            contains_margins: true,
            above: 0.0,
            below: 0.0,
            height: None,
            min_height: 0.0,
            max_height: f32::INFINITY,
            margin_bottom: 0.0,
        }],
        flow: Flow::default(),
        outer: Vec::new(),
        inline_blocks,
        extremes: Vec::new(),
        tree: flow,
        styles,
        initial: ComputedStyle::initial(),
        fonts,
        scale: area.scale,
        propagated,
    };
    if flow.has_inline_blocks {
        layout.measure();
    }
    layout.walk();
    let mut tree = LayoutTree {
        boxes: layout.boxes,
        canvas,
        height: 0.0,
    };
    relative(&mut tree);
    tree.height = reach(&tree);
    tree
}

/// The lowest edge of any box or line.
fn reach(tree: &LayoutTree) -> f32 {
    tree.painted()
        .iter()
        .filter_map(|painted| match painted.part {
            Part::Block(block) => {
                let lines = block.lines.last().map_or(0.0, |line| line.y + line.height);
                Some(painted.top + block.height.max(lines))
            }
            Part::Inline(_) | Part::Text(_) => None,
        })
        .filter(|bottom| bottom.is_finite())
        .fold(0.0, f32::max)
}

/// Makes every position relative to the parent box. A child always comes
/// after its parent in the list, so going backwards turns each child
/// relative while its parent is still on the page. An inline block goes where
/// its line has it.
fn relative(tree: &mut LayoutTree) {
    for index in (0..tree.boxes.len()).rev() {
        let (x, y) = (tree.boxes[index].x, tree.boxes[index].y);
        let mut lines = std::mem::take(&mut tree.boxes[index].lines);
        for line in &mut lines {
            line.y -= y;
            for piece in &line.pieces {
                if let Piece::Block {
                    index,
                    x: left,
                    y: top,
                } = piece
                    && let Some(block) = tree.boxes.get_mut(*index)
                {
                    (block.x, block.y) = (line.x + left, line.y + top);
                }
            }
        }
        tree.boxes[index].lines = lines;
        let children = std::mem::take(&mut tree.boxes[index].children);
        for &child in &children {
            if let Some(child) = tree.boxes.get_mut(child) {
                child.x -= x;
                child.y -= y;
            }
        }
        tree.boxes[index].children = children;
    }
}

/// A border width as drawn: a whole number of screen pixels, and at least
/// one when the width is not zero.
fn snap_border(width: f32, scale: f32) -> f32 {
    if width <= 0.0 {
        0.0
    } else if width * scale < 1.0 {
        1.0 / scale
    } else {
        (width * scale + 0.001).floor() / scale
    }
}

/// The borders as drawn, by side.
pub fn snapped_borders(style: &ComputedStyle, scale: f32) -> [Border; 4] {
    style.border.map(|side| Border {
        width: snap_border(side.width, scale),
        ..side
    })
}

/// A size limit in CSS pixels: `None` for `auto` or `none`.
fn limit(size: Size, of: Option<f32>) -> Option<f32> {
    size.definite(of).filter(|v| v.is_finite())
}

/// A box's edges, and the sizes asked for its content box.
struct Sizing {
    border: [Border; 4],
    padding: [f32; 4],
    /// The borders and padding on the left and right together.
    horizontal: f32,
    width: Option<f32>,
    min_width: f32,
    max_width: f32,
    height: Option<f32>,
    min_height: f32,
    max_height: f32,
}

impl Sizing {
    /// Percentages are of the containing block's width, or of its height, where
    /// those are known. Elsewhere they count as `auto` or nothing.
    fn of(
        style: &ComputedStyle,
        containing: Option<f32>,
        containing_height: Option<f32>,
        scale: f32,
    ) -> Sizing {
        let border = snapped_borders(style, scale);
        let padding = style
            .padding
            .map(|p| p.resolve(containing.unwrap_or(0.0)).max(0.0));
        let edge = |side: usize| border[side].width + padding[side];
        let horizontal = edge(LEFT) + edge(RIGHT);
        // `box-sizing: border-box` sizes include the border and padding.
        let (less_width, less_height) = match style.box_sizing {
            BoxSizing::ContentBox => (0.0, 0.0),
            BoxSizing::BorderBox => (horizontal, edge(TOP) + edge(BOTTOM)),
        };
        let across = |size: Size| limit(size, containing).map(|w| (w - less_width).max(0.0));
        let down = |size: Size| limit(size, containing_height).map(|h| (h - less_height).max(0.0));
        Sizing {
            border,
            padding,
            horizontal,
            width: across(style.width),
            min_width: across(style.min_width).unwrap_or(0.0),
            max_width: across(style.max_width).unwrap_or(f32::INFINITY),
            height: down(style.height),
            min_height: down(style.min_height).unwrap_or(0.0),
            max_height: down(style.max_height).unwrap_or(f32::INFINITY),
        }
    }

    /// The border and padding on one side.
    fn edge(&self, side: usize) -> f32 {
        self.border[side].width + self.padding[side]
    }

    fn clamp_width(&self, width: f32) -> f32 {
        width.min(self.max_width).max(self.min_width)
    }

    fn clamp_height(&self, height: f32) -> f32 {
        height.min(self.max_height).max(self.min_height)
    }
}

/// The walk's state.
struct Layout<'a> {
    boxes: Vec<BlockBox>,
    frames: Vec<Frame>,
    flow: Flow,
    /// The flows around the inline blocks being laid out.
    outer: Vec<Flow>,
    /// The inline blocks laid out so far, by their place in the flow tree.
    inline_blocks: Vec<Option<InlineBlock>>,
    /// For each box of the flow tree, how wide its contents have to be and how
    /// wide they are on lines that never wrap. Only worked out for a page with
    /// inline blocks, which are as wide as their contents.
    extremes: Vec<(f32, f32)>,
    tree: &'a FlowTree,
    styles: &'a Styles,
    initial: ComputedStyle,
    fonts: &'a Fonts,
    scale: f32,
    /// The element whose background the canvas took.
    propagated: Option<NodeId>,
}

impl Layout<'_> {
    fn walk(&mut self) {
        let mut walk = vec![Walk::Close];
        push_contents(&mut walk, self.tree, 0);
        while let Some(step) = walk.pop() {
            match step {
                Walk::Open(flow) => {
                    self.open_block(flow);
                    walk.push(Walk::Close);
                    push_contents(&mut walk, self.tree, flow);
                }
                Walk::Close => self.close_block(),
                Walk::Paragraph(flow, at) => {
                    walk.push(Walk::Lines(flow, at));
                    let tokens = paragraph(self.tree, flow, at).map_or(&[][..], |p| &p.tokens);
                    walk.extend(tokens.iter().rev().filter_map(|token| match token {
                        Token::InlineBlock { flow, .. } => Some(Walk::OpenInline(*flow)),
                        _ => None,
                    }));
                }
                Walk::Lines(flow, at) => {
                    if let Some(paragraph) = paragraph(self.tree, flow, at) {
                        self.add_lines(paragraph);
                    }
                }
                Walk::OpenInline(flow) => {
                    self.open_inline_block(flow);
                    walk.push(Walk::CloseInline(flow));
                    push_contents(&mut walk, self.tree, flow);
                }
                Walk::CloseInline(flow) => self.close_inline_block(flow),
            }
        }
    }

    fn style(&self, flow: usize) -> &ComputedStyle {
        self.tree
            .boxes
            .get(flow)
            .and_then(|holder| holder.source.style(self.styles))
            .unwrap_or(&self.initial)
    }

    /// Works out [`Layout::extremes`], inner boxes first.
    fn measure(&mut self) {
        self.extremes = vec![(0.0, 0.0); self.tree.boxes.len()];
        for (flow, holder) in self.tree.boxes.iter().enumerate().rev() {
            let (mut narrowest, mut widest) = (0.0f32, 0.0f32);
            for content in &holder.contents {
                let (least, most) = match content {
                    Content::Block(block) => self.outer_extremes(*block),
                    Content::Lines(paragraph) => {
                        // An inline block cannot be broken, but it can be as
                        // narrow as its own contents let it.
                        let with = |pick: fn((f32, f32)) -> f32| {
                            lines::extremes(&self.setup(flow, paragraph, 0.0, &|block| {
                                Some(InlineBlock {
                                    width: pick(self.outer_extremes(block)),
                                    ..InlineBlock::default()
                                })
                            }))
                        };
                        (with(|e| e.0).0, with(|e| e.1).1)
                    }
                };
                narrowest = narrowest.max(least);
                widest = widest.max(most);
            }
            self.extremes[flow] = (narrowest, widest);
        }
    }

    /// The same for a box's margin box, once its contents are measured.
    fn outer_extremes(&self, flow: usize) -> (f32, f32) {
        let style = self.style(flow);
        let sizing = Sizing::of(style, None, None, self.scale);
        let margin = |side: usize| style.margin[side].resolve(0.0);
        let around = margin(LEFT) + margin(RIGHT) + sizing.horizontal;
        let (least, most) = self.extremes.get(flow).copied().unwrap_or_default();
        let outer = |contents: f32| sizing.clamp_width(sizing.width.unwrap_or(contents)) + around;
        (outer(least), outer(most))
    }

    fn setup<'s>(
        &'s self,
        flow: usize,
        paragraph: &'s Paragraph,
        width: f32,
        inline_blocks: &'s dyn Fn(usize) -> Option<InlineBlock>,
    ) -> Setup<'s> {
        Setup {
            tree: self.tree,
            paragraph,
            styles: self.styles,
            fonts: self.fonts,
            style: self.style(flow),
            width,
            scale: self.scale,
            inline_blocks,
        }
    }

    /// Adds a paragraph's lines to the innermost box. Lines settle the margins
    /// above them.
    fn add_lines(&mut self, paragraph: &Paragraph) {
        self.settle();
        let Some(frame) = self.frames.last() else {
            return;
        };
        let inline_blocks = |flow: usize| self.inline_blocks.get(flow).copied().flatten();
        let mut lines =
            lines::lines(&self.setup(frame.flow, paragraph, frame.content_width, &inline_blocks));
        let Some(block) = self.boxes.get_mut(frame.box_index) else {
            return;
        };
        let top = self.flow.cursor;
        for line in &mut lines {
            line.x = frame.content_left - block.x;
            line.y += top;
        }
        if let Some(last) = lines.last() {
            self.flow.cursor = last.y + last.height;
            self.flow.baseline = Some(last.y + last.baseline);
        }
        block.lines.extend(lines);
    }

    /// Places the waiting margins: what comes next starts below them, and
    /// every box whose top waited for them starts there too.
    fn settle(&mut self) {
        let y = self.flow.cursor + self.flow.pending.total();
        self.flow.pending = Margins::default();
        self.flow.cursor = y;
        for frame in self.frames.iter_mut().rev() {
            if frame.top.is_some() {
                break;
            }
            frame.top = Some(y);
            if let Some(block) = self.boxes.get_mut(frame.box_index) {
                block.y = y;
            }
        }
    }

    /// Adds a box whose border box is `x` from the left and whose content box
    /// is `width` wide, and makes it the innermost one.
    fn open_box(&mut self, flow: usize, sizing: &Sizing, x: f32, width: f32) -> usize {
        let index = self.boxes.len();
        let source = self.tree.boxes[flow].source;
        let style = self.style(flow);
        let background = if self.propagated == Some(source.node) && source.pseudo.is_none() {
            Color::TRANSPARENT
        } else {
            style.background
        };
        let frame = Frame {
            box_index: index,
            flow,
            // An inline block is in a flow of its own, which starts at 0.
            top: (style.display == Display::InlineBlock).then_some(0.0),
            content_left: x + sizing.edge(LEFT),
            content_width: width,
            definite_height: sizing.height.map(|h| sizing.clamp_height(h)),
            contains_margins: matches!(style.display, Display::FlowRoot | Display::InlineBlock)
                || self.frames.len() == 1,
            above: sizing.edge(TOP),
            below: sizing.edge(BOTTOM),
            height: sizing.height,
            min_height: sizing.min_height,
            max_height: sizing.max_height,
            margin_bottom: style.margin[BOTTOM].resolve(
                self.frames
                    .last()
                    .map_or(0.0, |parent| parent.content_width),
            ),
        };
        self.frames.push(frame);
        self.boxes.push(BlockBox {
            node: source.node,
            pseudo: source.pseudo,
            x,
            y: 0.0,
            width: width + sizing.horizontal,
            height: 0.0,
            border: sizing.border,
            background,
            children: Vec::new(),
            lines: Vec::new(),
        });
        index
    }

    /// Starts a block box below what its parent box holds so far.
    fn open_block(&mut self, flow: usize) {
        let Some(parent) = self.frames.last() else {
            return;
        };
        let parent_index = parent.box_index;
        let parent_left = parent.content_left;
        let containing = parent.content_width;
        let style = self.style(flow);
        let sizing = Sizing::of(style, Some(containing), parent.definite_height, self.scale);
        let margin = |side: usize| style.margin[side].resolve(containing);
        let (auto_left, auto_right) = (
            style.margin[LEFT] == Size::Auto,
            style.margin[RIGHT] == Size::Auto,
        );
        // CSS 2 section 10.3.3, left to right.
        let mut asked = sizing.width;
        let (mut width, mut margin_left) = (0.0, 0.0);
        for _ in 0..3 {
            let (left, right) = (margin(LEFT), margin(RIGHT));
            let wanted;
            (wanted, margin_left) = match asked {
                None => {
                    let rest = containing - left - right - sizing.horizontal;
                    (rest.max(0.0), left)
                }
                Some(width) => {
                    let rest = containing - width - sizing.horizontal;
                    let left = match (auto_left, auto_right) {
                        (true, _) if rest - left - right < 0.0 => 0.0,
                        (true, true) => rest / 2.0,
                        (true, false) => rest - right,
                        // Over-constrained: the right margin gives way.
                        (false, _) => left,
                    };
                    (width, left)
                }
            };
            width = sizing.clamp_width(wanted);
            if width == wanted {
                break;
            }
            asked = Some(width);
        }
        let margin_top = margin(TOP);
        self.flow.pending.add(margin_top);
        let index = self.open_box(flow, &sizing, parent_left + margin_left, width);
        self.boxes[parent_index].children.push(index);
        // A border or padding above the contents, or a new formatting
        // context, keeps the first child's margin apart: the box's top is
        // settled now.
        let Some(frame) = self.frames.last() else {
            return;
        };
        let above = frame.above;
        if above > 0.0 || frame.contains_margins {
            self.settle();
            self.flow.cursor += above;
        }
    }

    /// Starts laying out an inline block on its own, its border box's corner
    /// at 0.
    fn open_inline_block(&mut self, flow: usize) {
        let Some(parent) = self.frames.last() else {
            return;
        };
        let containing = parent.content_width;
        let style = self.style(flow);
        let sizing = Sizing::of(style, Some(containing), parent.definite_height, self.scale);
        // As wide as its contents, but no wider than the box it is in unless
        // they cannot be broken (CSS 2 section 10.3.9).
        let width = sizing.width.unwrap_or_else(|| {
            let margin = |side: usize| style.margin[side].resolve(containing);
            let available = containing - margin(LEFT) - margin(RIGHT) - sizing.horizontal;
            let (least, most) = self.extremes.get(flow).copied().unwrap_or_default();
            most.min(available.max(least))
        });
        let width = sizing.clamp_width(width);
        self.outer.push(std::mem::take(&mut self.flow));
        self.open_box(flow, &sizing, 0.0, width);
        self.flow.cursor = sizing.edge(TOP);
    }

    /// Ends an inline block: it is ready to be put on its line.
    fn close_inline_block(&mut self, flow: usize) {
        let Some(index) = self.frames.last().map(|frame| frame.box_index) else {
            return;
        };
        self.close_block();
        let inner = std::mem::replace(&mut self.flow, self.outer.pop().unwrap_or_default());
        let containing = self.frames.last().map_or(0.0, |f| f.content_width);
        let margin = self.style(flow).margin.map(|m| m.resolve(containing));
        let Some(block) = self.boxes.get(index) else {
            return;
        };
        // It stands on its last line's baseline, or without lines on the
        // bottom of its margin.
        let bottom = block.height + margin[BOTTOM];
        let baseline = inner.baseline.unwrap_or(bottom);
        let made = InlineBlock {
            index,
            width: margin[LEFT] + block.width + margin[RIGHT],
            above: margin[TOP] + baseline,
            below: bottom - baseline,
            left: margin[LEFT],
            top: margin[TOP],
        };
        if let Some(slot) = self.inline_blocks.get_mut(flow) {
            *slot = Some(made);
        }
    }

    /// Ends the innermost block box: its height from its contents, and the
    /// margin below it waiting for what follows.
    fn close_block(&mut self) {
        let Some(frame) = self.frames.last() else {
            return;
        };
        let clamp = |h: f32| h.min(frame.max_height).max(frame.min_height);
        if frame.top.is_none() {
            let inner = clamp(frame.height.unwrap_or(0.0));
            if inner <= 0.0 && frame.below <= 0.0 {
                // Nothing in it and nothing to hold margins apart: its
                // margins collapse through it, and it sits where its top
                // margin ends.
                let y = self.flow.cursor + self.flow.pending.total();
                if let Some(block) = self.boxes.get_mut(frame.box_index) {
                    block.y = y;
                    block.height = 0.0;
                }
                let margin_bottom = frame.margin_bottom;
                self.flow.pending.add(margin_bottom);
                self.frames.pop();
                return;
            }
            self.settle();
        }
        let Some(frame) = self.frames.pop() else {
            return;
        };
        let top = frame.top.unwrap_or(self.flow.cursor);
        let content_top = top + frame.above;
        let clamp = |h: f32| h.min(frame.max_height).max(frame.min_height);
        // The last child's bottom margin collapses with this box's own unless
        // something holds them apart.
        let mut collapses = !frame.contains_margins && frame.below <= 0.0 && frame.height.is_none();
        let mut inner = if collapses {
            self.flow.cursor - content_top
        } else {
            self.flow.cursor + self.flow.pending.total() - content_top
        };
        let mut used = clamp(frame.height.unwrap_or(inner));
        if collapses && used != inner {
            collapses = false;
            inner = self.flow.cursor + self.flow.pending.total() - content_top;
            used = clamp(inner);
        }
        if !collapses {
            self.flow.pending = Margins::default();
        }
        let height = frame.above + used.max(0.0) + frame.below;
        if let Some(block) = self.boxes.get_mut(frame.box_index) {
            block.y = top;
            block.height = height;
        }
        self.flow.cursor = top + height;
        self.flow.pending.add(frame.margin_bottom);
        if frame.contains_margins && self.frames.is_empty() {
            // The root box holds everything.
            self.flow.pending = Margins::default();
        }
    }
}

/// Adds what a box of the flow tree holds to the walk, first things on top.
fn push_contents(walk: &mut Vec<Walk>, tree: &FlowTree, flow: usize) {
    let Some(holder) = tree.boxes.get(flow) else {
        return;
    };
    let contents = holder.contents.iter().enumerate().rev();
    walk.extend(contents.map(|(at, content)| match content {
        Content::Block(block) => Walk::Open(*block),
        Content::Lines(_) => Walk::Paragraph(flow, at),
    }));
}

/// A paragraph by its box in the flow tree and its place there.
fn paragraph(tree: &FlowTree, flow: usize, at: usize) -> Option<&Paragraph> {
    match tree.boxes.get(flow)?.contents.get(at)? {
        Content::Lines(paragraph) => Some(paragraph),
        Content::Block(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html;
    use crate::style::{self, Ignored, sheets};

    /// Each element box with an `id`: its border box on the page.
    fn laid_out(page: &str, scale: f32) -> (LayoutTree, Vec<(String, [f32; 4])>) {
        let document = html::read(page.as_bytes()).document;
        let mut ignored = Ignored::default();
        let rules = sheets::page_rules(&document, "rust-browser:test/t", &[], &mut ignored);
        let fonts = Fonts::default();
        let styles = style::compute(&document, &rules, &fonts, &mut ignored);
        let area = Area {
            width: 800.0,
            height: 600.0,
            scale,
        };
        let flow = crate::flow::build(&document, &styles, &fonts);
        let tree = layout(&document, &styles, &flow, &fonts, area);
        let mut found = Vec::new();
        let mut stack = vec![(0usize, 0.0f32, 0.0f32)];
        while let Some((index, px, py)) = stack.pop() {
            let block = &tree.boxes[index];
            let (x, y) = (px + block.x, py + block.y);
            if block.pseudo.is_none()
                && let Some(id) = document.element(block.node).and_then(|e| e.attribute("id"))
            {
                found.push((id.to_owned(), [x, y, block.width, block.height]));
            }
            stack.extend(block.children.iter().map(|&c| (c, x, y)));
        }
        (tree, found)
    }

    fn rect(page: &str, id: &str) -> [f32; 4] {
        rect_at(page, id, 1.0)
    }

    fn rect_at(page: &str, id: &str, scale: f32) -> [f32; 4] {
        let (_, found) = laid_out(page, scale);
        found
            .into_iter()
            .find(|(name, _)| name == id)
            .unwrap_or_else(|| panic!("no box #{id}"))
            .1
    }

    const PAGE: &str = "<!DOCTYPE html><style>body { margin: 0 } div { height: 10px }</style>";

    #[test]
    fn auto_widths_fill_the_containing_block_less_margins_border_and_padding() {
        let page = format!(
            "{PAGE}<div id=a style='margin: 0 10px 0 20px; padding: 0 5px; border: 3px solid'></div>"
        );
        assert_eq!(rect(&page, "a"), [20.0, 0.0, 770.0, 16.0]);
    }

    #[test]
    fn auto_margins_centre_and_too_much_takes_from_the_right_margin() {
        let page = format!(
            "{PAGE}<div id=c style='width: 200px; margin: 0 auto'></div>\
             <div id=r style='width: 200px; margin-left: auto'></div>\
             <div id=o style='width: 700px; margin: 0 200px 0 50px'></div>\
             <div id=w style='width: 900px; margin: 0 auto'></div>"
        );
        assert_eq!(rect(&page, "c")[0], 300.0);
        assert_eq!(rect(&page, "r")[0], 600.0);
        assert_eq!(rect(&page, "o")[0], 50.0);
        assert_eq!(rect(&page, "w")[0], 0.0);
    }

    #[test]
    fn minimums_win_over_maximums_and_box_sizing_counts_border_and_padding() {
        let page = format!(
            "{PAGE}<div id=m style='width: 100px; max-width: 50px; min-width: 80px'></div>\
             <div id=p style='width: 50%; max-width: 300px'></div>\
             <div id=b style='width: 100px; padding: 0 10px; border: 5px solid; box-sizing: border-box'></div>\
             <div id=c style='width: 100px; padding: 0 10px; border: 5px solid'></div>\
             <div id=t style='width: 10px; padding: 0 10px; box-sizing: border-box'></div>"
        );
        assert_eq!(rect(&page, "m")[2], 80.0);
        assert_eq!(rect(&page, "p")[2], 300.0);
        assert_eq!(rect(&page, "b")[2], 100.0);
        assert_eq!(rect(&page, "c")[2], 130.0);
        // The content cannot be narrower than nothing.
        assert_eq!(rect(&page, "t")[2], 20.0);
    }

    #[test]
    fn heights_and_their_limits() {
        let page = "<!DOCTYPE html><style>body { margin: 0 }</style>\
             <div id=h style='height: 30px; padding: 5px'></div>\
             <div id=min style='height: 10px; min-height: 40px'></div>\
             <div id=max style='height: 60px; max-height: 20px'></div>\
             <div id=auto><div style='height: 25px'></div></div>\
             <div id=percent style='height: 50%'></div>\
             <div style='height: 100px'><div id=inner style='height: 50%'></div></div>";
        assert_eq!(rect(page, "h")[3], 40.0);
        assert_eq!(rect(page, "min")[3], 40.0);
        assert_eq!(rect(page, "max")[3], 20.0);
        assert_eq!(rect(page, "auto")[3], 25.0);
        // The body's height is not known: the percentage is ignored.
        assert_eq!(rect(page, "percent")[3], 0.0);
        assert_eq!(rect(page, "inner")[3], 50.0);
    }

    #[test]
    fn percentages_of_the_viewport_from_the_root() {
        let page = "<!DOCTYPE html><style>html, body { height: 100%; margin: 0 }</style>\
                    <body id=body><div id=half style='height: 50%'></div>";
        assert_eq!(rect(page, "body")[3], 600.0);
        assert_eq!(rect(page, "half")[3], 300.0);
    }

    #[test]
    fn sibling_margins_collapse_to_the_largest_with_negatives_subtracted() {
        let page = format!(
            "{PAGE}<div id=a style='margin-bottom: 20px'></div>\
             <div id=b style='margin-top: 30px; margin-bottom: 30px'></div>\
             <div id=c style='margin-top: -10px'></div>\
             <div id=d style='margin: -5px 0'></div>\
             <div id=e style='margin-top: -8px'></div>"
        );
        assert_eq!(rect(&page, "a")[1], 0.0);
        assert_eq!(rect(&page, "b")[1], 40.0);
        assert_eq!(rect(&page, "c")[1], 70.0);
        assert_eq!(rect(&page, "d")[1], 75.0);
        // Only negative margins: the most negative.
        assert_eq!(rect(&page, "e")[1], 77.0);
    }

    #[test]
    fn a_first_childs_margin_goes_through_its_parent_unless_held() {
        let page = format!(
            "{PAGE}<section id=free><div id=c1 style='margin-top: 20px'></div></section>\
             <section id=held style='padding-top: 1px'><div id=c2 style='margin-top: 20px'></div></section>\
             <section id=root style='display: flow-root'><div id=c3 style='margin-top: 20px'></div></section>"
        );
        assert_eq!(rect(&page, "free")[1], 20.0);
        assert_eq!(rect(&page, "c1")[1], 20.0);
        assert_eq!(rect(&page, "free")[3], 10.0);
        assert_eq!(rect(&page, "held")[1], 30.0);
        assert_eq!(rect(&page, "c2")[1], 51.0);
        assert_eq!(rect(&page, "held")[3], 31.0);
        assert_eq!(rect(&page, "root")[1], 61.0);
        assert_eq!(rect(&page, "c3")[1], 81.0);
        assert_eq!(rect(&page, "root")[3], 30.0);
    }

    #[test]
    fn a_last_childs_margin_goes_through_an_auto_height_parent() {
        let page = format!(
            "{PAGE}<section id=p><div style='margin-bottom: 25px'></div></section>\
             <div id=after style='margin-top: 10px'></div>\
             <section id=q style='padding-bottom: 2px'><div style='margin-bottom: 25px'></div></section>\
             <div id=after2></div>"
        );
        assert_eq!(rect(&page, "p")[3], 10.0);
        assert_eq!(rect(&page, "after")[1], 35.0);
        assert_eq!(rect(&page, "q")[3], 37.0);
        assert_eq!(rect(&page, "after2")[1], 82.0);
    }

    #[test]
    fn empty_boxes_let_margins_collapse_through_them() {
        let page = "<!DOCTYPE html><style>body { margin: 0 } .s { height: 10px }</style>\
                    <div class=s id=a></div><div id=empty style='margin: 40px 0'></div>\
                    <div class=s id=b></div>\
                    <div id=tall style='margin: 40px 0; min-height: 1px'></div><div class=s id=c></div>";
        assert_eq!(rect(page, "b")[1], 50.0);
        assert_eq!(rect(page, "empty")[3], 0.0);
        assert_eq!(rect(page, "tall")[1], 100.0);
        assert_eq!(rect(page, "c")[1], 141.0);
    }

    #[test]
    fn the_root_elements_margins_never_collapse_with_its_children() {
        let page = "<!DOCTYPE html><style>html { margin-top: 5px } body { margin: 10px }</style>\
                    <body id=b><div id=d style='margin-top: 20px; height: 1px'></div>";
        assert_eq!(rect(page, "b")[1], 25.0);
        assert_eq!(rect(page, "d")[1], 25.0);
    }

    #[test]
    fn border_widths_snap_to_screen_pixels() {
        let page = format!(
            "{PAGE}<div id=half style='border: 0.5px solid; width: 10px'></div>\
             <div id=one style='border: 1.5px solid; width: 10px'></div>\
             <div id=none style='border: 5px none; width: 10px'></div>"
        );
        assert_eq!(rect(&page, "half")[2], 12.0);
        assert_eq!(rect_at(&page, "half", 2.0)[2], 11.0);
        assert_eq!(rect(&page, "one")[2], 12.0);
        assert_eq!(rect_at(&page, "one", 2.0)[2], 13.0);
        assert_eq!(rect(&page, "none")[2], 10.0);
    }

    #[test]
    fn positions_are_relative_to_the_parent_box() {
        let page = "<!DOCTYPE html><style>body { margin: 0 }</style>\
                    <div style='padding: 7px 0 0 9px; border: 1px solid'><div id=c style='height: 3px'></div></div>";
        let (tree, _) = laid_out(page, 1.0);
        let child = tree.boxes.iter().find(|b| b.height == 3.0).unwrap();
        assert_eq!((child.x, child.y), (10.0, 8.0));
    }

    #[test]
    fn the_canvas_takes_the_roots_background_or_else_the_bodys() {
        let canvas = |page: &str| laid_out(page, 1.0).0.canvas;
        let red = Color {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        assert_eq!(canvas("<body>"), Color::TRANSPARENT);
        assert_eq!(canvas("<style>body { background: red }</style>"), red);
        assert_eq!(
            canvas("<style>html { background: red } body { background: blue }</style>"),
            red
        );
        // The body that gave the canvas its colour paints none of its own.
        let (tree, _) = laid_out("<style>body { background: red }</style><body>", 1.0);
        assert!(tree.boxes.iter().all(|b| b.background.a == 0));
    }

    #[test]
    fn very_deep_pages_lay_out_without_recursion() {
        let mut page = String::from("<!DOCTYPE html>");
        for _ in 0..600 {
            page.push_str("<div style='margin-top: 1px; padding-left: 1px'>");
        }
        page.push('x');
        let (tree, _) = laid_out(&page, 1.0);
        assert!(tree.boxes.len() > 500);
    }
}
