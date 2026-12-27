//! What the addresses written on a page or in a style sheet lead to.

use crate::dom::{Document, Element, Namespace};
use std::sync::Arc;
use web_address::{Refused, WebAddress, refresh};

/// What addresses are resolved against. Without one, as for the browser's own
/// style sheet, only absolute addresses lead anywhere.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Base(Option<Arc<WebAddress>>);

impl Base {
    /// The base of a style sheet, or of a page without a `<base>`.
    pub fn at(address: &str) -> Base {
        Base(WebAddress::parse(address).ok().map(Arc::new))
    }

    /// The base of the page at `address`: its first `<base>` with an `href`, if
    /// that may be one, or else the address itself.
    pub fn of_page(document: &Document, address: &str) -> Base {
        let page = Base::at(address);
        let written = document.in_order().into_iter().find_map(|(id, _)| {
            let element = document.element(id)?;
            let is_base = element.is(Namespace::Html, "base");
            element.attribute("href").filter(|_| is_base)
        });
        written.map_or(page.clone(), |written| page.with(written))
    }

    /// The base of this page when its first `<base>` leads to `written`.
    pub fn with(&self, written: &str) -> Base {
        match self.resolve(written) {
            // Nothing beside a file on the computer ever opens, and the library
            // panics in debug builds on some relative addresses there.
            Ok(base) if base.scheme() == "file" => Base::default(),
            Ok(base) if !matches!(base.scheme(), "data" | "javascript") => {
                Base(Some(Arc::new(base)))
            }
            _ => self.clone(),
        }
    }

    /// The address a link leads to.
    pub fn resolve(&self, written: &str) -> Result<WebAddress, Refused> {
        match &self.0 {
            Some(base) => base.resolve(written),
            None => WebAddress::parse(written),
        }
    }

    /// Where this `<meta>` would forward the page at `page` to. `None` if it is for
    /// something else, only loads the page again or names no address that can be read.
    pub fn forward(&self, meta: &Element, page: &Base) -> Option<String> {
        let kind = meta.attribute("http-equiv")?;
        if !kind.eq_ignore_ascii_case("refresh") {
            return None;
        }
        let address = refresh::address_in(meta.attribute("content")?)?;
        let address = self.resolve(address).ok()?;
        let is_page = |page: &Arc<WebAddress>| address.is_same_page(page);
        (!page.0.as_ref().is_some_and(is_page)).then(|| address.as_str().to_owned())
    }

    /// The address of a style sheet or picture to ask for. `None` if there can be no such
    /// file, which then counts as missing. Only pictures may be in a `data:` address, and
    /// those never come here.
    pub fn file(&self, written: &str) -> Option<String> {
        // It would be the page or style sheet itself.
        if written.is_empty() {
            return None;
        }
        let address = self.resolve(written).ok()?.without_fragment();
        if address.scheme() == "data" {
            return None;
        }
        Some(address.as_str().to_owned())
    }
}
