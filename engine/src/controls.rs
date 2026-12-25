//! Form controls, drawn as plain boxes that do nothing: which elements are one,
//! what they say, and how large they are when the page does not say.
//!
//! Their colours, borders and padding are in the default style sheet, where the
//! page's own styles win over them. The HTML standard leaves the rest open; the
//! sizes are those of Edge with Arial, Times New Roman and Courier New, whose
//! letters are as wide as those of the shipped fonts.

use crate::dom::{Document, Element, Namespace, NodeId};
use crate::font::Family;
use crate::style::ComputedStyle;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// A line of text.
    Field,
    /// The same, with a dot for each letter.
    Password,
    /// A `<button>`, which shows what is in it.
    Button,
    /// An `<input>` that is a button.
    Push,
    Check,
    Radio,
    File,
    /// One that only a script or a hand could make sense of: an empty box.
    Blank,
    /// A list that shows one option until it is opened, which it never is.
    DropDown,
    /// A list that shows several.
    List,
    TextArea,
}

/// How large a box is without a size of its own from the page, and how its
/// contents stand in it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OwnSize {
    /// Of the content box, in CSS pixels. Without one it is as wide as its
    /// contents, also where another block would fill the room there is.
    pub width: Option<f32>,
    /// Without one it is as tall as its contents.
    pub height: Option<OwnHeight>,
    /// Its contents are in the middle when it is taller than they are.
    pub centred: bool,
    pub shrinks: Shrinks,
}

/// How far a flex container shrinks it by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shrinks {
    /// As any other box.
    #[default]
    AsAnyBox,
    /// Not below its own size, also when it cuts what is in it.
    Never,
    /// The same, unless its width is a percentage.
    WithPercentage,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OwnHeight {
    Px(f32),
    /// This many lines of its text.
    Lines(f32),
    /// This many options of a list, as the default style sheet makes them.
    Options(f32),
}

/// What is drawn in a control besides text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Check {
        on: bool,
    },
    Radio {
        on: bool,
    },
    /// Of a list that would open.
    Arrow,
}

/// What a control says.
#[derive(Debug, PartialEq, Eq)]
pub struct Label<'a> {
    pub text: Cow<'a, str>,
    /// It only says what to type.
    pub placeholder: bool,
}

/// How far the option a closed list shows is from its left and right edges,
/// where the arrow is.
pub const OPTION_ROOM: [f32; 2] = [4.0, 16.0];

/// Room that other browsers keep for a scrollbar beside a text area's columns
/// and a list's options.
pub const SCROLLBAR: f32 = 15.0;

/// The side of a box to tick.
const TICK_BOX: f32 = 13.0;

/// How many letters of an option count for how wide a list is. More take memory
/// to measure and never fit in a page area.
const MOST_MEASURED: usize = 5000;

/// An option's padding below its line, and its least height without that, as a
/// part of its font size: as in the default style sheet.
const OPTION_BELOW: f32 = 1.0;
const OPTION_LEAST: f32 = 1.2;

impl OwnHeight {
    /// In CSS pixels, for lines of `line`.
    pub fn resolve(self, line: f32, font_size: f32) -> f32 {
        match self {
            OwnHeight::Px(px) => px,
            OwnHeight::Lines(lines) => lines * line,
            OwnHeight::Options(options) => {
                options * (line.max(OPTION_LEAST * font_size) + OPTION_BELOW)
            }
        }
    }
}

