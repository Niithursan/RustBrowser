//! What the system engine showed for a saved page with scripts off, recorded once for each
//! copy. The own engine is compared with it.

use serde::{Deserialize, Serialize};

/// Where [`Measures`] lie in a page's folder.
pub const MEASURES: &str = "system-engine/measures.json";

/// The page area in screen pixels, and its zoom in percent. The display scale is 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub width: u32,
    pub height: u32,
    pub zoom: u32,
}

impl View {
    pub const WIDE: View = View {
        width: 1920,
        height: 1080,
        zoom: 100,
    };
    pub const NARROW: View = View {
        width: 960,
        ..View::WIDE
    };
    pub const ZOOMED: View = View {
        zoom: 150,
        ..View::WIDE
    };

    /// Where its recording lies in a page's folder.
    pub fn file(self) -> String {
        let View {
            width,
            height,
            zoom,
        } = self;
        format!("system-engine/{width}x{height}-{zoom}.json")
    }
}

/// The layout of a page in one view. Every place and size is in CSS pixels, from the top
/// left corner of the page as it is before anyone scrolls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recording {
    /// The version of WebView2.
    pub engine: String,
    pub view: View,
    #[serde(flatten)]
    pub layout: Layout,
}

/// What the script in `layout.js` finds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub title: String,
    pub quirks: bool,
    /// The page area without its scrollbar.
    pub area: [f64; 2],
    /// The whole page.
    pub page: [f64; 2],
    /// In the order of the page's HTML, which is also the order of copied text.
    pub texts: Vec<Text>,
    pub pictures: Vec<Picture>,
}

/// One text node. Text that the engine makes itself (bullets, `content`) and that of text
/// fields and lists to choose from is not in the recording. That of a `<button>` is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Text {
    /// The element it is in.
    pub element: String,
    /// The address, if it is in a link.
    pub link: Option<String>,
    /// The size of its letters. `None` in a closed `<details>`.
    pub size: Option<f64>,
    /// How well its first visible word stands out from the colours behind it, from 1 to 21
    /// (WCAG). `None` if no word shows, or if a colour is not a plain one.
    pub contrast: Option<f64>,
    /// Whether an element behind that word has a picture, which `contrast` leaves out. It
    /// may be only beside the word, such as the icon of a link to another site.
    pub over_picture: bool,
    /// Text without a place on the page, such as in a closed `<details>`, has only its
    /// words. A word that is broken over lines has an entry for each piece, and only the
    /// first of those has its letters.
    pub words: Vec<(String, Option<Place>)>,
}

/// Something the page shows, or tries to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// Left, top, width, height.
    pub at: [f64; 4],
    pub shown: Shown,
}

/// What a person sees at the middle of a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Shown {
    Yes,
    /// `visibility: hidden`, nothing of its opacity is left, or it has no size.
    Invisible,
    /// Cut off by something around it, for good or until someone scrolls inside that.
    Cut,
    /// Something else is in front of it.
    Covered,
    /// Beside the page, where nobody can scroll to.
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PictureKind {
    /// `<img>` and `<input type=image>`.
    Image,
    /// One of an element's background, not of its `::before` or `::after`.
    Background,
    /// An `<svg>` in the page itself.
    Drawing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Picture {
    pub kind: PictureKind,
    /// Empty for a drawing.
    pub address: String,
    pub alt: Option<String>,
    /// Its own size. `None` for one that is missing, and for the other kinds.
    pub own: Option<[f64; 2]>,
    pub place: Place,
}

/// What the system engine needs for the page. These change a little from run to run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measures {
    pub engine: String,
    /// The day, as `2026-12-26`.
    pub measured: String,
    /// At 100% and at 150% zoom.
    pub memory: Vec<Memory>,
    pub times: Times,
}

/// The private memory of all of the engine's processes, in MiB (issue #188).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub zoom: u32,
    /// What the page adds to a tab that showed nothing, once it no longer changes: the
    /// middle of `runs`. The own engine's budget.
    pub added: f64,
    /// The most it added while the page opened and scrolled from start to end.
    pub most: f64,
    pub runs: Vec<MemoryRun>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemoryRun {
    pub empty: f64,
    pub settled: f64,
    pub most: f64,
}

/// How often a page is opened for its times; the first does not count.
pub const OPENINGS: usize = 6;
/// How many steps are taken of each kind.
pub const STEPS: u32 = 100;
/// The zooms of the zoom steps, in both engines, as in `engine/tests/measure.rs`.
pub const ZOOMS: [f64; 18] = [
    1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0, 4.0, 3.0, 2.5, 2.0, 1.75, 1.5, 1.25, 1.1,
];

