//! Opens a saved page in the own engine, from its files alone, and says what a person sees
//! of it in the same terms as the system engine's recording.

use crate::folder::Got;
use crate::recording::{Layout, Picture, PictureKind, Place, Shown, Text, View};
use own_engine::{
    Delivery, Drawn, EmptyBoxes, Event, FileKind, Fonts, Notice, Page, SeenPage, SeenPlace, Sent,
    Sight, Viewport,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

/// How wide the browser makes a scrollbar at a display scale of 1 (`src/page_area.rs`).
const SCROLLBAR: u32 = 15;
/// The formats milestone 2 has. Files of others are refused before they reach a page.
const PICTURES: [&[u8]; 4] = [b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff", b"GIF87a", b"GIF89a"];

/// What the own engine showed for a page.
#[derive(Clone, Debug)]
pub struct Opened {
    pub layout: Layout,
    /// For each of the layout's texts.
    pub notes: Vec<Note>,
    /// The addresses of pictures of a kind the engine does not have, such as SVG. They only
    /// keep their space (issue #187).
    pub other_pictures: HashSet<String>,
    /// All of the page was read, laid out and drawn.
    pub is_whole: bool,
}

/// What a recording does not say.
#[derive(Clone, Debug)]
pub struct Note {
    pub in_footer: bool,
    /// For each entry of the text's words.
    pub boxes: Vec<EmptyBoxes>,
}

/// The shipped fonts, from `engine/fonts/`.
pub fn fonts() -> Result<Fonts, String> {
    let folder = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../fonts"));
    let mut files = Fonts::NAMES.map(|_| Vec::new());
    for (file, name) in files.iter_mut().zip(Fonts::NAMES) {
        *file = std::fs::read(folder.join(name)).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(Fonts::new(files))
}

/// Opens the page whose files these are, the page itself first. `None` if there is no page
/// or nothing of it is drawn.
pub fn open(files: &[Got], view: View, fonts: Fonts) -> Option<Opened> {
    let first = files.first()?;
    let by_address: HashMap<&str, &Got> = files.iter().map(|f| (f.address.as_str(), f)).collect();
    let mut page = Page::open(address(first), sent(first), fonts);
    page.set_viewport(Viewport {
        width: view.width,
        height: view.height,
        scale: view.zoom as f32 / 100.0,
        scrollbar: SCROLLBAR,
    });
    // Nobody looks while it loads, so there are no drafts.
    page.set_hidden(true);
    page.add(&first.bytes);
    page.end();
    let mut is_whole = work(&mut page, &by_address);
    page.set_hidden(false);
    let mut picture = own_engine::Picture::new(view.width, view.height)?;
    is_whole &= page.draw(&mut picture)? == Drawn::Complete;
    is_whole &= work(&mut page, &by_address);
    let other_pictures = files.iter().filter(|file| is_other_picture(file));
    let other_pictures = other_pictures.map(|file| file.address.clone()).collect();
    Some(Opened {
        other_pictures,
        is_whole,
        ..opened(page.seen()?)
    })
}

/// Lets the page do all there is to do. False if it could not take in all that came.
fn work(page: &mut Page, files: &HashMap<&str, &Got>) -> bool {
    let mut is_whole = true;
    loop {
        let has_more = page.work(Duration::from_secs(1));
        let mut is_quiet = true;
        while let Some(event) = page.next_event() {
            is_quiet = false;
            match event {
                Event::Wanted(wanted) => {
                    let file = files.get(wanted.address.as_str());
                    let delivery = file.map_or(Delivery::Missing, |f| deliver(f, wanted.kind));
                    page.deliver(wanted.file, delivery);
                }
                Event::Notice(
                    Notice::TooLarge
                    | Notice::BrokenStructure
                    | Notice::Incomplete
                    | Notice::FilesLeftOut,
                ) => is_whole = false,
                _ => {}
            }
        }
        if !has_more && is_quiet {
            return is_whole;
        }
    }
}

/// What the browser hands the page of a file, by its rules for each kind.
fn deliver(file: &Got, kind: FileKind) -> Delivery {
    if file.status != 200 {
        return Delivery::Missing;
    }
    match kind {
        FileKind::StyleSheet if content_type(file) == "text/css" => Delivery::StyleSheet {
            address: address(file).to_owned(),
            sent: sent(file),
            bytes: file.bytes.clone(),
        },
        FileKind::Picture => match file.unpacked() {
            Ok(bytes) if is_known_picture(&bytes) => Delivery::Picture(bytes),
            _ => Delivery::Missing,
        },
        FileKind::StyleSheet => Delivery::Missing,
    }
}

fn is_known_picture(bytes: &[u8]) -> bool {
    PICTURES.iter().any(|start| bytes.starts_with(start))
}

fn is_other_picture(file: &Got) -> bool {
    file.status == 200
        && content_type(file).starts_with("image/")
        && !file.unpacked().is_ok_and(|bytes| is_known_picture(&bytes))
}

fn address(file: &Got) -> &str {
    file.moved_to.as_ref().unwrap_or(&file.address)
}

fn content_type(file: &Got) -> String {
    let kind = file.header("content-type").unwrap_or_default().split(';');
    let kind = kind.map(str::trim).next().unwrap_or_default();
    kind.to_ascii_lowercase()
}

fn sent(file: &Got) -> Sent {
    let packing = file.header("content-encoding").map(str::trim);
    let parameters = file.header("content-type").unwrap_or_default().split(';');
    let charset = parameters.skip(1).find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        let is_charset = name.trim().eq_ignore_ascii_case("charset");
        is_charset.then(|| value.trim().trim_matches('"').to_owned())
    });
    Sent {
        encoding: charset,
        gzip: matches!(packing, Some("gzip" | "x-gzip")),
    }
}

fn opened(seen: SeenPage) -> Opened {
    let (mut texts, mut notes) = (Vec::new(), Vec::new());
    for text in seen.texts {
        notes.push(Note {
            in_footer: text.in_footer,
            boxes: text.words.iter().map(|word| word.boxes).collect(),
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
        other_pictures: HashSet::new(),
        is_whole: true,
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