impl Control {
    /// The control an element is. A hidden one is none, and neither is a button
    /// that is a picture.
    pub fn of(element: &Element) -> Option<Control> {
        if element.namespace != Namespace::Html {
            return None;
        }
        match element.name.as_str() {
            "input" => {
                let kind = element.attribute("type").unwrap_or_default();
                match kind.to_ascii_lowercase().as_str() {
                    "hidden" | "image" => None,
                    "password" => Some(Control::Password),
                    "submit" | "reset" | "button" => Some(Control::Push),
                    "checkbox" => Some(Control::Check),
                    "radio" => Some(Control::Radio),
                    "file" => Some(Control::File),
                    "range" | "color" => Some(Control::Blank),
                    _ => Some(Control::Field),
                }
            }
            "button" => Some(Control::Button),
            "select" if element.attribute("multiple").is_some() => Some(Control::List),
            "select" if count(element, "size", 1) > 1.0 => Some(Control::List),
            "select" => Some(Control::DropDown),
            "textarea" => Some(Control::TextArea),
            _ => None,
        }
    }

    /// Shows the elements inside it.
    pub fn shows_contents(self) -> bool {
        matches!(self, Control::Button | Control::List | Control::TextArea)
    }

    /// Cuts what it holds, and stands on its bottom edge instead of a line.
    pub fn cuts(self) -> bool {
        matches!(self, Control::List | Control::TextArea)
    }

    pub fn mark(self, element: &Element) -> Option<Mark> {
        let on = element.attribute("checked").is_some();
        match self {
            Control::Check => Some(Mark::Check { on }),
            Control::Radio => Some(Mark::Radio { on }),
            Control::DropDown => Some(Mark::Arrow),
            _ => None,
        }
    }

    /// What the control at `node` says besides what is inside it, if it has
    /// room for words.
    pub fn label<'a>(
        self,
        document: &Document,
        node: NodeId,
        element: &'a Element,
    ) -> Option<Label<'a>> {
        let value = element.attribute("value");
        let typed = one_line(value.unwrap_or_default());
        let hint = element.attribute("placeholder").unwrap_or_default();
        let says = |text: Cow<'a, str>| Label {
            text,
            placeholder: false,
        };
        match self {
            Control::Field | Control::Password if typed.is_empty() => Some(Label {
                text: one_line(hint).into(),
                placeholder: true,
            }),
            Control::Field => Some(says(typed.into())),
            Control::Password => Some(says("\u{2022}".repeat(typed.chars().count()).into())),
            Control::Push => {
                let kind = element.attribute("type").unwrap_or_default();
                let missing = match kind.to_ascii_lowercase().as_str() {
                    "submit" => "Submit",
                    "reset" => "Reset",
                    _ => "",
                };
                Some(says(value.unwrap_or(missing).into()))
            }
            Control::File => Some(says("No file chosen".into())),
            Control::DropDown => {
                let chosen = options(document, node).into_iter().fold(
                    None,
                    |chosen: Option<Choice>, option| match &chosen {
                        Some(_) if !option.selected => chosen,
                        _ if option.selected || !option.disabled => Some(option),
                        _ => chosen,
                    },
                );
                Some(says(
                    chosen.map(|option| option.text).unwrap_or_default().into(),
                ))
            }
            Control::TextArea if document.nodes.children(node).next().is_none() => Some(Label {
                text: hint.into(),
                placeholder: true,
            }),
            Control::TextArea
            | Control::Button
            | Control::Check
            | Control::Radio
            | Control::Blank
            | Control::List => None,
        }
    }

    /// Its size, where `measure` tells how wide a text is in its font.
    pub fn own_size(
        self,
        document: &Document,
        node: NodeId,
        element: &Element,
        style: &ComputedStyle,
        mut measure: impl FnMut(&str) -> f32,
    ) -> OwnSize {
        let mut own = OwnSize {
            centred: !self.cuts(),
            shrinks: match self {
                Control::TextArea | Control::List | Control::Button => Shrinks::AsAnyBox,
                _ => Shrinks::WithPercentage,
            },
            ..OwnSize::default()
        };
        match self {
            Control::Check | Control::Radio => {
                own.width = Some(TICK_BOX);
                own.height = Some(OwnHeight::Px(TICK_BOX));
            }
            Control::Field | Control::Password => {
                own.width = Some(field_width(style, count(element, "size", 20)));
            }
            Control::TextArea => {
                let columns = count(element, "cols", 20) * letter_width(style);
                own.width = Some(columns + SCROLLBAR);
                own.height = Some(OwnHeight::Lines(count(element, "rows", 2)));
            }
            Control::DropDown => {
                let widest = options(document, node)
                    .iter()
                    .map(|option| {
                        // Those in a group are set in by four spaces.
                        let inset = if option.grouped { "    " } else { "" };
                        let text = option.text.chars().take(MOST_MEASURED);
                        measure(&inset.chars().chain(text).collect::<String>())
                    })
                    .fold(0.0, f32::max);
                own.width = Some(widest.ceil() + OPTION_ROOM[0] + OPTION_ROOM[1]);
            }
            Control::List => own.height = Some(OwnHeight::Options(count(element, "size", 4))),
            _ => {}
        }
        own
    }
}

