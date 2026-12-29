//! Lines of text: a paragraph's chunks are put on lines as they fit, each line
//! is aligned, and everything on it is moved up or down as `vertical-align`
//! says (CSS 2 sections 9.4.2 and 10.8). Lines are only as wide as the floats
//! beside them let them be, and a float between two words goes beside the line
//! they are on, or below it.
//!
//! Where CSS leaves the rounding open, this follows Chromium: a font's ascent,
//! descent and gap are whole screen pixels, and the space a line height adds
//! above the letters is rounded down to one.

use crate::corners::{Corners, Rounded};
use crate::css::selector::PseudoElement;
use crate::display;
use crate::dom::NodeId;
use crate::floats::Row;
use crate::flow::{FlowTree, Paragraph, Run, Source, TextToken, Token};
use crate::font::{self, Face, Fonts, LineMetrics};
use crate::style::{
    AlignKeyword, BOTTOM, BackgroundImage, Border, BulletShape, Clear, Color, ComputedStyle,
    Display, LEFT, LineHeight, OverflowWrap, RIGHT, Styles, TOP, TextAlign, VerticalAlign,
};
use crate::text::{Glyph, Letter};
use skrifa::GlyphId;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::{ControlFlow, Range};
use std::sync::Arc;

/// Lengths are in CSS pixels. A copy shares what is on the line, so that a later
/// layout can take it over.
#[derive(Clone, Debug)]
pub struct Line {
    /// The line's left edge, relative to the box's left border edge.
    pub x: f32,
    /// Relative to the box's top border edge.
    pub y: f32,
    pub height: f32,
    /// The block container's own baseline, from the line's top.
    pub baseline: f32,
    /// How many of its block container's children come before it.
    pub after: usize,
    /// In painting order.
    pub pieces: Arc<Vec<Piece>>,
}

/// Something on a line. Its position is relative to the line's top-left corner.
#[derive(Debug)]
pub enum Piece {
    Inline(InlineBox),
    Text(TextPiece),
    /// An inline block, by its place in the layout tree, and where its border
    /// box goes.
    Block {
        index: usize,
        x: f32,
        y: f32,
        /// Where its margin box ends.
        end: f32,
    },
}

/// The part of an inline element's box on one line.
#[derive(Debug)]
pub struct InlineBox {
    pub source: Source,
    /// The border box.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// By side; none on the left or right where the box goes on on another
    /// line.
    pub border: [Border; 4],
    pub corners: Option<Arc<Corners>>,
    /// Whether the element starts at its left edge and ends at its right one.
    pub ends: [bool; 2],
    pub background: Color,
    pub background_image: BackgroundImage,
    /// What the background picture is placed in: its left edge from that of this
    /// part, and its width. It is the padding box the element would have with all
    /// its parts in this paragraph beside each other.
    pub background_area: (f32, f32),
    pub visible: bool,
    /// The innermost layer it is in or is itself, in [`FlowTree::layers`],
    /// inside its block container.
    pub layer: Option<usize>,
}

impl InlineBox {
    /// The same as [`crate::layout::BlockBox::shape`].
    pub fn rounded(&self, edges: display::Edges, scale: f32) -> Option<Rounded> {
        let corners = self.corners.as_ref()?;
        corners.round((self.width, self.height), edges, scale, self.ends)
    }
}

/// Text from one node on one line.
#[derive(Debug)]
pub struct TextPiece {
    pub node: NodeId,
    pub visible: bool,
    /// The innermost layer it is in, inside its block container.
    pub layer: Option<usize>,
    /// Set for text an element's `::before`, `::after` or marker generates;
    /// `range` is then in that text.
    pub pseudo: Option<PseudoElement>,
    /// The bytes of the node's text this piece shows.
    pub range: Range<usize>,
    pub x: f32,
    pub width: f32,
    /// From the line's top.
    pub baseline: f32,
    /// How far the font reaches above and below the baseline.
    pub ascent: f32,
    pub descent: f32,
    pub face: Face,
    pub size: f32,
    pub color: Color,
    pub letters: Letters,
    /// Lines drawn along it.
    pub strokes: Vec<Stroke>,
    /// Drawn instead of letters: a list item's bullet.
    pub bullet: Option<Bullet>,
}

/// The letters of a piece, which are some of its paragraph's. Where they go is worked out
/// when it is asked for: a long page has very many, and most of them are never looked at.
#[derive(Clone, Debug)]
pub struct Letters {
    paragraph: Arc<Paragraph>,
    /// In [`Paragraph::letters`].
    range: Range<u32>,
    /// How much wider each space is.
    widen: f32,
    /// Drawn after the last one, this far from the piece's left edge.
    hyphen: Option<(GlyphId, f32)>,
    /// In place of all these a tab or a bullet, at this byte of the node's text.
    alone: Option<usize>,
}

impl Letters {
    fn none(paragraph: &Arc<Paragraph>) -> Letters {
        Letters {
            paragraph: Arc::clone(paragraph),
            range: 0..0,
            widen: 0.0,
            hyphen: None,
            alone: None,
        }
    }

    fn range(&self) -> Range<usize> {
        self.range.start as usize..self.range.end as usize
    }

    /// The paragraph's letters among them, each with its left edge from the piece's.
    fn placed(&self) -> impl Iterator<Item = (&Letter, f32)> {
        let mut x = 0.0;
        let letters = self.paragraph.letters.get(self.range());
        letters.unwrap_or_default().iter().map(move |letter| {
            let left = x;
            x += letter.advance;
            if letter.is_space() {
                x += self.widen;
            }
            (letter, left)
        })
    }

    /// Each letter: the byte of the node's text it starts at, and its left edge from the
    /// piece's. The last one ends at the end of the piece's `range`, at its `width`.
    pub fn edges(&self) -> impl Iterator<Item = (usize, f32)> {
        let source = |letter: &Letter| self.paragraph.source_of(letter.at as usize);
        let alone = self.alone.map(|at| (at, 0.0));
        let placed = self.placed().map(move |(letter, x)| (source(letter), x));
        alone.into_iter().chain(placed)
    }

    /// The bytes that they start at, from the first to past the last.
    pub fn bytes(&self) -> Option<Range<usize>> {
        if let Some(at) = self.alone {
            return Some(at..at + 1);
        }
        let letters = self.paragraph.letters.get(self.range())?;
        let source = |letter: &Letter| self.paragraph.source_of(letter.at as usize);
        Some(source(letters.first()?)..source(letters.last()?) + 1)
    }

    /// Each shape, from the piece's left edge and baseline, `y` pointing up.
    pub fn glyphs(&self) -> impl Iterator<Item = Glyph> {
        let before = (self.range.start as usize).checked_sub(1);
        let mut from = before
            .and_then(|before| self.paragraph.letters.get(before))
            .map_or(0, |letter| letter.glyphs());
        let shapes = self.placed().flat_map(move |(letter, left)| {
            let to = letter.glyphs();
            let shapes = self.paragraph.glyphs.range(from..to);
            from = to;
            shapes.map(move |shape| Glyph {
                x: left + shape.x,
                ..shape
            })
        });
        let hyphen = self.hyphen.map(|(id, x)| Glyph { id, x, y: 0.0 });
        shapes.chain(hyphen)
    }
}

/// A list item's bullet: a shape in a square at the left edge of its piece.
/// Chromium takes its measures from the font's ascent, in whole screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bullet {
    pub shape: BulletShape,
    /// The square's side.
    pub size: f32,
    /// How far its top is above the baseline.
    pub above: f32,
    /// How far beside its list item the square's left edge is.
    pub beside: f32,
    /// How far what follows it in the same line is from its left edge.
    advance: f32,
}

impl Bullet {
    /// None if the list item's marker is a number.
    fn of(fonts: &Fonts, style: &ComputedStyle, scale: f32) -> Option<Bullet> {
        let shape = style.list_style.bullet()?;
        let metrics = font::line_metrics(fonts, style.face(), style.font_size, scale);
        let ascent = (metrics.ascent * scale).round();
        let two_thirds = (ascent * 2.0 / 3.0).floor();
        let size = ((two_thirds + 1.0) / 2.0).floor();
        Some(Bullet {
            shape,
            size: size / scale,
            above: (ascent - (3.0 * (ascent - two_thirds) / 2.0).floor()) / scale,
            beside: (two_thirds + 7.0) / scale,
            advance: (size + 1.0) / scale + style.font_size,
        })
    }
}

/// A line that `text-decoration` draws along a piece of text: whole screen
/// pixels from the baseline, pointing down, and thick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub y: f32,
    pub thickness: f32,
    pub color: Color,
    /// Drawn over the letters instead of under them.
    pub over: bool,
}

/// An inline block laid out on its own, to be put on a line, or a float, to be
/// put beside it.
#[derive(Clone, Copy, Debug, Default)]
pub struct InlineBlock {
    /// In the layout tree.
    pub index: usize,
    /// The margin box's width, and its reach above and below the baseline.
    pub width: f32,
    pub above: f32,
    pub below: f32,
    /// From the margin box to the border box.
    pub left: f32,
    pub top: f32,
}

/// What the lines of one paragraph are made from.
pub struct Setup<'a> {
    pub tree: &'a FlowTree,
    pub paragraph: &'a Arc<Paragraph>,
    pub styles: &'a Styles,
    pub fonts: &'a Fonts,
    /// The block container's style.
    pub style: &'a ComputedStyle,
    /// The width of its content box.
    pub width: f32,
    /// The height of its content box, if it is known before its contents.
    pub height: Option<f32>,
    /// Screen pixels to a CSS pixel.
    pub scale: f32,
    /// Only what is on a line makes it taller, not the block around it, as in quirks mode.
    pub quirky: bool,
    /// The paragraph's inline blocks and floats, by their place in the flow
    /// tree.
    pub inline_blocks: &'a dyn Fn(usize) -> Option<InlineBlock>,
}

/// What floats leave of a block container. Positions are from the left edge of
/// its content box and the top of the paragraph.
pub trait Room {
    /// The edges that everything between `y` and `y + height` has to stay
    /// within.
    fn between(&self, y: f32, height: f32) -> (f32, f32);
    /// Whether not even a line without a width has a place between `y` and
    /// `y + height`.
    fn closed(&self, y: f32, height: f32) -> bool;
    /// Where the first float below `y` ends.
    fn next(&self, y: f32) -> Option<f32>;
    /// Where the floats at the sides that `clear` names end; far above if there are none.
    fn below(&self, clear: Clear) -> f32;
    /// Whether a float may start as high as `y`, for the floats before it.
    fn starts(&self, flow: usize, y: f32) -> bool;
    /// Puts a float, by its place in the flow tree, at `y` or below.
    fn float(&mut self, flow: usize, y: f32);
}

/// Where a box taken out of the flow would stand, in the same positions.
#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    pub flow: usize,
    pub x: f32,
    pub y: f32,
}

/// Text may stick out this much before it has to go on the next line, as sums
/// of widths are not exact.
pub const SLACK: f32 = 1.0 / 64.0;

/// Spaces between tab stops.
const TAB: f32 = 8.0;

/// How far a box with text reaches from its baseline, and the font's part of
/// it.
#[derive(Clone, Copy)]
struct Strut {
    above: f32,
    below: f32,
    metrics: LineMetrics,
}

fn strut(fonts: &Fonts, style: &ComputedStyle, scale: f32) -> Strut {
    let metrics = font::line_metrics(fonts, style.face(), style.font_size, scale);
    let height = line_height(style, &metrics, scale);
    let spare = height - metrics.ascent - metrics.descent;
    // Half goes above, in whole screen pixels rounded down.
    let above = metrics.ascent + (spare / 2.0 * scale + 0.001).floor() / scale;
    Strut {
        above,
        below: height - above,
        metrics,
    }
}

