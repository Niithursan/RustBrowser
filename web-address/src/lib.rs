//! Web addresses, read and resolved by the URL standard, and the site each
//! belongs to. Whoever handles addresses of the own engine's pages uses this one
//! reader, so that they never disagree about where an address leads.
//!
//! It only reads text. Which addresses may be opened or contacted is decided
//! elsewhere.

pub mod refresh;

pub use url::Host;
use url::{ParseError, Url};

/// The longest address, in bytes, both as it is written and once it is read.
pub const MAX_ADDRESS: usize = 8192;

/// The scheme of the pages the browser itself ships. Their addresses, such as
/// `rust-browser:test/start`, have no slash after the colon, and the standard
/// resolves nothing but a fragment against those.
const OWN_SCHEME: &str = "rust-browser";

/// Why text is not an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The standard finds no address in it.
    Unreadable,
    /// It is longer than [`MAX_ADDRESS`].
    TooLong,
}

/// An absolute address of any scheme, written the standard's way: addresses that
/// mean the same by the standard are equal.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WebAddress(Url);

impl WebAddress {
    /// Reads an absolute address.
    pub fn parse(text: &str) -> Result<WebAddress, Refused> {
        within_limit(text)?;
        WebAddress::checked(Url::parse(text).map_err(|_| Refused::Unreadable)?)
    }

    /// Reads what a page or style sheet at this address wrote, absolute or
    /// relative.
    pub fn resolve(&self, written: &str) -> Result<WebAddress, Refused> {
        within_limit(written)?;
        let read = match self.0.join(written) {
            // More than two slashes before a host, which the library refuses and
            // the standard passes over. With the scheme before them both do.
            Err(ParseError::EmptyHost) if self.0.is_special() && starts_with_slashes(written) => {
                Url::parse(&format!("{}:{}", self.0.scheme(), trimmed(written)))
            }
            // Tried only now, so that an absolute address is never changed.
            Err(ParseError::RelativeUrlWithCannotBeABaseBase) if self.0.scheme() == OWN_SCHEME => {
                self.resolve_own(written)
            }
            read => read,
        };
        WebAddress::checked(read.map_err(|_| Refused::Unreadable)?)
    }

    /// As if there were a slash after the colon, which is then taken out again.
    fn resolve_own(&self, written: &str) -> Result<Url, ParseError> {
        let rest = &self.0.as_str()[OWN_SCHEME.len() + 1..];
        let read = Url::parse(&format!("{OWN_SCHEME}:/{rest}"))?.join(written)?;
        match read.as_str()[OWN_SCHEME.len() + 1..].strip_prefix('/') {
            // `//` is followed by a host, which such an address cannot have.
            Some(rest) if !rest.starts_with('/') => Url::parse(&format!("{OWN_SCHEME}:{rest}")),
            _ => Ok(read),
        }
    }

