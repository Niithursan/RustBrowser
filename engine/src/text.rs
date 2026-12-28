//! Shaping: which letter shapes a run of text shows, and how far apart.
//!
//! `harfrust` shapes each run in font units; this module turns the result into
//! letters, one for each grapheme as `icu_segmenter` finds them, so that a
//! caret has a place before and after each even where the font draws two as one
//! shape. All text is shaped left to right: right-to-left text comes out in
//! the wrong order, which milestone 1 accepts.

use crate::flow::narrow;
use crate::font::{Face, Fonts};
use crate::shapes::Quick;
use crate::style::ComputedStyle;
use harfrust::{
    Buffer, Direction, Feature, Script, ShapeOptions, ShapePlan, ShaperFont, Tag, unicode,
};
use icu_segmenter::GraphemeClusterSegmenter;
use skrifa::{GlyphId, MetadataProvider};
use std::collections::HashMap;
use std::ops::Range;

/// One grapheme of a paragraph's text. Lengths are in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Letter {
    /// Where it starts in the paragraph's text, in bytes.
    pub at: u32,
    /// How far it moves the pen, the page's spacing included.
    pub advance: f32,
    /// [`Letter::glyphs`], with the other two in its highest bits: a long page has very
    /// many letters.
    packed: u32,
}

/// Drawn as one shape with the letter before.
const JOINED: u32 = 1 << 31;
/// A space between words, which justified lines widen.
const SPACE: u32 = 1 << 30;

impl Letter {
    /// Where its shapes end in the paragraph's list; they start where the letter before
    /// ends.
    pub fn glyphs(&self) -> usize {
        (self.packed & !(JOINED | SPACE)) as usize
    }

    pub fn is_joined(&self) -> bool {
        self.packed & JOINED != 0
    }

    pub fn is_space(&self) -> bool {
        self.packed & SPACE != 0
    }
}

/// A letter shape and where it is drawn from the pen, `y` pointing up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub id: GlyphId,
    pub x: f32,
    pub y: f32,
}

/// The shapes of a paragraph. Nearly all stand where the pen is, so that is said only of
/// the others: a long page has very many.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glyphs {
    /// Their numbers in the font, which has no larger ones.
    ids: Vec<u16>,
    /// Which stand beside the pen, in their order, and where.
    moved: Vec<(u32, [f32; 2])>,
}

/// Makes a list no larger than what is in it, and gives the one that was lent for it back to
/// be used again, unless it became so long that copying it would take much room.
pub fn give_back<T: Clone>(list: &mut Vec<T>, lent: &mut Vec<T>) {
    const LONG: usize = 64 * 1024;
    if list.len() > LONG {
        list.shrink_to_fit();
        return;
    }
    let exact = list.as_slice().to_vec();
    *lent = std::mem::replace(list, exact);
    lent.clear();
}

impl Glyphs {
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    fn reserve(&mut self, more: usize) {
        self.ids.reserve(more);
    }

    /// See [`give_back`].
    pub fn give_back(&mut self, lent: &mut Glyphs) {
        give_back(&mut self.ids, &mut lent.ids);
        give_back(&mut self.moved, &mut lent.moved);
    }

    fn push(&mut self, glyph: Glyph) {
        if (glyph.x, glyph.y) != (0.0, 0.0) {
            let at = narrow(self.ids.len());
            self.moved.push((at, [glyph.x, glyph.y]));
        }
        self.ids
            .push(u16::try_from(glyph.id.to_u32()).unwrap_or_default());
    }

    /// Those in this range; none if it is not all there.
    pub fn range(&self, range: Range<usize>) -> impl Iterator<Item = Glyph> + '_ {
        let first = self
            .moved
            .partition_point(|&(at, _)| (at as usize) < range.start);
        let mut moved = self
            .moved
            .get(first..)
            .unwrap_or_default()
            .iter()
            .peekable();
        let ids = self.ids.get(range.clone()).unwrap_or_default();
        range.zip(ids).map(move |(at, &id)| {
            let place = moved.next_if(|(moved, _)| *moved as usize == at);
            let [x, y] = place.map_or([0.0, 0.0], |&(_, place)| place);
            Glyph {
                id: GlyphId::new(u32::from(id)),
                x,
                y,
            }
        })
    }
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

/// The most words that are kept for one font in one script, in bytes. Then all are forgotten:
/// a page has this many different ones only if it means to. What all fonts together keep is
/// within what the flow tree counts for each byte of text, and goes once it is made.
const MOST_KEPT: usize = 2 << 20;
/// A longer word is shaped each time.
const LONGEST_KEPT: usize = 64;