/// How tall a line of text in `style` is, in CSS pixels.
pub fn one_line(fonts: &Fonts, style: &ComputedStyle, scale: f32) -> f32 {
    let metrics = font::line_metrics(fonts, style.face(), style.font_size, scale);
    line_height(style, &metrics, scale)
}

/// Line heights are whole 64ths of a screen pixel, rounded down, as in Chromium: the
/// heights of many lines add up, and where a box lands on half a pixel decides
/// which pixel it is drawn at.
fn line_height(style: &ComputedStyle, metrics: &LineMetrics, scale: f32) -> f32 {
    let height = match style.line_height {
        LineHeight::Normal => metrics.ascent + metrics.descent + metrics.gap,
        LineHeight::Number(n) => n * style.font_size,
        LineHeight::Px(px) => px,
    };
    (height * scale * 64.0 + 0.01).floor() / 64.0 / scale
}

/// The left and right edges of an inline box, and its vertical ones.
struct Edges {
    /// Left, right.
    margin: [f32; 2],
    border: [Border; 4],
    padding: [f32; 4],
}

impl Edges {
    /// One that goes on after a block inside it has its left edge before that.
    fn of(inline: &crate::flow::Inline, style: &ComputedStyle, width: f32, scale: f32) -> Edges {
        let mut edges = Edges {
            margin: [LEFT, RIGHT].map(|side| style.margin[side].resolve(width)),
            border: crate::layout::snapped_borders(style, scale),
            padding: style.padding.each_ref().map(|p| p.resolve(width).max(0.0)),
        };
        if !inline.starts {
            edges.margin[0] = 0.0;
            edges.border[LEFT].width = 0.0;
            edges.padding[LEFT] = 0.0;
        }
        edges
    }

    /// The margin, border and padding on the left or right.
    fn outer(&self, side: usize) -> f32 {
        self.margin[usize::from(side == RIGHT)] + self.inner(side)
    }

    /// The border and padding on one side.
    fn inner(&self, side: usize) -> f32 {
        self.border[side].width + self.padding[side]
    }
}

/// A paragraph's inline box with what layout needs of it.
struct Inline<'a> {
    style: &'a ComputedStyle,
    strut: Strut,
    edges: Edges,
    /// How far `position: relative` moves it, with the boxes around it.
    offset: (f32, f32),
}

/// Where a line starts: in a chunk, at one of its tokens. If a word is broken there, the
/// lines before have `letters` of that token already.
#[derive(Clone, Copy, Debug, Default)]
struct Start {
    chunk: usize,
    token: usize,
    letters: usize,
}

/// A place in a word that is too long for a line where that line may end.
#[derive(Clone, Copy, Debug)]
struct Cut {
    /// Where the tokens end that are on the line at least in part.
    end: usize,
    /// How many letters of the last of them are on this line and those before, if
    /// not all.
    letters: Option<usize>,
    /// How far the line reaches.
    x: f32,
}

/// Which part of a paragraph one line shows.
struct Span {
    tokens: Range<usize>,
    /// The letters of the first token that are on the lines before.
    from: usize,
    /// How many letters of the last token are on this line and those before, if not all.
    to: Option<usize>,
    /// The inline boxes that started on an earlier line, outermost first.
    open: Vec<usize>,
    /// Ends with a forced break, or is the last line.
    last: bool,
    /// The line's first letter is moved this far.
    indent: f32,
    /// Where the floats beside it let it start, and how wide they let it be.
    left: f32,
    width: f32,
}

/// How often a line that turns out taller than the room looked for is made
/// again in the room there is.
const MAX_TRIES: usize = 4;

/// The lines of a paragraph, the first at `y` 0.
pub struct Lines {
    pub lines: Vec<Line>,
    /// Where what comes after it starts: lower than the last line if that ends by
    /// clearing floats.
    pub end: f32,
    pub anchors: Vec<Anchor>,
    /// What they count toward the most that a page may have.
    pub count: usize,
    /// It would have had more than it was allowed.
    pub is_cut: bool,
}

/// Breaks the paragraph into lines and places the floats in it.
///
/// Makes at most `most` lines. Two inline boxes that go on from the line before count as one
/// line more, as each has a part on every line.
pub fn lines(setup: &Setup<'_>, room: &mut dyn Room, most: usize) -> Lines {
    let initial = ComputedStyle::initial();
    let mut inlines: Vec<Inline<'_>> = Vec::with_capacity(setup.paragraph.inlines.len());
    for inline in &setup.paragraph.inlines {
        let style = inline.source.style(setup.styles).unwrap_or(&initial);
        let around = inline.parent.and_then(|parent| inlines.get(parent));
        let (x, y) = around.map_or((0.0, 0.0), |parent| parent.offset);
        let own = crate::layout::relative_offset(style, setup.width, setup.height);
        inlines.push(Inline {
            style,
            strut: strut(setup.fonts, style, setup.scale),
            edges: Edges::of(inline, style, setup.width, setup.scale),
            offset: (x + own.0, y + own.1),
        });
    }
    let floats = setup.paragraph.tokens.iter().enumerate();
    let floats = floats.filter_map(|(at, token)| match token {
        Token::Float(flow) => Some((at, *flow)),
        _ => None,
    });
    let maker = Maker {
        root: strut(setup.fonts, setup.style, setup.scale),
        floats: floats.collect(),
        inlines,
        initial: &initial,
        setup,
    };
    maker.lines(room, most)
}

/// The width of the paragraph's widest part that cannot be broken, and of its
/// longest line if only forced breaks end lines.
/// `beside` are the floats before it.
pub fn extremes(setup: &Setup<'_>, mut beside: Row) -> (f32, f32) {
    let initial = ComputedStyle::initial();
    let edges: Vec<Edges> = setup
        .paragraph
        .inlines
        .iter()
        .map(|inline| {
            let style = inline.source.style(setup.styles).unwrap_or(&initial);
            Edges::of(inline, style, 0.0, setup.scale)
        })
        .collect();
    // Whether a word that is broken where it does not fit counts by its letters.
    let anywhere = |style: &ComputedStyle| style.breaks_words() == OverflowWrap::Anywhere;
    let runs = 0..setup.paragraph.runs.len();
    let mut styles = runs.filter_map(|run| Some(setup.run(run)?.1));
    let breaks = styles.any(anywhere);
    let indent = setup.indent(0.0);
    let (mut narrowest, mut widest) = (0.0f32, 0.0f32);
    let mut x = indent;
    let mut first = indent;
    for chunk in &setup.paragraph.chunks {
        for token in setup.tokens(&chunk.tokens()) {
            if let Token::Float(flow) = token {
                let width = (setup.inline_blocks)(*flow).map_or(0.0, |float| float.width);
                narrowest = narrowest.max(width);
                beside.add(setup.style_of(*flow).unwrap_or(&initial), width);
            }
        }
        let measured = setup.measure(&chunk.tokens(), 0, x, &|inline| edges.get(inline));
        // Where the last part starts that cannot be broken.
        let mut from = -std::mem::take(&mut first);
        if breaks {
            let edges = |inline| edges.get(inline);
            setup.each_cut(&chunk.tokens(), 0, 0.0, &edges, &anywhere, &mut |cut, _| {
                if let Some(cut) = cut {
                    narrowest = narrowest.max(cut.x - from);
                    from = cut.x;
                }
                ControlFlow::Continue(())
            });
        }
        narrowest = narrowest.max(measured.trimmed() - from);
        widest = widest.max(beside.width() + x + measured.width - measured.spaces);
        (x, beside) = if chunk.forced {
            (0.0, Row::default())
        } else {
            (x + measured.width, beside)
        };
    }
    (narrowest, widest)
}

/// How wide a chunk is, and what of that goes away when a line ends there.
#[derive(Clone, Copy, Default)]
struct Measured {
    width: f32,
    spaces: f32,
    /// The hyphen drawn when a line ends there.
    hyphen: f32,
}

impl Measured {
    /// Its width at the end of a line.
    fn trimmed(self) -> f32 {
        self.width - self.spaces + self.hyphen
    }
}

impl<'a> Setup<'a> {
    fn indent(&self, width: f32) -> f32 {
        if self.paragraph.first {
            self.style.text_indent.resolve(width)
        } else {
            0.0
        }
    }

