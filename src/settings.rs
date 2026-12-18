use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchEngine {
    #[default]
    Google,
    DuckDuckGo,
    Bing,
}

impl SearchEngine {
    pub fn search(self, query: &str) -> String {
        let base = match self {
            Self::Google => "https://www.google.com/search",
            Self::DuckDuckGo => "https://duckduckgo.com/",
            Self::Bing => "https://www.bing.com/search",
        };
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("q", query)
            .finish();
        format!("{base}?{query}")
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub search_engine: SearchEngine,
    pub history_enabled: bool,
    pub restore_session: bool,
    pub automatic_suspension: bool,
    pub suspend_after_seconds: u64,
    pub theme: Theme,
    pub favorites: Vec<Favorite>,
    pub show_recent: bool,
    /// Offer to save passwords and fill them in (v0.19, opt-in). Missing from
    /// older files, so existing profiles start with it off. Since v0.24 it
    /// switches Rust Browser's own logins on Windows too, not WebView2's.
    pub save_passwords: bool,
    /// Let WebView2 fill in forms (addresses and similar) automatically (v0.19,
    /// opt-in). Off by default even though WebView2's own default is on.
    pub autofill: bool,
    /// Set once the toolbar profile's leftover form data (WebView2 turned autofill
    /// on in the toolbar before 0.19) has been cleared. Missing from older files.
    pub toolbar_autofill_cleared: bool,
    /// Extensions the user added from a folder (v0.20). WebView2 keeps whether each
    /// is installed and enabled; this list only says which ones are the user's.
    pub extensions: Vec<SavedExtension>,
    /// Show tabs as a list in a column at the left of every window (v0.21).
    /// Missing from older files, so existing profiles keep the tab strip.
    pub vertical_tabs: bool,
    /// The new-tab page's background, drawn from the theme's own colours (v0.21).
    pub newtab_background: Background,
    /// The shield counts requests extensions block (v0.21). On when missing; off
    /// removes the network listener from every page.
    pub count_blocked: bool,
    /// Show the bookmarks bar under the address line in normal windows (v0.21).
    /// On when missing, so existing profiles see their bookmarks.
    pub bookmarks_bar: bool,
    /// Linux only: sites (hosts) where the shield's filters are paused. On
    /// Windows an extension's own panel keeps its site exceptions.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shield_paused_sites: Vec<String>,
    /// Origins where the user chose never to save passwords (on Windows since
    /// v0.24, when Rust Browser began keeping its own logins there).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub password_never_sites: Vec<String>,
    /// Windows: set at a profile's first start with Rust Browser's own logins
    /// (v0.24), after telling a profile that had `save_passwords` on that its
    /// WebView2 passwords stay behind. Missing from older files. Written only
    /// when set.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own_logins_explained: bool,
    /// The ad blocker that comes with Rust Browser (v0.23): uBlock Origin on
    /// Windows, hBlock's domain list on Linux. On when missing, so existing
    /// profiles get it; removing or turning it off sets this to false, so it is
    /// not added again.
    pub built_in_blocker: bool,
    /// Settings > System > "Own engine (experimental)" (v0.24): the Menu offers
    /// "Own engine test pages", and own-engine tabs are restored. Off when
    /// missing, and never in effect in a build without the own engine
    /// (`test_pages::AVAILABLE`). Written only when on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own_engine: bool,
}

/// Most sites the shield can be paused on.
pub const MAX_PAUSED_SITES: usize = 1000;

/// An origin as a URL serializes it (`https://host[:port]`).
pub fn valid_origin(origin: &str) -> bool {
    url::Url::parse(origin).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https") && url.origin().ascii_serialization() == origin
    })
}

/// A host as a page address gives it (lowercase name, IPv4 or bracketed IPv6).
pub fn valid_site(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && host.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'.' | b'-' | b'[' | b']' | b':')
        })
}

