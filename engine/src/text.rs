//! Shaping: which letter shapes a run of text shows, and how far apart.
//!
//! `harfrust` shapes each run in font units; this module turns the result into
//! letters, one for each grapheme as `icu_segmenter` finds them, so that a
//! caret has a place before and after each even where the font draws two as one
//! shape. All text is shaped left to right: right-to-left text comes out in
//! the wrong order, which milestone 1 accepts.

use crate::font::{Face, Fonts};
use crate::style::ComputedStyle;
use harfrust::{
    Buffer, Direction, Feature, Script, ShapeOptions, ShapePlan, ShaperFont, Tag, unicode,
};
use icu_segmenter::GraphemeClusterSegmenter;
use skrifa::{GlyphId, MetadataProvider};
use std::collections::HashMap;

/// One grapheme of a paragraph's text. Lengths are in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Letter {
    /// Where it starts in the paragraph's text, in bytes.
    pub at: u32,
    /// How far it moves the pen, the page's spacing included.
    pub advance: f32,
    /// Where its shapes end in the paragraph's list; they start where the
    /// letter before ends.
    pub glyphs: u32,
    /// Drawn as one shape with the letter before.
    pub joined: bool,
    /// A space between words, which justified lines widen.
    pub space: bool,
}

/// A letter shape and where it is drawn from the pen, `y` pointing up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub id: GlyphId,
    pub x: f32,
    pub y: f32,
}

/// The hyphen drawn where a line ends at a soft hyphen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hyphen {
    pub glyph: GlyphId,
    pub advance: f32,
}

/// The script of a character, or `None` for one that any script uses, such as
/// a space or a full stop.
pub fn script(c: char) -> Option<Script> {
    const SHARED: [&[u8; 4]; 3] = [b"Zyyy", b"Zinh", b"Zzzz"];
    let script = unicode::script(c.into());
    (!SHARED.iter().any(|tag| script.tag() == Tag::new(tag))).then_some(script)
}

/// Whether `c` is inside a word, given whether the character before was: an
/// apostrophe continues a word but starts none.
pub fn continues_word(c: char, in_word: bool) -> bool {
    c.is_alphanumeric() || (in_word && (matches!(c, '\'' | '\u{2019}' | '\u{AD}') || is_mark(c)))
}

fn is_mark(c: char) -> bool {
    unicode::combining_class(c.into()) != 0
}

/// Shapes runs, keeping what it worked out for each font.
pub struct Shaper<'a> {
    fonts: &'a Fonts,
    faces: HashMap<Face, ShaperFont<'a, 'static>>,
    plans: HashMap<(Face, Option<Tag>, bool), ShapePlan>,
    buffer: Buffer,
}

