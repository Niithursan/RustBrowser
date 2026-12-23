use url::Url;

/// Internal model identity only. Never passed to a remote view or accepted as a website URL.
pub const HOME: &str = "rust-browser:new-tab";

/// What text typed into the address field is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    /// A checked HTTP(S) address, `https` if no scheme was typed.
    Address(String),
    /// Anything that does not look like an address, to search for.
    Words(String),
}

/// Resolve explicit URLs, host-like input, or a percent-encoded search query.
pub fn resolve(input: &str, engine: crate::settings::SearchEngine) -> Result<String, String> {
    let destination = match typed(input)? {
        Typed::Address(address) => address,
        Typed::Words(words) => engine.search(&words),
    };
    // Encoding can expand a short query beyond the persisted URL size limit.
    if destination.len() > MAX_ADDRESS {
        return Err("The resulting address or search URL is too long.".into());
    }
    Ok(destination)
}

/// Tells an address from search words. Text that is meant as an address but
/// cannot be one the browser opens, such as `file:`, is an error.
pub fn typed(input: &str) -> Result<Typed, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Enter an address or search query.".into());
    }
    if input.len() > MAX_ADDRESS {
        return Err("Address or query is too long.".into());
    }
    let host = input.split(['/', '?', '#']).next().unwrap_or(input);
    let host_like = host.contains('.') || host.starts_with("localhost") || host.starts_with('[');
    let explicit_scheme = input.contains("://")
        || input.find(':').is_some_and(|colon| {
            let prefix = &input[..colon];
            let port = input[colon + 1..]
                .split(['/', '?', '#'])
                .next()
                .unwrap_or("");
            let host_port =
                host_like && !port.is_empty() && port.chars().all(|c| c.is_ascii_digit());
            !host_port
                && prefix.starts_with(|c: char| c.is_ascii_alphabetic())
                && prefix
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        });
    if explicit_scheme || (!input.chars().any(char::is_whitespace) && host_like) {
        address(input).map(Typed::Address)
    } else {
        Ok(Typed::Words(input.into()))
    }
}

/// Clipboard text pasted into the single-line address field: line breaks and tabs
/// become spaces, other control characters are dropped, and the result is cut to
/// `MAX_ADDRESS` characters.
pub fn paste_text(raw: &str) -> String {
    raw.chars()
        .filter_map(|c| match c {
            '\r' | '\n' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .take(MAX_ADDRESS)
        .collect()
}

/// Longest address accepted anywhere (address bar, session, command line, hand-off).
pub const MAX_ADDRESS: usize = 8192;

/// A link handed over by another application (command line or a second launch).
/// Stricter than the address bar: the scheme must be written out as http:// or
/// https://, nothing becomes a search, and no host is guessed. The address-bar
/// checks (no credentials, valid host) still apply.
pub fn external(input: &str) -> Result<String, String> {
    if input.len() > MAX_ADDRESS {
        return Err("The link is too long.".into());
    }
    if input.is_empty() || input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("The link is empty or contains spaces or control characters.".into());
    }
    let lower = input.get(..8).unwrap_or(input).to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("Only http:// or https:// links can be opened from other apps.".into());
    }
    let url = address(input)?;
    if url.len() > MAX_ADDRESS {
        return Err("The link is too long.".into());
    }
    Ok(url)
}

/// Only HTTP(S) can enter the remote content view. Never execute address-bar JS.
pub fn address(input: &str) -> Result<String, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Enter a website address.".into());
    }
    if input.chars().any(char::is_whitespace) {
        return Err("Enter a URL without spaces. Search is not implemented yet.".into());
    }
    let parsed = Url::parse(&with_scheme(input)).map_err(|_| "That website address is invalid.")?;
    if !allowed(parsed.as_str()) || parsed.host_str().is_none() {
        return Err("Only http:// and https:// websites are supported.".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Addresses containing usernames or passwords are not supported.".into());
    }
    Ok(parsed.into())
}

/// Text that is meant as an address, with `https://` before it if it names no scheme.
pub fn with_scheme(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let explicit = lower.contains("://")
        || [
            "javascript:",
            "data:",
            "file:",
            "about:",
            "mailto:",
            "tel:",
            "blob:",
        ]
        .iter()
        .any(|s| lower.starts_with(s));
    if explicit {
        input.to_owned()
    } else {
        format!("https://{input}")
    }
}

pub fn allowed(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_addresses() {
        assert_eq!(address(" example.com ").unwrap(), "https://example.com/");
        assert_eq!(
            address("localhost:8080/a").unwrap(),
            "https://localhost:8080/a"
        );
        assert_eq!(
            address("http://localhost:8080").unwrap(),
            "http://localhost:8080/"
        );
        assert_eq!(
            address("https://example.com/a?q=1#x").unwrap(),
            "https://example.com/a?q=1#x"
        );
    }
    #[test]
    fn rejects_unsafe_or_ambiguous_input() {
        for value in [
            "",
            "hello world",
            "javascript:alert(1)",
            "data:text/html,test",
            "file:///C:/test",
            "about:blank",
            "https://",
            "https://user:pass@example.com",
        ] {
            assert!(address(value).is_err(), "{value}");
        }
        assert!(!allowed("javascript:alert(1)"));
        assert!(allowed("https://example.com/"));
        assert!(!allowed(HOME)); // Internal tabs never enter the remote URL policy.
    }
}
