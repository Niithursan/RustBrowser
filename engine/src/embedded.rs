//! Pages inside a page (`<iframe>`, `<object>`, `<embed>`): the engine never
//! fetches them. Their box keeps its place and holds a link to them. The box of a film
//! (`<video>`) keeps its place too, and holds what the page has for browsers that cannot
//! play it.

use crate::address::Base;
use crate::controls::{OwnHeight, OwnSize, Shrinks};
use crate::dom::{Document, Element, Namespace, NodeId};
use web_address::WebAddress;

/// What stands for an embedded page.
#[derive(Debug, PartialEq, Eq)]
pub struct Embedded<'a> {
    /// Its address as the page wrote it, if a link can lead there.
    pub address: Option<&'a str>,
    /// What the link says, or the box without one. `None` for a frame that has
    /// nothing to show.
    pub words: Option<String>,
}

/// How large its box is when the page does not say.
pub const OWN_SIZE: OwnSize = OwnSize {
    width: Some(300.0),
    height: Some(OwnHeight::Px(150.0)),
    ratio: None,
    centred: false,
    shrinks: Shrinks::Never,
};

pub fn is_film(element: &Element) -> bool {
    element.is(Namespace::Html, "video")
}

impl<'a> Embedded<'a> {
    /// What the element at `node` embeds, if it does. An `<object>` that is not
    /// clearly a page shows what is in it instead, if anything is.
    pub fn of(document: &'a Document, node: NodeId, base: &Base) -> Option<Embedded<'a>> {
        let element = document.element(node)?;
        if element.namespace != Namespace::Html {
            return None;
        }
        let (name, frame) = match element.name.as_str() {
            "iframe" if element.attribute("srcdoc").is_some() => {
                return Some(Embedded::unlinked(true));
            }
            "iframe" => ("src", true),
            "embed" => ("src", false),
            "object" => ("data", false),
            _ => return None,
        };
        let nothing = Embedded {
            address: None,
            words: None,
        };
        let written = element.attribute(name).unwrap_or_default();
        let kind = element.attribute("type").unwrap_or_default();
        let (embedded, page) = if let Some(kind) = data_type(written) {
            let page = frame || is_page_type(kind);
            (Embedded::unlinked(page), page)
        } else if let Some(leads) = opens(written, base) {
            let page = frame || is_page(kind, &leads);
            (Embedded::new(element, written, &leads, page), page)
        } else {
            return frame.then_some(nothing);
        };
        let instead = element.name == "object" && !page && has_contents(document, node);
        (!instead).then_some(embedded)
    }

    /// For what is written into the page itself, which no link can lead to.
    fn unlinked(page: bool) -> Embedded<'a> {
        let what = if page { "page" } else { "content" };
        Embedded {
            address: None,
            words: Some(format!("Embedded {what}")),
        }
    }

    fn new(element: &Element, address: &'a str, leads: &WebAddress, page: bool) -> Embedded<'a> {
        let title = element.attribute("title").unwrap_or_default();
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let what = if page { "page" } else { "content" };
        let name = if title.is_empty() {
            // What is asked of the page is long and says little.
            let end = leads.as_str().find(['?', '#']);
            leads.as_str()[..end.unwrap_or(leads.as_str().len())].to_owned()
        } else {
            title
        };
        Embedded {
            address: Some(address),
            words: Some(format!("Embedded {what}: {name}")),
        }
    }
}

/// The address written in an attribute, if it is one that a link could open.
fn opens(written: &str, base: &Base) -> Option<WebAddress> {
    if written.trim().is_empty() {
        return None;
    }
    let leads = base.resolve(written).ok()?;
    matches!(leads.scheme(), "https" | "http" | "rust-browser").then_some(leads)
}

/// The type of what a `data:` address holds.
fn data_type(written: &str) -> Option<&str> {
    let written = written.trim_start();
    let scheme = written.get(..5)?;
    let rest = written.get(5..)?;
    let end = rest.find([',', ';']).unwrap_or(rest.len());
    scheme.eq_ignore_ascii_case("data:").then(|| &rest[..end])
}

fn is_page_type(kind: &str) -> bool {
    let page = ["text/html", "application/xhtml+xml"];
    page.iter().any(|page| kind.eq_ignore_ascii_case(page))
}

/// Whether a type, or without one the name of the file, says that it is a page.
/// So does a name that tells nothing.
fn is_page(kind: &str, address: &WebAddress) -> bool {
    let kind = kind.split(';').next().unwrap_or_default().trim();
    if !kind.is_empty() {
        return is_page_type(kind);
    }
    let path = address.as_str().split(['?', '#']).next();
    let path = path.unwrap_or_default();
    let host_and_path = path.split_once("//").map_or(path, |(_, rest)| rest);
    let Some((_, file)) = host_and_path.rsplit_once('/') else {
        return true;
    };
    let pages = ["html", "htm", "xhtml", "php", "asp", "aspx", "jsp", "cgi"];
    file.rsplit_once('.')
        .is_none_or(|(_, end)| pages.iter().any(|page| end.eq_ignore_ascii_case(page)))
}

/// Whether an `<object>` holds something to show in its stead.
fn has_contents(document: &Document, node: NodeId) -> bool {
    document.nodes.children(node).any(|child| {
        let words = document.text(child).is_some_and(|t| !t.trim().is_empty());
        let name = document.element(child).map(|e| e.name.as_str());
        let never_shows = ["param", "script", "style", "template"];
        words || name.is_some_and(|name| !never_shows.contains(&name))
    })
}
