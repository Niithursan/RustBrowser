//! What a page's attributes ask for that are older than style sheets, such as
//! `bgcolor` and `<font size>`: the presentational hints of the HTML standard's
//! rendering section. Every rule of the page wins over them, and they win over the
//! browser's default style sheet.

use super::values::{
    self, AlignKeyword, BorderStyle, Clear, Declared, Float, FontSize, Length, LengthOrAuto,
    Property, SizeValue, TextAlign, VerticalAlignValue, WhiteSpace,
};
use super::{BOTTOM, LEFT, RIGHT, TOP, sheets::Declarations};
use crate::address::Base;
use crate::counters::integer;
use crate::css::color::{self, Color};
use crate::dom::{Document, Element, Namespace, NodeId};
use crate::image::Images;
use std::collections::HashMap;

/// Every side of a box, and those on the left and right or above and below.
const ALL: [usize; 4] = [TOP, RIGHT, BOTTOM, LEFT];
const ACROSS: [usize; 2] = [LEFT, RIGHT];
const DOWN: [usize; 2] = [TOP, BOTTOM];

/// Which lines the `rules` attribute of a table draws.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rules {
    None,
    Groups,
    Rows,
    Columns,
    All,
}

/// What the page around an element says about its attributes.
pub struct Surroundings<'a> {
    pub document: &'a Document,
    pub quirks: bool,
    pub body: BodyColors,
    pub tables: &'a mut Tables,
    /// Whose `width` and `height` say how large the element is, if it is a picture.
    pub sized_by: &'a Element,
}

/// What each table with a row or column in it says about them and its cells: read once,
/// as its attributes can be long and its cells many.
pub type Tables = HashMap<NodeId, TableParts>;

#[derive(Clone, Copy)]
pub struct TableParts {
    padding: Option<f32>,
    border: bool,
    rules: Option<Rules>,
}

/// The colours of a page's body, which count elsewhere too.
#[derive(Clone, Copy, Default)]
pub struct BodyColors {
    /// Of links, if it names one.
    link: Option<Color>,
    text: Option<Color>,
}

impl BodyColors {
    /// Of a body whose own text has this colour.
    pub fn new(element: &Element, text: super::Color) -> BodyColors {
        let super::Color { r, g, b, a } = text;
        let alpha = f32::from(a) / 255.0;
        BodyColors {
            link: element.attribute("link").and_then(legacy_color),
            text: Some(Color::Rgba { r, g, b, alpha }),
        }
    }
}

/// What the attributes on the element at `node` ask for, and those on the table around
/// a part of one. Later declarations win over earlier ones.
pub fn hints(
    page: &mut Surroundings<'_>,
    node: NodeId,
    element: &Element,
    base: &Base,
    images: &mut Images,
) -> Declarations {
    let mut hints = Hints {
        element,
        list: Vec::new(),
    };
    match element.name.as_str() {
        "a" => {
            if let Some(color) = page
                .body
                .link
                .filter(|_| element.attribute("href").is_some())
            {
                hints.set(Property::Color, Declared::Color(color));
            }
        }
        "font" => hints.font(),
        "body" => {
            hints.body_margins(["marginheight", "topmargin"], &DOWN);
            hints.body_margins(["marginwidth", "leftmargin"], &ACROSS);
            hints.color("text", Property::Color);
            hints.background(base, images);
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => hints.align_text(),
        // The standard moves only the text in a paragraph. Other browsers also move the
        // blocks: in quirks mode a table can be in one.
        "div" | "p" => hints.align_blocks(),
        "pre" => {
            if element.attribute("wrap").is_some() {
                hints.set(
                    Property::WhiteSpace,
                    Declared::WhiteSpace(WhiteSpace::PreWrap),
                );
            }
        }
        "br" => hints.clear(),
        "hr" => hints.horizontal_rule(),
        "img" | "input" | "iframe" | "embed" | "object" => {
            hints.embedded(page.quirks, page.sized_by);
        }
        "video" => hints.sides(element),
        "table" => {
            // In quirks mode a table takes no colour from what is around it (the Quirks
            // Mode standard).
            if let Some(color) = page.body.text.filter(|_| page.quirks) {
                hints.set(Property::Color, Declared::Color(color));
            }
            hints.table();
            hints.background(base, images);
        }
        "caption" => {
            if hints.is("align", "bottom") {
                let below = Declared::CaptionSide { bottom: true };
                hints.set(Property::CaptionSide, below);
            }
        }
        "colgroup" | "col" => {
            // The standard names only `<col>`, but other browsers take both.
            hints.size("width", Property::Width);
            hints.line_columns(page, node);
        }
        "thead" | "tbody" | "tfoot" | "tr" => {
            hints.size("height", Property::Height);
            hints.align_part();
            hints.line_rows(page, node);
            hints.background(base, images);
        }
        "td" | "th" => {
            for (name, property) in [("width", Property::Width), ("height", Property::Height)] {
                hints.size_unless_zero(name, property);
            }
            hints.align_part();
            hints.keep_on_a_line(page.quirks);
            hints.cell(page, node);
            hints.background(base, images);
        }
        _ => {}
    }
    hints.list
}

struct Hints<'a> {
    element: &'a Element,
    list: Declarations,
}

