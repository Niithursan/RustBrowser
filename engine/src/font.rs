//! Fonts the browser hands to a page as bytes. The engine opens no files.

use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
};
use std::sync::Arc;

/// The three families milestone 1 ships, standing in for the generic families.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Serif,
    Sans,
    Mono,
    /// The public layout tests' own font (see [`Fonts::with_ahem`]).
    #[cfg(feature = "layout-tests")]
    Ahem,
}

/// One font of a family: each comes in four.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Face {
    pub family: Family,
    pub bold: bool,
    pub italic: bool,
}

impl Face {
    /// Its place in [`Fonts::NAMES`].
    fn index(self) -> usize {
        self.family as usize * 4 + usize::from(self.bold) * 2 + usize::from(self.italic)
    }
}

/// One font file, read.
#[derive(Clone)]
struct File {
    bytes: Arc<Vec<u8>>,
    /// Keeps what shaping has to know about the font, worked out once.
    shaping: harfrust::Font,
    measures: Measures,
}

/// A font's vertical measures in font units, `per_em` of them to its size. Kept
/// because each line needs them, and finding them in the file takes longer than
/// the rest of what a short line needs.
#[derive(Clone, Copy)]
struct Measures {
    per_em: f32,
    ascent: f32,
    descent: f32,
    gap: f32,
    x_height: Option<f32>,
}

impl Measures {
    fn of(font: &FontRef<'_>) -> Measures {
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        Measures {
            per_em: f32::from(metrics.units_per_em),
            ascent: metrics.ascent,
            descent: metrics.descent,
            gap: metrics.leading,
            x_height: metrics.x_height,
        }
    }

    /// Font units to CSS pixels.
    fn scale(&self, size: f32) -> f32 {
        if self.per_em > 0.0 {
            size / self.per_em
        } else {
            1.0
        }
    }

    /// The x-height, or half the size when the font does not say (as the CSS
    /// standard allows).
    fn x_height(&self, size: f32) -> f32 {
        self.x_height
            .map(|height| height * self.scale(size))
            .filter(|h| h.is_finite() && *h > 0.0)
            .unwrap_or(size / 2.0)
    }
}

impl File {
    fn read(bytes: Vec<u8>) -> Option<File> {
        let measures = Measures::of(&FontRef::new(&bytes).ok()?);
        let bytes = Arc::new(bytes);
        let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
        let shaping = harfrust::Font::new(shared, 0)?;
        Some(File {
            bytes,
            shaping,
            measures,
        })
    }
}

/// The shipped fonts. Cloning shares them.
#[derive(Clone, Default)]
pub struct Fonts {
    files: [Option<File>; Fonts::NAMES.len()],
    #[cfg(feature = "layout-tests")]
    ahem: Option<File>,
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let read = self.files.iter().flatten().count();
        f.debug_struct("Fonts")
            .field("read", &read)
            .finish_non_exhaustive()
    }
}

impl Fonts {
    /// The file names of the shipped fonts, in the order [`Fonts::new`] takes
    /// their bytes.
    pub const NAMES: [&'static str; 12] = [
        "LiberationSerif-Regular.ttf",
        "LiberationSerif-Italic.ttf",
        "LiberationSerif-Bold.ttf",
        "LiberationSerif-BoldItalic.ttf",
        "LiberationSans-Regular.ttf",
        "LiberationSans-Italic.ttf",
        "LiberationSans-Bold.ttf",
        "LiberationSans-BoldItalic.ttf",
        "LiberationMono-Regular.ttf",
        "LiberationMono-Italic.ttf",
        "LiberationMono-Bold.ttf",
        "LiberationMono-BoldItalic.ttf",
    ];

    /// The fonts from their files' bytes, in the order of [`Fonts::NAMES`].
    /// Bytes that are not a font we can read count as missing.
    pub fn new(files: [Vec<u8>; Fonts::NAMES.len()]) -> Fonts {
        Fonts {
            files: files.map(File::read),
            #[cfg(feature = "layout-tests")]
            ahem: None,
        }
    }