/// New-tab page backgrounds. The first four are drawn from the current theme's
/// colours; the drawn wallpapers (Aurora to Contours) are inline pictures under
/// a wash of the theme; `Image` is the user's own picture (`wallpaper`).
/// Nothing is downloaded.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    /// From the tab strip's colour at the top to the surface.
    Dusk,
    /// A soft glow of the theme's accent at the top.
    Glow,
    /// From the panel colour to the card colour, corner to corner.
    Panels,
    /// Ribbons of green and violet light over a night sky.
    Aurora,
    /// Layered sand dunes in low sun.
    Dunes,
    /// A sun low over hills at the horizon.
    Horizon,
    /// Contour lines of a map.
    Contours,
    /// The picture the user chose, saved in the profile (`wallpaper::FILE`).
    Image,
    /// The theme's surface colour (also used for names a later version adds;
    /// serde needs this catch-all to be the last variant).
    #[default]
    #[serde(other)]
    Plain,
}

/// Largest favourite icon kept, as its `data:image/png;base64,...` text.
pub const MAX_FAVORITE_ICON: usize = 8 * 1024;

/// Whether `icon` is a favourite icon the toolbar may show: a small PNG data URL.
pub fn valid_icon(icon: &str) -> bool {
    icon.len() <= MAX_FAVORITE_ICON
        && icon
            .strip_prefix("data:image/png;base64,")
            .is_some_and(|data| {
                !data.is_empty()
                    && data
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
            })
}

/// Whether two web addresses are on the same site for a favourite's icon: the
/// same host, ignoring a leading `www.`.
pub fn same_site(a: &str, b: &str) -> bool {
    let host = |address: &str| {
        url::Url::parse(address).ok().and_then(|u| {
            matches!(u.scheme(), "http" | "https")
                .then(|| {
                    u.host_str()
                        .map(|h| h.trim_start_matches("www.").to_owned())
                })
                .flatten()
        })
    };
    matches!((host(a), host(b)), (Some(x), Some(y)) if !x.is_empty() && x == y)
}