impl Hints<'_> {
    /// Whether an attribute has this value, in any case.
    fn is(&self, name: &str, value: &str) -> bool {
        let written = self.element.attribute(name);
        written.is_some_and(|written| written.eq_ignore_ascii_case(value))
    }

    fn set(&mut self, property: Property, value: Declared) {
        self.list.push((property, value));
    }

    /// Sets the properties of some sides, from all four.
    fn set_sides(&mut self, of: [Property; 4], sides: &[usize], value: &Declared) {
        let sides = sides.iter().map(|&side| (of[side], value.clone()));
        self.list.extend(sides);
    }

    /// The value of an attribute in small letters.
    fn lower(&self, name: &str) -> Option<String> {
        self.element.attribute(name).map(str::to_ascii_lowercase)
    }

    fn margins(&mut self, sides: &[usize], margin: LengthOrAuto) {
        self.set_sides(values::MARGINS, sides, &Declared::Margin(margin));
    }

    /// The first of two attributes that is there gives the margins of the body.
    fn body_margins(&mut self, names: [&str; 2], sides: &[usize]) {
        let mut written = names
            .into_iter()
            .filter_map(|name| self.element.attribute(name));
        if let Some(margin) = written.next().and_then(non_negative) {
            self.margins(sides, LengthOrAuto::Length(Length::Px(margin)));
        }
    }

    fn font(&mut self) {
        self.color("color", Property::Color);
        if let Some(families) = self.element.attribute("face").and_then(values::families) {
            self.set(Property::FontFamily, families);
        }
        if let Some(size) = self.element.attribute("size").and_then(legacy_font_size) {
            self.set(Property::FontSize, Declared::FontSize(size));
        }
    }

    /// Moves only the text in an element.
    fn align_text(&mut self) {
        if !self.is("align", "middle") {
            self.align([TextAlign::Left, TextAlign::Center, TextAlign::Right]);
        }
    }

    /// Moves the text in an element and also the blocks.
    fn align_blocks(&mut self) {
        self.align([
            TextAlign::BlocksLeft,
            TextAlign::BlocksCenter,
            TextAlign::BlocksRight,
        ]);
    }

    fn align(&mut self, [left, center, right]: [TextAlign; 3]) {
        let align = match self.lower("align").as_deref() {
            Some("left") => left,
            Some("center" | "middle") => center,
            Some("right") => right,
            Some("justify") => TextAlign::Justify,
            _ => return,
        };
        self.set(Property::TextAlign, Declared::TextAlign(align));
    }

    /// Where what is in a cell goes, by the cell, its row or its group.
    fn align_part(&mut self) {
        self.align_blocks();
        if self.is("align", "absmiddle") {
            self.set(Property::TextAlign, Declared::TextAlign(TextAlign::Center));
        }
        let align = match self.lower("valign").as_deref() {
            Some("top") => AlignKeyword::Top,
            Some("middle") => AlignKeyword::Middle,
            Some("bottom") => AlignKeyword::Bottom,
            Some("baseline") => AlignKeyword::Baseline,
            _ => return,
        };
        self.vertical(align);
    }

    fn vertical(&mut self, align: AlignKeyword) {
        let align = Declared::VerticalAlign(VerticalAlignValue::Keyword(align));
        self.set(Property::VerticalAlign, align);
    }

    /// `nowrap`, which in quirks mode a width in pixels wins over.
    fn keep_on_a_line(&mut self, quirks: bool) {
        if self.element.attribute("nowrap").is_none() {
            return;
        }
        let width = self.element.attribute("width").and_then(dimension);
        let sized = matches!(width, Some(Length::Px(width)) if width != 0.0);
        let wrap = if quirks && sized {
            WhiteSpace::Normal
        } else {
            WhiteSpace::NoWrap
        };
        self.set(Property::WhiteSpace, Declared::WhiteSpace(wrap));
    }

    fn clear(&mut self) {
        let (left, right) = match self.lower("clear").as_deref() {
            Some("left") => (true, false),
            Some("right") => (false, true),
            Some("all" | "both") => (true, true),
            _ => return,
        };
        self.set(Property::Clear, Declared::Clear(Clear { left, right }));
    }

    fn float(&mut self, float: Float) {
        self.set(Property::Float, Declared::Float(float));
    }

    /// `<hr>`.
    fn horizontal_rule(&mut self) {
        let zero = LengthOrAuto::Length(Length::Px(0.0));
        let margins = match self.lower("align").as_deref() {
            Some("left") => Some([zero, LengthOrAuto::Auto]),
            Some("right") => Some([LengthOrAuto::Auto, zero]),
            Some("center") => Some([const { LengthOrAuto::Auto }; 2]),
            _ => None,
        };
        if let Some([left, right]) = margins {
            self.margins(&[LEFT], left);
            self.margins(&[RIGHT], right);
        }
        self.size("width", Property::Width);
        self.color("color", Property::Color);
        let plain = ["color", "noshade"]
            .iter()
            .any(|name| self.element.attribute(name).is_some());
        if plain {
            let solid = Declared::BorderStyle(BorderStyle::Solid);
            self.set_sides(values::BORDER_STYLES, &ALL, &solid);
        }
        let Some(size) = self.element.attribute("size").and_then(non_negative) else {
            return;
        };
        let px = |size: f32| Declared::Length(Length::Px(size));
        if plain {
            // Half of it at each side, but whole pixels above and below, or an odd
            // size would not be the height that comes out.
            let half = size / 2.0;
            self.set_sides(values::BORDER_WIDTHS, &ACROSS, &px(half));
            self.set_sides(values::BORDER_WIDTHS, &[TOP], &px(half.ceil()));
            self.set_sides(values::BORDER_WIDTHS, &[BOTTOM], &px(half.floor()));
        } else if size == 1.0 {
            self.set_sides(values::BORDER_WIDTHS, &[BOTTOM], &px(0.0));
        } else if size > 1.0 {
            let height = SizeValue::Length(Length::Px(size - 2.0));
            self.set(Property::Height, Declared::Size(height));
        }
    }

    /// The `width` and `height` that `sized_by` says.
    fn sides(&mut self, sized_by: &Element) {
        for (name, property) in [("width", Property::Width), ("height", Property::Height)] {
            if let Some(length) = sized_by.attribute(name).and_then(dimension) {
                self.set(property, Declared::Size(SizeValue::Length(length)));
            }
        }
    }

    /// A picture, an embedded page, or what stands for one.
    fn embedded(&mut self, quirks: bool, sized_by: &Element) {
        let name = self.element.name.as_str();
        if name == "input" && !super::is_picture(self.element) {
            return;
        }
        self.sides(sized_by);
        let align = self.lower("align");
        match align.as_deref() {
            Some("left") => self.float(Float::Left),
            Some("right") => self.float(Float::Right),
            Some("top") => self.vertical(AlignKeyword::Top),
            Some("texttop") => self.vertical(AlignKeyword::TextTop),
            Some("baseline") => self.vertical(AlignKeyword::Baseline),
            // `absbottom` is not in the standard, but in other browsers.
            Some("bottom" | "absbottom") => self.vertical(AlignKeyword::Bottom),
            Some("absmiddle" | "abscenter") => self.vertical(AlignKeyword::Middle),
            Some("middle" | "center") => self.vertical(AlignKeyword::MiddleOnBaseline),
            _ => {}
        }
        if quirks && name == "img" {
            let away = LengthOrAuto::Length(Length::Px(3.0));
            match align.as_deref() {
                Some("left") => self.margins(&[RIGHT], away),
                Some("right") => self.margins(&[LEFT], away),
                _ => {}
            }
        }
        if name == "iframe" {
            let border = self.element.attribute("frameborder").map(integer);
            if matches!(border, Some(None | Some(0))) {
                let none = Declared::Length(Length::Px(0.0));
                self.set_sides(values::BORDER_WIDTHS, &ALL, &none);
            }
            return;
        }
        for (name, sides) in [("hspace", ACROSS), ("vspace", DOWN)] {
            if let Some(space) = self.element.attribute(name).and_then(dimension) {
                self.margins(&sides, LengthOrAuto::Length(space));
            }
        }
        let border = self.element.attribute("border").and_then(non_negative);
        if let Some(border) = border.filter(|border| *border > 0.0 && name != "embed") {
            let width = Declared::Length(Length::Px(border));
            self.set_sides(values::BORDER_WIDTHS, &ALL, &width);
            let solid = Declared::BorderStyle(BorderStyle::Solid);
            self.set_sides(values::BORDER_STYLES, &ALL, &solid);
        }
    }

    fn size(&mut self, name: &str, property: Property) {
        self.size_if(name, property, |_| true);
    }

    fn size_unless_zero(&mut self, name: &str, property: Property) {
        self.size_if(name, property, |length| !is_zero(length));
    }

    fn size_if(&mut self, name: &str, property: Property, counts: fn(&Length) -> bool) {
        let length = self.element.attribute(name).and_then(dimension);
        if let Some(length) = length.filter(counts) {
            self.set(property, Declared::Size(SizeValue::Length(length)));
        }
    }

    fn color(&mut self, name: &str, property: Property) {
        if let Some(color) = self.element.attribute(name).and_then(legacy_color) {
            self.set(property, Declared::Color(color));
        }
    }

    fn background(&mut self, base: &Base, images: &mut Images) {
        self.color("bgcolor", Property::BackgroundColor);
        let picture = self.element.attribute("background");
        if let Some(picture) = picture.filter(|picture| !picture.is_empty()) {
            let image = images.written(base, picture);
            let image = Declared::BackgroundImage(Some(image));
            self.set(Property::BackgroundImage, image);
        }
    }

    /// Lines of one pixel, or of the width there is, at these sides and none at the
    /// others.
    fn only_lines(&mut self, style: BorderStyle, sides: &[usize]) {
        let none = Declared::BorderStyle(BorderStyle::None);
        let line = Declared::Length(Length::Px(1.0));
        self.set_sides(values::BORDER_WIDTHS, &ALL, &line);
        self.set_sides(values::BORDER_STYLES, &ALL, &none);
        self.set_sides(values::BORDER_STYLES, sides, &Declared::BorderStyle(style));
        self.black_lines();
    }

    fn black_lines(&mut self) {
        if let Some(black) = color::named("black") {
            self.set_sides(values::BORDER_COLORS, &ALL, &Declared::Color(black));
        }
    }

    fn table(&mut self) {
        match self.lower("align").as_deref() {
            Some("left") => self.float(Float::Left),
            Some("right") => self.float(Float::Right),
            Some("center") => self.margins(&ACROSS, LengthOrAuto::Auto),
            _ => {}
        }
        self.size_unless_zero("width", Property::Width);
        self.size("height", Property::Height);
        if let Some(between) = self.element.attribute("cellspacing").and_then(non_negative) {
            let between = Declared::BorderSpacing([Length::Px(between), Length::Px(between)]);
            self.set(Property::BorderSpacing, between);
        }
        let rules = rules(self.element);
        if rules.is_some() {
            let hidden = Declared::BorderStyle(BorderStyle::Hidden);
            self.set_sides(values::BORDER_STYLES, &ALL, &hidden);
            self.set(Property::BorderCollapse, Declared::BorderCollapse(true));
        }
        if let Some(width) = border(self.element) {
            let width = Declared::Length(Length::Px(width));
            self.set_sides(values::BORDER_WIDTHS, &ALL, &width);
        }
        let outset = Declared::BorderStyle(BorderStyle::Outset);
        if has_border(self.element) {
            self.set_sides(values::BORDER_STYLES, &ALL, &outset);
        }
        let frame = frame(self.element);
        if let Some(sides) = frame {
            let hidden = Declared::BorderStyle(BorderStyle::Hidden);
            self.set_sides(values::BORDER_STYLES, &ALL, &hidden);
            self.set_sides(values::BORDER_STYLES, sides, &outset);
        }
        if rules.is_some() || frame.is_some() {
            self.black_lines();
        }
        if let Some(color) = self.element.attribute("bordercolor").and_then(legacy_color) {
            self.set_sides(values::BORDER_COLORS, &ALL, &Declared::Color(color));
        }
    }

    /// What the table around it says about a cell.
    fn cell(&mut self, page: &mut Surroundings<'_>, cell: NodeId) {
        let row = parent(page.document, cell, &["tr"]);
        let Some(table) = row.and_then(|(row, _)| page.table_of(row)) else {
            return;
        };
        if let Some(padding) = table.padding {
            let padding = Declared::Length(Length::Px(padding));
            self.set_sides(values::PADDINGS, &ALL, &padding);
        }
        if table.border {
            let line = Declared::Length(Length::Px(1.0));
            self.set_sides(values::BORDER_WIDTHS, &ALL, &line);
            let inset = Declared::BorderStyle(BorderStyle::Inset);
            self.set_sides(values::BORDER_STYLES, &ALL, &inset);
        }
        match table.rules {
            None => {}
            Some(Rules::None | Rules::Groups | Rules::Rows) => {
                self.only_lines(BorderStyle::None, &[])
            }
            Some(Rules::Columns) => self.only_lines(BorderStyle::Solid, &ACROSS),
            Some(Rules::All) => self.only_lines(BorderStyle::Solid, &ALL),
        }
    }

    /// Lines beside a group of columns.
    fn line_columns(&mut self, page: &mut Surroundings<'_>, node: NodeId) {
        let rules = page.table_around(node).and_then(|table| table.rules);
        if rules == Some(Rules::Groups) && self.element.name == "colgroup" {
            self.add_lines(&ACROSS);
        }
    }

    /// Lines above and below a row or a group of rows.
    fn line_rows(&mut self, page: &mut Surroundings<'_>, node: NodeId) {
        let row = self.element.name == "tr";
        let table = if row {
            page.table_of(node)
        } else {
            page.table_around(node)
        };
        match table.and_then(|table| table.rules) {
            Some(Rules::Rows) if row => self.add_lines(&DOWN),
            Some(Rules::Groups) if !row => self.add_lines(&DOWN),
            _ => {}
        }
    }

    fn add_lines(&mut self, sides: &[usize]) {
        let width = Declared::Length(Length::Px(1.0));
        self.set_sides(values::BORDER_WIDTHS, sides, &width);
        let solid = Declared::BorderStyle(BorderStyle::Solid);
        self.set_sides(values::BORDER_STYLES, sides, &solid);
    }
}

