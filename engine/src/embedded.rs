//! Pages inside a page (`<iframe>`, `<object>`, `<embed>`): the engine never
//! fetches them. Their box keeps its place and holds a link to them.

use crate::address::Base;
use crate::controls::{OwnHeight, OwnSize};
use crate::dom::{Document, Element, Namespace, NodeId};
use web_address::WebAddress;

/// What stands for an embedded page.
#[derive(Debug, PartialEq, Eq)]
pub struct Embedded<'a> {
    /// Its address as the page wrote it, if a link can lead there.
    pub address: Option<&'a str>,
    /// What the link says. `None` for a box that would show nothing anyway.
    pub words: Option<String>,
}

/// How large its box is when the page does not say.
pub const OWN_SIZE: OwnSize = OwnSize {
    width: Some(300.0),
    height: Some(OwnHeight::Px(150.0)),
    centred: false,
};

impl<'a> Embedded<'a> {
    /// What the element at `node` embeds, if it does. An `<object>` that is not
    /// clearly a page shows what is in it instead, if anything is.
    pub fn of(document: &'a Document, node: NodeId, base: &Base) -> Option<Embedded<'a>> {
        let element = document.element(node)?;
        if element.namespace != Namespace::Html {
            return None;
        }
        let kind = element.attribute("type").unwrap_or_default();
        match element.name.as_str() {
            "iframe" if element.attribute("srcdoc").is_some() => Some(Embedded {
                address: None,
                words: Some("Embedded page".to_owned()),
            }),
            "iframe" => Some(link(element, "src", base).map_or(
                Embedded {
                    address: None,
                    words: None,
                },
                |(address, leads)| Embedded::new(element, address, &leads, true),
            )),
            "embed" => {
                let (address, leads) = link(element, "src", base)?;
                let page = is_page(kind, &leads);
                Some(Embedded::new(element, address, &leads, page))
            }
            "object" => {
                let (address, leads) = link(element, "data", base)?;
                let page = is_page(kind, &leads);
                (page || !has_contents(document, node))
                    .then(|| Embedded::new(element, address, &leads, page))
            }
            _ => None,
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

/// The address in an attribute, as written and as read, if it is one that a
/// link could open.
fn link<'a>(element: &'a Element, name: &str, base: &Base) -> Option<(&'a str, WebAddress)> {
    let written = element.attribute(name).filter(|a| !a.trim().is_empty())?;
    let leads = base.resolve(written).ok()?;
    let opens = matches!(leads.scheme(), "https" | "http" | "rust-browser");
    opens.then_some((written, leads))
}

/// Whether a type, or without one the name of the file, says that it is a page.
fn is_page(kind: &str, address: &WebAddress) -> bool {
    let kind = kind.split(';').next().unwrap_or_default().trim();
    if !kind.is_empty() {
        let page = ["text/html", "application/xhtml+xml"];
        return page.iter().any(|page| kind.eq_ignore_ascii_case(page));
    }
    let path = address.as_str().split(['?', '#']).next();
    let path = path.unwrap_or_default().to_ascii_lowercase();
    [".html", ".htm", ".xhtml"]
        .iter()
        .any(|end| path.ends_with(end))
}

/// Whether an `<object>` holds something to show in its stead.
fn has_contents(document: &Document, node: NodeId) -> bool {
    document.nodes.children(node).any(|child| {
        let words = document.text(child).is_some_and(|t| !t.trim().is_empty());
        let name = document.element(child).map(|e| e.name.as_str());
        words || name.is_some_and(|name| name != "param")
    })
}
