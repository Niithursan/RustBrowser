//! Which file an `<img>` in a `<picture>` shows: the first `<source>` before it whose type
//! the engine has and whose media holds, as the HTML standard says. A `srcset` counts only
//! where it names a picture for a screen of ordinary density.

use super::Ignored;
use super::media::MediaList;
use crate::Viewport;
use crate::css::parser;
use crate::dom::{Document, Element, Namespace, NodeId};
use crate::image;
use std::collections::HashMap;

/// How many children of a `<picture>` before the `<img>` are looked at. Without a limit,
/// one with as many pictures as sources would take a time that grows with both.
const MOST_LOOKED_AT: usize = 64;

/// What the `media` attributes that go by the page area said when the styles were made,
/// by what is written in them.
#[derive(Clone, Debug, Default)]
pub struct SourceMedia(HashMap<String, (MediaList, bool)>);

impl SourceMedia {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether each says the same in another page area.
    pub fn same_in(&self, viewport: Viewport) -> bool {
        let mut all = self.0.values();
        all.all(|(list, held)| list.holds(viewport) == *held)
    }

    /// About how much memory they take.
    pub fn memory(&self) -> usize {
        let one = |(written, (list, _)): (&String, &(MediaList, bool))| {
            size_of::<(String, (MediaList, bool))>() + written.len() + list.memory()
        };
        self.0.iter().map(one).sum()
    }

    fn holds(&mut self, written: &str, viewport: Viewport, ignored: &mut Ignored) -> bool {
        if let Some((_, held)) = self.0.get(written) {
            return *held;
        }
        let list = MediaList::read(&parser::component_values(written), ignored);
        let held = list.holds(viewport);
        if matches!(list, MediaList::GoesByArea(_)) {
            self.0.insert(written.to_owned(), (list, held));
        }
        held
    }
}

/// The `<source>` that the `<img>` at `node` takes its file from, if it is not its own.
pub fn chosen(
    document: &Document,
    node: NodeId,
    viewport: Viewport,
    media: &mut SourceMedia,
    ignored: &mut Ignored,
) -> Option<NodeId> {
    if !document.element(node)?.is(Namespace::Html, "img") {
        return None;
    }
    let holder = document.nodes.get(node)?.parent?;
    if !document.element(holder)?.is(Namespace::Html, "picture") {
        return None;
    }
    let mut next = document.nodes.get(holder)?.first_child;
    for _ in 0..MOST_LOOKED_AT {
        let at = next.filter(|at| *at != node)?;
        next = document.nodes.get(at)?.next_sibling;
        let Some(source) = document.element(at) else {
            continue;
        };
        if source.is(Namespace::Html, "source")
            && address(source).is_some()
            && source.attribute("type").is_none_or(has_type)
            && source
                .attribute("media")
                .is_none_or(|written| media.holds(written, viewport, ignored))
        {
            return Some(at);
        }
    }
    None
}

/// Whether the engine has pictures of a type. No type says nothing.
fn has_type(written: &str) -> bool {
    let kind = written.split(';').next().unwrap_or_default();
    let kind = kind.trim().to_ascii_lowercase();
    kind.is_empty() || image::is_our_type(&kind)
}

/// The address in the `srcset` of a `<source>` that is for one screen pixel in a CSS pixel.
pub fn address(source: &Element) -> Option<&str> {
    let is_space = |c: char| c.is_ascii_whitespace();
    let mut rest = source.attribute("srcset")?;
    loop {
        rest = rest.trim_start_matches(|c| is_space(c) || c == ',');
        if rest.is_empty() {
            return None;
        }
        let (written, after) = rest.split_at(rest.find(is_space).unwrap_or(rest.len()));
        let address = written.trim_end_matches(',');
        // A comma right after an address ends what is said about it.
        let (about, after) = if address.len() < written.len() {
            ("", after)
        } else {
            after.split_at(after.find(',').unwrap_or(after.len()))
        };
        let density = about.trim().strip_suffix('x').map(str::parse::<f32>);
        if about.trim().is_empty() || density == Some(Ok(1.0)) {
            return Some(address);
        }
        rest = after;
    }
}