/// The parent of `node`, if it is one of these elements.
fn parent<'a>(
    document: &'a Document,
    node: NodeId,
    names: &[&str],
) -> Option<(NodeId, &'a Element)> {
    let id = document.nodes.get(node)?.parent?;
    let parent = document.element(id)?;
    let fits = parent.namespace == Namespace::Html && names.contains(&parent.name.as_str());
    fits.then_some((id, parent))
}

impl Surroundings<'_> {
    /// Of the table that a row is in, by itself or in a group.
    fn table_of(&mut self, row: NodeId) -> Option<TableParts> {
        let group = parent(self.document, row, &["thead", "tbody", "tfoot"]);
        self.table_around(group.map_or(row, |(group, _)| group))
    }

    /// Of the table whose child `node` is.
    fn table_around(&mut self, node: NodeId) -> Option<TableParts> {
        let (id, table) = parent(self.document, node, &["table"])?;
        let read = || TableParts {
            padding: table.attribute("cellpadding").and_then(non_negative),
            border: has_border(table),
            rules: rules(table),
        };
        Some(*self.tables.entry(id).or_insert_with(read))
    }
}

/// How wide the border of a table is that has the attribute.
fn border(table: &Element) -> Option<f32> {
    let border = table.attribute("border")?;
    Some(non_negative(border).unwrap_or(1.0))
}

