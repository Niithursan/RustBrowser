//! Colours as CSS writes them: the named and system colours, `transparent`,
//! `currentcolor`, `#` with 3, 4, 6 or 8 hex digits, and `rgb()`/`rgba()` in
//! both their comma and their space-separated forms, with transparency.

use super::math::{self, Read};
use super::parser::{Sibling, Value, siblings};
use super::tokenizer::Token;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Color {
    CurrentColor,
    Rgba {
        r: u8,
        g: u8,
        b: u8,
        /// From 0 (transparent) to 1 (opaque).
        alpha: f32,
    },
}

impl Color {
    pub const fn opaque(r: u8, g: u8, b: u8) -> Self {
        Color::Rgba {
            r,
            g,
            b,
            alpha: 1.0,
        }
    }

    /// The standard's serialization: `rgb(r, g, b)`, `rgba(r, g, b, a)` or
    /// `currentcolor`.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "only the CSS parsing tests use it")
    )]
    pub fn serialize(self) -> String {
        match self {
            Color::CurrentColor => "currentcolor".to_owned(),
            Color::Rgba { r, g, b, alpha } if alpha >= 1.0 => format!("rgb({r}, {g}, {b})"),
            Color::Rgba { r, g, b, alpha } => {
                let mut a = format!("{alpha:.6}");
                while a.ends_with('0') {
                    a.pop();
                }
                if a.ends_with('.') {
                    a.pop();
                }
                format!("rgba({r}, {g}, {b}, {a})")
            }
        }
    }
}

/// Reads a colour from a value, whitespace around it allowed.
pub fn parse(values: &[Value]) -> Option<Color> {
    let mut found = siblings(values).filter(|(value, _)| !value.is_whitespace());
    let (value, contents) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    match value {
        Value::Token(Token::Ident(name)) => keyword(name),
        Value::Token(Token::Hash { value, .. }) => hex(value),
        Value::Function { name, .. }
            if name.eq_ignore_ascii_case("rgb") || name.eq_ignore_ascii_case("rgba") =>
        {
            rgb(contents)
        }
        _ => None,
    }
}

fn keyword(name: &str) -> Option<Color> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "currentcolor" => return Some(Color::CurrentColor),
        "transparent" => {
            return Some(Color::Rgba {
                r: 0,
                g: 0,
                b: 0,
                alpha: 0.0,
            });
        }
        _ => {}
    }
    named(&lower).or_else(|| find(SYSTEM, &lower))
}

/// The colour of a name, in any case.
pub fn named(name: &str) -> Option<Color> {
    find(NAMED, &name.to_ascii_lowercase())
}

fn find(sorted: &[(&str, u32)], lower: &str) -> Option<Color> {
    let at = sorted
        .binary_search_by(|(name, _)| (*name).cmp(lower))
        .ok()?;
    let rgb = sorted[at].1;
    Some(Color::opaque(
        (rgb >> 16) as u8,
        (rgb >> 8) as u8,
        rgb as u8,
    ))
}

fn hex(value: &str) -> Option<Color> {
    if !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize| u8::from_str_radix(&value[i..=i], 16).ok();
    let pair = |i: usize| u8::from_str_radix(&value[i..i + 2], 16).ok();
    let (r, g, b, a) = match value.len() {
        3 | 4 => {
            let double = |i: usize| digit(i).map(|d| d * 17);
            let a = if value.len() == 4 { double(3)? } else { 255 };
            (double(0)?, double(1)?, double(2)?, a)
        }
        6 | 8 => {
            let a = if value.len() == 8 { pair(6)? } else { 255 };
            (pair(0)?, pair(2)?, pair(4)?, a)
        }
        _ => return None,
    };
    Some(Color::Rgba {
        r,
        g,
        b,
        alpha: f32::from(a) / 255.0,
    })
}

/// A number or percentage argument.
#[derive(Clone, Copy)]
enum Argument {
    Number(f64),
    Percentage(f64),
    None,
}

fn argument((value, inner): Sibling<'_>) -> Option<Argument> {
    match value {
        Value::Token(Token::Number(n)) => Some(Argument::Number(n.value)),
        Value::Token(Token::Percentage(n)) => Some(Argument::Percentage(n.value)),
        Value::Token(Token::Ident(name)) if name.eq_ignore_ascii_case("none") => {
            Some(Argument::None)
        }
        _ => match math::read(value, inner)? {
            Read::Number(n) => Some(Argument::Number(n)),
            Read::Percentage(n) => Some(Argument::Percentage(n)),
            Read::Length(_) => None,
        },
    }
}

