//! The own engine's test pages: pages written by this project that ship with the
//! browser and are the only pages an own-engine tab opens while the opening gate is
//! shut (`own_place::OPENING_GATE_PASSED`).
//!
//! A test page's address is `rust-browser:test/<name>`. It is an internal
//! identity like the new-tab page's: never a website address, never handed to
//! the system engine.

/// Whether this build offers the own engine: only on Windows, and never in a
/// public release ([`crate::own_place::BUILT`]), which leaves out the switch, the Menu
/// item and own-engine tabs.
pub const AVAILABLE: bool = cfg!(windows) && crate::own_place::BUILT.is_none();

/// The start of every test page's address.
pub const PREFIX: &str = "rust-browser:test/";

/// The page the Menu item "New own engine tab" opens.
pub const START: &str = "start";

/// Every test page that ships, by name.
pub const NAMES: [&str; 17] = [
    START,
    "article",
    "boxes",
    "broken",
    "columns",
    "discussion",
    "flexbox",
    "forms",
    "grid",
    "lists",
    "long",
    "magazine",
    "pictures",
    "rules",
    "scrolling",
    "sections",
    "tables",
];

/// The address of the test page `name`.
pub fn address(name: &str) -> String {
    format!("{PREFIX}{name}")
}

/// The name of the test page at `address`, if it is exactly a shipped test
/// page's address.
pub fn name(address: &str) -> Option<&'static str> {
    let wanted = address.strip_prefix(PREFIX)?;
    NAMES.into_iter().find(|name| *name == wanted)
}

/// The test page at `address` and the part of it named after a `#`, written as in the
/// addresses of websites.
pub fn page_and_part(address: &str) -> Option<(&'static str, Option<String>)> {
    let Some((page, _)) = address.split_once('#') else {
        return Some((name(address)?, None));
    };
    let name = name(page)?;
    let read = url::Url::parse(address).ok()?;
    let part = read.fragment()?;
    (read.as_str().len() <= crate::navigation::MAX_ADDRESS).then(|| (name, Some(part.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shipped_pages_have_addresses() {
        for page in NAMES {
            assert_eq!(name(&address(page)), Some(page));
        }
        for other in [
            "rust-browser:test/",
            "rust-browser:test/first",
            "rust-browser:test/start/",
            "rust-browser:test/START",
            "rust-browser:test/start?x",
            "rust-browser:new-tab",
            "https://example.com/",
            " rust-browser:test/start",
        ] {
            assert_eq!(name(other), None, "{other}");
        }
    }

    #[test]
    fn a_part_of_a_test_page_is_written_as_in_other_addresses() {
        let part = |address: &str| page_and_part(&format!("rust-browser:test/{address}"));
        let start = |part: &str| Some((START, Some(part.to_owned())));
        assert_eq!(part("start"), Some((START, None)));
        assert_eq!(part("start#x"), start("x"));
        assert_eq!(part("start#"), start(""));
        assert_eq!(part("start#a b#\u{fc}"), start("a%20b#%C3%BC"));
        assert_eq!(part("start?x#y"), None);
        assert_eq!(part("first#x"), None);
        assert_eq!(part(&format!("start#{}", "x".repeat(9000))), None);
    }

    #[test]
    fn a_test_page_is_never_a_website_address() {
        for page in NAMES {
            assert!(crate::navigation::address(&address(page)).is_err());
            assert!(!crate::navigation::allowed(&address(page)));
        }
    }
}