fn has_border(table: &Element) -> bool {
    border(table).is_some_and(|width| width != 0.0)
}

fn rules(table: &Element) -> Option<Rules> {
    let rules = table.attribute("rules")?;
    let known = [
        ("none", Rules::None),
        ("groups", Rules::Groups),
        ("rows", Rules::Rows),
        ("cols", Rules::Columns),
        ("all", Rules::All),
    ];
    let mut known = known.into_iter();
    known.find_map(|(name, known)| rules.eq_ignore_ascii_case(name).then_some(known))
}

/// The sides at which the `frame` attribute draws the border of a table.
fn frame(table: &Element) -> Option<&'static [usize]> {
    let sides: &[usize] = match table.attribute("frame")?.to_ascii_lowercase().as_str() {
        "void" => &[],
        "above" => &[TOP],
        "below" => &[BOTTOM],
        "hsides" => &DOWN,
        "lhs" => &[LEFT],
        "rhs" => &[RIGHT],
        "vsides" => &ACROSS,
        "box" | "border" => &ALL,
        _ => return None,
    };
    Some(sides)
}

/// A whole number that is not negative; whatever comes after it does not count.
fn non_negative(text: &str) -> Option<f32> {
    let text = text.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let end = digits.bytes().take_while(u8::is_ascii_digit).count();
    let number = pixels(&digits[..end])?;
    (number == 0.0 || !text.starts_with('-')).then_some(number)
}

/// A number, or the largest there is in its place.
fn pixels(number: &str) -> Option<f32> {
    let number: f64 = number.parse().ok()?;
    values::finite(number.min(values::LARGEST))
}

fn is_zero(length: &Length) -> bool {
    matches!(length, Length::Px(0.0) | Length::Percent(0.0))
}

/// A number of pixels, or a percentage, by the HTML standard's rules for such
/// attributes: whatever comes after it does not count.
pub fn dimension(text: &str) -> Option<Length> {
    let text = text.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let whole = digits(text);
    if whole == 0 {
        return None;
    }
    let fraction = text[whole..]
        .strip_prefix('.')
        .map_or(0, |rest| 1 + digits(rest));
    let (number, rest) = text.split_at(whole + fraction);
    let number = pixels(number)?;
    Some(if rest.starts_with('%') {
        Length::Percent(number)
    } else {
        Length::Px(number)
    })
}

/// The size of a `<font>`, from 1 to 7, or how much larger or smaller than 3 it is.
fn legacy_font_size(text: &str) -> Option<FontSize> {
    let text = text.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let end = digits.bytes().take_while(u8::is_ascii_digit).count();
    let digits = digits.get(..end).filter(|digits| !digits.is_empty())?;
    // One too large to read is larger than any size.
    let number: i64 = digits.parse().map_or(7, |number: u32| number.into());
    let size = match text.as_bytes().first() {
        Some(b'+') => 3 + number,
        Some(b'-') => 3 - number,
        _ => number,
    };
    let word = match size {
        ..=1 => "x-small",
        2 => "small",
        3 => "medium",
        4 => "large",
        5 => "x-large",
        6 => "xx-large",
        7.. => "xxx-large",
    };
    values::font_size_keyword(word)
}

/// No more letters of a colour count.
const LONGEST_COLOR: usize = 128;

/// A colour by the HTML standard's rules for old attributes, which make one out of
/// almost anything.
fn legacy_color(text: &str) -> Option<Color> {
    if text.is_empty() {
        return None;
    }
    let text = text.trim_matches(|c: char| c.is_ascii_whitespace());
    if text.eq_ignore_ascii_case("transparent") {
        return None;
    }
    if let Some(named) = color::named(text) {
        return Some(named);
    }
    let digit = |c: char| c.to_digit(16).and_then(|digit| u8::try_from(digit).ok());
    if let Some(short) = text.strip_prefix('#')
        && let [Some(r), Some(g), Some(b)] = *short.chars().take(4).map(digit).collect::<Vec<_>>()
    {
        return Some(Color::opaque(r * 17, g * 17, b * 17));
    }
    // A letter past the first 65,536 counts as two.
    let letters = text.chars().flat_map(|c| {
        let twice = usize::from(c > '\u{FFFF}');
        std::iter::repeat_n(c, 1 + twice)
    });
    let mut letters = letters.take(LONGEST_COLOR).peekable();
    letters.next_if_eq(&'#');
    // What is no digit is a zero.
    let mut digits: Vec<u8> = letters.map(|c| digit(c).unwrap_or(0)).collect();
    while digits.is_empty() || !digits.len().is_multiple_of(3) {
        digits.push(0);
    }
    let length = digits.len() / 3;
    let parts = [0, 1, 2].map(|part| &digits[part * length..(part + 1) * length]);
    // The last eight digits of each part, without the zeros that all of them start with,
    // and of those the first two.
    let mut from = length.saturating_sub(8);
    while length - from > 2 && parts.iter().all(|part| part[from] == 0) {
        from += 1;
    }
    let [r, g, b] = parts.map(|part| {
        let digits = part[from..].iter().take(2);
        digits.fold(0, |value, digit| value * 16 + digit)
    });
    Some(Color::opaque(r, g, b))
}