    fn checked(url: Url) -> Result<WebAddress, Refused> {
        within_limit(url.as_str())?;
        Ok(WebAddress(url))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// In lower case, without the colon.
    pub fn scheme(&self) -> &str {
        self.0.scheme()
    }

    /// Whether it is one of the browser's own pages, or of the files beside them.
    pub fn is_own(&self) -> bool {
        self.scheme() == OWN_SCHEME
    }

    /// The address of the file itself, without the part of it that is meant.
    #[must_use]
    pub fn without_fragment(mut self) -> WebAddress {
        self.0.set_fragment(None);
        self
    }

    /// Whether both are parts of one page. An `http` address is opened over HTTPS, so it
    /// is that page too.
    pub fn is_same_page(&self, other: &WebAddress) -> bool {
        let page = |address: &WebAddress| {
            let address = address.clone().without_fragment();
            address.clone().over_https().unwrap_or(address)
        };
        page(self) == page(other)
    }

    /// This address, with the part of a page that `other` means if it means none
    /// itself: where a page has moved, the same part of it is still meant.
    pub fn or_fragment_of(mut self, other: &WebAddress) -> Result<WebAddress, Refused> {
        if self.0.fragment().is_none() {
            self.0.set_fragment(other.0.fragment());
        }
        WebAddress::checked(self.0)
    }

    /// The server's name or number, as the standard writes it. None for an address
    /// that names no server, such as `data:`.
    pub fn host(&self) -> Option<Host<&str>> {
        self.0.host()
    }

    /// The port it names, or the usual one of its scheme.
    pub fn port(&self) -> Option<u16> {
        self.0.port_or_known_default()
    }

    /// Whether it carries a username or a password.
    pub fn has_login(&self) -> bool {
        !self.0.username().is_empty() || self.0.password().is_some()
    }

    /// What a server is asked for: the path and the query, never the fragment.
    pub fn path_and_query(&self) -> String {
        match self.0.query() {
            Some(query) => format!("{}?{query}", self.0.path()),
            None => self.0.path().to_owned(),
        }
    }

    /// The same address with `https` in place of `http`. None for any other scheme,
    /// and if the longer address is over [`MAX_ADDRESS`].
    #[must_use]
    pub fn over_https(mut self) -> Option<WebAddress> {
        if self.0.scheme() != "http" {
            return (self.0.scheme() == "https").then_some(self);
        }
        self.0.set_scheme("https").ok()?;
        WebAddress::checked(self.0).ok()
    }

    /// The site it belongs to; only `https` addresses have one.
    pub fn site(&self) -> Option<Site> {
        if self.0.scheme() != "https" {
            return None;
        }
        Some(Site {
            host: self.0.host()?.to_owned(),
            port: self.0.port_or_known_default()?,
        })
    }
}

/// One exact origin (decision record 0010): `https`, the full host name and the
/// port. Two addresses are of the same site only if their sites are equal.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Site {
    host: Host,
    port: u16,
}

/// Without what the standard leaves out before it reads an address.
fn trimmed(written: &str) -> &str {
    written.trim_start_matches(|c: char| c <= ' ')
}

fn starts_with_slashes(written: &str) -> bool {
    let mut letters = trimmed(written)
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'));
    (0..2).all(|_| matches!(letters.next(), Some('/' | '\\')))
}