    fn tokens(&self, range: &Range<usize>) -> &'a [Token] {
        self.paragraph.tokens.get(range.clone()).unwrap_or(&[])
    }

    fn run(&self, index: usize) -> Option<(&'a Run, &'a ComputedStyle)> {
        let run = self.paragraph.runs.get(index)?;
        Some((run, run.source.style(self.styles)?))
    }

    /// The style of a box of the flow tree.
    fn style_of(&self, flow: usize) -> Option<&'a ComputedStyle> {
        self.tree.boxes.get(flow)?.source.style(self.styles)
    }

    /// The bullet of `run`, whose style is a marker's.
    fn bullet(&self, run: usize) -> Option<Bullet> {
        let (_, style) = self.run(run)?;
        Bullet::of(self.fonts, style, self.scale)
    }

    /// From `x` to the next tab stop in the font of `run`.
    fn tab(&self, run: usize, x: f32) -> f32 {
        let Some((_, style)) = self.run(run) else {
            return 0.0;
        };
        let space = self.fonts.outlines(style.face()).map_or(0.0, |font| {
            let glyph = skrifa::MetadataProvider::charmap(&font).map(' ');
            glyph.map_or(0.0, |glyph| font::advance(&font, glyph, style.font_size))
        });
        let stop = TAB * (space + style.letter_spacing + style.word_spacing);
        if stop <= 0.0 {
            return 0.0;
        }
        let next = ((x / stop).floor() + 1.0) * stop;
        // A stop closer than half a digit is skipped.
        let width = next - x;
        if width < space / 2.0 {
            width + stop
        } else {
            width
        }
    }

    /// The width of `tokens`, without the first `from` letters, when they start at `x`.
    /// `edges` gives an inline box's edges.
    fn measure<'e>(
        &self,
        tokens: &Range<usize>,
        from: usize,
        x: f32,
        edges: &dyn Fn(usize) -> Option<&'e Edges>,
    ) -> Measured {
        let mut measured = Measured::default();
        for token in self.part(tokens, from, None).iter() {
            self.measure_one(&mut measured, token, x, edges);
        }
        measured
    }

    /// The tokens in `range` without the first `from` letters of the first one, and with
    /// the last one ending after `to` letters, if that is given.
    fn part(&self, range: &Range<usize>, from: usize, to: Option<usize>) -> Cow<'a, [Token]> {
        let tokens = self.tokens(range);
        if from == 0 && to.is_none() {
            return Cow::Borrowed(tokens);
        }
        let mut tokens = tokens.to_vec();
        let last = tokens.len().saturating_sub(1);
        for at in [0, last] {
            let Some(Token::Text(text)) = tokens.get_mut(at) else {
                continue;
            };
            if let Some(to) = to.filter(|_| at == last) {
                text.end_at(to);
            }
            if at == 0 {
                text.start_at(from);
            }
            let letters = self.paragraph.letters.get(text.letters());
            text.width = letters.unwrap_or(&[]).iter().map(|l| l.advance).sum();
            if last == 0 {
                break;
            }
        }
        Cow::Owned(tokens)
    }

    /// Goes through the letters of `tokens`, without the first `from` of the first one, when
    /// they start at `x`. Gives `see` each place where a word in an element that `breaks`
    /// may be broken, once it is known that something of the word comes after it, and how
    /// far each letter that is no space reaches. The last is how far all of it reaches,
    /// without what hangs: spaces at the end and the edges after them.
    fn each_cut<'e>(
        &self,
        tokens: &Range<usize>,
        from: usize,
        x: f32,
        edges: &dyn Fn(usize) -> Option<&'e Edges>,
        breaks: &dyn Fn(&ComputedStyle) -> bool,
        see: &mut dyn FnMut(Option<Cut>, f32) -> ControlFlow<()>,
    ) {
        let mut measured = Measured::default();
        // After the letter before, with the ends of the elements that end there.
        let mut cut: Option<Cut> = None;
        // The elements opened since.
        let mut opened = 0usize;
        // How far it goes without what hangs, and whether a space was the last letter.
        let (mut reached, mut hangs) = (0.0, false);
        for (at, token) in tokens.clone().zip(self.tokens(tokens)) {
            let Token::Text(text) = token else {
                if token.is_content()
                    && !matches!(token, Token::Break(..))
                    && see(cut.take(), x + measured.width).is_break()
                {
                    return;
                }
                self.measure_one(&mut measured, token, x, edges);
                hangs &= !token.is_content();
                if !hangs {
                    reached = measured.width;
                }
                match (token, &mut cut) {
                    (Token::Open(_), Some(_)) => opened += 1,
                    (Token::Close(_), Some(_)) if opened > 0 => opened -= 1,
                    (Token::Close(_), Some(cut)) => {
                        (cut.end, cut.letters) = (at + 1, None);
                        cut.x = x + measured.width;
                    }
                    _ => {}
                }
                continue;
            };
            let breaks = self.run(text.run()).is_some_and(|(_, style)| breaks(style));
            let skipped = if at == tokens.start { from } else { 0 };
            let letters = self.paragraph.letters.get(text.letters());
            for (index, letter) in letters.unwrap_or(&[]).iter().enumerate().skip(skipped) {
                let here = self.paragraph.text.get(letter.at as usize..);
                let is = |letters: &[char]| here.is_some_and(|text| text.starts_with(letters));
                // Chinese text has a space of its own, which hangs as well.
                let is_space = is(&[' ', '\u{3000}']);
                measured.width += letter.advance;
                hangs = is_space;
                if !is_space {
                    reached = measured.width;
                }
                // Spaces and soft hyphens go with what they are after.
                let goes_along = letter.is_joined() || is_space || is(&['\u{ad}']);
                let before = cut.take().filter(|_| !goes_along);
                if !is_space && see(before, x + measured.width).is_break() {
                    return;
                }
                if breaks {
                    let letters = Some(index + 1).filter(|&n| n < text.letters().len());
                    cut = Some(Cut {
                        end: at + 1,
                        letters,
                        x: x + measured.width,
                    });
                    opened = 0;
                }
            }
            measured.hyphen = text.hyphen.map_or(0.0, |hyphen| hyphen.advance);
        }
        let _ = see(None, x + reached + measured.hyphen);
    }

    /// Adds the next token to what is `measured` so far.
    fn measure_one<'e>(
        &self,
        measured: &mut Measured,
        token: &Token,
        x: f32,
        edges: &dyn Fn(usize) -> Option<&'e Edges>,
    ) {
        let edge = |inline: usize, side: usize| edges(inline).map_or(0.0, |e| e.outer(side));
        match token {
            Token::Open(inline) => measured.width += edge(*inline, LEFT),
            Token::Close(inline) => measured.width += edge(*inline, RIGHT),
            Token::Break(..) | Token::Float(_) | Token::Out(_) => {}
            Token::Text(text) => {
                measured.width += text.width;
                measured.spaces = if text.spaces() == text.letters().len() {
                    measured.spaces + text.spaces_width
                } else {
                    text.spaces_width
                };
                measured.hyphen = text.hyphen.map_or(0.0, |h| h.advance);
            }
            Token::Tab { run, .. } => {
                measured.width += self.tab(*run, x + measured.width);
                (measured.spaces, measured.hyphen) = (0.0, 0.0);
            }
            Token::Bullet(run) => {
                measured.width += self.bullet(*run).map_or(0.0, |bullet| bullet.advance);
                (measured.spaces, measured.hyphen) = (0.0, 0.0);
            }
            Token::InlineBlock { flow, .. } => {
                measured.width += (self.inline_blocks)(*flow).map_or(0.0, |block| block.width);
                (measured.spaces, measured.hyphen) = (0.0, 0.0);
            }
        }
    }
}

/// The paragraph's floats while its lines are made.
#[derive(Default)]
struct Floats {
    /// The first token not looked at yet.
    next: usize,
    /// Those that did not fit beside the line: they go below it.
    below: Vec<usize>,
    /// Those after the line break that ends the line: they go below the floats it
    /// clears, too.
    after_break: Vec<usize>,
}

struct Maker<'a> {
    setup: &'a Setup<'a>,
    root: Strut,
    /// The paragraph's floats, each with its place among the tokens, in order. Lines look
    /// for them here and not among the rest of a word that can be very long.
    floats: Vec<(usize, usize)>,
    inlines: Vec<Inline<'a>>,
    initial: &'a ComputedStyle,
}

/// Where a box out of the flow would stand on a line whose height is not known
/// yet: at its top, or `below` it.
struct Stood {
    flow: usize,
    x: f32,
    below: bool,
}

/// Something put on a line, before its height is known.
struct Placed {
    piece: Piece,
    /// The inline box that decides its height, or the line itself.
    owner: Option<usize>,
    /// The run of a text.
    run: Option<usize>,
    /// More letters of that run may join it.
    grows: bool,
}

/// What is on a line but not seen, by the inline boxes it is in.
#[derive(Default)]
struct Unseen {
    /// What broke the line, with the `<br>` if one did.
    broken: Option<(Option<usize>, Option<NodeId>)>,
    /// Spaces past its end that the page keeps.
    spaces: Vec<Option<usize>>,
}

/// What makes a line taller, by its inline boxes, and the line itself as `None`. In
/// quirks mode those without text on the line do not, unless their sides show.
struct Counting {
    /// `None` if all count.
    only: Option<HashSet<Option<usize>>>,
    /// The break that ends the line, if it counts, and the inline box it is in.
    alone: Option<(Option<usize>, Strut)>,
}

impl Counting {
    fn counts(&self, inline: Option<usize>) -> bool {
        self.only.as_ref().is_none_or(|only| only.contains(&inline))
    }
}

/// Boxes moved up or down together: the line's own, and those of each box
/// aligned to the line's top or bottom.
struct Group {
    above: f32,
    below: f32,
    align: AlignKeyword,
}

impl Group {
    /// One with nothing in it yet.
    fn new(align: AlignKeyword) -> Group {
        Group {
            above: f32::NEG_INFINITY,
            below: f32::NEG_INFINITY,
            align,
        }
    }

    fn make_room(&mut self, above: f32, below: f32) {
        self.above = self.above.max(above);
        self.below = self.below.max(below);
    }
}

/// Where a box's baseline is: in which group, and how far below its baseline.
#[derive(Clone, Copy)]
struct Place {
    group: usize,
    shift: f32,
}