#[cfg(test)]
mod tests {
    use crate::font::Family;
    use crate::style::tests::{style_of, styled};
    use crate::style::{
        AlignKeyword, BOTTOM, BorderStyle, Clear, Color, ComputedStyle, Float, LEFT, RIGHT, Size,
        TOP, TextAlign, VerticalAlign, WhiteSpace,
    };

    /// The style of the element `x` on a page without anything ignored.
    fn x(page: &str) -> ComputedStyle {
        let (document, styles, ignored) = styled(&format!("<!DOCTYPE html>{page}"));
        assert!(ignored.is_empty(), "{:?} in {page}", ignored.list());
        style_of(&document, &styles, "x").clone()
    }

    /// The same in quirks mode.
    fn quirky(page: &str) -> ComputedStyle {
        let (document, styles, _) = styled(page);
        style_of(&document, &styles, "x").clone()
    }

    fn rgb(value: u32) -> Color {
        let [_, r, g, b] = value.to_be_bytes();
        Color { r, g, b, a: 255 }
    }

    #[test]
    fn colours_are_read_by_the_rules_for_old_ones() {
        for (written, expected) in [
            ("red", Some(0xFF0000)),
            (" ReD\n", Some(0xFF0000)),
            ("#abc", Some(0xAABBCC)),
            ("abc", Some(0x0A0B0C)),
            ("#ff6600", Some(0xFF6600)),
            ("ff6600", Some(0xFF6600)),
            ("chucknorris", Some(0xC00000)),
            ("#12", Some(0x010200)),
            ("#ff00ff80", Some(0xFF0F80)),
            ("rgb(255, 0, 0)", Some(0x005500)),
            ("0000000ff000000000000000000", Some(0xFF0000)),
            (" ", Some(0x000000)),
            ("#", Some(0x000000)),
            ("\u{1F600}1", Some(0x000001)),
            ("", None),
            ("transparent", None),
            (" Transparent ", None),
        ] {
            let got = x(&format!("<table id=x bgcolor='{written}'>")).background;
            assert_eq!(got, expected.map_or(Color::TRANSPARENT, rgb), "{written:?}");
        }
        let long = format!("{}ff", "0".repeat(200));
        assert_eq!(
            x(&format!("<table id=x bgcolor={long}>")).background,
            rgb(0)
        );
    }

    #[test]
    fn sizes_are_pixels_or_percentages_whatever_follows_them() {
        for (written, expected) in [
            ("100", Size::Px(100.0)),
            (" 100px", Size::Px(100.0)),
            ("12.5", Size::Px(12.5)),
            ("50%", Size::Percent(50.0)),
            ("50.5 %", Size::Px(50.5)),
            ("7.%", Size::Percent(7.0)),
            ("0", Size::Px(0.0)),
            ("-5", Size::Auto),
            ("+5", Size::Auto),
            (".5", Size::Auto),
            ("*", Size::Auto),
            ("", Size::Auto),
        ] {
            let col = format!("<table><col id=x width='{written}'></table>");
            assert_eq!(x(&col).width, expected, "{written:?}");
            // A width of nothing is no width for a table and its cells.
            let expected = match expected {
                Size::Px(0.0) => Size::Auto,
                other => other,
            };
            assert_eq!(
                x(&format!("<table id=x width='{written}'>")).width,
                expected
            );
            let cell = format!("<table><td id=x width='{written}' height='{written}'>");
            assert_eq!(
                [x(&cell).width, x(&cell).height],
                [expected.clone(), expected]
            );
        }
        assert_eq!(x("<table id=x height=0>").height, Size::Px(0.0));
        for part in ["<tbody id=x height=30>", "<tr id=x height=30>"] {
            assert_eq!(x(&format!("<table>{part}")).height, Size::Px(30.0));
        }
        assert_eq!(x("<table><colgroup id=x width=9>").width, Size::Px(9.0));
        // Only what the standard names has them.
        assert_eq!(x("<div id=x width=9 height=9>").width, Size::Auto);
        assert_eq!(x("<table><tr id=x width=9>").width, Size::Auto);
    }

    #[test]
    fn a_table_spaces_and_pads_its_own_cells() {
        let table = x("<table id=x cellspacing=7 cellpadding=5>");
        assert_eq!(
            (table.table.spacing, table.padding[TOP].clone()),
            ([7.0; 2], Size::Px(0.0))
        );
        for wrong in ["x", "-3", ""] {
            let page = format!("<table id=x cellspacing='{wrong}'>");
            assert_eq!(x(&page).table.spacing, [2.0; 2]);
        }
        let cell = |table: &str, cell: &str| x(&format!("<table {table}><tr>{cell}")).padding;
        assert_eq!(
            cell("cellpadding=5", "<td id=x>"),
            [const { Size::Px(5.0) }; 4]
        );
        assert_eq!(
            cell("cellpadding=0", "<th id=x>"),
            [const { Size::Px(0.0) }; 4]
        );
        assert_eq!(
            cell("cellpadding=5%", "<td id=x>"),
            [const { Size::Px(5.0) }; 4]
        );
        assert_eq!(
            cell("cellpadding=x", "<td id=x>"),
            [const { Size::Px(1.0) }; 4]
        );
        let nested = "<td><table><tr><td id=x>";
        assert_eq!(cell("cellpadding=5", nested), [const { Size::Px(1.0) }; 4]);
    }