    /// The shipped fonts, read from the folder they are in.
    #[cfg(feature = "layout-tests")]
    pub fn from_folder(folder: &std::path::Path) -> Result<Fonts, String> {
        let mut files = Fonts::NAMES.map(|_| Vec::new());
        for (file, name) in files.iter_mut().zip(Fonts::NAMES) {
            let path = folder.join(name);
            *file = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(Fonts::new(files))
    }

    /// These fonts and Ahem, whose letters are solid squares, for pages that
    /// name it. Only the public layout tests do.
    #[cfg(feature = "layout-tests")]
    pub fn with_ahem(self, bytes: Vec<u8>) -> Fonts {
        Fonts {
            ahem: File::read(bytes),
            ..self
        }
    }

    /// The file for `face`, or the family's regular one when it is missing.
    fn file(&self, face: Face) -> Option<&File> {
        #[cfg(feature = "layout-tests")]
        if face.family == Family::Ahem {
            return self.ahem.as_ref();
        }
        let regular = Face {
            bold: false,
            italic: false,
            ..face
        };
        self.files[face.index()]
            .as_ref()
            .or(self.files[regular.index()].as_ref())
    }

    /// The font for `face`, for its outlines and measures.
    pub(crate) fn outlines(&self, face: Face) -> Option<FontRef<'_>> {
        FontRef::new(&self.file(face)?.bytes).ok()
    }

    /// The font for `face`, for shaping text.
    pub(crate) fn shaping(&self, face: Face) -> Option<&harfrust::Font> {
        Some(&self.file(face)?.shaping)
    }
}

/// Vertical measures of a font at one size, in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LineMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub gap: f32,
    pub x_height: f32,
}

/// The measures of `face` at `size` CSS pixels. The ascent, descent and gap are
/// each a whole number of screen pixels (`scale` to a CSS pixel), as browsers
/// make them, so that lines of text are evenly spaced. All are 0 without the
/// font.
pub fn line_metrics(fonts: &Fonts, face: Face, size: f32, scale: f32) -> LineMetrics {
    let Some(file) = fonts.file(face) else {
        return LineMetrics::default();
    };
    let measures = file.measures;
    let to_pixels = measures.scale(size);
    let whole = |units: f32| (units * to_pixels * scale).round() / scale;
    LineMetrics {
        ascent: whole(measures.ascent),
        descent: whole(-measures.descent),
        gap: whole(measures.gap),
        x_height: measures.x_height(size),
    }
}

/// How far a glyph moves the pen at `size` CSS pixels.
pub fn advance(font: &FontRef<'_>, glyph: GlyphId, size: f32) -> f32 {
    font.glyph_metrics(Size::new(size), LocationRef::default())
        .advance_width(glyph)
        .unwrap_or(0.0)
}

/// The x-height of `face` at `size` CSS pixels.
pub fn x_height(fonts: &Fonts, face: Face, size: f32) -> f32 {
    fonts
        .file(face)
        .map_or(size / 2.0, |file| file.measures.x_height(size))
}

/// The width of `0` in `face` at `size` CSS pixels, for `ch`, or half the
/// size without the font.
pub fn zero_width(fonts: &Fonts, face: Face, size: f32) -> f32 {
    fonts
        .outlines(face)
        .and_then(|font| {
            let zero = font.charmap().map('0')?;
            Some(advance(&font, zero, size))
        })
        .filter(|w| w.is_finite() && *w > 0.0)
        .unwrap_or(size / 2.0)
}

/// The shipped fonts, for tests.
#[cfg(test)]
pub fn shipped() -> Fonts {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    Fonts::new(Fonts::NAMES.map(|name| std::fs::read(dir.join(name)).unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The measures kept for each font give what reading its file again would.
    #[test]
    fn kept_measures_are_those_of_the_font_at_every_size() {
        let fonts = shipped();
        for family in [Family::Serif, Family::Sans, Family::Mono] {
            for (bold, italic) in [(false, false), (false, true), (true, false), (true, true)] {
                let face = Face {
                    family,
                    bold,
                    italic,
                };
                let font = fonts.outlines(face).unwrap();
                for step in 0..2000 {
                    let size = step as f32 * 0.37;
                    for scale in [1.0, 1.25, 2.0] {
                        let read = font.metrics(Size::new(size), LocationRef::default());
                        let whole = |value: f32| (value * scale).round() / scale;
                        let expected = LineMetrics {
                            ascent: whole(read.ascent),
                            descent: whole(-read.descent),
                            gap: whole(read.leading),
                            x_height: read.x_height.filter(|h| *h > 0.0).unwrap_or(size / 2.0),
                        };
                        assert_eq!(line_metrics(&fonts, face, size, scale), expected);
                    }
                }
            }
        }
    }
}
