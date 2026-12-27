//! Opens a saved page in the own engine, from its files alone, and says what a person sees
//! of it in the same terms as the system engine's recording.

use crate::folder::Got;
use crate::recording::{Layout, Picture, PictureKind, Place, Shown, Text, View};
use own_engine::{
    Delivery, Drawn, EmptyBoxes, Event, FileKind, Fonts, Input, Notice, Page, SeenPage, SeenPlace,
    SeenWord, Sent, Sight, Viewport,
};
use request_rules::content_type::{self, Declared};
use request_rules::first_bytes;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

/// How wide the browser makes a scrollbar at a display scale of 1 (`src/page_area.rs`).
pub(crate) const SCROLLBAR: u32 = 15;
/// The kinds of picture the own engine has.
const PICTURES: [&str; 4] = ["image/png", "image/jpeg", "image/jpg", "image/gif"];

/// What the own engine showed for a page.
#[derive(Clone, Debug)]
pub struct Opened {
    pub layout: Layout,
    /// For each of the layout's texts.
    pub notes: Vec<Note>,
    /// For each of the layout's pictures, how much of it is cut off, from 0 to 1.
    pub cut_pictures: Vec<f64>,
    /// The addresses of pictures of a kind the own engine does not have, such as SVG. They only
    /// keep their space (issue #187).
    pub other_pictures: HashSet<String>,
    /// The addresses of pictures for which the page does not give both a width and a height.
    pub unsized_pictures: HashSet<String>,
    /// All of the page was read, laid out and drawn.
    pub is_whole: bool,
}