    #[test]
    fn a_table_with_a_border_draws_one_around_its_cells_too() {
        let lines = |style: &ComputedStyle| (style.border[LEFT].width, style.border[LEFT].style);
        for (border, width) in [("border", 1.0), ("border=3", 3.0), ("border=no", 1.0)] {
            let table = x(&format!("<table id=x {border}>"));
            assert_eq!(lines(&table), (width, BorderStyle::Outset), "{border}");
            let cell = x(&format!("<table {border}><thead><tr><th id=x>"));
            assert_eq!(lines(&cell), (1.0, BorderStyle::Inset), "{border}");
        }
        assert_eq!(lines(&x("<table id=x border=0>")).0, 0.0);
        assert_eq!(lines(&x("<table border=0><td id=x>")).0, 0.0);
        // In the colour of the text, unless the table names one for itself.
        let table = x("<table id=x border style='color: green'>");
        assert_eq!(table.border[TOP].color, rgb(0x008000));
        let table = x("<table id=x border bordercolor=red>");
        assert_eq!(table.border[TOP].color, rgb(0xFF0000));
        let cell = x("<table border bordercolor=red><td id=x>");
        assert_eq!(cell.border[TOP].color, Color::BLACK);
    }

    #[test]
    fn rules_and_frame_choose_the_lines_of_a_table() {
        use BorderStyle::{Hidden, Inset, None as No, Outset, Solid};
        let styles = |page: &str| x(page).border.map(|side| side.style);
        for (table, sides) in [
            ("rules=all", [Hidden; 4]),
            ("rules=ALL border", [Outset; 4]),
            ("rules=all border=0", [Hidden; 4]),
            ("rules=some", [No; 4]),
            ("frame=void border", [Hidden; 4]),
            ("frame=above", [Outset, Hidden, Hidden, Hidden]),
            ("frame=below", [Hidden, Hidden, Outset, Hidden]),
            ("frame=hsides", [Outset, Hidden, Outset, Hidden]),
            ("frame=lhs", [Hidden, Hidden, Hidden, Outset]),
            ("frame=rhs", [Hidden, Outset, Hidden, Hidden]),
            ("frame=vsides rules=all", [Hidden, Outset, Hidden, Outset]),
            ("frame=box", [Outset; 4]),
            ("frame=border", [Outset; 4]),
        ] {
            assert_eq!(styles(&format!("<table id=x {table}>")), sides, "{table}");
        }
        assert!(x("<table id=x rules=none>").table.collapses);
        assert!(!x("<table id=x frame=box>").table.collapses);
        for (table, sides) in [
            ("border", [Inset; 4]),
            ("rules=none border", [No; 4]),
            ("rules=groups border", [No; 4]),
            ("rules=rows", [No; 4]),
            ("rules=cols", [No, Solid, No, Solid]),
            ("rules=all border", [Solid; 4]),
            ("frame=box", [No; 4]),
        ] {
            let page = format!("<table {table}><tr><td id=x>");
            assert_eq!(styles(&page), sides, "{table}");
        }
        let (across, down) = ([Solid, No, Solid, No], [No, Solid, No, Solid]);
        assert_eq!(styles("<table rules=rows><tr id=x>"), across);
        assert_eq!(styles("<table rules=groups><tfoot id=x>"), across);
        assert_eq!(styles("<table rules=groups><colgroup id=x>"), down);
        assert_eq!(styles("<table rules=groups><tr id=x>"), [No; 4]);
        assert_eq!(styles("<table rules=rows><tfoot id=x>"), [No; 4]);
        // Such lines are black whatever the text is.
        let cell = x("<table rules=all style='color: red'><td id=x>");
        assert_eq!(
            (cell.border[TOP].width, cell.border[TOP].color),
            (1.0, Color::BLACK)
        );
    }

    #[test]
    fn align_moves_text_and_some_of_it_blocks_too() {
        use TextAlign::{BlocksCenter, BlocksLeft, BlocksRight, Center, Justify, Left, Right};
        let of = |page: &str| x(page).text_align;
        for (value, blocks) in [
            ("left", BlocksLeft),
            ("RIGHT", BlocksRight),
            ("center", BlocksCenter),
            ("middle", BlocksCenter),
            ("justify", Justify),
            ("char", TextAlign::Start),
        ] {
            assert_eq!(of(&format!("<div id=x align={value}>")), blocks);
            assert_eq!(of(&format!("<p id=x align={value}>")), blocks);
            for part in ["tbody", "tr", "td"] {
                assert_eq!(of(&format!("<table><{part} id=x align={value}>")), blocks);
            }
        }
        assert_eq!(of("<table><td id=x align=absmiddle>"), Center);
        for (value, text) in [
            ("left", Left),
            ("right", Right),
            ("Center", Center),
            ("justify", Justify),
            ("middle", TextAlign::Start),
        ] {
            assert_eq!(of(&format!("<h3 id=x align={value}>")), text);
        }
        assert_eq!(of("<center id=x>"), BlocksCenter);
        assert_eq!(of("<table><caption id=x>"), BlocksCenter);
        // What is in it takes it over, but a table begins anew.
        assert_eq!(of("<center><p><b id=x>"), BlocksCenter);
        assert_eq!(of("<center><table id=x>"), TextAlign::Start);
        assert_eq!(of("<center><table><th id=x>"), Center);
        assert_eq!(of("<div style='text-align: right'><table id=x>"), Right);
        assert_eq!(of("<table><tr align=right><th id=x>"), BlocksRight);
        assert_eq!(of("<table><th id=x align=left>"), BlocksLeft);
    }

    #[test]
    fn cells_align_what_is_in_them_and_may_keep_it_on_one_line() {
        for (value, keyword) in [
            ("top", AlignKeyword::Top),
            ("MIDDLE", AlignKeyword::Middle),
            ("bottom", AlignKeyword::Bottom),
            ("baseline", AlignKeyword::Baseline),
            ("center", AlignKeyword::Middle),
        ] {
            for page in [
                "<td id=x valign=V>",
                "<tr valign=V><td id=x>",
                "<tfoot valign=V><td id=x>",
            ] {
                let page = format!("<table>{}", page.replace('V', value));
                let align = VerticalAlign::Keyword(keyword);
                assert_eq!(x(&page).vertical_align, align, "{page}");
            }
        }
        let cell = "<table><td id=x nowrap width=50>";
        assert_eq!(x("<table><th id=x nowrap>").white_space, WhiteSpace::NoWrap);
        assert_eq!(x(cell).white_space, WhiteSpace::NoWrap);
        // In quirks mode a width in pixels wins.
        assert_eq!(quirky(cell).white_space, WhiteSpace::Normal);
        for width in ["", "width=0", "width=50%", "width=x"] {
            let cell = format!("<table><td id=x nowrap {width}>");
            assert_eq!(quirky(&cell).white_space, WhiteSpace::NoWrap);
        }
        assert_eq!(x("<nobr id=x>").white_space, WhiteSpace::NoWrap);
        assert_eq!(x("<nobr><wbr id=x>").white_space, WhiteSpace::Normal);
        assert_eq!(x("<pre id=x wrap>").white_space, WhiteSpace::PreWrap);
    }