impl<'a> Shaper<'a> {
    pub fn new(fonts: &'a Fonts) -> Shaper<'a> {
        Shaper {
            fonts,
            faces: HashMap::new(),
            plans: HashMap::new(),
            buffer: Buffer::new(),
        }
    }

    /// Shapes `text`, which starts at byte `start` of its paragraph, and adds
    /// its letters and their shapes to the paragraph's lists. Adds nothing
    /// without the font.
    pub fn shape(
        &mut self,
        text: &str,
        start: usize,
        script: Option<Script>,
        style: &ComputedStyle,
        letters: &mut Vec<Letter>,
        glyphs: &mut Vec<Glyph>,
    ) {
        let face = style.face();
        let Some(file) = self.fonts.shaping(face) else {
            return;
        };
        let font = &*self
            .faces
            .entry(face)
            .or_insert_with(|| ShaperFont::new(file));
        // Letters set apart by the page are never drawn as one shape.
        let apart = style.letter_spacing != 0.0;
        let off = |tag| Feature::new(Tag::new(tag), 0, ..);
        let no_ligatures = [off(b"liga"), off(b"clig"), off(b"calt")];
        let features: &[Feature] = if apart { &no_ligatures } else { &[] };
        let plan = self
            .plans
            .entry((face, script.map(|s| s.tag()), apart))
            .or_insert_with(|| {
                ShapePlan::new(file, Direction::LeftToRight, script, None, features)
            });
        self.buffer.reset();
        self.buffer.push_str(text);
        self.buffer.set_direction(Direction::LeftToRight);
        self.buffer.set_script(script);
        let options = ShapeOptions::new().plan(Some(plan)).features(features);
        if harfrust::shape(font, &mut self.buffer, options).is_err() {
            return;
        }
        let scale = style.font_size / f32::from(file.units_per_em().max(1));
        let shaped: Vec<_> = self
            .buffer
            .glyph_infos()
            .iter()
            .zip(self.buffer.glyph_positions())
            .collect();
        // Every grapheme starts a letter. Most text has one for each byte.
        let starts: Vec<usize> = if text.is_ascii() {
            (0..text.len()).collect()
        } else {
            GraphemeClusterSegmenter::new()
                .segment_str(text)
                .filter(|&at| at < text.len())
                .collect()
        };
        let mut graphemes = starts.iter().copied().peekable();
        let mut groups = shaped
            .chunk_by(|a, b| a.0.cluster == b.0.cluster)
            .peekable();
        // How wide the shapes of the last letter are so far.
        let mut drawn = 0.0;
        while let Some(group) = groups.next() {
            let end = groups
                .peek()
                .and_then(|next| next.first())
                .map_or(text.len(), |(info, _)| info.cluster as usize);
            let mut members = Vec::new();
            while let Some(at) = graphemes.next_if(|&at| at < end) {
                members.push(at);
            }
            // Shapes for the rest of the letter before go on after it.
            let from = if members.is_empty() { drawn } else { 0.0 };
            let mut pen = 0.0;
            for (info, position) in group {
                glyphs.push(Glyph {
                    id: GlyphId::new(info.glyph_id),
                    x: from + pen + position.x_offset as f32 * scale,
                    y: position.y_offset as f32 * scale,
                });
                pen += position.x_advance as f32 * scale;
            }
            let glyph_end = u32::try_from(glyphs.len()).unwrap_or(u32::MAX);
            if members.is_empty() {
                drawn += pen;
                if let Some(letter) = letters.last_mut() {
                    letter.advance += pen;
                    letter.glyphs = glyph_end;
                }
                continue;
            }
            // Letters drawn as one shape share its width evenly.
            let share = pen / members.len() as f32;
            drawn = share;
            for (n, &at) in members.iter().enumerate() {
                let c = text.get(at..).and_then(|rest| rest.chars().next());
                let space = matches!(c, Some(' ' | '\u{A0}'));
                let mut advance = share;
                // Characters that show nothing are not set apart.
                if pen != 0.0 {
                    advance += style.letter_spacing;
                }
                if space {
                    advance += style.word_spacing;
                }
                letters.push(Letter {
                    at: u32::try_from(start + at).unwrap_or(u32::MAX),
                    advance,
                    glyphs: glyph_end,
                    joined: n > 0,
                    space,
                });
            }
        }
    }

    /// The hyphen in `style`'s font.
    pub fn hyphen(&self, style: &ComputedStyle) -> Option<Hyphen> {
        let font = self.fonts.outlines(style.face())?;
        let charmap = font.charmap();
        let glyph = charmap.map('\u{2010}').or_else(|| charmap.map('-'))?;
        Some(Hyphen {
            glyph,
            advance: crate::font::advance(&font, glyph, style.font_size),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shaped(text: &str, change: impl Fn(&mut ComputedStyle)) -> (Vec<Letter>, Vec<Glyph>) {
        let fonts = crate::font::shipped();
        let mut style = ComputedStyle::initial();
        style.font_size = 18.0;
        change(&mut style);
        let (mut letters, mut glyphs) = (Vec::new(), Vec::new());
        let script = text.chars().find_map(script);
        Shaper::new(&fonts).shape(text, 0, script, &style, &mut letters, &mut glyphs);
        (letters, glyphs)
    }

    fn width(letters: &[Letter]) -> f32 {
        letters.iter().map(|l| l.advance).sum()
    }

    /// The fonts have no Hindi letters: each character has an empty box, whether
    /// it starts a letter or goes on with one.
    #[test]
    fn missing_characters_of_one_letter_stand_beside_each_other() {
        for spacing in [0.0, 3.0] {
            let (letters, glyphs) = shaped("\u{938}\u{94D}\u{924}\u{947}", |style| {
                style.letter_spacing = spacing;
            });
            let wide = letters[0].advance - spacing;
            let box_wide = wide / 4.0;
            assert_eq!((letters.len(), glyphs.len()), (1, 4));
            for (n, glyph) in glyphs.iter().enumerate() {
                assert!((glyph.x - box_wide * n as f32).abs() < 0.01, "{glyphs:?}");
            }
        }
    }

    /// Edge gives the same text in Times New Roman, whose widths and kerning
    /// Liberation Serif copies, 115.797 pixels.
    #[test]
    fn letters_are_kerned_like_in_edge() {
        let (letters, _) = shaped("AVAToWa. fi ffi", |_| {});
        assert!(
            (width(&letters) - 115.797).abs() < 0.05,
            "{}",
            width(&letters)
        );
    }

    #[test]
    fn each_grapheme_is_one_letter() {
        // An e with a combining accent, then a ligature if the font has one.
        let (letters, _) = shaped("e\u{301}fi", |_| {});
        let starts: Vec<u32> = letters.iter().map(|l| l.at).collect();
        assert_eq!(starts, [0, 3, 4]);
    }

    #[test]
    fn spacing_is_added_after_each_letter_and_each_space() {
        let (plain, _) = shaped("a bc", |_| {});
        let (spaced, _) = shaped("a bc", |s| {
            s.letter_spacing = 2.0;
            s.word_spacing = 5.0;
        });
        assert!((width(&spaced) - width(&plain) - 13.0).abs() < 0.001);
        assert!(spaced[1].space && !spaced[0].space);
        // No ligature: every letter has its own shape.
        let (letters, glyphs) = shaped("fi", |s| s.letter_spacing = 1.0);
        assert_eq!((letters.len(), glyphs.len()), (2, 2));
        assert!(!letters[1].joined);
    }

    #[test]
    fn missing_characters_show_the_empty_box() {
        let (letters, glyphs) = shaped("a\u{4E00}", |_| {});
        assert_eq!(letters.len(), 2);
        assert_eq!(glyphs[1].id, GlyphId::NOTDEF);
        assert!(letters[1].advance > 0.0);
    }

    #[test]
    fn right_to_left_text_goes_left_to_right() {
        let (letters, glyphs) = shaped("\u{5D0}\u{5D1}", |_| {});
        assert_eq!((letters[0].at, letters[1].at), (0, 2));
        let (first, _) = (shaped("\u{5D0}", |_| {}).1, ());
        assert_eq!(glyphs[0].id, first[0].id);
    }

    #[test]
    fn bold_and_italic_have_their_own_shapes() {
        let (plain, _) = shaped("Hello", |_| {});
        let (bold, _) = shaped("Hello", |s| s.weight = 700);
        let (italic, _) = shaped("wave", |s| s.italic = true);
        assert_ne!(width(&plain), width(&bold));
        // "Hello" is as wide in italics.
        let (plain, _) = shaped("wave", |_| {});
        assert_ne!(width(&plain), width(&italic));
    }
}