/// One letter shape as `harfrust` gives it, in font units.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    id: u32,
    /// The byte of the text that it starts to show.
    from: u32,
    advance: i32,
    x: i32,
    y: i32,
}

/// What is known of one font for text of one script.
struct Known {
    plan: ShapePlan,
    /// Where the shapes of a word are in `shapes`, whose places count from the word's start.
    words: HashMap<Box<str>, Range<usize>, Quick>,
    shapes: Vec<Shape>,
    /// What the words take, in bytes.
    used: usize,
    /// Whether text can be shaped apart between this character and a space.
    parts: HashMap<char, bool, Quick>,
}

/// Shapes runs, keeping what it worked out for each font. Words are shaped once: most of a
/// long text are words that came before.
pub struct Shaper<'a> {
    fonts: &'a Fonts,
    faces: HashMap<Face, ShaperFont<'a, 'static>>,
    known: HashMap<(Face, Option<Tag>, bool), Known>,
    buffer: Buffer,
    /// The shapes of the run being shaped.
    shaped: Vec<Shape>,
}

/// What a [`Shaper`] knows, for another one with the same fonts.
#[derive(Default)]
pub struct Learned(HashMap<(Face, Option<Tag>, bool), Known>);

/// One font to shape text of one script with.
struct Shaping<'s, 'f> {
    font: &'s ShaperFont<'f, 'static>,
    script: Option<Script>,
    features: &'s [Feature],
    buffer: &'s mut Buffer,
}

impl Shaping<'_, '_> {
    /// Adds the shapes of `text`, which starts at byte `start` of its run.
    fn whole(&mut self, plan: &ShapePlan, text: &str, start: usize, shaped: &mut Vec<Shape>) {
        self.buffer.reset();
        self.buffer.push_str(text);
        self.buffer.set_direction(Direction::LeftToRight);
        self.buffer.set_script(self.script);
        let options = ShapeOptions::new().plan(Some(plan)).features(self.features);
        if harfrust::shape(self.font, self.buffer, options).is_err() {
            return;
        }
        let start = narrow(start);
        let shapes = self.buffer.glyph_infos().iter();
        shaped.extend(
            shapes
                .zip(self.buffer.glyph_positions())
                .map(|(info, at)| Shape {
                    id: info.glyph_id,
                    from: start.saturating_add(info.cluster),
                    advance: at.x_advance,
                    x: at.x_offset,
                    y: at.y_offset,
                }),
        );
    }

    /// The same for a run, each word of which is shaped with the space before it. That gives
    /// the same shapes: in the scripts that this is used for, nothing in a font looks past a
    /// space but at the letter beside it, for the distance between the two.
    fn by_word(&mut self, known: &mut Known, text: &str, shaped: &mut Vec<Shape>) {
        let mut start = 0;
        for (at, _) in text.match_indices(' ') {
            let before = text
                .get(start..at)
                .and_then(|word| word.chars().next_back());
            if before.is_some_and(|before| self.parts(known, before)) {
                self.word(
                    known,
                    text.get(start..at).unwrap_or_default(),
                    start,
                    shaped,
                );
                start = at;
            }
        }
        self.word(known, text.get(start..).unwrap_or_default(), start, shaped);
    }

    fn word(&mut self, known: &mut Known, word: &str, start: usize, shaped: &mut Vec<Shape>) {
        if word.len() > LONGEST_KEPT {
            return self.whole(&known.plan, word, start, shaped);
        }
        let at = known.words.get(word).cloned().unwrap_or_else(|| {
            if known.used > MOST_KEPT {
                known.words.clear();
                known.shapes.clear();
                known.used = 0;
            }
            let first = known.shapes.len();
            self.whole(&known.plan, word, 0, &mut known.shapes);
            let at = first..known.shapes.len();
            known.used += word.len() + size_of::<Shape>() * at.len() + WORD_COST;
            known.words.insert(word.into(), at.clone());
            at
        });
        let start = narrow(start);
        let shapes = known.shapes.get(at).unwrap_or_default();
        shaped.extend(shapes.iter().map(|shape| Shape {
            from: start.saturating_add(shape.from),
            ..*shape
        }));
    }