/// The standard takes the line feeds out of what a field says.
fn one_line(text: &str) -> String {
    text.replace(['\n', '\r'], "")
}

/// What an `<option>` shows instead of what is in it.
pub fn option_label(element: &Element) -> Option<&str> {
    let label = element.attribute("label")?;
    (element.is(Namespace::Html, "option") && !label.is_empty()).then_some(label)
}

struct Choice {
    text: String,
    selected: bool,
    disabled: bool,
    grouped: bool,
}

/// The options of the `<select>` at `list`, in order.
fn options(document: &Document, list: NodeId) -> Vec<Choice> {
    let children = |id: NodeId| document.nodes.children(id);
    let mut found = Vec::new();
    // Each with whether it is in a group, and in one that is disabled.
    let mut open: Vec<(NodeId, bool, bool)> = Vec::new();
    let add = |open: &mut Vec<_>, id: NodeId, grouped: bool, disabled: bool| {
        let from = open.len();
        open.extend(children(id).map(|child| (child, grouped, disabled)));
        open[from..].reverse();
    };
    add(&mut open, list, false, false);
    while let Some((id, grouped, disabled)) = open.pop() {
        let Some(element) = document.element(id) else {
            continue;
        };
        let off = disabled || element.attribute("disabled").is_some();
        match document.element_name(id) {
            Some("option") => found.push(Choice {
                text: match option_label(element) {
                    Some(label) => label.to_owned(),
                    None => text_in(document, id),
                },
                selected: element.attribute("selected").is_some(),
                disabled: off,
                grouped,
            }),
            Some("optgroup") => add(&mut open, id, true, off),
            _ => add(&mut open, id, grouped, disabled),
        }
    }
    found
}

/// All text inside an element, with white space collapsed.
fn text_in(document: &Document, id: NodeId) -> String {
    let mut text = String::new();
    let mut open = vec![id];
    while let Some(id) = open.pop() {
        text += document.text(id).unwrap_or_default();
        let from = open.len();
        open.extend(document.nodes.children(id));
        open[from..].reverse();
    }
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// An attribute that is a number of letters or lines: `missing` unless it is one
/// above 0.
fn count(element: &Element, name: &str, missing: u32) -> f32 {
    let written = element.attribute(name).map(str::trim_start);
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let number = written.and_then(|text| text[..digits(text)].parse().ok());
    number.filter(|&n| n > 0).unwrap_or(missing) as f32
}

/// How wide a letter counts as, in CSS pixels.
fn letter_width(style: &ComputedStyle) -> f32 {
    match style.family {
        Family::Mono => 0.6 * style.font_size,
        _ => (0.5 * style.font_size).round(),
    }
}

/// Room for this many letters, the last of which may be the font's widest.
fn field_width(style: &ComputedStyle, letters: f32) -> f32 {
    let widest = match style.family {
        Family::Mono => 0.75,
        Family::Serif => 2.625,
        _ => 2.664,
    };
    (letters - 1.0) * letter_width(style) + (widest * style.font_size).round()
}
