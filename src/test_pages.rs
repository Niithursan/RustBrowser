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
pub const NAMES: [&str; 15] = [
    START,
    "article",
    "boxes",
    "broken",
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
    fn a_test_page_is_never_a_website_address() {
        for page in NAMES {
            assert!(crate::navigation::address(&address(page)).is_err());
            assert!(!crate::navigation::allowed(&address(page)));
        }
    }
}