    /// Whether a space can be shaped without what `before` is right before it.
    fn parts(&mut self, known: &mut Known, before: char) -> bool {
        if let Some(&parts) = known.parts.get(&before) {
            return parts;
        }
        // Not marks and signs without a width, which can be passed over.
        let stands_alone = !is_mark(before)
            && (before.is_alphanumeric()
                || before.is_ascii_graphic()
                || matches!(before, '\u{2010}'..='\u{2027}'));
        let mut text = String::from(before);
        let (mut together, mut apart) = (Vec::new(), Vec::new());
        self.whole(&known.plan, &text, 0, &mut apart);
        self.whole(&known.plan, " ", text.len(), &mut apart);
        text.push(' ');
        self.whole(&known.plan, &text, 0, &mut together);
        let parts = stands_alone && together == apart;
        known.parts.insert(before, parts);
        parts
    }
}

/// About what a kept word takes besides its text and shapes.
const WORD_COST: usize = 48;

/// Whether words of a script are shaped apart: not where a font can join or reorder more.
fn has_plain_words(script: Option<Script>) -> bool {
    const PLAIN: [&[u8; 4]; 3] = [b"Latn", b"Grek", b"Cyrl"];
    script.is_none_or(|script| PLAIN.iter().any(|tag| script.tag() == Tag::new(tag)))
}

