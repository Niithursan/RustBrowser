//! PROTOTYPE. Stands in for the own engine: safe Rust that draws a text-heavy page
//! into memory it is given. It knows nothing about processes, handles or Windows.
#![forbid(unsafe_code)]
use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;

pub const BACKGROUND: u32 = 0xFFFFFF;
pub const MARK_WIDTH: usize = 8;
/// The left edge of every frame is one colour made from the frame number, so a
/// picture mixed from two frames can be recognised.
pub fn mark(frame: u32) -> u32 {
    frame.wrapping_mul(0x9E37_79B1) >> 8
}

const TEXT: &str = "The browser keeps its own copy of every picture. A page process that stops, \
crashes or sends wrong data can spoil only its own page, because it never touches the window. This \
paragraph exists to fill the page with letters, since letters are most of what a real page draws, \
and each letter is blended over what lies below it. ";

struct Line {
    x: usize,
    y: i32,
    size: u32,
    color: u32,
    text: String,
}
struct Rect {
    x: usize,
    y: i32,
    w: usize,
    h: i32,
    color: Option<u32>,
}

pub struct Engine {
    font: Font,
    glyphs: HashMap<(char, u32), (Metrics, Vec<u8>)>,
    lines: Vec<Line>,
    rects: Vec<Rect>,
    width: usize,
    pub height: i32,
}

impl Engine {
    pub fn new(font: &[u8]) -> Self {
        let font = Font::from_bytes(font, FontSettings::default()).expect("font");
        Self {
            font,
            glyphs: HashMap::new(),
            lines: vec![],
            rects: vec![],
            width: 0,
            height: 0,
        }
    }
    fn glyph(&mut self, c: char, size: u32) -> &(Metrics, Vec<u8>) {
        let font = &self.font;
        self.glyphs
            .entry((c, size))
            .or_insert_with(|| font.rasterize(c, size as f32))
    }
    pub fn layout(&mut self, width: usize) {
        self.width = width;
        self.lines.clear();
        self.rects.clear();
        self.height = 12_000;
        let columns = (width / 640).max(1);
        let column = width / columns;
        for c in 0..columns {
            let left = c * column + 24;
            let right = ((c + 1) * column).saturating_sub(24);
            let mut y = 24;
            let mut block = 0;
            while y < self.height - 400 {
                self.lines.push(Line {
                    x: left,
                    y,
                    size: 28,
                    color: 0x1A3C6E,
                    text: format!("Section {}", block + 1),
                });
                y += 44;
                if block % 3 == 1 {
                    // `None` is the stand-in for a picture.
                    self.rects.push(Rect {
                        x: left,
                        y,
                        w: right.saturating_sub(left),
                        h: 160,
                        color: None,
                    });
                    y += 176;
                }
                if block % 3 == 2 {
                    self.rects.push(Rect {
                        x: left.saturating_sub(8),
                        y: y - 4,
                        w: right.saturating_sub(left) + 16,
                        h: 200,
                        color: Some(0xF2E8D0),
                    });
                }
                let (mut text, mut x, mut made) = (String::new(), 0.0, 0);
                for word in TEXT.split_whitespace().cycle() {
                    let w: f32 = word
                        .chars()
                        .chain([' '])
                        .map(|ch| self.glyph(ch, 16).0.advance_width)
                        .sum();
                    if x + w > right.saturating_sub(left) as f32 && !text.is_empty() {
                        self.lines.push(Line {
                            x: left,
                            y,
                            size: 16,
                            color: 0x222222,
                            text: std::mem::take(&mut text),
                        });
                        y += 24;
                        x = 0.0;
                        made += 1;
                        if made == 9 {
                            break;
                        }
                    }
                    text.push_str(word);
                    text.push(' ');
                    x += w;
                }
                y += 28;
                block += 1;
            }
        }
    }
    pub fn draw(&mut self, out: &mut [u32], width: usize, height: usize, scroll: i32, frame: u32) {
        assert!(out.len() == width * height && width == self.width);
        out.fill(BACKGROUND);
        let h = height as i32;
        for r in &self.rects {
            for y in (r.y - scroll).max(0)..(r.y + r.h - scroll).min(h) {
                let row = &mut out[y as usize * width..][..width];
                let row = &mut row[r.x.min(width)..(r.x + r.w).min(width)];
                match r.color {
                    Some(color) => row.fill(color),
                    None => {
                        let down = (y + scroll - r.y) as u32;
                        for (i, p) in row.iter_mut().enumerate() {
                            let i = i as u32;
                            *p = ((i / 4) & 255) << 16 | (down & 255) << 8 | ((i + down) / 3 & 255);
                        }
                    }
                }
            }
        }
        let lines = std::mem::take(&mut self.lines);
        for line in lines
            .iter()
            .filter(|l| l.y - scroll > -60 && l.y - scroll < h)
        {
            let baseline = line.y - scroll + line.size as i32;
            let mut x = line.x as f32;
            for c in line.text.chars() {
                let (m, cover) = self.glyph(c, line.size);
                let top = baseline - m.height as i32 - m.ymin;
                let left = x as i32 + m.xmin;
                for gy in 0..m.height {
                    let y = top + gy as i32;
                    if y < 0 || y >= h {
                        continue;
                    }
                    let row = &mut out[y as usize * width..][..width];
                    for gx in 0..m.width {
                        let px = left + gx as i32;
                        if px < 0 || px >= width as i32 {
                            continue;
                        }
                        let a = cover[gy * m.width + gx] as u32;
                        if a != 0 {
                            row[px as usize] = blend(row[px as usize], line.color, a);
                        }
                    }
                }
                x += m.advance_width;
            }
        }
        self.lines = lines;
        let mark = mark(frame);
        for row in out.chunks_exact_mut(width) {
            let end = MARK_WIDTH.min(width);
            row[..end].fill(mark);
        }
    }
}
fn blend(under: u32, over: u32, a: u32) -> u32 {
    let one = |s: u32| {
        let (u, o) = (under >> s & 255, over >> s & 255);
        ((u * (255 - a) + o * a + 127) / 255) << s
    };
    one(0) | one(8) | one(16)
}