fn within_limit(text: &str) -> Result<(), Refused> {
    if text.len() > MAX_ADDRESS {
        return Err(Refused::TooLong);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(address: &str) -> WebAddress {
        WebAddress::parse(address).unwrap()
    }

    #[test]
    fn an_address_over_the_limit_is_refused() {
        let start = "https://a.example/";
        let long = |length: usize| format!("{start}{}", "x".repeat(length - start.len()));
        assert_eq!(read(&long(MAX_ADDRESS)).as_str(), long(MAX_ADDRESS));
        assert_eq!(
            WebAddress::parse(&long(MAX_ADDRESS + 1)),
            Err(Refused::TooLong)
        );

        let base = read(start);
        let part = |length: usize| "x".repeat(length - start.len());
        let read = base.resolve(&part(MAX_ADDRESS)).unwrap();
        assert_eq!(read.as_str().len(), MAX_ADDRESS);
        assert_eq!(base.resolve(&part(MAX_ADDRESS + 1)), Err(Refused::TooLong));
        assert_eq!(
            base.resolve(&"x".repeat(MAX_ADDRESS + 1)),
            Err(Refused::TooLong)
        );
        // Short as written, but each of these letters is read as six bytes.
        let letters = (MAX_ADDRESS - start.len()) / 6;
        assert!(base.resolve(&"é".repeat(letters)).is_ok());
        assert_eq!(
            base.resolve(&"é".repeat(letters + 1)),
            Err(Refused::TooLong)
        );
    }

    #[test]
    fn text_without_an_address_is_refused() {
        for text in [
            "",
            "a.css",
            "//a.example/",
            "https://",
            "https://a b/",
            "https://[1/",
        ] {
            assert_eq!(WebAddress::parse(text), Err(Refused::Unreadable), "{text}");
        }
        let base = read("https://a.example/");
        assert_eq!(base.resolve("https://a b/"), Err(Refused::Unreadable));
        assert_eq!(read("mailto:x").resolve("y"), Err(Refused::Unreadable));
    }

    #[test]
    fn an_address_without_a_scheme_takes_the_pages() {
        let base = read("https://a.example/x/y?q");
        for (written, address) in [
            ("//b.example/c", "https://b.example/c"),
            (" //b.example/c", "https://b.example/c"),
            // The standard passes over more slashes, and tabs and line ends anywhere.
            ("////b.example/c", "https://b.example/c"),
            ("\n/\t\\/b.example/c", "https://b.example/c"),
            ("/b.example/c", "https://a.example/b.example/c"),
        ] {
            let read = base.resolve(written).unwrap();
            assert_eq!(read.as_str(), address, "{written:?}");
        }
        for nowhere in ["//", "///", "//?a"] {
            assert_eq!(base.resolve(nowhere), Err(Refused::Unreadable));
        }
    }

    #[test]
    fn a_site_is_the_same_only_with_the_same_scheme_host_and_port() {
        let same = |a: &str, b: &str| {
            let (a, b) = (read(a).site(), read(b).site());
            assert!(a.is_some() && b.is_some());
            a == b
        };
        let page = "https://www.example.com/a?b#c";
        for address in [
            "https://www.example.com",
            "HTTPS://WWW.Example.COM/other",
            "https://www.example.com:443/",
            "https://www.example.com:0443/",
            "https://name:word@www.example.com/",
            "https://www%2Eexample.com/",
            "https://ｗｗｗ.example.com/",
        ] {
            assert!(same(page, address), "{address}");
        }
        for address in [
            "https://example.com/",
            "https://a.www.example.com/",
            "https://www.example.com.evil.example/",
            "https://www.example.com:444/",
            "https://www.example.com:80/",
            // The dot makes it another name, as in browsers.
            "https://www.example.com./",
            "https://www.example.com@evil.example/",
            // A Cyrillic letter that looks like the Latin one.
            "https://www.ex\u{430}mple.com/",
        ] {
            assert!(!same(page, address), "{address}");
        }
        assert!(same("https://example.com./", "https://EXAMPLE.com.:443/"));
        assert!(same("https://bücher.example/", "https://BÜCHER.example/"));
        assert!(same(
            "https://bücher.example/",
            "https://xn--bcher-kva.example/"
        ));
        assert!(!same("https://bücher.example/", "https://bucher.example/"));
        assert!(same("https://1.1.1.1/", "https://0x1010101/"));
        assert!(same(
            "https://[2606:4700::1]/",
            "https://[2606:4700:0:0::0001]/"
        ));
        assert!(!same("https://1.1.1.1/", "https://[::ffff:1.1.1.1]/"));
    }

    #[test]
    fn only_https_addresses_have_a_site() {
        for address in [
            "http://example.com/",
            "http://example.com:443/",
            "wss://example.com/",
            "ftp://example.com/",
            "file:///C:/a.html",
            "data:text/html,x",
            "blob:https://example.com/1",
            "about:blank",
            "rust-browser:test/start",
        ] {
            assert_eq!(read(address).site(), None, "{address}");
        }
    }

    #[test]
    fn a_shipped_page_names_the_files_beside_it() {
        let base = read("rust-browser:test/rules?q#f");
        for (written, address) in [
            ("rules.css", "rust-browser:test/rules.css"),
            ("./a.css", "rust-browser:test/a.css"),
            ("x/../../a.css", "rust-browser:a.css"),
            ("/a.css", "rust-browser:a.css"),
            (" b.css\n", "rust-browser:test/b.css"),
            ("", "rust-browser:test/rules?q"),
            ("?a", "rust-browser:test/rules?a"),
            ("#a", "rust-browser:test/rules?q#a"),
            // An absolute address stays as it is.
            ("rust-browser:/test/a", "rust-browser:/test/a"),
            ("rust-browser:other", "rust-browser:other"),
            ("https://a.example/b", "https://a.example/b"),
            ("//a.example/b", "rust-browser://a.example/b"),
        ] {
            let read = base.resolve(written).unwrap();
            assert_eq!(read.as_str(), address, "{written:?}");
        }
    }

    #[test]
    fn a_file_is_the_same_whatever_part_of_it_is_meant() {
        let file = |address: &str| read(address).without_fragment();
        assert_eq!(
            file("https://a.example/b?c#d"),
            read("https://a.example/b?c")
        );
        assert_eq!(file("https://a.example/b"), read("https://a.example/b"));
    }

    #[test]
    fn a_page_is_the_same_whatever_part_of_it_is_meant_and_without_encryption() {
        let page = read("https://a.example/b?c#d");
        for same in ["https://a.example/b?c", "http://a.example/b?c#e"] {
            assert!(page.is_same_page(&read(same)), "{same}");
        }
        for other in [
            "https://a.example/b",
            "https://a.example/b?C",
            "https://b.example/b?c",
            "http://a.example:8080/b?c",
            "mailto:b?c",
        ] {
            assert!(!page.is_same_page(&read(other)), "{other}");
        }
        let own = read("rust-browser:test/start");
        assert!(own.is_same_page(&read("rust-browser:test/start#a")));
    }

    #[test]
    fn the_part_that_is_meant_is_kept_when_a_page_moves() {
        let from = read("https://a.example/#%C3%BC-1");
        for (to, kept) in [
            ("https://b.example/c", "https://b.example/c#%C3%BC-1"),
            ("https://b.example/c#d", "https://b.example/c#d"),
            ("https://b.example/c#", "https://b.example/c#"),
        ] {
            assert_eq!(read(to).or_fragment_of(&from), Ok(read(kept)), "{to}");
        }
        let none = read("https://a.example/");
        let to = read("https://b.example/c");
        assert_eq!(to.clone().or_fragment_of(&none), Ok(to));

        let long = |length: usize| read(&format!("https://b.example/{}", "x".repeat(length - 18)));
        let part = "#%C3%BC-1".len();
        assert!(long(MAX_ADDRESS - part).or_fragment_of(&from).is_ok());
        let refused = long(MAX_ADDRESS - part + 1).or_fragment_of(&from);
        assert_eq!(refused, Err(Refused::TooLong));
    }

    #[test]
    fn an_http_address_becomes_the_same_one_over_https() {
        let over = |address: &str| read(address).over_https().map(|a| a.as_str().to_owned());
        for (http, https) in [
            ("http://a.example/b?c#d", "https://a.example/b?c#d"),
            ("http://a.example:80/", "https://a.example/"),
            ("http://a.example:443/", "https://a.example/"),
            ("http://a.example:8080/", "https://a.example:8080/"),
            ("http://name:word@[::1]/", "https://name:word@[::1]/"),
            ("https://a.example/b", "https://a.example/b"),
        ] {
            assert_eq!(over(http).as_deref(), Some(https), "{http}");
        }
        for other in [
            "ftp://a.example/",
            "data:text/html,x",
            "rust-browser:test/start",
        ] {
            assert_eq!(over(other), None, "{other}");
        }
        let longest = format!("http://a.example/{}", "x".repeat(MAX_ADDRESS - 17));
        assert_eq!(read(&longest).over_https(), None);
        assert!(read(&longest[..MAX_ADDRESS - 1]).over_https().is_some());
    }

    #[test]
    fn the_parts_a_request_is_made_of() {
        let address = read("https://A.example:0443/b c?d=\"e\"#f");
        assert_eq!(address.host(), Some(Host::Domain("a.example")));
        assert_eq!(address.port(), Some(443));
        assert_eq!(address.path_and_query(), "/b%20c?d=%22e%22");
        assert_eq!(read("https://a.example").path_and_query(), "/");
        assert_eq!(read("https://a.example?").path_and_query(), "/?");
        assert_eq!(read("http://a.example").port(), Some(80));
        assert_eq!(read("https://a.example:8443").port(), Some(8443));
        assert_eq!(
            read("https://0x7f.1/").host(),
            Some(Host::Ipv4([127, 0, 0, 1].into()))
        );
        assert_eq!(read("data:text/html,x").host(), None);

        for address in ["https://a@b.example/", "https://:c@b.example/"] {
            assert!(read(address).has_login(), "{address}");
        }
        for address in [
            "https://b.example/",
            "https://@b.example/",
            "https://b.example/a@b",
        ] {
            assert!(!read(address).has_login(), "{address}");
        }
    }
}