/// `rgb()` and `rgba()`: three channels, all numbers or all percentages in
/// the comma form, and an optional alpha.
fn rgb(contents: &[Value]) -> Option<Color> {
    let entries: Vec<Sibling<'_>> = siblings(contents)
        .filter(|(value, _)| !value.is_whitespace())
        .collect();
    let comma = |entry: &Sibling<'_>| matches!(entry.0, Value::Token(Token::Comma));
    let (channels, alpha) = if entries.iter().any(comma) {
        // rgb(r, g, b) or rgb(r, g, b, a): commas between every argument.
        let parts: Vec<Sibling<'_>> = entries.iter().copied().step_by(2).collect();
        let separators_right = entries.iter().skip(1).step_by(2).all(comma);
        if !separators_right || entries.len().is_multiple_of(2) || !(3..=4).contains(&parts.len()) {
            return None;
        }
        let channels: Vec<Argument> = parts[..3]
            .iter()
            .map(|v| argument(*v))
            .collect::<Option<_>>()?;
        let same_kind = channels.iter().all(|c| matches!(c, Argument::Number(_)))
            || channels
                .iter()
                .all(|c| matches!(c, Argument::Percentage(_)));
        if !same_kind {
            return None;
        }
        let alpha = match parts.get(3) {
            Some(v) => Some(argument(*v).filter(|a| !matches!(a, Argument::None))?),
            None => None,
        };
        (channels, alpha)
    } else {
        // rgb(r g b) or rgb(r g b / a).
        let slash = entries
            .iter()
            .position(|v| matches!(v.0, Value::Token(Token::Delim('/'))));
        let (channels, alpha) = match slash {
            Some(at) if entries.len() == at + 2 => (&entries[..at], Some(entries[at + 1])),
            Some(_) => return None,
            None => (&entries[..], None),
        };
        if channels.len() != 3 {
            return None;
        }
        let channels: Vec<Argument> = channels
            .iter()
            .map(|v| argument(*v))
            .collect::<Option<_>>()?;
        let alpha = match alpha {
            Some(v) => Some(argument(v)?),
            None => None,
        };
        (channels, alpha)
    };
    let channel = |a: Argument| -> u8 {
        let value = match a {
            Argument::Number(n) => n,
            Argument::Percentage(p) => p * 255.0 / 100.0,
            Argument::None => 0.0,
        };
        value.round().clamp(0.0, 255.0) as u8
    };
    let alpha = match alpha {
        None => 1.0,
        Some(Argument::Number(n)) => n,
        Some(Argument::Percentage(p)) => p / 100.0,
        Some(Argument::None) => 0.0,
    };
    Some(Color::Rgba {
        r: channel(channels[0]),
        g: channel(channels[1]),
        b: channel(channels[2]),
        alpha: alpha.clamp(0.0, 1.0) as f32,
    })
}

/// The system colours of CSS Color 4 and the older ones that stand for them, as
/// Edge has them in a light page, sorted by name. They are the same on every
/// computer, so that a page cannot learn a person's settings from them. Only
/// `InactiveCaptionText` is not Edge's (808080) but `GrayText`, which CSS Color 4 has it
/// stand for.
const SYSTEM: &[(&str, u32)] = &[
    ("-webkit-activelink", 0xFF0000),
    ("-webkit-link", 0x0000EE),
    ("accentcolor", 0x0075FF),
    ("accentcolortext", 0x000000),
    ("activeborder", 0x000000),
    ("activecaption", 0xFFFFFF),
    ("activetext", 0x0066CC),
    ("appworkspace", 0xFFFFFF),
    ("background", 0xFFFFFF),
    ("buttonborder", 0x000000),
    ("buttonface", 0xF0F0F0),
    ("buttonhighlight", 0xF0F0F0),
    ("buttonshadow", 0xF0F0F0),
    ("buttontext", 0x000000),
    ("canvas", 0xFFFFFF),
    ("canvastext", 0x000000),
    ("captiontext", 0x000000),
    ("field", 0xFFFFFF),
    ("fieldtext", 0x000000),
    ("graytext", 0x6D6D6D),
    ("highlight", 0x0078D4),
    ("highlighttext", 0xFFFFFF),
    ("inactiveborder", 0x000000),
    ("inactivecaption", 0xFFFFFF),
    ("inactivecaptiontext", 0x6D6D6D),
    ("infobackground", 0xFFFFFF),
    ("infotext", 0x000000),
    ("linktext", 0x0066CC),
    ("mark", 0xFFFF00),
    ("marktext", 0x000000),
    ("menu", 0xFFFFFF),
    ("menutext", 0x000000),
    ("scrollbar", 0xFFFFFF),
    ("selecteditem", 0x1967D2),
    ("selecteditemtext", 0xFFFFFF),
    ("threeddarkshadow", 0x000000),
    ("threedface", 0xF0F0F0),
    ("threedhighlight", 0x000000),
    ("threedlightshadow", 0x000000),
    ("threedshadow", 0x000000),
    ("visitedtext", 0x0066CC),
    ("window", 0xFFFFFF),
    ("windowframe", 0x000000),
    ("windowtext", 0x000000),
];