impl<'a> Shaper<'a> {
    pub fn new(fonts: &'a Fonts, learned: Learned) -> Shaper<'a> {
        Shaper {
            fonts,
            faces: HashMap::new(),
            known: learned.0,
            buffer: Buffer::new(),
            shaped: Vec::new(),
        }
    }

    /// Hands over what it learned. It would have to learn all of it again.
    pub fn learned(&mut self) -> Learned {
        Learned(std::mem::take(&mut self.known))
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
        glyphs: &mut Glyphs,
    ) {
        let Some(file) = self.fonts.shaping(style.face()) else {
            return;
        };
        let scale = style.font_size / f32::from(file.units_per_em().max(1));
        self.find_shapes(text, script, style, has_plain_words(script));
        self.add_letters(text, start, scale, style, letters, glyphs);
    }

    /// Finds the shapes of a run, by its words or as a whole.
    fn find_shapes(
        &mut self,
        text: &str,
        script: Option<Script>,
        style: &ComputedStyle,
        by_word: bool,
    ) {
        self.shaped.clear();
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
        let known = self
            .known
            .entry((face, script.map(|s| s.tag()), apart))
            .or_insert_with(|| Known {
                plan: ShapePlan::new(file, Direction::LeftToRight, script, None, features),
                words: HashMap::with_hasher(Quick::new()),
                shapes: Vec::new(),
                used: 0,
                parts: HashMap::with_hasher(Quick::new()),
            });
        let mut shaping = Shaping {
            font,
            script,
            features,
            buffer: &mut self.buffer,
        };
        if by_word {
            shaping.by_word(known, text, &mut self.shaped);
        } else {
            shaping.whole(&known.plan, text, 0, &mut self.shaped);
        }
    }

    /// Makes the letters of a run from its shapes. `scale` turns font units into pixels.
    fn add_letters(
        &self,
        text: &str,
        start: usize,
        scale: f32,
        style: &ComputedStyle,
        letters: &mut Vec<Letter>,
        glyphs: &mut Glyphs,
    ) {
        // Every grapheme starts a letter. Most text has one for each byte.
        let starts: Option<Vec<usize>> = (!text.is_ascii()).then(|| {
            GraphemeClusterSegmenter::new()
                .segment_str(text)
                .filter(|&at| at < text.len())
                .collect()
        });
        let count = starts.as_ref().map_or(text.len(), Vec::len);
        let start_of = |letter: usize| match &starts {
            Some(starts) => starts.get(letter).copied().unwrap_or(text.len()),
            None => letter,
        };
        letters.reserve(count);
        glyphs.reserve(self.shaped.len());
        let mut groups = self.shaped.chunk_by(|a, b| a.from == b.from).peekable();
        // The next letter, and how wide the shapes of the last one are so far.
        let mut next = 0;
        let mut drawn = 0.0;
        while let Some(group) = groups.next() {
            let end = groups
                .peek()
                .and_then(|next| next.first())
                .map_or(text.len(), |shape| shape.from as usize);
            let first = next;
            while next < count && start_of(next) < end {
                next += 1;
            }
            let members = next - first;
            // Shapes for the rest of the letter before go on after it.
            let from = if members == 0 { drawn } else { 0.0 };
            let mut pen = 0.0;
            for shape in group {
                glyphs.push(Glyph {
                    id: GlyphId::new(shape.id),
                    x: from + pen + shape.x as f32 * scale,
                    y: shape.y as f32 * scale,
                });
                pen += shape.advance as f32 * scale;
            }
            // No text that fits into a page has so many.
            let glyph_end = narrow(glyphs.len()).min(SPACE - 1);
            if members == 0 {
                drawn += pen;
                if let Some(letter) = letters.last_mut() {
                    letter.advance += pen;
                    letter.packed = letter.packed & (JOINED | SPACE) | glyph_end;
                }
                continue;
            }
            // Letters drawn as one shape share its width evenly.
            let share = pen / members as f32;
            drawn = share;
            for letter in first..next {
                let at = start_of(letter);
                let rest = text.as_bytes().get(at..).unwrap_or_default();
                let space = matches!(rest, [b' ', ..] | [0xC2, 0xA0, ..]);
                let mut advance = share;
                // Characters that show nothing are not set apart.
                if pen != 0.0 {
                    advance += style.letter_spacing;
                }
                if space {
                    advance += style.word_spacing;
                }
                letters.push(Letter {
                    at: narrow(start + at),
                    advance,
                    packed: glyph_end
                        | if letter > first { JOINED } else { 0 }
                        | if space { SPACE } else { 0 },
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
    use crate::font::Family;

    fn shaped(text: &str, change: impl Fn(&mut ComputedStyle)) -> (Vec<Letter>, Vec<Glyph>) {
        let fonts = crate::font::shipped();
        let mut style = ComputedStyle::initial();
        style.font_size = 18.0;
        change(&mut style);
        let (mut letters, mut glyphs) = (Vec::new(), Glyphs::default());
        let script = text.chars().find_map(script);
        Shaper::new(&fonts, Learned::default()).shape(
            text,
            0,
            script,
            &style,
            &mut letters,
            &mut glyphs,
        );
        let glyphs = glyphs.range(0..glyphs.len()).collect();
        (letters, glyphs)
    }

    /// Every word apart gives the shapes of the whole text, in every font: between all signs
    /// and letters that text is made of, and in words that one of them starts or ends.
    #[test]
    fn words_shaped_apart_look_as_in_the_whole_text() {
        let fonts = crate::font::shipped();
        let mut shaper = Shaper::new(&fonts, Learned::default());
        let signs = (' '..='~').chain('\u{A0}'..='\u{17F}');
        let signs = signs
            .chain('\u{370}'..='\u{45F}')
            .chain('\u{2010}'..='\u{2027}');
        let more = [
            '\u{301}', '\u{200B}', '\u{200D}', '\u{FB01}', '\u{4E00}', '\u{600}',
        ];
        let signs: Vec<char> = signs.chain(more).collect();
        let mut texts = Vec::new();
        for (n, &c) in signs.iter().enumerate() {
            let other = |by: usize| signs[(n * 7 + by) % signs.len()];
            texts.push(format!("A{c} {c}V fi{c} {c}{c}  Y {c} T{c}\u{301} {c}"));
            texts.push(format!(
                "{} {c}{} {}{c} {}",
                other(1),
                other(2),
                other(3),
                other(4)
            ));
        }
        for family in [Family::Serif, Family::Sans, Family::Mono] {
            for (weight, italic) in [(400, false), (400, true), (700, false), (700, true)] {
                let mut style = ComputedStyle::initial();
                (style.family, style.weight, style.italic) = (family, weight, italic);
                for spacing in [0.0, 1.0] {
                    style.letter_spacing = spacing;
                    for text in &texts {
                        let script = text.chars().find_map(script);
                        shaper.find_shapes(text, script, &style, true);
                        let apart = shaper.shaped.clone();
                        shaper.find_shapes(text, script, &style, false);
                        assert_eq!(apart, shaper.shaped, "{text:?} in {:?}", style.face());
                    }
                }
            }
        }
    }

    /// More words than are kept at once: the later ones look right too.
    #[test]
    fn a_page_of_countless_words_forgets_them() {
        let fonts = crate::font::shipped();
        let mut shaper = Shaper::new(&fonts, Learned::default());
        let style = ComputedStyle::initial();
        let text: String = (0..60_000).map(|n| format!("w{n} ")).collect();
        shaper.find_shapes(&text, None, &style, true);
        let apart = shaper.shaped.clone();
        let most = shaper.known.values().map(|known| known.used).max();
        assert!(
            most.is_some_and(|most| most <= MOST_KEPT + 4096),
            "{most:?}"
        );
        shaper.find_shapes(&text, None, &style, false);
        assert!(apart == shaper.shaped);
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
        assert!(spaced[1].is_space() && !spaced[0].is_space());
        // No ligature: every letter has its own shape.
        let (letters, glyphs) = shaped("fi", |s| s.letter_spacing = 1.0);
        assert_eq!((letters.len(), glyphs.len()), (2, 2));
        assert!(!letters[1].is_joined());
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