    #[test]
    fn tables_and_captions_go_to_a_side() {
        assert_eq!(x("<table id=x align=left>").float, Float::Left);
        assert_eq!(x("<table id=x align=Right>").float, Float::Right);
        let centred = x("<table id=x align=center>");
        assert_eq!(
            [centred.margin[LEFT].clone(), centred.margin[RIGHT].clone()],
            [const { Size::Auto }; 2]
        );
        assert_eq!(centred.text_align, TextAlign::Start);
        assert!(x("<table><caption id=x align=bottom>").table.caption_below);
        assert!(!x("<table><caption id=x align=top>").table.caption_below);
    }

    #[test]
    fn fonts_have_a_size_a_face_and_a_colour() {
        for (size, expected) in [
            ("1", 12.0),
            ("2", 16.0 * 8.0 / 9.0),
            ("3", 16.0),
            ("4", 19.2),
            ("5", 24.0),
            ("6", 32.0),
            ("7", 48.0),
            ("12", 48.0),
            ("99999999999", 48.0),
            ("0", 12.0),
            ("+1", 19.2),
            ("-1", 16.0 * 8.0 / 9.0),
            ("-9", 12.0),
            (" +2x", 24.0),
            ("x", 20.0),
            ("+", 20.0),
            ("+-1", 20.0),
            ("", 20.0),
        ] {
            let page = format!("<p style='font-size: 20px'><font id=x size='{size}'>");
            assert!((x(&page).font_size - expected).abs() < 0.01, "{size:?}");
        }
        let family = |face: &str| x(&format!("<font id=x face=\"{face}\">")).family;
        assert_eq!(family("Nothing here, Arial"), Family::Sans);
        assert_eq!(family("'Courier New', serif"), Family::Mono);
        assert_eq!(family("monospace; color: red"), Family::Serif);
        assert_eq!(x("<font id=x color=ff6600>").color, rgb(0xFF6600));
    }

    #[test]
    fn a_body_has_margins_and_colours() {
        let px = |sides: [f32; 4]| sides.map(Size::Px);
        for (attributes, margin) in [
            ("marginwidth=3 marginheight=4", [4.0, 3.0, 4.0, 3.0]),
            ("leftmargin=0 topmargin=5", [5.0, 0.0, 5.0, 0.0]),
            ("topmargin=5 marginheight=6", [6.0, 8.0, 6.0, 8.0]),
            // The first that is there counts, even when it says nothing.
            ("marginwidth=x leftmargin=3", [8.0; 4]),
            ("rightmargin=3 bottommargin=4", [8.0; 4]),
        ] {
            let page = format!("<body id=x {attributes}>");
            assert_eq!(x(&page).margin, px(margin), "{attributes}");
        }
        let body = x("<body id=x bgcolor=red text=lime background=x.png>");
        assert_eq!(
            (body.background, body.color),
            (rgb(0xFF0000), rgb(0x00FF00))
        );
        assert!(body.background_image.image.is_some());
        assert!(
            x("<body id=x background=''>")
                .background_image
                .image
                .is_none()
        );
        let link = |page: &str| x(page).color;
        assert_eq!(
            link("<body link=green vlink=red><a href=y id=x>"),
            rgb(0x008000)
        );
        assert_eq!(link("<body link=green><a id=x>"), Color::BLACK);
        assert_eq!(link("<body link=''><a href=y id=x>"), rgb(0x0000EE));
        assert_eq!(
            link("<body link=green><font color=red><a href=y id=x>"),
            rgb(0x008000)
        );
        let page = "<style>a { color: red }</style><body link=green><a href=y id=x>";
        assert_eq!(link(page), rgb(0xFF0000));
    }

    /// Read again for every cell, this attribute took minutes.
    #[test]
    fn a_long_attribute_on_a_table_with_many_cells_is_read_once() {
        let padding = "0".repeat(1_000_000);
        let cells = "<td>".repeat(5_000);
        let start = std::time::Instant::now();
        let cell = x(&format!(
            "<table cellpadding={padding}7><tr>{cells}<td id=x></table>"
        ));
        assert_eq!(cell.padding[TOP], Size::Px(7.0));
        let took = start.elapsed();
        assert!(took.as_secs() < 10, "{took:?}");
    }

    #[test]
    fn numbers_past_the_largest_count_as_the_largest() {
        let table = x("<table id=x width=99999999 cellspacing=99999999999999999999>");
        assert_eq!(table.width, Size::Px(1.0e7));
        assert_eq!(table.table.spacing, [1.0e7; 2]);
        let table = x("<table id=x width=99999999% border=-3>");
        assert_eq!(table.width, Size::Percent(1.0e7));
        assert_eq!(table.border[TOP].width, 1.0);
    }