/// In milliseconds, until the picture that shows it is ready (issue #195).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Times {
    /// The middle of several runs, with every file at hand.
    pub first_show: f64,
    pub complete: f64,
    pub resize: Steps,
    pub zoom: Steps,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Steps {
    pub count: usize,
    /// What half of the steps stayed within, and what 95 of 100 did.
    pub half: f64,
    pub most: f64,
}

/// A time as precisely as it says anything.
pub fn tenths(number: f64) -> f64 {
    (number * 10.0).round() / 10.0
}

/// The middle one by size, or the larger of the two in the middle.
pub fn middle(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut values: Vec<f64> = values.into_iter().collect();
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(f64::NAN)
}

impl Steps {
    pub fn of(mut times: Vec<f64>) -> Steps {
        times.sort_by(f64::total_cmp);
        let within = |share: usize| {
            let at = (times.len() * share).div_ceil(100).max(1) - 1;
            times.get(at).copied().unwrap_or(f64::NAN)
        };
        Steps {
            count: times.len(),
            half: within(50),
            most: within(95),
        }
    }
}

impl Memory {
    pub fn of(zoom: u32, runs: Vec<MemoryRun>) -> Memory {
        let added = |to: fn(&MemoryRun) -> f64| {
            (middle(runs.iter().map(|run| to(run) - run.empty)) * 10.0).round() / 10.0
        };
        Memory {
            zoom,
            added: added(|run| run.settled),
            most: added(|run| run.most),
            runs,
        }
    }
}

/// Where two recordings of a page differ, at most ten of them. This has text of the page.
pub fn differences(one: &Recording, other: &Recording) -> Vec<String> {
    let mut found = Vec::new();
    let mut compare = |what: String, a: String, b: String| {
        if a != b && found.len() < 10 {
            found.push(format!("{what}: {a} and {b}"));
        }
    };
    compare("engine".into(), one.engine.clone(), other.engine.clone());
    compare(
        "view".into(),
        format!("{:?}", one.view),
        format!("{:?}", other.view),
    );
    let (one, other) = (&one.layout, &other.layout);
    let facts = |layout: &Layout| {
        let Layout {
            title,
            quirks,
            area,
            page,
            texts,
            pictures,
        } = layout;
        let counts = (texts.len(), pictures.len());
        format!("{title:?}, quirks {quirks}, area {area:?}, page {page:?}, {counts:?} parts")
    };
    compare("page".into(), facts(one), facts(other));
    for (number, (a, b)) in one.texts.iter().zip(&other.texts).enumerate() {
        if a != b {
            compare(format!("text {number}"), format!("{a:?}"), format!("{b:?}"));
        }
    }
    for (number, (a, b)) in one.pictures.iter().zip(&other.pictures).enumerate() {
        if a != b {
            compare(
                format!("picture {number}"),
                format!("{a:?}"),
                format!("{b:?}"),
            );
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_say_what_half_and_95_of_100_stayed_within() {
        let steps = Steps::of((1..=100).rev().map(f64::from).collect());
        assert_eq!((steps.count, steps.half, steps.most), (100, 50.0, 95.0));
        let one = Steps::of(vec![7.0]);
        assert_eq!((one.half, one.most), (7.0, 7.0));
    }

    #[test]
    fn memory_is_what_the_page_adds_in_the_middle_run() {
        let run = |empty, settled, most| MemoryRun {
            empty,
            settled,
            most,
        };
        let runs = vec![
            run(100.0, 150.0, 160.0),
            run(110.0, 150.0, 190.0),
            run(90.0, 190.0, 191.0),
        ];
        let memory = Memory::of(150, runs);
        assert_eq!((memory.added, memory.most), (50.0, 80.0));
    }

    #[test]
    fn a_recording_is_read_back_and_a_moved_word_is_a_difference() {
        let place = Place {
            at: [1.0, 2.5, 3.0, 4.0],
            shown: Shown::Yes,
        };
        let text = Text {
            element: "p".into(),
            link: None,
            size: Some(16.0),
            contrast: Some(21.0),
            over_picture: false,
            words: vec![("Word".into(), Some(place)), ("gone".into(), None)],
        };
        let recording = Recording {
            engine: "1".into(),
            view: View::ZOOMED,
            layout: Layout {
                title: "T".into(),
                quirks: false,
                area: [1905.0, 1080.0],
                page: [1905.0, 2000.0],
                texts: vec![text],
                pictures: vec![],
            },
        };
        let json = serde_json::to_string(&recording).unwrap();
        let mut again: Recording = serde_json::from_str(&json).unwrap();
        assert_eq!(differences(&recording, &again), Vec::<String>::new());
        again.layout.texts[0].words[0].1.as_mut().unwrap().at[0] += 0.02;
        assert_eq!(differences(&recording, &again).len(), 1);
    }
}
