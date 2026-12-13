//! Fonts the browser hands to a page as bytes. The engine opens no files.

use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
};

/// The three families milestone 1 ships, standing in for the generic families.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Serif,
    Sans,
    Mono,
}

/// The bytes of each shipped font file, as the browser hands them over.
#[derive(Clone, Debug, Default)]
pub struct Fonts {
    pub serif: Vec<u8>,
    pub sans: Vec<u8>,
    pub mono: Vec<u8>,
}

impl Fonts {
    pub(crate) fn bytes(&self, family: Family) -> &[u8] {
        match family {
            Family::Serif => &self.serif,
            Family::Sans => &self.sans,
            Family::Mono => &self.mono,
        }
    }

    /// The font for `family`, or `None` if its bytes are not a font we can read.
    pub(crate) fn face(&self, family: Family) -> Option<FontRef<'_>> {
        FontRef::new(self.bytes(family)).ok()
    }
}

/// Vertical measures of a font at one size, in CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub gap: f32,
}

pub fn line_metrics(face: &FontRef<'_>, size: f32) -> LineMetrics {
    let metrics = face.metrics(Size::new(size), LocationRef::default());
    LineMetrics {
        ascent: metrics.ascent,
        descent: -metrics.descent,
        gap: metrics.leading,
    }
}

/// The glyph for a character, falling back to glyph 0 (the empty box).
pub fn glyph(face: &FontRef<'_>, c: char) -> GlyphId {
    face.charmap().map(c).unwrap_or(GlyphId::NOTDEF)
}

/// How far a glyph moves the pen at `size` CSS pixels.
pub fn advance(face: &FontRef<'_>, glyph: GlyphId, size: f32) -> f32 {
    face.glyph_metrics(Size::new(size), LocationRef::default())
        .advance_width(glyph)
        .unwrap_or(0.0)
}

/// The x-height of `family` at `size` CSS pixels, or half the size when the
/// font does not say (as the CSS standard allows).
pub fn x_height(fonts: &Fonts, family: Family, size: f32) -> f32 {
    fonts
        .face(family)
        .and_then(|face| {
            face.metrics(Size::new(size), LocationRef::default())
                .x_height
        })
        .filter(|h| h.is_finite() && *h > 0.0)
        .unwrap_or(size / 2.0)
}

/// The width of `0` in `family` at `size` CSS pixels, for `ch`, or half the
/// size without the font.
pub fn zero_width(fonts: &Fonts, family: Family, size: f32) -> f32 {
    fonts
        .face(family)
        .and_then(|face| {
            let zero = face.charmap().map('0')?;
            Some(advance(&face, zero, size))
        })
        .filter(|w| w.is_finite() && *w > 0.0)
        .unwrap_or(size / 2.0)
}
