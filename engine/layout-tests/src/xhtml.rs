//! Reads XHTML and other XML pages into a page tree. The engine reads only
//! HTML; most of the CSS 2 tests are XHTML files.

use own_engine::{ElementKind, Tree};
use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{PrefixDeclaration, ResolveResult};

// The references a page with an XHTML doctype may use: the engine's table has
// them all.
#[path = "../../src/html/entities.rs"]
#[allow(dead_code)]
mod entities;

/// Builds the tree of a page. At the first error in the XML the page ends, with
/// what came before it.
pub fn read(text: &str) -> Tree {
    let mut tree = Tree::default();
    let mut reader = NsReader::from_str(text);
    // The text since the last tag, which becomes one node.
    let mut run = String::new();
    while let Ok((namespace, event)) = reader.read_resolved_event() {
        match &event {
            Event::Text(text) => match text.decode() {
                Ok(text) => run.push_str(&text.replace("\r\n", "\n").replace('\r', "\n")),
                Err(_) => break,
            },
            Event::CData(text) => match text.decode() {
                Ok(text) => run.push_str(&text.replace("\r\n", "\n").replace('\r', "\n")),
                Err(_) => break,
            },
            Event::GeneralRef(name) => match name.decode().ok().and_then(|name| reference(&name)) {
                Some(text) => run.push_str(&text),
                None => break,
            },
            Event::Start(_) | Event::Empty(_) | Event::End(_) | Event::Eof => {
                if !run.is_empty() {
                    tree.text(&std::mem::take(&mut run));
                }
                if let Event::Start(tag) | Event::Empty(tag) = &event {
                    let kind = match namespace {
                        ResolveResult::Bound(name) if name.0 == b"http://www.w3.org/2000/svg" => {
                            ElementKind::Svg
                        }
                        ResolveResult::Bound(name)
                            if name.0 == b"http://www.w3.org/1998/Math/MathML" =>
                        {
                            ElementKind::MathMl
                        }
                        // Elements of other languages are taken for unknown HTML
                        // ones: the engine keeps no other namespaces.
                        _ => ElementKind::Html,
                    };
                    let Some(attributes) = attributes(tag) else {
                        break;
                    };
                    let name = String::from_utf8_lossy(tag.local_name().as_ref()).into_owned();
                    tree.open(kind, &name, attributes);
                }
                match event {
                    Event::Empty(_) | Event::End(_) => tree.close(),
                    Event::Eof => return tree,
                    _ => {}
                }
            }
            Event::Comment(_) | Event::PI(_) | Event::Decl(_) | Event::DocType(_) => {}
        }
    }
    if !run.is_empty() {
        tree.text(&run);
    }
    tree
}

/// A tag's attributes by their local names, or `None` if they are malformed.
/// Those of a language of their own, such as `xml:lang`, are left out.
fn attributes(tag: &BytesStart<'_>) -> Option<Vec<(String, String)>> {
    let mut attributes = Vec::new();
    for attribute in tag.attributes() {
        let attribute = attribute.ok()?;
        let key = attribute.key;
        if key.prefix().is_some()
            || matches!(key.as_namespace_binding(), Some(PrefixDeclaration::Default))
        {
            continue;
        }
        let value = std::str::from_utf8(&attribute.value).ok()?;
        let name = std::str::from_utf8(key.as_ref()).ok()?;
        attributes.push((name.to_owned(), attribute_value(value)?));
    }
    Some(attributes)
}

/// An attribute's value: references replaced, and white space turned into
/// spaces as XML says.
fn attribute_value(value: &str) -> Option<String> {
    let value = value.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ");
    let mut out = String::with_capacity(value.len());
    let mut rest = value.as_str();
    while let Some((before, after)) = rest.split_once('&') {
        let (name, after) = after.split_once(';')?;
        out.push_str(before);
        out.push_str(&reference(name)?);
        rest = after;
    }
    out.push_str(rest);
    Some(out)
}

/// What `&name;` stands for.
fn reference(name: &str) -> Option<String> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix('x') {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return Some(char::from_u32(code)?.to_string());
    }
    if name == "apos" {
        return Some("'".to_owned());
    }
    let (name, all) = (format!("{name};"), &entities::NAMED);
    let at = all
        .binary_search_by_key(&name.as_str(), |(n, _, _)| n)
        .ok()?;
    let (_, first, second) = all[at];
    let second = Some(second).filter(|&code| code != 0);
    let codes = [Some(first), second].into_iter().flatten();
    codes.map(char::from_u32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use own_engine::{Drawn, Event, Page, Picture, Resources, Viewport};

    fn page(text: &str) -> Page {
        Page::from_tree(read(text), "test:/page.xht", Resources::default())
    }

    fn title(inside: &str) -> Option<Event> {
        let text = format!(
            "<?xml version='1.0'?><!DOCTYPE html PUBLIC 'a' 'b'>\
             <h:html xmlns:h='http://www.w3.org/1999/xhtml'><h:title>{inside}</h:title></h:html>"
        );
        page(&text).next_event()
    }

    #[test]
    fn references_and_cdata_are_text() {
        let is = |title: &str| Some(Event::Title(title.into()));
        assert_eq!(
            title("a &lt;&#65;&#x42;&apos;&eacute;<![CDATA[<b>&lt;]]>"),
            is("a <AB'\u{e9}<b>&lt;")
        );
        // The page ends at the first mistake, with what came before it.
        assert_eq!(title("a &unknown; b"), is("a"));
        assert_eq!(title("a</b> c"), is("a"));
    }

    #[test]
    fn attributes_lose_their_references() {
        let text = "<html xmlns='http://www.w3.org/1999/xhtml'>\
            <style>p[title='a &amp; \u{e9} b'] { background: url(x.png) }</style>\
            <p xml:lang='en' title='a &amp;&#32;&eacute;\nb'>x</p></html>";
        assert_eq!(page(text).missing_files(), ["test:/x.png"]);
    }

    #[test]
    fn deep_pages_are_kept_within_the_engines_depth() {
        let deep = "<b>".repeat(5000) + "x" + &"</b>".repeat(5000);
        let mut page = page(&deep);
        assert!(page.set_viewport(Viewport {
            width: 8,
            height: 8,
            scale: 1.0
        }));
        let mut picture = Picture::new(8, 8).unwrap();
        assert_eq!(page.draw(&mut picture), Some(Drawn::Complete));
    }
}