impl Maker<'_> {
    /// Puts as many chunks on each line as fit beside the floats.
    fn lines(&self, room: &mut dyn Room, most: usize) -> Lines {
        let chunks = &self.setup.paragraph.chunks;
        let (mut lines, mut anchors) = (Vec::new(), Vec::new());
        // The inline boxes open where the line starts.
        let mut open: Vec<usize> = Vec::new();
        let mut y = 0.0;
        let mut at = Start::default();
        let mut floats = Floats::default();
        let mut count = 0;
        while at.chunk < chunks.len() && count < most {
            count += 1 + open.len() / 2;
            let mut height = self.root.above + self.root.below;
            let mut tries = 0;
            let mut clear = Clear::default();
            let (line, tokens, end, mut outs) = loop {
                let (mut span, end) = self.fill(at, &mut y, height, &mut floats, room);
                span.open.clone_from(&open);
                let mut outs = Vec::new();
                let line = self.line(&span, y, &mut outs);
                if line.height > height && tries < MAX_TRIES {
                    let (left, right) = room.between(y, line.height);
                    if left > span.left || right < span.left + span.width {
                        height = line.height;
                        tries += 1;
                        continue;
                    }
                }
                break (line, span.tokens, end, outs);
            };
            for token in self.setup.tokens(&tokens) {
                match token {
                    Token::Open(inline) => open.push(*inline),
                    Token::Close(_) => {
                        open.pop();
                    }
                    Token::Break(floats, _) => clear = *floats,
                    _ => {}
                }
            }
            at = end;
            y += line.height;
            for flow in floats.below.drain(..) {
                room.float(flow, y);
            }
            if clear.any() {
                y = y.max(room.below(clear));
            }
            for flow in floats.after_break.drain(..) {
                room.float(flow, y);
            }
            lines.push(line);
            anchors.append(&mut outs);
        }
        self.join_backgrounds(&mut lines);
        Lines {
            lines,
            end: y,
            anchors,
            count,
            is_cut: at.chunk < chunks.len(),
        }
    }

    /// Works out [`InlineBox::background_area`] for the elements with a
    /// background picture, once all their parts are on lines.
    fn join_backgrounds(&self, lines: &mut [Line]) {
        let pictured = |inline: &Inline<'_>| inline.style.background_image.image.is_some();
        if !self.inlines.iter().any(pictured) {
            return;
        }
        fn shapes(lines: &mut [Line]) -> impl Iterator<Item = &mut InlineBox> {
            // Nothing shares the lines yet.
            let pieces = lines
                .iter_mut()
                .filter_map(|line| Arc::get_mut(&mut line.pieces));
            pieces.flatten().filter_map(|piece| match piece {
                Piece::Inline(shape) if shape.background_image.image.is_some() => Some(shape),
                _ => None,
            })
        }
        /// An element's parts so far.
        #[derive(Default)]
        struct Parts {
            width: f32,
            /// The borders at the left of the first and the right of the last.
            left: f32,
            right: f32,
        }
        let key = |shape: &InlineBox| (shape.source.node, shape.source.pseudo);
        let mut joined: HashMap<_, Parts> = HashMap::new();
        for shape in shapes(lines) {
            let parts = joined.entry(key(shape)).or_insert(Parts {
                left: shape.border[LEFT].width,
                ..Parts::default()
            });
            shape.background_area.0 = parts.left - parts.width;
            parts.width += shape.width;
            parts.right = shape.border[RIGHT].width;
        }
        for shape in shapes(lines) {
            if let Some(parts) = joined.get(&key(shape)) {
                shape.background_area.1 = parts.width - parts.left - parts.right;
            }
        }
    }

    /// Where a line that starts at `first` and has room up to `free` ends inside its
    /// first word, and whether it fits there; `None` if it does not have to, or no element
    /// lets it.
    fn cut(&self, first: Start, tokens: &Range<usize>, x: f32, free: f32) -> Option<(Cut, bool)> {
        let edges = |inline: usize| self.inlines.get(inline).map(|inline| &inline.edges);
        let breaks = |style: &ComputedStyle| style.breaks_words() != OverflowWrap::Normal;
        let mut best: Option<Cut> = None;
        let mut over = false;
        let see = &mut |cut: Option<Cut>, reached: f32| {
            if let Some(cut) = cut
                && (best.is_none() || cut.x <= free + SLACK)
            {
                best = Some(cut);
            }
            over |= reached > free + SLACK;
            if over && best.is_some() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        self.setup
            .each_cut(tokens, first.letters, x, &edges, &breaks, see);
        best.filter(|_| over)
            .map(|cut| (cut, cut.x <= free + SLACK))
    }

    /// Decides what goes on the line that starts at `first`, and where the next one starts,
    /// which is at least a letter further on. `y` goes down until something fits beside the
    /// floats in `height`.
    fn fill(
        &self,
        first: Start,
        y: &mut f32,
        height: f32,
        floats: &mut Floats,
        room: &mut dyn Room,
    ) -> (Span, Start) {
        let chunks = &self.setup.paragraph.chunks;
        let edges = |inline: usize| self.inlines.get(inline).map(|inline| &inline.edges);
        let indent = if first.token == 0 && first.letters == 0 {
            self.setup.indent(self.setup.width)
        } else {
            0.0
        };
        'down: loop {
            let mut sides = room.between(*y, height);
            let mut x = indent;
            // Without the spaces at the end, or `None` while the line is empty.
            let mut used: Option<f32> = None;
            let mut end = first.chunk;
            let mut forced = false;
            while let Some(chunk) = chunks.get(end).filter(|_| !forced) {
                let start = if end == first.chunk {
                    first
                } else {
                    Start {
                        chunk: end,
                        token: chunk.start(),
                        letters: 0,
                    }
                };
                let rest = start.token..chunk.end();
                let content = self.setup.tokens(&rest).iter().any(Token::is_content);
                // Only the first word on a line is broken: another goes on to the next one.
                let is_first = used.is_none();
                let cut = |free: f32| self.cut(start, &rest, x, free.max(0.0));
                // The floats after that go with what is on the next line.
                let mut looks = rest.clone();
                if is_first
                    && self.floats_from(floats.next, &rest).next().is_some()
                    && let Some((cut, _)) = cut(sides.1 - sides.0)
                {
                    looks.end = cut.end;
                }
                // Floats that go beside the line if the chunk stays on it, and
                // else on to the next line with it: those in one of its words or
                // elements. One that comes before them stays on this line.
                let mut beside: Vec<(usize, usize)> = Vec::new();
                let mut taken = 0.0;
                // What is on the line before each of them.
                let mut before = Measured::default();
                let mut looked = rest.start;
                let (mut inside, mut opened, mut ended) = (false, false, false);
                for (at, flow) in self.floats_from(floats.next, &looks) {
                    let skipped = if looked == rest.start {
                        start.letters
                    } else {
                        0
                    };
                    for token in self.setup.part(&(looked..at), skipped, None).iter() {
                        self.setup.measure_one(&mut before, token, x, &edges);
                        inside |= token.is_content();
                        opened |= matches!(token, Token::Open(_));
                        ended |= matches!(token, Token::Break(..));
                    }
                    looked = at;
                    let on = if inside {
                        Some(x + before.width - before.spaces)
                    } else {
                        used
                    };
                    let free = on.map(|on| sides.1 - sides.0 - taken - on);
                    if ended {
                        floats.after_break.push(flow);
                    } else if floats.below.is_empty() && self.fits(flow, *y, free, room) {
                        if (inside || opened) && used.is_some() {
                            beside.push((at, flow));
                            taken += self.float_width(flow).max(0.0);
                            floats.next = at + 1;
                            continue;
                        }
                        room.float(flow, *y);
                        sides = room.between(*y, height);
                    } else if inside {
                        // It goes below the line this chunk is on.
                        break;
                    } else {
                        floats.below.push(flow);
                    }
                    floats.next = at + 1;
                }
                let free = (sides.1 - sides.0 - taken).max(0.0);
                let closed = is_first && room.closed(*y, height);
                // What is left of a word can be long, so it is measured only once it fits.
                let mut broken = None;
                if start.token > chunk.start() || start.letters > 0 {
                    broken = cut(free);
                }
                let mut measured = Measured::default();
                if broken.is_none() {
                    measured = self.setup.measure(&rest, start.letters, x, &edges);
                }
                let over = broken.is_some() || x + measured.trimmed() > free + SLACK;
                if closed || over {
                    if !is_first {
                        if let Some(&(at, _)) = beside.first() {
                            floats.next = at;
                        }
                        break;
                    }
                    let broken = broken.or_else(|| cut(free));
                    // Not even a letter of the first word fits: look further down.
                    if (closed || !broken.is_some_and(|(_, fits)| fits))
                        && (sides.0 > 0.0 || sides.1 < self.setup.width)
                        && let Some(next) = room.next(*y)
                    {
                        *y = next;
                        continue 'down;
                    }
                    if let Some((cut, _)) = broken {
                        return self.end_inside(first, (cut, end), indent, sides, floats);
                    }
                }
                for &(_, flow) in &beside {
                    room.float(flow, *y);
                    sides = room.between(*y, height);
                }
                x += measured.width;
                if content || measured.width > 0.0 {
                    used = Some(x - measured.spaces);
                }
                end += 1;
                forced = chunk.forced;
                for (at, flow) in self.floats_from(floats.next, &rest) {
                    floats.below.push(flow);
                    floats.next = at + 1;
                }
            }
            // The next chunk starts where the last one on the line ends.
            let before = end.checked_sub(1).and_then(|at| chunks.get(at));
            let stop = before.map_or(first.token, |chunk| chunk.end());
            let span = Span {
                tokens: first.token..stop,
                from: first.letters,
                to: None,
                open: Vec::new(),
                last: forced || end >= chunks.len(),
                indent,
                left: sides.0,
                width: sides.1 - sides.0,
            };
            let next = Start {
                chunk: end,
                token: stop,
                letters: 0,
            };
            return (span, next);
        }
    }

    /// The floats among `tokens` from the token `next` on, each with its place.
    fn floats_from(
        &self,
        next: usize,
        tokens: &Range<usize>,
    ) -> impl Iterator<Item = (usize, usize)> {
        let (from, end) = (next.max(tokens.start), tokens.end);
        let passed = self.floats.partition_point(|&(at, _)| at < from);
        let left = self.floats.iter().skip(passed).copied();
        left.take_while(move |&(at, _)| at < end)
    }

    /// The line that ends at `cut` inside a word, and where the next one starts. The
    /// floats up to there go below it.
    fn end_inside(
        &self,
        first: Start,
        (cut, chunk): (Cut, usize),
        indent: f32,
        sides: (f32, f32),
        floats: &mut Floats,
    ) -> (Span, Start) {
        for (at, flow) in self.floats_from(floats.next, &(first.token..cut.end)) {
            floats.below.push(flow);
            floats.next = at + 1;
        }
        let next = Start {
            chunk,
            token: cut.end - usize::from(cut.letters.is_some()),
            letters: cut.letters.unwrap_or(0),
        };
        let span = Span {
            tokens: first.token..cut.end,
            from: first.letters,
            to: cut.letters,
            open: Vec::new(),
            last: false,
            indent,
            left: sides.0,
            width: sides.1 - sides.0,
        };
        (span, next)
    }

    /// The width of a float's margin box.
    fn float_width(&self, flow: usize) -> f32 {
        (self.setup.inline_blocks)(flow).map_or(0.0, |float| float.width)
    }

    /// Whether a float goes beside the line at `y`: it may start there, and there
    /// is enough room `free`. `None` is for an empty line, where it goes anyway.
    fn fits(&self, flow: usize, y: f32, free: Option<f32>, room: &dyn Room) -> bool {
        let width = self.float_width(flow);
        free.is_none_or(|free| width <= free + SLACK) && room.starts(flow, y)
    }

    /// Lays out one line whose top is at `y`. `outs` takes where the boxes out
    /// of the flow would stand.
    fn line(&self, span: &Span, y: f32, outs: &mut Vec<Anchor>) -> Line {
        let tokens = &*self.setup.part(&span.tokens, span.from, span.to);
        let mut shown = trim(tokens);
        if span.last {
            self.keep_spaces(tokens, &mut shown, span);
        }
        let free = span.width - self.width(tokens, &shown, span);
        // A line too long for its box starts at the left and sticks out right.
        let mut start = span.indent;
        let mut widen = 0.0;
        let align = self.setup.style.text_align;
        start += (free * align.share_of_line()).max(0.0);
        if align == TextAlign::Justify {
            let spaces = self.spaces(tokens, &shown);
            if !span.last && free > 0.0 && spaces > 0 {
                widen = free / spaces as f32;
            }
        }
        let mut stood = Vec::new();
        let (placed, unseen) = self.place(tokens, &shown, span, start, widen, &mut stood);
        let line = self.stack(placed, unseen, span.left, y);
        outs.extend(stood.into_iter().map(|out| Anchor {
            flow: out.flow,
            x: out.x,
            y: if out.below { y + line.height } else { y },
        }));
        line
    }

    /// Where a box out of the flow would stand when `x` is where the line has
    /// come to. Nothing is on the line yet if it is `empty`, and a forced break
    /// has ended it if it is `broken`.
    fn stood(&self, flow: usize, span: &Span, x: f32, empty: bool, broken: bool) -> Stood {
        let style = self.setup.style_of(flow);
        if !broken && style.is_some_and(|s| s.from_line) {
            Stood {
                flow,
                x: span.left + x,
                below: false,
            }
        } else {
            // A block would start below what is on the line.
            Stood {
                flow,
                x: 0.0,
                below: broken || !empty,
            }
        }
    }

    /// Shows again the kept spaces at the end of a line that does not wrap, as
    /// many as fit on it: the others hang over its end. Only the spaces at the
    /// end were taken away.
    fn keep_spaces(&self, tokens: &[Token], shown: &mut [usize], span: &Span) {
        let mut x = self.width(tokens, shown, span);
        let letters = &self.setup.paragraph.letters;
        for (token, shown) in tokens.iter().zip(shown.iter_mut()) {
            let Token::Text(text) = token else {
                continue;
            };
            if !text.kept {
                continue;
            }
            let hidden = letters.get(text.letters().start + *shown..text.letters().end);
            for letter in hidden.unwrap_or(&[]) {
                if x + letter.advance > span.width + SLACK {
                    return;
                }
                x += letter.advance;
                *shown += 1;
            }
        }
    }

    /// How wide the line is from its box's left edge.
    fn width(&self, tokens: &[Token], shown: &[usize], span: &Span) -> f32 {
        let mut x = span.indent;
        for (token, &shown) in tokens.iter().zip(shown) {
            x += match token {
                Token::Open(inline) => self.edge(*inline, LEFT),
                Token::Close(inline) => self.edge(*inline, RIGHT),
                Token::Break(..) | Token::Float(_) | Token::Out(_) => 0.0,
                Token::Text(text) if shown < text.letters().len() => {
                    let letters = &self.setup.paragraph.letters;
                    let hidden = letters.get(text.letters().start + shown..text.letters().end);
                    text.width - hidden.unwrap_or(&[]).iter().map(|l| l.advance).sum::<f32>()
                }
                Token::Text(text) => text.width,
                Token::Tab { run, .. } => self.setup.tab(*run, x),
                Token::Bullet(run) => self.setup.bullet(*run).map_or(0.0, |b| b.advance),
                Token::InlineBlock { flow, .. } => {
                    (self.setup.inline_blocks)(*flow).map_or(0.0, |block| block.width)
                }
            };
        }
        x + self.hyphen(tokens, span).map_or(0.0, |h| h.advance)
    }

    /// The hyphen a line ending at a soft hyphen shows.
    fn hyphen(&self, tokens: &[Token], span: &Span) -> Option<crate::text::Hyphen> {
        if span.last {
            return None;
        }
        tokens.iter().rev().find_map(|token| match token {
            Token::Close(_) | Token::Float(_) | Token::Out(_) => None,
            Token::Text(text) => Some(text.hyphen),
            _ => Some(None),
        })?
    }

    fn edge(&self, inline: usize, side: usize) -> f32 {
        self.inlines
            .get(inline)
            .map_or(0.0, |inline| inline.edges.outer(side))
    }

    /// The spaces a justified line widens: none on a line with tabs, whose
    /// text has to stay at its tab stops.
    fn spaces(&self, tokens: &[Token], shown: &[usize]) -> usize {
        if tokens.iter().any(|t| matches!(t, Token::Tab { .. })) {
            return 0;
        }
        tokens
            .iter()
            .zip(shown)
            .map(|(token, &shown)| match token {
                Token::Text(text) => {
                    let range = text.letters().start..text.letters().start + shown;
                    let letters = self.setup.paragraph.letters.get(range).unwrap_or(&[]);
                    letters.iter().filter(|l| l.is_space()).count()
                }
                _ => 0,
            })
            .sum()
    }

    /// Puts everything on the line from left to right, starting at `x`, with
    /// each space `widen` wider.
    fn place(
        &self,
        tokens: &[Token],
        shown: &[usize],
        span: &Span,
        mut x: f32,
        widen: f32,
        outs: &mut Vec<Stood>,
    ) -> (Vec<Placed>, Unseen) {
        let mut unseen = Unseen::default();
        let mut placed: Vec<Placed> = Vec::new();
        // Where each open inline box is in `placed`.
        let mut open: Vec<usize> = Vec::new();
        for &inline in &span.open {
            open.push(placed.len());
            placed.extend(self.inline_box(inline, x, false));
        }
        // Tab stops are counted from where the line would start without its
        // alignment.
        let moved = x - span.indent;
        let mut hyphen = self.hyphen(tokens, span);
        let last = tokens.iter().rposition(Token::is_content);
        let first = tokens.iter().position(Token::is_content);
        let mut broken = false;
        for (at, (token, &shown)) in tokens.iter().zip(shown).enumerate() {
            match token {
                Token::Open(inline) => {
                    let margin = self.inlines.get(*inline).map_or(0.0, |i| i.edges.margin[0]);
                    open.push(placed.len());
                    placed.extend(self.inline_box(*inline, x + margin, true));
                    x += self.edge(*inline, LEFT);
                }
                Token::Close(inline) => {
                    let Some(edges) = self.inlines.get(*inline).map(|i| &i.edges) else {
                        continue;
                    };
                    x += edges.inner(RIGHT);
                    if let Some(Placed {
                        piece: Piece::Inline(shape),
                        ..
                    }) = open.pop().and_then(|at| placed.get_mut(at))
                    {
                        shape.width = x - shape.x;
                        shape.border[RIGHT] = edges.border[RIGHT];
                        shape.ends[1] = true;
                    }
                    x += edges.margin[1];
                }
                Token::Break(_, node) => {
                    broken = true;
                    let inline = open.last().and_then(|&at| placed.get(at)?.owner);
                    unseen.broken = Some((inline, *node));
                }
                Token::Float(_) => {}
                Token::Out(flow) => {
                    let empty = first.is_none_or(|first| at < first);
                    outs.push(self.stood(*flow, span, x, empty, broken));
                }
                Token::Text(text) => {
                    if shown == 0 {
                        let run = self.setup.run(text.run());
                        if let Some((run, _)) = run.filter(|(_, s)| !s.white_space.collapses()) {
                            unseen.spaces.push(run.inline);
                        }
                        continue;
                    }
                    let goes_on = |piece: &Piece| {
                        let Piece::Text(piece) = piece else {
                            return false;
                        };
                        let range = piece.letters.range();
                        range.is_empty() || range.end == text.letters().start
                    };
                    let grows =
                        |p: &Placed| p.grows && p.run == Some(text.run()) && goes_on(&p.piece);
                    if !placed.last().is_some_and(grows) {
                        let Some(new) = self.text_piece(text.run(), x) else {
                            continue;
                        };
                        placed.push(new);
                    }
                    if let Some(Placed {
                        piece: Piece::Text(piece),
                        ..
                    }) = placed.last_mut()
                    {
                        self.add_letters(piece, text, shown, widen);
                        if let Some(hyphen) = hyphen.take_if(|_| last == Some(at)) {
                            piece.letters.hyphen = Some((hyphen.glyph, piece.width));
                            piece.width += hyphen.advance;
                        }
                        x = piece.x + piece.width;
                    }
                }
                Token::Tab { run, at } => {
                    let width = self.setup.tab(*run, x - moved);
                    if let Some(mut tab) = self.text_piece(*run, x) {
                        if let Piece::Text(piece) = &mut tab.piece {
                            let from = self.setup.paragraph.source_of(*at);
                            piece.range = from..from + 1;
                            piece.letters.alone = Some(from);
                            piece.width = width;
                        }
                        tab.grows = false;
                        placed.push(tab);
                    }
                    x += width;
                }
                Token::Bullet(run) => {
                    let Some(bullet) = self.setup.bullet(*run) else {
                        continue;
                    };
                    if let Some(mut placed_bullet) = self.text_piece(*run, x) {
                        if let Piece::Text(piece) = &mut placed_bullet.piece {
                            piece.letters.alone = Some(0);
                            piece.width = bullet.advance;
                            piece.bullet = Some(bullet);
                        }
                        placed_bullet.grows = false;
                        placed.push(placed_bullet);
                    }
                    x += bullet.advance;
                }
                Token::InlineBlock { flow, inline } => {
                    if let Some(block) = (self.setup.inline_blocks)(*flow) {
                        placed.push(Placed {
                            piece: Piece::Block {
                                index: *flow,
                                x: x + block.left,
                                y: 0.0,
                                end: x + block.width,
                            },
                            owner: *inline,
                            run: None,
                            grows: false,
                        });
                        x += block.width;
                    }
                }
            }
        }
        // Boxes that go on on the next line end with this one.
        for at in open {
            if let Some(Placed {
                piece: Piece::Inline(shape),
                ..
            }) = placed.get_mut(at)
            {
                shape.width = x - shape.x;
            }
        }
        (placed, unseen)
    }

    /// The part on this line of an inline box, whose width comes later.
    fn inline_box(&self, index: usize, x: f32, starts: bool) -> Option<Placed> {
        let read = self.setup.paragraph.inlines.get(index)?;
        let inline = self.inlines.get(index)?;
        let mut border = inline.edges.border;
        border[RIGHT].width = 0.0;
        if !starts {
            border[LEFT].width = 0.0;
        }
        let metrics = inline.strut.metrics;
        Some(Placed {
            piece: Piece::Inline(InlineBox {
                source: read.source,
                visible: inline.style.visible,
                layer: read.layer,
                x,
                y: 0.0,
                width: 0.0,
                height: metrics.ascent
                    + metrics.descent
                    + inline.edges.inner(TOP)
                    + inline.edges.inner(BOTTOM),
                border,
                corners: inline.style.corners.clone(),
                ends: [starts && read.starts, false],
                background: inline.style.background,
                background_image: inline.style.background_image.clone(),
                background_area: (0.0, 0.0),
            }),
            owner: Some(index),
            run: None,
            grows: false,
        })
    }

    /// A piece for `run` at `x`, without letters yet.
    fn text_piece(&self, run: usize, x: f32) -> Option<Placed> {
        let (text, style) = self.setup.run(run)?;
        let metrics = self.strut_of(text.inline).metrics;
        let start = self.setup.paragraph.source_of(text.text.start);
        Some(Placed {
            piece: Piece::Text(TextPiece {
                node: text.source.node,
                visible: style.visible,
                layer: text
                    .inline
                    .and_then(|at| self.setup.paragraph.inlines.get(at)?.layer),
                pseudo: text.source.pseudo,
                range: start..start,
                x,
                width: 0.0,
                baseline: 0.0,
                ascent: metrics.ascent,
                descent: metrics.descent,
                face: style.face(),
                size: style.font_size,
                color: style.color,
                letters: Letters::none(self.setup.paragraph),
                strokes: Vec::new(),
                bullet: None,
            }),
            owner: text.inline,
            run: Some(run),
            grows: true,
        })
    }

    /// Adds the first `shown` letters of `text` to the piece.
    fn add_letters(&self, piece: &mut TextPiece, text: &TextToken, shown: usize, widen: f32) {
        let paragraph = self.setup.paragraph;
        let range = text.letters().start..text.letters().start + shown;
        let (Some(run), Some(letters)) = (
            paragraph.runs.get(text.run()),
            paragraph.letters.get(range.clone()),
        ) else {
            return;
        };
        let place = crate::flow::narrow;
        if piece.letters.range.is_empty()
            && let Some(first) = letters.first()
        {
            piece.range.start = paragraph.source_of(first.at as usize);
            piece.letters.range.start = place(range.start);
        }
        piece.letters.range.end = place(range.end);
        piece.letters.widen = widen;
        for letter in letters {
            piece.width += letter.advance;
            if letter.is_space() {
                piece.width += widen;
            }
        }
        let next = paragraph.letters.get(range.end).map(|l| l.at as usize);
        let end = next.map_or(run.text.end, |at| at.min(run.text.end));
        // Letters of a later run start after this one's text.
        piece.range.end = paragraph.source_end(run, end);
    }

    fn strut_of(&self, inline: Option<usize>) -> Strut {
        inline
            .and_then(|at| self.inlines.get(at))
            .map_or(self.root, |inline| inline.strut)
    }

    fn style_of(&self, inline: Option<usize>) -> &ComputedStyle {
        inline
            .and_then(|at| self.inlines.get(at))
            .map_or(self.setup.style, |inline| inline.style)
    }

    /// What makes a line with this on it taller.
    fn counting(&self, placed: &[Placed], unseen: Unseen) -> Counting {
        if !self.setup.quirky {
            return Counting {
                only: None,
                alone: None,
            };
        }
        let mut only: HashSet<_> = unseen.spaces.into_iter().collect();
        // The lines of a list item always count, as in browsers.
        if self.setup.style.display == Display::ListItem {
            only.insert(None);
        }
        for item in placed {
            let shows = match &item.piece {
                Piece::Text(_) => true,
                Piece::Inline(shape) => {
                    item.owner
                        .and_then(|at| self.inlines.get(at))
                        .is_some_and(|inline| {
                            (shape.ends[0] && inline.edges.inner(LEFT) != 0.0)
                                || inline.edges.inner(RIGHT) != 0.0
                        })
                }
                Piece::Block { .. } => false,
            };
            if shows {
                only.insert(item.owner);
            }
        }
        // The break itself counts where there is nothing else: on the line, or in the
        // inline box it is in.
        let alone = unseen.broken.and_then(|(inline, node)| {
            let is_in = |mut at: Option<usize>| {
                while at != inline
                    && let Some(index) = at
                {
                    let read = self.setup.paragraph.inlines.get(index);
                    at = read.and_then(|read| read.parent);
                }
                at == inline
            };
            let has = |item: &Placed| match &item.piece {
                Piece::Inline(_) => false,
                Piece::Text(_) => is_in(item.owner),
                Piece::Block { index, .. } => {
                    let align = self
                        .setup
                        .style_of(*index)
                        .map(|style| &style.vertical_align);
                    let aside = matches!(
                        align,
                        Some(VerticalAlign::Keyword(
                            AlignKeyword::Top | AlignKeyword::Bottom
                        ))
                    );
                    is_in(item.owner) && (inline.is_none() || !aside)
                }
            };
            if placed.iter().any(has) || (inline.is_none() && !only.is_empty()) {
                return None;
            }
            let source = node.map(|node| Source { node, pseudo: None });
            let style = source.and_then(|source| source.style(self.setup.styles));
            let own = style.map(|style| strut(self.setup.fonts, style, self.setup.scale));
            Some((inline, own.unwrap_or(self.strut_of(inline))))
        });
        Counting {
            only: Some(only),
            alone,
        }
    }

    /// Gives everything on the line its height, and the line its own.
    fn stack(&self, placed: Vec<Placed>, unseen: Unseen, x: f32, y: f32) -> Line {
        let counting = self.counting(&placed, unseen);
        let mut groups = vec![Group::new(AlignKeyword::Baseline)];
        if counting.counts(None) {
            groups[0].make_room(self.root.above, self.root.below);
        }
        // By inline box.
        let mut places: HashMap<usize, Place> = HashMap::new();
        let place_of = |places: &HashMap<usize, Place>, inline: Option<usize>| {
            inline
                .and_then(|at| places.get(&at))
                .copied()
                .unwrap_or(Place {
                    group: 0,
                    shift: 0.0,
                })
        };
        // Where each piece's baseline is.
        let mut at = Vec::with_capacity(placed.len());
        for item in &placed {
            let place = match &item.piece {
                Piece::Inline(_) => {
                    let parent = item
                        .owner
                        .and_then(|o| self.setup.paragraph.inlines.get(o))
                        .and_then(|inline| inline.parent);
                    let strut = self.strut_of(item.owner);
                    let around = place_of(&places, parent);
                    let place = self.align(
                        &self.style_of(item.owner).vertical_align,
                        strut.above + strut.below,
                        (strut.above, strut.below),
                        (parent, around),
                        &mut groups,
                        counting.counts(item.owner),
                    );
                    places.extend(item.owner.map(|index| (index, place)));
                    place
                }
                Piece::Text(_) => place_of(&places, item.owner),
                Piece::Block { index, .. } => {
                    let block = (self.setup.inline_blocks)(*index);
                    let style = self
                        .setup
                        .tree
                        .boxes
                        .get(*index)
                        .and_then(|flow| flow.source.style(self.setup.styles))
                        .unwrap_or(self.initial);
                    let (above, below) = block.map_or((0.0, 0.0), |b| (b.above, b.below));
                    let metrics = font::line_metrics(
                        self.setup.fonts,
                        style.face(),
                        style.font_size,
                        self.setup.scale,
                    );
                    self.align(
                        &style.vertical_align,
                        line_height(style, &metrics, self.setup.scale),
                        (above, below),
                        (item.owner, place_of(&places, item.owner)),
                        &mut groups,
                        true,
                    )
                }
            };
            at.push(place);
        }
        if let Some((inline, strut)) = counting.alone {
            let place = place_of(&places, inline);
            if let Some(group) = groups.get_mut(place.group) {
                group.make_room(strut.above - place.shift, strut.below + place.shift);
            }
        }
        for group in &mut groups {
            // Nothing in it counted.
            if group.above + group.below == f32::NEG_INFINITY {
                (group.above, group.below) = (0.0, 0.0);
            }
        }
        // Boxes aligned to the line's top or bottom only make it taller.
        let (mut above, mut below) = (groups[0].above, groups[0].below);
        for group in groups.iter().skip(1) {
            let missing = (group.above + group.below - above - below).max(0.0);
            if group.align == AlignKeyword::Bottom {
                above += missing;
            } else {
                below += missing;
            }
        }
        let height = above + below;
        let baseline = |place: Place| {
            let group = groups.get(place.group);
            place.shift
                + match group.map(|g| (g.align, g)) {
                    Some((AlignKeyword::Top, group)) => group.above,
                    Some((AlignKeyword::Bottom, group)) => height - group.below,
                    _ => above,
                }
        };
        let mut pieces = Vec::with_capacity(placed.len());
        for (mut item, place) in placed.into_iter().zip(at) {
            let baseline_here = baseline(place);
            let owner = item.owner.and_then(|at| self.inlines.get(at));
            let moved = owner.map_or((0.0, 0.0), |inline| inline.offset);
            match &mut item.piece {
                Piece::Inline(shape) => {
                    if let Some(inline) = owner {
                        let above = inline.strut.metrics.ascent + inline.edges.inner(TOP);
                        shape.x += moved.0;
                        shape.y = baseline_here - above + moved.1;
                    }
                }
                Piece::Text(piece) => {
                    piece.x += moved.0;
                    piece.baseline = baseline_here + moved.1;
                    if let Some(run) = item.run.and_then(|run| self.setup.paragraph.runs.get(run)) {
                        piece.strokes = self.strokes(run, baseline_here, &|inline| {
                            baseline(place_of(&places, inline))
                        });
                    }
                }
                // It moves with the elements around it once it has its place.
                Piece::Block { index, y, .. } => {
                    if let Some(block) = (self.setup.inline_blocks)(*index) {
                        *y = baseline_here - block.above + block.top;
                        *index = block.index;
                    }
                }
            }
            pieces.push(item.piece);
        }
        Line {
            after: 0,
            x,
            y,
            height,
            baseline: above,
            pieces: Arc::new(pieces),
        }
    }

    /// Where a box's baseline goes, given how far it reaches above and below
    /// it and the place of the inline box around it, and makes room for it.
    fn align(
        &self,
        align: &VerticalAlign,
        line_height: f32,
        (above, below): (f32, f32),
        (parent, around): (Option<usize>, Place),
        groups: &mut Vec<Group>,
        counts: bool,
    ) -> Place {
        let outer = self.strut_of(parent).metrics;
        let outer_size = self.style_of(parent).font_size;
        let pixel = 1.0 / self.setup.scale;
        // How far down from the baseline around it.
        let down = match align {
            VerticalAlign::Raised(by) => -by.resolve(line_height),
            VerticalAlign::Keyword(keyword) => match *keyword {
                AlignKeyword::Baseline => 0.0,
                // As Chromium and other browsers have it.
                AlignKeyword::Sub => outer_size / 5.0 + pixel,
                AlignKeyword::Super => -(outer_size / 3.0 + pixel),
                AlignKeyword::Middle => (above - below) / 2.0 - outer.x_height / 2.0,
                AlignKeyword::MiddleOnBaseline => (above - below) / 2.0,
                AlignKeyword::TextTop => above - outer.ascent,
                AlignKeyword::TextBottom => outer.descent - below,
                AlignKeyword::Top | AlignKeyword::Bottom => {
                    let mut group = Group::new(*keyword);
                    if counts {
                        group.make_room(above, below);
                    }
                    groups.push(group);
                    return Place {
                        group: groups.len() - 1,
                        shift: 0.0,
                    };
                }
            },
        };
        let place = Place {
            group: around.group,
            shift: around.shift + down,
        };
        if let Some(group) = groups.get_mut(place.group).filter(|_| counts) {
            group.make_room(above - place.shift, below + place.shift);
        }
        place
    }

    /// The lines drawn along `run`, whose baseline is at `baseline`. Each is
    /// placed by the element that draws it, whose baseline `of` gives, so it
    /// stays straight under raised and lowered text.
    fn strokes(&self, run: &Run, baseline: f32, of: &dyn Fn(Option<usize>) -> f32) -> Vec<Stroke> {
        let scale = self.setup.scale;
        let mut strokes = Vec::new();
        let mut next = run.decoration;
        while let Some(decoration) = next.and_then(|at| self.setup.tree.decorations.get(at)) {
            next = decoration.outer;
            let Some(style) = decoration.source.style(self.setup.styles) else {
                continue;
            };
            let from = of(self.inline_of(run.inline, decoration.source)) - baseline;
            let metrics =
                font::line_metrics(self.setup.fonts, style.face(), style.font_size, scale);
            // A tenth of the font size thick, placed by its exact thickness
            // and drawn in whole pixels, as Chromium does.
            let exact = (style.font_size * scale / 10.0).max(1.0);
            let thickness = exact.floor();
            let mut stroke = |y: f32, over: bool| {
                strokes.push(Stroke {
                    y: (from * scale + y + 0.5).floor() / scale,
                    thickness: thickness / scale,
                    color: style.decoration_color,
                    over,
                });
            };
            if style.decoration.underline {
                stroke((exact / 2.0).ceil(), false);
            }
            if style.decoration.overline {
                stroke(-metrics.ascent * scale - thickness, false);
            }
            if style.decoration.through {
                stroke(-metrics.ascent * scale / 3.0 - exact / 2.0, true);
            }
        }
        // An outer element's lines go under those of the elements inside it.
        strokes.reverse();
        strokes
    }

    /// The inline box of `source` around `inline`, or `None` when a block is
    /// what draws the line.
    fn inline_of(&self, inline: Option<usize>, source: Source) -> Option<usize> {
        let mut next = inline;
        while let Some(at) = next {
            let inline = self.setup.paragraph.inlines.get(at)?;
            if inline.source == source {
                return Some(at);
            }
            next = inline.parent;
        }
        None
    }
}