/// The named colours of CSS Color 4, sorted by name, as `0xRRGGBB`.
const NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::parser::component_values;

    fn read(text: &str) -> Option<String> {
        parse(&component_values(text)).map(Color::serialize)
    }

    #[test]
    fn the_named_colours_are_sorted_for_searching() {
        assert!(NAMED.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(NAMED.len(), 148);
    }

    /// Edge's values in a light page, measured on Windows 11.
    #[test]
    fn system_colours_are_the_light_ones_of_edge() {
        assert!(SYSTEM.windows(2).all(|w| w[0].0 < w[1].0));
        for (names, expected) in [
            ("Canvas Field Window Menu Scrollbar", "rgb(255, 255, 255)"),
            (
                "CanvasText FieldText ButtonText ButtonBorder",
                "rgb(0, 0, 0)",
            ),
            ("ThreeDShadow WindowFrame infotext", "rgb(0, 0, 0)"),
            ("buttonface THREEDFACE ButtonShadow", "rgb(240, 240, 240)"),
            ("GrayText InactiveCaptionText", "rgb(109, 109, 109)"),
            ("LinkText VisitedText ActiveText", "rgb(0, 102, 204)"),
            ("Highlight", "rgb(0, 120, 212)"),
            ("Mark", "rgb(255, 255, 0)"),
            ("-webkit-link", "rgb(0, 0, 238)"),
        ] {
            for name in names.split(' ') {
                assert_eq!(read(name).as_deref(), Some(expected), "{name}");
            }
        }
        assert_eq!(read("CanvasTexts"), None);
        // HTML's old attributes know only the names of CSS.
        assert_eq!(named("window"), None);
    }

    #[test]
    fn rgb_reads_both_forms_with_transparency() {
        for (text, expected) in [
            ("rgb(255, 0, 0)", Some("rgb(255, 0, 0)")),
            ("rgba(255, 0, 0, 0.5)", Some("rgba(255, 0, 0, 0.5)")),
            ("rgb(255,0,0,50%)", Some("rgba(255, 0, 0, 0.5)")),
            ("RGB(100%, 50%, 0%)", Some("rgb(255, 128, 0)")),
            ("rgb(0 128 255 / 0.25)", Some("rgba(0, 128, 255, 0.25)")),
            ("rgb(0 128 255 / 25%)", Some("rgba(0, 128, 255, 0.25)")),
            ("rgba(0 128 255)", Some("rgb(0, 128, 255)")),
            ("rgb(300, -20, 12.6)", Some("rgb(255, 0, 13)")),
            ("rgb(0, 0, 0, 2)", Some("rgb(0, 0, 0)")),
            ("rgb(0, 0, 0, -1)", Some("rgba(0, 0, 0, 0)")),
            ("rgb(none 0 0)", Some("rgb(0, 0, 0)")),
            ("rgb(100%, 0, 0)", None),
            ("rgb(0, 0)", None),
            ("rgb(0, 0, 0,)", None),
            ("rgb(0 0, 0)", None),
            ("rgb(0 0 0 /)", None),
            ("rgb(0 0 0 0)", None),
            ("rgb(none, 0, 0)", None),
            ("rgb(a, b, c)", None),
            ("rgb(0, 0, 0) x", None),
        ] {
            assert_eq!(read(text).as_deref(), expected, "{text}");
        }
    }
}
