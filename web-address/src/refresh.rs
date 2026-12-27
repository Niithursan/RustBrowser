//! Where a page forwards to by itself: the text of `<meta http-equiv="refresh">` and of a
//! `Refresh` header, read by the HTML standard's rules for both.

/// The address in it as it is written, for the page's base. `None` if the page only loads
/// itself again, or if the text means nothing. How long the page would wait does not
/// matter, because nobody is forwarded without asking.
pub fn address_in(text: &str) -> Option<&str> {
    let rest = skip_spaces(text);
    let after_time = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if after_time.len() == rest.len() && !rest.starts_with('.') {
        return None;
    }
    let rest = after_time.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    if !rest.starts_with(|c: char| matches!(c, ';' | ',') || c.is_ascii_whitespace()) {
        return None;
    }
    let rest = skip_spaces(rest);
    let rest = skip_spaces(rest.strip_prefix([';', ',']).unwrap_or(rest));
    let address = match after_url_word(rest) {
        Some(address) => without_quotes(address),
        // By the standard `url foo` is an address, quotes and all.
        None if rest.starts_with(['u', 'U']) => rest,
        None => without_quotes(rest),
    };
    let address = address.trim_matches(|c: char| c <= ' ');
    (!address.is_empty()).then_some(address)
}

/// What follows `url =`.
fn after_url_word(text: &str) -> Option<&str> {
    let (word, rest) = text.split_at_checked(3)?;
    let is_url = word.eq_ignore_ascii_case("url");
    let rest = skip_spaces(rest).strip_prefix('=').filter(|_| is_url)?;
    Some(skip_spaces(rest))
}

/// What is between quotes, if it starts with one.
fn without_quotes(text: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(rest) = text.strip_prefix(quote) {
            return rest.split(quote).next().unwrap_or(rest);
        }
    }
    text
}

fn skip_spaces(text: &str) -> &str {
    text.trim_start_matches(|c: char| c.is_ascii_whitespace())
}

#[cfg(test)]
mod tests {
    use super::address_in;

    /// The cases of web-platform-tests' `attr-meta-http-equiv-refresh/parsing.html`.
    #[test]
    fn it_is_read_as_the_public_tests_say() {
        for only_itself_or_nothing in [
            "",
            "1",
            "1 ",
            "1\t",
            "1\r",
            "1\n",
            "1\u{c}",
            "1;",
            "1,",
            "1url=foo",
            "1x;url=foo",
            "; foo",
            ";foo",
            ", foo",
            ",foo",
            "foo",
            "+1; url=foo",
            "-1; url=foo",
            "+0; url=foo",
            "-0; url=foo",
            "+1; foo",
            "-1; foo",
            "+0; foo",
            "-0; foo",
            "+1",
            "-1",
            "+0",
            "-0",
            "0",
            "1e0; url=foo",
            "1e1; url=foo",
            "10e-1; url=foo",
            "-0.1; url=foo",
        ] {
            assert_eq!(
                address_in(only_itself_or_nothing),
                None,
                "{only_itself_or_nothing:?}"
            );
        }
        for foo in [
            "1; url=foo",
            "1, url=foo",
            "1 url=foo",
            "1;\turl=foo",
            "1,\turl=foo",
            "1\turl=foo",
            "1;\rurl=foo",
            "1,\rurl=foo",
            "1\rurl=foo",
            "1;\nurl=foo",
            "1,\nurl=foo",
            "1\nurl=foo",
            "1;\u{c}url=foo",
            "1,\u{c}url=foo",
            "1\u{c}url=foo",
            "  1  ;  url  =  foo",
            "  1  ,  url  =  foo",
            "  1  ;  foo",
            "  1  ,  foo",
            "  1  url  =  foo",
            "1; url=foo ",
            "1; url=\"foo\"bar",
            "1; url='foo'bar",
            "1; \"foo\"bar",
            "0; url=foo",
            "0; foo",
            "1.9; url=foo",
            "1.9..5.; url=foo",
            ".9; url=foo",
            "0.9; url=foo",
            "0...9; url=foo",
            "0...; url=foo",
        ] {
            assert_eq!(address_in(foo), Some("foo"), "{foo:?}");
        }
        for (text, address) in [
            ("1 x;url=foo", "x;url=foo"),
            ("1;;url=foo", ";url=foo"),
            // Whoever reads the address passes over these.
            ("1; url=f\to\no", "f\to\no"),
            ("1; url=\"foo'bar", "foo'bar"),
            ("1; url foo", "url foo"),
            ("1; urlfoo", "urlfoo"),
            ("1; urfoo", "urfoo"),
            ("1; ufoo", "ufoo"),
        ] {
            assert_eq!(address_in(text), Some(address), "{text:?}");
        }
    }

    #[test]
    fn an_empty_address_and_letters_outside_ascii_are_no_trouble() {
        for text in [
            "0;url=",
            "0; url=''",
            "0;url=\" \"",
            "0; \"",
            "é",
            "0é",
            "0;",
        ] {
            assert_eq!(address_in(text), None, "{text:?}");
        }
        assert_eq!(address_in("0; URL=/é"), Some("/é"));
        assert_eq!(address_in("0; é"), Some("é"));
        assert_eq!(address_in("0; uré=x"), Some("uré=x"));
        assert_eq!(address_in("99999999999999999999999;/a"), Some("/a"));
    }
}
