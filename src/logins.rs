//! The rules every login follows, whichever way it reaches the browser: saved
//! after a sign-in by the form helper, or imported from another browser's
//! export. Platform-free, so Windows, Linux and the importer share them.

/// The longest username kept.
pub const MAX_USERNAME: usize = 256;
/// The longest password kept.
pub const MAX_PASSWORD: usize = 1024;
/// The most logins kept for one site.
pub const MAX_PER_SITE: usize = 20;

/// Text from a page or a file: within `max` characters and without control
/// characters.
pub fn plain(text: &str, max: usize) -> bool {
    text.chars().count() <= max && !text.chars().any(char::is_control)
}

/// Whether `username` may be kept (it may be empty: some sites ask only for a
/// password).
pub fn valid_username(username: &str) -> bool {
    plain(username, MAX_USERNAME)
}

/// Whether `password` may be kept.
pub fn valid_password(password: &str) -> bool {
    !password.is_empty() && plain(password, MAX_PASSWORD)
}

/// The origin logins are kept under for a page at `url`: HTTPS sites, and HTTP
/// only on this computer (loopback), as for site permissions.
pub fn origin(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let secure = match url.scheme() {
        "https" => true,
        "http" => {
            matches!(url.host(), Some(url::Host::Domain("localhost")))
                || matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
                || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
        }
        _ => false,
    };
    secure.then(|| url.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logins_are_kept_only_for_secure_or_local_sites() {
        assert_eq!(
            origin("https://a.test/login?x=1").as_deref(),
            Some("https://a.test")
        );
        assert_eq!(
            origin("https://a.test:8443/").as_deref(),
            Some("https://a.test:8443")
        );
        assert_eq!(
            origin("http://localhost:8000/x").as_deref(),
            Some("http://localhost:8000")
        );
        assert_eq!(
            origin("http://127.0.0.1/").as_deref(),
            Some("http://127.0.0.1")
        );
        assert_eq!(origin("http://a.test/"), None);
        assert_eq!(origin("about:blank"), None);
        assert_eq!(origin("rust-browser://toolbar/"), None);
    }

    #[test]
    fn usernames_and_passwords_are_bounded_plain_text() {
        assert!(valid_username(""));
        assert!(valid_username("me@a.test"));
        assert!(!valid_username("a\nb"));
        assert!(!valid_username(&"u".repeat(MAX_USERNAME + 1)));
        assert!(valid_password("pw"));
        assert!(valid_password(&"p".repeat(MAX_PASSWORD)));
        assert!(!valid_password(""));
        assert!(!valid_password("p\tw"));
        assert!(!valid_password(&"p".repeat(MAX_PASSWORD + 1)));
    }
}