/// How many letters of each text token the line shows: the spaces at its end
/// disappear.
fn trim(tokens: &[Token]) -> Vec<usize> {
    let mut shown: Vec<usize> = tokens
        .iter()
        .map(|token| match token {
            Token::Text(text) => text.letters().len(),
            _ => 0,
        })
        .collect();
    for (token, shown) in tokens.iter().zip(&mut shown).rev() {
        match token {
            Token::Open(_)
            | Token::Close(_)
            | Token::Break(..)
            | Token::Float(_)
            | Token::Out(_) => {}
            Token::Text(text) => {
                *shown -= text.spaces().min(*shown);
                if *shown > 0 {
                    break;
                }
            }
            Token::Tab { .. } | Token::Bullet(_) | Token::InlineBlock { .. } => break,
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use crate::display::Step;
    use crate::paint::{Painted, Part};
    use crate::{Page, Resources, Viewport};

    /// Liberation Mono is 0.6 of its size wide: 6 pixels a letter here. Its
    /// lines are 8 + 3 pixels high with `line-height: normal`.
    const PLAIN: &str = "<!DOCTYPE html><style>body { margin: 0; width: 60px; \
        font-family: monospace; font-size: 10px } p { margin: 0 }</style>";

    fn page(contents: &str) -> Page {
        let resources = Resources {
            fonts: crate::font::shipped(),
            style_sheets: vec![],
            images: vec![],
        };
        let html = format!("{PLAIN}{contents}");
        let mut page = Page::load(html.as_bytes(), "rust-browser:test/x", resources);
        assert!(page.set_viewport(Viewport {
            width: 400,
            height: 300,
            scale: 1.0,
            scrollbar: 0
        }));
        page.lay_out();
        page
    }

    fn painted(page: &Page) -> Vec<Painted<'_>> {
        page.drawing.as_ref().unwrap().tree.painted()
    }

    fn round(v: f32) -> f32 {
        (v * 10.0).round() / 10.0
    }

    /// Each piece of text: what its node has at its range, its left edge, its
    /// baseline on the page and its width, to a tenth of a pixel.
    fn pieces(page: &Page) -> Vec<(&str, f32, f32, f32)> {
        painted(page)
            .into_iter()
            .filter_map(|p| match p.part {
                Part::Text(text, _) => {
                    let shown = match text.pseudo {
                        None => &page.document.text(text.node)?[text.range.clone()],
                        Some(_) => "generated",
                    };
                    let baseline = round(p.top + text.baseline);
                    Some((shown, round(p.left), baseline, round(text.width)))
                }
                _ => None,
            })
            .collect()
    }

    fn lefts(contents: &str) -> Vec<f32> {
        pieces(&page(contents)).iter().map(|p| p.1).collect()
    }

    /// The border box of every element called `name`, on the page.
    fn boxes(page: &Page, name: &str) -> Vec<[f32; 4]> {
        painted(page)
            .into_iter()
            .filter_map(|p| {
                let (node, width, height) = match p.part {
                    Part::Block(b) => (b.node, b.width, b.height),
                    Part::Inline(b) => (b.source.node, b.width, b.height),
                    Part::Text(..)
                    | Part::Picture(_)
                    | Part::Behind(_)
                    | Part::Rules(_)
                    | Part::Shared(_) => {
                        return None;
                    }
                };
                (page.document.element_name(node) == Some(name))
                    .then_some([p.left, p.top, width, height].map(round))
            })
            .collect()
    }

    #[test]
    fn lines_are_filled_and_aligned() {
        let text = "aaaa bbbb cc";
        let page = page(&format!("<p>{text}"));
        let found = pieces(&page);
        assert_eq!(
            found.iter().map(|p| p.0).collect::<Vec<_>>(),
            ["aaaa bbbb", "cc"]
        );
        assert_eq!(found[1].2 - found[0].2, 11.0);
        assert_eq!(
            lefts(&format!("<p align=x style='text-align: right'>{text}")),
            [6.0, 48.0]
        );
        assert_eq!(
            lefts(&format!("<p style='text-align: center'>{text}")),
            [3.0, 24.0]
        );
        assert_eq!(
            lefts(&format!("<p style='text-indent: 6px'>{text}")),
            [6.0, 0.0]
        );
        // Too long for its box: it sticks out on the right.
        assert_eq!(lefts("<p style='text-align: center'>aaaaaaaaaaaaaa"), [0.0]);
    }

    /// What each line shows.
    fn line_texts(contents: &str) -> Vec<String> {
        let page = page(contents);
        let mut lines: Vec<(f32, String)> = Vec::new();
        for (text, _, baseline, _) in pieces(&page) {
            match lines.last_mut() {
                Some((at, line)) if *at == baseline => line.push_str(text),
                _ => lines.push((baseline, text.to_owned())),
            }
        }
        lines.into_iter().map(|(_, line)| line).collect()
    }

    /// The lines are Edge's for the same text, 10 letters wide.
    #[test]
    fn a_word_that_does_not_fit_breaks_anywhere_if_it_may() {
        let word = "cc aaaaaaaaaaaaaa bb";
        assert_eq!(
            line_texts(&format!("<p>{word}")),
            ["cc", "aaaaaaaaaaaaaa", "bb"]
        );
        for style in [
            "overflow-wrap: break-word",
            "overflow-wrap: anywhere",
            "word-wrap: break-word",
            "word-break: break-word",
        ] {
            // Only a word that a line of its own is too short for, and the next word
            // goes on after it.
            assert_eq!(
                line_texts(&format!("<p style='{style}'>{word}")),
                ["cc", "aaaaaaaaaa", "aaaa bb"],
                "{style}"
            );
        }
        let broken = |style: &str, text: &str| {
            line_texts(&format!(
                "<p style='overflow-wrap: break-word; {style}'>{text}"
            ))
        };
        // Where lines do not wrap, nothing breaks.
        assert_eq!(broken("white-space: nowrap", word), [word]);
        assert_eq!(
            broken("white-space: pre-wrap", "aaaaaaaaaaaaaaaaa    bb"),
            ["aaaaaaaaaa", "aaaaaaa", "bb"]
        );
        assert_eq!(broken("", "aaaaaaaaaa bb"), ["aaaaaaaaaa", "bb"]);
        assert_eq!(broken("", "aaaaaaaaaa<br>bb"), ["aaaaaaaaaa", "bb"]);
        assert_eq!(
            broken("text-indent: 30px", "aaaaaaaaaaaaaa"),
            ["aaaaa", "aaaaaaaaa"]
        );
        assert_eq!(
            broken("", "aaa&nbsp;bbb&nbsp;ccc&nbsp;ddd"),
            ["aaa\u{a0}bbb\u{a0}cc", "c\u{a0}ddd"]
        );
        // At least one letter is on each line, and none after the last.
        assert_eq!(broken("width: 3px", "abc"), ["a", "b", "c"]);
        assert_eq!(broken("width: 0", "ab<br>c<b></b> d"), ["a", "b", "c", "d"]);
        // The wide space of Chinese text hangs, others do not.
        assert_eq!(broken("width: 13px", "aa\u{3000}bb"), ["aa\u{3000}", "bb"]);
        assert_eq!(
            broken("width: 13px", "aa\u{2003}bb"),
            ["aa", "\u{2003}", "bb"]
        );
        // An accent stays with its letter.
        assert_eq!(broken("width: 0", "ae\u{301}o"), ["a", "e\u{301}", "o"]);
    }

    #[test]
    fn a_broken_word_goes_beside_floats_if_a_letter_of_it_fits() {
        let beside = |float: f32, text: &str| {
            line_texts(&format!(
                "<div style='float: left; width: {float}px; height: 15px'></div>\
                 <p style='overflow-wrap: break-word'>{text}"
            ))
        };
        assert_eq!(
            beside(40.0, &"a".repeat(22)),
            ["aaa", "aaa", &"a".repeat(10), "aaaaaa"]
        );
        assert_eq!(beside(40.0, "aaaaaa bb"), ["aaa", "aaa", "bb"]);
        assert_eq!(beside(58.0, "aaaaaa bb"), ["aaaaaa bb"]);
        // A float in the word goes beside the line that the word has come to.
        let html = "<p style='overflow-wrap: break-word'>aaaaaaaaaaaa\
            <i style='float: left; width: 20px; height: 5px'></i>aaaaaaaaaaaaaaaaa";
        let page = page(html);
        let found: Vec<_> = pieces(&page).iter().map(|p| (p.0.len(), p.1)).collect();
        assert_eq!(
            found,
            [(10, 0.0), (2, 20.0), (4, 32.0), (10, 0.0), (3, 0.0)]
        );
    }

    /// A line may end after a letter if the element that this letter is in allows it.
    #[test]
    fn each_element_decides_whether_its_letters_come_apart() {
        let wrap = "overflow-wrap: break-word";
        assert_eq!(
            line_texts(&format!(
                "<p>aaaaaaa<span style='{wrap}'>bbbbbbbbbbbbbbb</span>cc"
            )),
            ["aaaaaaabbb", "bbbbbbbbbb", "bbcc"]
        );
        assert_eq!(
            line_texts(&format!(
                "<p style='{wrap}'>aaaaaaaaaaaa<span style='overflow-wrap: normal'>bbbbbbb</span>cc"
            )),
            ["aaaaaaaaaa", "aabbbbbbbc", "c"]
        );
        assert_eq!(
            line_texts(&format!(
                "<p style='{wrap}'>aaaaaaa<span style='overflow-wrap: normal'>bbbbbbbbbbbbbbb</span>cc"
            )),
            ["aaaaaaa", "bbbbbbbbbbbbbbbc", "c"]
        );
    }

    #[test]
    fn the_edges_of_an_element_stay_with_its_first_and_last_letter() {
        let page = page(
            "<p style='overflow-wrap: break-word'>aaaaaaaa\
             <b style='font-weight: 400; padding: 0 10px'>cccccccc</b>dd",
        );
        let found: Vec<_> = pieces(&page).iter().map(|p| (p.0, p.1)).collect();
        assert_eq!(
            found,
            [
                ("aaaaaaaa", 0.0),
                ("ccccccc", 10.0),
                ("c", 0.0),
                ("dd", 16.0)
            ]
        );
        let parts: Vec<_> = boxes(&page, "b").iter().map(|b| (b[0], b[2])).collect();
        assert_eq!(parts, [(0.0, 52.0), (0.0, 16.0)]);
    }

    #[test]
    fn word_break_says_which_letters_are_words() {
        let lines = |style: &str, text: &str| line_texts(&format!("<p style='{style}'>{text}"));
        let all = "word-break: break-all";
        assert_eq!(
            lines(all, "cc aaaaaaaaaaaaaa bb"),
            ["cc aaaaaaa", "aaaaaaa bb"]
        );
        // Punctuation stays where it belongs.
        assert_eq!(lines(all, "aaaaaaaaaa,b c"), ["aaaaaaaaa", "a,b c"]);
        assert_eq!(lines(all, "a......... 'bcd'"), ["a.........", "'bcd'"]);
        assert_eq!(
            lines(
                &format!("{all}; overflow-wrap: anywhere"),
                "..................... a"
            ),
            ["..........", "..........", ". a"]
        );
        let keep = "word-break: keep-all";
        let chinese = "\u{4e2d}\u{6587}".repeat(3);
        let text = format!("{chinese}{chinese} {chinese}");
        // Usually Chinese breaks between any two letters.
        let first = &text[..text.char_indices().nth(10).unwrap().0];
        assert_eq!(lines("", &text), [first, &text[first.len()..]]);
        assert_eq!(lines(keep, &text), [format!("{chinese}{chinese}"), chinese]);
        // The element that the letter before the break is in decides.
        let normal = "<span style='word-break: normal'>";
        assert_eq!(
            lines(all, &format!("aaaaaa{normal}bbbbbbbbbbb</span>ccc")),
            ["aaaaaa", "bbbbbbbbbbbc", "cc"]
        );
        assert_eq!(
            line_texts("<p>aaaaaa<span style='word-break: break-all'>bbbbbbbbbbb</span>ccc"),
            ["aaaaaabbbb", "bbbbbbbccc"]
        );
    }

    #[test]
    fn what_hangs_at_the_end_of_a_line_does_not_break_a_word() {
        // The padding comes after the space, so it hangs as well.
        let html = |space: &str| {
            format!(
                "<p style='width: 63px; overflow-wrap: anywhere'>\
                 <b style='font-weight: 400; padding: 0 5px'>abcdefghi{space}</b>x"
            )
        };
        assert_eq!(line_texts(&html(" ")), ["abcdefghi", "x"]);
        assert_eq!(line_texts(&html("")), ["abcdefgh", "ix"]);
    }

    #[test]
    fn a_word_is_not_broken_right_before_its_soft_hyphen() {
        let lines = |width: u32| {
            line_texts(&format!(
                "<p style='width: {width}px; overflow-wrap: anywhere'>super&shy;cali&shy;fra"
            ))
        };
        // The hyphen needs room beside the letter before it.
        assert_eq!(lines(36), ["super\u{ad}", "cali\u{ad}", "fra"]);
        assert_eq!(lines(32), ["supe", "r\u{ad}", "cali\u{ad}", "fra"]);
        assert_eq!(lines(26), ["supe", "r\u{ad}", "cal", "i\u{ad}fra"]);
    }

    /// `anywhere` and `word-break` count for the smallest width; `break-word` does not.
    #[test]
    fn shrink_to_fit_widths_know_where_words_break() {
        let width = |style: &str, text: &str| {
            let html = format!("<i style='font-style: normal; float: left; {style}'>{text}</i>");
            boxes(&page(&html), "i")[0][2]
        };
        let long = "aaaaaaaaaaaaa";
        assert_eq!(width("overflow-wrap: break-word", long), 78.0);
        assert_eq!(width("overflow-wrap: anywhere", long), 60.0);
        assert_eq!(width("word-break: break-word", long), 60.0);
        assert_eq!(width("word-break: break-all", long), 60.0);
        let narrow = |style: &str, text: &str| {
            let cells = format!(
                "<div style='width: 0'><table cellspacing=0 cellpadding=0>\
                 <td><i style='font-style: normal; display: block; {style}'>{text}</i></table></div>"
            );
            boxes(&page(&cells), "i")[0][2]
        };
        assert_eq!(narrow("overflow-wrap: break-word", "aaaaa bb"), 30.0);
        assert_eq!(narrow("overflow-wrap: anywhere", "aaaaa bb"), 6.0);
        assert_eq!(narrow("word-break: break-word", "aaaaa bb"), 6.0);
        assert_eq!(narrow("word-break: break-all", "aaaaa bb,"), 12.0);
        assert_eq!(
            narrow("overflow-wrap: anywhere; white-space: nowrap", "aaaaa bb"),
            48.0
        );
        let padded = "aa<b style='font-weight: 400; padding: 0 3px'>bb</b>cc";
        assert_eq!(narrow("overflow-wrap: anywhere", padded), 9.0);
    }

    #[test]
    fn kept_spaces_at_the_end_of_the_last_line_count_as_far_as_they_fit() {
        let pre_wrap = |align: &str, text: &str| {
            lefts(&format!(
                "<p style='white-space: pre-wrap; text-align: {align}'>{text}"
            ))
        };
        assert_eq!(pre_wrap("right", "a  "), [42.0]);
        assert_eq!(pre_wrap("center", " b "), [21.0]);
        // Only those that fit: the others hang over the end.
        assert_eq!(pre_wrap("center", &format!("b{}", " ".repeat(20))), [0.0]);
        // Before a forced break too.
        assert_eq!(pre_wrap("right", "a \nb"), [48.0, 54.0]);
        // Where the line wraps they hang, as in other text.
        assert_eq!(pre_wrap("right", "aaaa bbbb cc"), [6.0, 48.0]);
        assert_eq!(lefts("<p style='text-align: right'>a  "), [54.0]);
    }

    #[test]
    fn justified_lines_widen_their_spaces_except_the_last() {
        let contents = "<p style='text-align: justify'>a bb ccc dddd e<br>f g";
        let page = page(contents);
        let widths: Vec<_> = pieces(&page).iter().map(|p| (p.0, p.3)).collect();
        // Ended by a forced break: not widened either.
        assert_eq!(
            widths,
            [("a bb ccc", 60.0), ("dddd e", 36.0), ("f g", 18.0)]
        );
        let tree = painted(&page);
        let Some(Part::Text(first, _)) = tree.iter().find_map(|p| match &p.part {
            Part::Text(t, height) => Some(Part::Text(t, *height)),
            _ => None,
        }) else {
            panic!()
        };
        // Two spaces share the 12 pixels left over.
        let at: Vec<f32> = first.letters.edges().map(|l| l.1.round()).collect();
        assert_eq!(at, [0.0, 6.0, 18.0, 24.0, 30.0, 42.0, 48.0, 54.0]);
    }

    #[test]
    fn pieces_and_drawing_steps_know_their_node_and_characters() {
        let page =
            page("<style>i::before { content: 'x' }</style><p>a\u{e9} <b>b</b>c <i>d</i>  efgh ij");
        let found = pieces(&page);
        let texts: Vec<_> = found.iter().map(|p| p.0).collect();
        assert_eq!(texts, ["a\u{e9} ", "b", "c ", "generated", "d", "efgh ij"]);
        // Every letter starts where the one before ends, in bytes and pixels.
        let letters = painted(&page).into_iter().find_map(|p| match p.part {
            Part::Text(t, _) => Some(t.letters.edges().collect::<Vec<_>>()),
            _ => None,
        });
        let first = letters.unwrap();
        assert_eq!(first.iter().map(|l| l.0).collect::<Vec<_>>(), [0, 1, 3]);
        assert_eq!(
            first.iter().map(|l| l.1.round()).collect::<Vec<_>>(),
            [0.0, 6.0, 12.0]
        );
        // The drawing steps keep the same nodes and ranges.
        let in_tree: Vec<_> = painted(&page)
            .into_iter()
            .filter_map(|p| match p.part {
                Part::Text(t, _) => Some((t.node, t.pseudo, t.range.clone())),
                _ => None,
            })
            .collect();
        let steps = &page.drawing.as_ref().unwrap().list.steps;
        let drawn: Vec<_> = steps
            .iter()
            .filter_map(|step| match step {
                Step::Glyphs {
                    node,
                    pseudo,
                    range,
                    ..
                } => Some((*node, *pseudo, range.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(drawn, in_tree);
    }

    #[test]
    fn text_of_two_nodes_is_never_one_piece_even_in_the_same_style() {
        let page = page("<p>ab<span>cd</span>ef");
        let found: Vec<_> = pieces(&page).iter().map(|p| (p.0, p.1)).collect();
        assert_eq!(found, [("ab", 0.0), ("cd", 12.0), ("ef", 24.0)]);
    }

    #[test]
    fn changed_case_keeps_the_positions_of_the_text_as_written() {
        let page = page("<p style='text-transform: uppercase'>stra\u{df}e x");
        let found = pieces(&page);
        assert_eq!((found[0].0, found[0].3), ("stra\u{df}e x", 54.0));
    }

    #[test]
    fn line_heights_put_half_the_spare_room_above() {
        let baseline = |height: &str| {
            let page = page(&format!("<p style='line-height: {height}'>a"));
            (pieces(&page)[0].2, boxes(&page, "p")[0][3])
        };
        assert_eq!(baseline("normal"), (8.0, 11.0));
        assert_eq!(baseline("2"), (12.0, 20.0));
        assert_eq!(baseline("20px"), (12.0, 20.0));
        assert_eq!(baseline("5px"), (5.0, 5.0));
    }

    #[test]
    fn vertical_align_moves_text_and_makes_room() {
        let with = |align: &str| {
            let page = page(&format!(
                "<p>a<span style='vertical-align: {align}'>b</span>"
            ));
            let found = pieces(&page);
            (found[1].2 - found[0].2, boxes(&page, "p")[0][3])
        };
        assert_eq!(with("baseline"), (0.0, 11.0));
        assert_eq!(with("sub"), (3.0, 14.0));
        assert_eq!(with("5px"), (-5.0, 16.0));
        assert_eq!(with("-100%"), (11.0, 22.0));
        assert_eq!(with("top"), (0.0, 11.0));
    }

    #[test]
    fn inline_blocks_are_as_wide_as_their_text_and_stand_on_its_baseline() {
        let page = page(
            "<p>a<span style='display: inline-block; padding: 2px; margin: 1px'>bcd<br>e</span>f",
        );
        assert_eq!(boxes(&page, "span"), [[7.0, 1.0, 22.0, 26.0]]);
        let found: Vec<_> = pieces(&page).iter().map(|p| (p.0, p.1, p.2)).collect();
        // The last line's baseline is the line's.
        assert_eq!(
            found,
            [
                ("a", 0.0, 22.0),
                ("bcd", 9.0, 11.0),
                ("e", 9.0, 22.0),
                ("f", 30.0, 22.0)
            ]
        );
    }

    #[test]
    fn inline_blocks_wrap_inside_when_the_box_is_too_narrow() {
        let wide = page("<p><span style='display: inline-block'>aaaa bbbb cccc</span>");
        assert_eq!(boxes(&wide, "span"), [[0.0, 0.0, 60.0, 22.0]]);
        // One without text stands on the bottom of its margin.
        let empty =
            page("<p>a<span style='display: inline-block; width: 5px; height: 20px'></span>");
        assert_eq!(boxes(&empty, "span"), [[6.0, 0.0, 5.0, 20.0]]);
        assert_eq!(pieces(&empty)[0].2, 20.0);
        // One inside another is measured first.
        let nested = page(
            "<p><span style='display: inline-block'>a<b style='display: inline-block; width: 30px'>b</b></span>",
        );
        assert_eq!(boxes(&nested, "span")[0][2], 36.0);
    }

    #[test]
    fn inline_boxes_open_and_close_where_the_element_does() {
        let page = page(
            "<p>a <b style='font-weight: 400; padding: 0 6px; border: 1px solid'>bbbb cc</b>d",
        );
        let found = boxes(&page, "b");
        assert_eq!(found.len(), 2);
        // From after "a " to the end of the line, without a right edge.
        assert_eq!((found[0][0], found[0][2]), (12.0, 31.0));
        assert_eq!((found[1][0], found[1][2]), (0.0, 19.0));
        assert_eq!(pieces(&page)[3].1, 19.0);
    }

    #[test]
    fn tabs_go_to_the_next_stop_and_soft_hyphens_show_at_a_cut() {
        let page_ = page("<p style='white-space: pre'>a\tb\t\tc");
        let at: Vec<_> = pieces(&page_).iter().map(|p| (p.0, p.1)).collect();
        assert_eq!(
            at,
            [
                ("a", 0.0),
                ("\t", 6.0),
                ("b", 48.0),
                ("\t", 54.0),
                ("\t", 96.0),
                ("c", 144.0)
            ]
        );
        let cut = page("<p>aaaaaa&shy;bbbbbb");
        let widths: Vec<_> = pieces(&cut).iter().map(|p| p.3).collect();
        assert_eq!(widths, [42.0, 36.0]);
        let whole = page("<p>aaa&shy;bbb");
        assert_eq!(pieces(&whole)[0].3, 36.0);
    }

    #[test]
    fn decorations_run_along_the_text_at_one_height() {
        let page = page("<p><u>a<sup>b</sup></u><s>c</s>");
        let tree = painted(&page);
        let strokes: Vec<_> = tree
            .iter()
            .filter_map(|p| match p.part {
                Part::Text(t, _) => Some((p.top + t.baseline + t.strokes[0].y, t.strokes.len())),
                _ => None,
            })
            .collect();
        assert_eq!(strokes[0].1, 1);
        assert!((strokes[0].0 - strokes[1].0).abs() < 1.0, "{strokes:?}");
        assert!(strokes[2].0 < strokes[0].0);
        let over = tree.iter().filter_map(|p| match p.part {
            Part::Text(t, _) => Some(t.strokes[0].over),
            _ => None,
        });
        assert_eq!(over.collect::<Vec<_>>(), [false, false, true]);
    }

    #[test]
    fn the_innermost_elements_line_is_drawn_last() {
        let page = page("<p><u style='color: red'><u style='color: blue'>a</u></u>");
        let tree = painted(&page);
        let blue = tree.iter().find_map(|p| match p.part {
            Part::Text(t, _) => Some(t.strokes.iter().map(|s| s.color.b).collect::<Vec<_>>()),
            _ => None,
        });
        assert_eq!(blue.unwrap(), [0, 255]);
    }

    #[test]
    fn tabs_keep_their_width_on_aligned_lines() {
        // Six pixels, a tab to 48 and six more: 54 of 100.
        let with = |align: &str| {
            let page = page(&format!(
                "<p style='white-space: pre; width: 100px; text-align: {align}'>a\tb"
            ));
            pieces(&page).iter().map(|p| p.1).collect::<Vec<_>>()
        };
        assert_eq!(with("right"), [46.0, 52.0, 94.0]);
        assert_eq!(with("center"), [23.0, 29.0, 71.0]);
    }

    #[test]
    fn a_hyphen_is_inside_the_element_it_ends() {
        let page = page("<p>aaaa<b style='font-weight: 400'>aa&shy;</b>bbbbbb");
        let text = pieces(&page)[1];
        assert_eq!((text.1, text.3), (24.0, 18.0));
        assert_eq!(boxes(&page, "b")[0][2], 18.0);
    }

    #[test]
    fn empty_elements_at_the_end_make_no_line() {
        let height = |contents: &str| boxes(&page(contents), "p")[0][3];
        assert_eq!(height("<p>a<br><span></span>"), 11.0);
        assert_eq!(height("<p>a<br> <span> </span> "), 11.0);
        assert_eq!(height("<p style='white-space: pre'>a\n<i></i>"), 11.0);
        // The line is full, and its space hangs over the end.
        assert_eq!(height("<p>aaaaaaaaaa <span></span>"), 11.0);
        // One with an edge does make a line.
        let edge = "<p>a<br><span style='padding-left: 1px'></span>";
        assert_eq!(height(edge), 22.0);
    }

    #[test]
    fn many_elements_on_one_line_lay_out_in_reasonable_time() {
        let start = std::time::Instant::now();
        let page = page(&format!("<p><i>{}x</i>", "<b></b>".repeat(60_000)));
        assert_eq!(pieces(&page).len(), 1);
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    }

    #[test]
    fn letters_come_out_the_same_from_the_store_as_fresh() {
        let mut page = page("<p>store and store again, AVAToWa");
        let mut draw = || {
            let mut picture = crate::Picture::new(400, 300).unwrap();
            page.draw(&mut picture);
            picture
        };
        let fresh = draw();
        assert_eq!(draw(), fresh);
    }

    #[test]
    fn a_long_paragraph_lays_out_in_reasonable_time() {
        let text = "word <b>bold</b> ".repeat(30_000);
        let start = std::time::Instant::now();
        let page = page(&format!("<p>{text}"));
        assert!(pieces(&page).len() > 50_000);
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }

    #[test]
    fn deep_and_empty_inline_content_lays_out() {
        let deep = format!("<p>{}x", "<span style='display: inline-block'>".repeat(300));
        assert_eq!(pieces(&page(&deep)).len(), 1);
        assert!(pieces(&page("<p><b></b><i> </i>")).is_empty());
        assert_eq!(boxes(&page("<p><br>"), "p")[0][3], 11.0);
    }
}