/// What a recording does not say of a text.
#[derive(Clone, Debug)]
pub struct Note {
    pub in_footer: bool,
    /// For each entry of the text's words.
    pub words: Vec<WordNote>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WordNote {
    pub boxes: EmptyBoxes,
    /// How much of it is cut off, from 0 to 1.
    pub cut: f64,
    /// How much of it is still cut off once the boxes around it are scrolled to it.
    pub cut_for_good: f64,
}

/// The shipped fonts, from `engine/fonts/`.
pub fn fonts() -> Result<Fonts, String> {
    Fonts::from_folder(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../fonts")))
}

/// Opens the page whose files these are, the page itself first. `None` if there is no page
/// or nothing of it is drawn.
pub fn open(files: &[Got], view: View, fonts: Fonts) -> Option<Opened> {
    let mut live = Live::open(files, view, fonts, [0.0; 2])?;
    let other_pictures = files.iter().filter(|file| is_other_picture(file));
    let other_pictures = other_pictures.map(|file| file.address.clone()).collect();
    Some(Opened {
        other_pictures,
        ..live.look()?
    })
}

/// A saved page that is open in the own engine and can be used.
pub(crate) struct Live<'a> {
    pub page: Page,
    files: HashMap<&'a str, &'a Got>,
    view: View,
    picture: own_engine::Picture,
    is_whole: bool,
    /// How far to the right and down it is scrolled, as the browser hears it.
    pub scroll: [f32; 2],
}

impl<'a> Live<'a> {
    /// Opens the page where it was left, once all of it is there.
    pub fn open(files: &'a [Got], view: View, fonts: Fonts, scroll: [f32; 2]) -> Option<Live<'a>> {
        let first = files.first()?;
        let mut live = Live {
            page: Page::open(address(first), sent(first, "text/html"), fonts),
            files: files.iter().map(|f| (f.address.as_str(), f)).collect(),
            view,
            picture: own_engine::Picture::new(view.width, view.height)?,
            is_whole: true,
            scroll,
        };
        live.page.start_at(scroll[0], scroll[1]);
        live.set_view();
        // Nobody looks while it loads, so there are no drafts.
        live.page.set_hidden(true);
        live.page.add(&first.bytes);
        live.page.end();
        live.work();
        live.page.set_hidden(false);
        live.draw()?;
        Some(live)
    }

    fn set_view(&mut self) {
        self.page.set_viewport(Viewport {
            width: self.view.width,
            height: self.view.height,
            scale: self.view.zoom as f32 / 100.0,
            scrollbar: SCROLLBAR,
        });
    }

    /// Zooms the page as the browser does.
    pub fn zoom(&mut self, zoom: u32) -> Option<()> {
        self.view.zoom = zoom;
        self.set_view();
        self.draw()
    }

    /// Draws the page and lets it finish what that leaves to do.
    pub fn draw(&mut self) -> Option<()> {
        self.is_whole &= self.page.draw(&mut self.picture)? == Drawn::Complete;
        self.work();
        Some(())
    }

    /// Gives the page input and returns what it asks of the browser.
    pub fn input(&mut self, input: Input) -> Vec<Event> {
        let events = self.page.input(input);
        for event in &events {
            self.hear(event);
        }
        events
    }

    /// Goes to a part of the page, or back to where it was, as the browser asks for it.
    pub fn go(&mut self, address: &str, to: Option<f32>) {
        if let Some(to) = self.page.go_to(address, to.map(|y| [0.0, y])) {
            self.scroll = to;
        }
        // It reports this if it does not reach that far.
        self.input(Input::Focus(true));
        while let Some(event) = self.page.next_event() {
            self.hear(&event);
        }
    }

    /// What a person sees of the page, whatever it is scrolled to.
    pub fn look(&mut self) -> Option<Opened> {
        let seen = self.page.seen()?;
        Some(Opened {
            is_whole: self.is_whole,
            ..opened(seen)
        })
    }

    fn hear(&mut self, event: &Event) {
        if let Event::Scrolled { x, y } = *event {
            self.scroll = [x, y];
        }
    }

    /// Lets the page do all there is to do.
    fn work(&mut self) {
        loop {
            let has_more = self.page.work(Duration::from_secs(1));
            let mut is_quiet = true;
            while let Some(event) = self.page.next_event() {
                is_quiet = false;
                self.hear(&event);
                match event {
                    Event::Wanted(wanted) => {
                        let file = self.files.get(wanted.address.as_str());
                        // The system engine was told that one which is not there failed.
                        let delivery =
                            file.map_or(Delivery::Failed, |file| deliver(file, wanted.kind));
                        self.page.deliver(wanted.file, delivery);
                    }
                    Event::Notice(
                        Notice::TooLarge
                        | Notice::BrokenStructure
                        | Notice::Incomplete
                        | Notice::FilesLeftOut,
                    ) => self.is_whole = false,
                    _ => {}
                }
            }
            if !has_more && is_quiet {
                return;
            }
        }
    }
}

/// What the browser hands the page of a file: a style sheet by its declared type, a picture
/// by its first bytes, as in `request-rules/`.
pub(crate) fn deliver(file: &Got, kind: FileKind) -> Delivery {
    if file.status != 200 {
        return Delivery::Missing;
    }
    match kind {
        FileKind::StyleSheet if declared(file, "text/css").is_some() => Delivery::StyleSheet {
            address: address(file).to_owned(),
            sent: sent(file, "text/css"),
            bytes: file.bytes.clone(),
        },
        FileKind::Picture => match file.unpacked() {
            Ok(bytes) if first_bytes::is_picture(&bytes) == Some(true) => Delivery::Picture(bytes),
            _ => Delivery::Missing,
        },
        FileKind::StyleSheet => Delivery::Missing,
    }
}

/// Whether it is a picture of a kind the own engine does not have, by what its server says
/// and not by its contents: a damaged PNG is none.
fn is_other_picture(file: &Got) -> bool {
    let kind = file.header("content-type").unwrap_or_default();
    let is_picture = kind.trim_start().to_ascii_lowercase().starts_with("image/");
    let is_ours = PICTURES.iter().any(|ours| declared(file, ours).is_some());
    file.status == 200 && is_picture && !is_ours
}

pub(crate) fn address(file: &Got) -> &str {
    file.moved_to.as_ref().unwrap_or(&file.address)
}

/// What its server says of its contents, if they are of this type.
fn declared(file: &Got, kind: &str) -> Option<Declared> {
    let header = file.header("content-type").map(str::as_bytes);
    content_type::only(kind, header.into_iter())
}

pub(crate) fn sent(file: &Got, kind: &str) -> Sent {
    let packing = file.header("content-encoding").map(str::trim);
    Sent {
        encoding: declared(file, kind).and_then(|declared| declared.charset),
        gzip: matches!(packing, Some("gzip" | "x-gzip")),
    }
}

fn opened(seen: SeenPage) -> Opened {
    let (mut texts, mut notes) = (Vec::new(), Vec::new());
    for text in seen.texts {
        notes.push(Note {
            in_footer: text.in_footer,
            words: text.words.iter().map(note).collect(),
        });
        let words = text.words.into_iter();
        texts.push(Text {
            element: text.element,
            link: text.link,
            size: Some(text.size.into()),
            contrast: text.contrast.map(f64::from),
            over_picture: text.over_picture,
            words: words
                .map(|word| (word.text, word.place.map(place)))
                .collect(),
        });
    }
    let cut_pictures = seen.pictures.iter().map(|picture| picture.place.cut.into());
    let cut_pictures = cut_pictures.collect();
    let pictures = seen.pictures.into_iter().map(|picture| Picture {
        kind: PictureKind::Image,
        address: picture.address,
        alt: picture.alt,
        own: picture.own.map(|size| size.map(f64::from)),
        place: place(picture.place),
    });
    Opened {
        layout: Layout {
            title: String::new(),
            quirks: seen.quirks,
            area: seen.area.map(f64::from),
            page: seen.page.map(f64::from),
            texts,
            pictures: pictures.collect(),
        },
        notes,
        cut_pictures,
        other_pictures: HashSet::new(),
        unsized_pictures: seen.unsized_pictures.into_iter().collect(),
        is_whole: true,
    }
}

fn note(word: &SeenWord) -> WordNote {
    WordNote {
        boxes: word.boxes,
        cut: word.place.map_or(0.0, |place| place.cut.into()),
        cut_for_good: word.place.map_or(0.0, |place| place.cut_for_good.into()),
    }
}

fn place(place: SeenPlace) -> Place {
    Place {
        at: place.at.map(f64::from),
        shown: match place.sight {
            Sight::Shown => Shown::Yes,
            Sight::Invisible => Shown::Invisible,
            Sight::Cut => Shown::Cut,
            Sight::Covered => Shown::Covered,
            Sight::Outside => Shown::Outside,
        },
    }
}