/// Most extensions a profile may add.
pub const MAX_EXTENSIONS: usize = 16;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SavedExtension {
    /// WebView2's extension ID (32 letters a to p).
    pub id: String,
    pub name: String,
    pub version: String,
    /// The folder it was added from, shown so the user knows what was added.
    pub folder: String,
    /// Whether its manifest asks to block or redirect requests (v0.21). Missing
    /// for extensions added before 0.21 until their folder is read again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocks: Option<bool>,
    /// The user turned it off. On Windows WebView2 keeps the state itself and
    /// this copy (v0.23) tells private windows which extensions to leave out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// Windows: the uBlock Origin that comes with Rust Browser (v0.23), added by
    /// the browser from its own copy rather than from a folder the user chose.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub built_in: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search_engine: SearchEngine::default(),
            history_enabled: true,
            restore_session: true,
            automatic_suspension: true,
            suspend_after_seconds: 120,
            theme: Theme::Dark,
            favorites: Vec::new(),
            show_recent: false,
            save_passwords: false,
            autofill: false,
            toolbar_autofill_cleared: false,
            extensions: Vec::new(),
            vertical_tabs: false,
            newtab_background: Background::Plain,
            count_blocked: true,
            bookmarks_bar: true,
            shield_paused_sites: Vec::new(),
            password_never_sites: Vec::new(),
            own_logins_explained: false,
            built_in_blocker: true,
            own_engine: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Dark,
    /// Dark with pure black surfaces, for OLED screens.
    Black,
    Light,
    Slate,
    Plum,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Favorite {
    pub title: String,
    pub url: String,
    /// The site's icon, saved the last time a tab showed it (v0.21); empty for a
    /// letter tile. Left out of the file when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
}
impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !(15..=3600).contains(&self.suspend_after_seconds) || self.favorites.len() > 12 {
            return Err("Invalid background timer or too many favorites.".into());
        }
        // The built-in ad blocker does not count against the limit.
        if self.extensions.iter().filter(|e| !e.built_in).count() > MAX_EXTENSIONS
            || self.extensions.iter().filter(|e| e.built_in).count() > 1
            || self.extensions.iter().any(|e| {
                e.id.len() != 32
                    || !e.id.bytes().all(|b| (b'a'..=b'p').contains(&b))
                    || e.name.chars().count() > 80
                    || e.version.chars().count() > 32
                    || e.folder.len() > 1024
                    || [&e.name, &e.version, &e.folder]
                        .iter()
                        .any(|t| t.chars().any(char::is_control))
            })
        {
            return Err("Invalid saved extensions.".into());
        }
        if self.shield_paused_sites.len() > MAX_PAUSED_SITES
            || !self.shield_paused_sites.iter().all(|h| valid_site(h))
        {
            return Err("Invalid sites with ad blocking paused.".into());
        }
        if self.password_never_sites.len() > MAX_PAUSED_SITES
            || !self.password_never_sites.iter().all(|o| valid_origin(o))
        {
            return Err("Invalid sites that never save passwords.".into());
        }
        let mut urls = std::collections::HashSet::new();
        for item in &self.favorites {
            if item.title.trim().is_empty()
                || item.title.chars().count() > 60
                || item.title.chars().any(char::is_control)
                || item.url.len() > 8192
                || crate::navigation::address(&item.url).as_deref() != Ok(item.url.as_str())
                || !urls.insert(&item.url)
                || (!item.icon.is_empty() && !valid_icon(&item.icon))
            {
                return Err("Invalid or duplicate favorite.".into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_sites_are_plain_hosts_and_bounded() {
        for host in ["example.com", "127.0.0.1", "[::1]", "a-b.example"] {
            assert!(valid_site(host), "{host}");
        }
        for host in [
            "",
            "Example.com",
            "a b",
            "a/b",
            "\u{e9}.test",
            &"a".repeat(256),
        ] {
            assert!(!valid_site(host), "{host:?}");
        }
        let mut settings = Settings {
            shield_paused_sites: vec!["example.com".into()],
            ..Settings::default()
        };
        assert!(settings.validate().is_ok());
        settings.shield_paused_sites.push("Bad Host".into());
        assert!(settings.validate().is_err());
        settings.shield_paused_sites = vec!["a.test".into(); MAX_PAUSED_SITES + 1];
        assert!(settings.validate().is_err());
        let never = Settings {
            password_never_sites: vec!["https://a.test".into(), "http://localhost:8000".into()],
            ..Settings::default()
        };
        assert!(never.validate().is_ok());
        for bad in [
            "https://a.test/",
            "a.test",
            "ftp://a.test",
            "https://A.test",
        ] {
            assert!(!valid_origin(bad), "{bad}");
        }
        // Older files have no list; an empty one is not written.
        let json = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!json.contains("shield_paused_sites"));
    }

    #[test]
    fn black_is_saved_as_black_and_new_profiles_start_in_dark() {
        let black: Settings = serde_json::from_str(r#"{"theme":"black"}"#).unwrap();
        assert_eq!(black.theme, Theme::Black);
        let json = serde_json::to_string(&black).unwrap();
        assert!(json.contains(r#""theme":"black""#), "{json}");
        assert_eq!(Settings::default().theme, Theme::Dark);
    }

    #[test]
    fn the_built_in_blocker_is_on_for_new_and_existing_profiles() {
        assert!(Settings::default().built_in_blocker);
        // A file from before 0.23 has no switch: the blocker is on.
        let old: Settings = serde_json::from_str(r#"{"history_enabled":false}"#).unwrap();
        assert!(old.built_in_blocker && !old.history_enabled);
        let off: Settings = serde_json::from_str(r#"{"built_in_blocker":false}"#).unwrap();
        assert!(!off.built_in_blocker);
        let saved: SavedExtension = serde_json::from_str(
            r#"{"id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","name":"A","version":"1","folder":"/a"}"#,
        )
        .unwrap();
        assert!(!saved.built_in);
        assert!(!serde_json::to_string(&saved).unwrap().contains("built_in"));
    }

    #[test]
    fn the_own_engine_switch_is_off_unless_turned_on() {
        assert!(!Settings::default().own_engine);
        let old: Settings = serde_json::from_str(r#"{"history_enabled":false}"#).unwrap();
        assert!(!old.own_engine);
        assert!(!serde_json::to_string(&old).unwrap().contains("own_engine"));
        let on: Settings = serde_json::from_str(r#"{"own_engine":true}"#).unwrap();
        assert!(on.own_engine);
        assert!(
            serde_json::to_string(&on)
                .unwrap()
                .contains(r#""own_engine":true"#)
        );
    }
}