    #[test]
    fn rules_across_the_page_have_a_size_and_a_side() {
        let box_of = |attributes: &str| {
            let hr = x(&format!("<hr id=x {attributes}>"));
            let borders = [TOP, BOTTOM, LEFT].map(|side| hr.border[side].width);
            (hr.height, borders, hr.border[TOP].style)
        };
        let (auto, inset, solid) = (Size::Auto, BorderStyle::Inset, BorderStyle::Solid);
        assert_eq!(box_of(""), (auto.clone(), [1.0; 3], inset));
        assert_eq!(box_of("size=1"), (auto.clone(), [1.0, 0.0, 1.0], inset));
        assert_eq!(box_of("size=2"), (Size::Px(0.0), [1.0; 3], inset));
        assert_eq!(box_of("size=10"), (Size::Px(8.0), [1.0; 3], inset));
        assert_eq!(box_of("size=0"), (auto.clone(), [1.0; 3], inset));
        assert_eq!(box_of("noshade"), (auto.clone(), [1.0; 3], solid));
        assert_eq!(box_of("size=10 color=red"), (auto.clone(), [5.0; 3], solid));
        // As high as it says, like in Edge.
        assert_eq!(box_of("size=5 noshade").1[..2], [3.0, 2.0]);
        assert_eq!(box_of("size=1 noshade").1[..2], [1.0, 0.0]);
        assert_eq!(x("<hr id=x color=red>").border[TOP].color, rgb(0xFF0000));
        let hr = x("<hr id=x align=right width=50%>");
        assert_eq!(hr.width, Size::Percent(50.0));
        assert_eq!(
            [hr.margin[LEFT].clone(), hr.margin[RIGHT].clone()],
            [Size::Auto, Size::Px(0.0)]
        );
        let hr = x("<hr id=x align=left>");
        assert_eq!(
            [hr.margin[LEFT].clone(), hr.margin[RIGHT].clone()],
            [Size::Px(0.0), Size::Auto]
        );
    }

    #[test]
    fn pictures_and_embedded_pages_stand_where_they_should() {
        let side = |page: &str| x(page).vertical_align;
        for (value, keyword) in [
            ("top", AlignKeyword::Top),
            ("texttop", AlignKeyword::TextTop),
            ("absmiddle", AlignKeyword::Middle),
            ("abscenter", AlignKeyword::Middle),
            ("middle", AlignKeyword::MiddleOnBaseline),
            ("center", AlignKeyword::MiddleOnBaseline),
            ("bottom", AlignKeyword::Bottom),
            ("baseline", AlignKeyword::Baseline),
        ] {
            for element in ["img", "input type=image", "iframe", "embed", "object"] {
                let page = format!("<{element} id=x align={value}>");
                assert_eq!(side(&page), VerticalAlign::Keyword(keyword), "{page}");
            }
        }
        assert_eq!(x("<img id=x align=left>").float, Float::Left);
        assert_eq!(x("<object id=x align=right>").float, Float::Right);
        assert_eq!(x("<input id=x align=right>").float, Float::None);
        let img = x("<img id=x hspace=5 vspace=10% border=2>");
        assert_eq!(
            [img.margin[LEFT].clone(), img.margin[RIGHT].clone()],
            [const { Size::Px(5.0) }; 2]
        );
        assert_eq!(
            [img.margin[TOP].clone(), img.margin[BOTTOM].clone()],
            [const { Size::Percent(10.0) }; 2]
        );
        assert_eq!(
            (img.border[LEFT].width, img.border[LEFT].style),
            (2.0, BorderStyle::Solid)
        );
        assert_eq!(x("<img id=x border=0>").border[LEFT].width, 0.0);
        assert_eq!(x("<iframe id=x hspace=5>").margin[LEFT], Size::Px(0.0));
        for (value, width) in [("0", 0.0), ("no", 0.0), ("", 0.0), ("1", 2.0)] {
            let page = format!("<iframe id=x frameborder='{value}'>");
            assert_eq!(x(&page).border[LEFT].width, width, "{value:?}");
        }
        // Old browsers kept text away from such pictures.
        let quirky = |attributes: &str| {
            let img = quirky(&format!("<img id=x {attributes}>"));
            [img.margin[LEFT].clone(), img.margin[RIGHT].clone()]
        };
        assert_eq!(quirky("align=left"), [Size::Px(0.0), Size::Px(3.0)]);
        assert_eq!(quirky("align=right"), [Size::Px(3.0), Size::Px(0.0)]);
        assert_eq!(quirky("align=left hspace=1"), [const { Size::Px(1.0) }; 2]);
        assert_eq!(x("<img id=x align=left>").margin[RIGHT], Size::Px(0.0));
    }

    #[test]
    fn a_line_break_may_clear_floats() {
        let (left, right) = (
            Clear {
                left: true,
                right: false,
            },
            Clear {
                left: false,
                right: true,
            },
        );
        for (value, clear) in [
            ("left", left),
            ("RIGHT", right),
            ("all", Clear::BOTH),
            ("both", Clear::BOTH),
            ("none", Clear::default()),
        ] {
            assert_eq!(x(&format!("<br id=x clear={value}>")).clear, clear);
        }
    }

    #[test]
    fn style_sheets_win_over_attributes() {
        // Even a rule that is as weak as can be.
        for quirks in [false, true] {
            let style = |page: &str| if quirks { quirky(page) } else { x(page) };
            let sheet = "<style>* { background: none; text-align: right; padding: 0;\
                         border: 0; width: auto; color: green; white-space: pre }</style>";
            let cell = style(&format!(
                "{sheet}<table border=3 cellpadding=5><td id=x bgcolor=red align=center \
                 width=50 nowrap>"
            ));
            assert_eq!(cell.background, Color::TRANSPARENT);
            assert_eq!(
                (cell.text_align, cell.white_space),
                (TextAlign::Right, WhiteSpace::Pre)
            );
            assert_eq!(
                (cell.padding[TOP].clone(), cell.border[TOP].width),
                (Size::Px(0.0), 0.0)
            );
            assert_eq!(cell.width, Size::Auto);
            let font = style(&format!("{sheet}<font id=x color=red>"));
            assert_eq!(font.color, rgb(0x008000));
            let page = "<table id=x border=3 style='border: 1px solid; width: 9px' width=50>";
            let table = style(page);
            assert_eq!((table.border[TOP].width, table.width), (1.0, Size::Px(9.0)));
            // The browser's own rules do not, those of quirks mode included.
            let page = "<font size=5><table align=center><td id=x align=right><font size=1>";
            assert_eq!(style(page).text_align, TextAlign::BlocksRight);
        }
        assert_eq!(quirky("<font size=5><table><td id=x>").font_size, 16.0);
        assert_eq!(
            quirky("<table><tr align=right><td id=x>").text_align,
            TextAlign::BlocksRight
        );
    }

    #[test]
    fn tables_have_the_colour_of_the_body_in_quirks_mode() {
        let page = "<body text=blue><font color=red><table><td id=x>";
        assert_eq!(x(page).color, rgb(0xFF0000));
        assert_eq!(quirky(page).color, rgb(0x0000FF));
        let page = "<style>table { color: lime }</style><body text=blue><table><td id=x>";
        assert_eq!(quirky(page).color, rgb(0x00FF00));
    }
}
