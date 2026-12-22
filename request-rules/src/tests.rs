use super::*;
use web_address::MAX_ADDRESS;

const VERSION: &str = "0.24.1";

fn ask(address: &str) -> Result<PageRequest, Refusal> {
    let address = WebAddress::parse(address).unwrap();
    Rules::new(VERSION).ask_for_page(&address, Load::Open)
}

fn answer(status: u16, headers: &[(&str, &str)]) -> Answer {
    let headers = headers.iter();
    Answer {
        status,
        headers: headers
            .map(|(name, value)| ((*name).to_owned(), value.as_bytes().to_vec()))
            .collect(),
    }
}

#[test]
fn addresses_that_are_refused_as_they_are_written() {
    for (address, refusal) in [
        ("https://localhost/", Refusal::LocalName),
        ("https://LOCALHOST/", Refusal::LocalName),
        ("https://localhost./", Refusal::LocalName),
        ("https://localhost../", Refusal::LocalName),
        ("https://ｌｏｃａｌｈｏｓｔ/", Refusal::LocalName),
        ("https://a.b.localhost/", Refusal::LocalName),
        ("https://a.localhost./", Refusal::LocalName),
        ("https://printer.local/", Refusal::LocalName),
        ("https://printer.LOCAL./", Refusal::LocalName),
        ("https://intranet/", Refusal::LocalName),
        ("https://intranet./", Refusal::LocalName),
        ("https://local/", Refusal::LocalName),
        ("https://name@a.example/", Refusal::Login),
        ("https://name:word@a.example/", Refusal::Login),
        ("https://:word@a.example/", Refusal::Login),
        ("http://name@a.example/", Refusal::Login),
        ("https://a.example:8443/", Refusal::Port),
        ("https://a.example:80/", Refusal::Port),
        ("https://a.example:0/", Refusal::Port),
        ("http://a.example:8080/", Refusal::Port),
        ("https://127.0.0.1/", Refusal::NotPublic),
        ("https://127.1/", Refusal::NotPublic),
        ("https://0x7f000001/", Refusal::NotPublic),
        ("https://017700000001/", Refusal::NotPublic),
        ("https://192.168.1.1/", Refusal::NotPublic),
        ("https://169.254.169.254/latest/", Refusal::NotPublic),
        ("https://[::1]/", Refusal::NotPublic),
        ("https://[::ffff:127.0.0.1]/", Refusal::NotPublic),
        ("https://[fe80::1]/", Refusal::NotPublic),
        ("ftp://a.example/", Refusal::Scheme),
        ("file:///C:/a.html", Refusal::Scheme),
        ("data:text/html,x", Refusal::Scheme),
        ("javascript:alert(1)", Refusal::Scheme),
        ("blob:https://a.example/1", Refusal::Scheme),
        ("rust-browser:test/start", Refusal::Scheme),
    ] {
        assert_eq!(ask(address).err(), Some(refusal), "{address}");
    }
}

#[test]
fn an_address_that_https_makes_too_long() {
    let longest = |scheme: &str| {
        let start = format!("{scheme}://a.example/");
        format!("{start}{}", "x".repeat(MAX_ADDRESS - start.len()))
    };
    assert_eq!(ask(&longest("http")).err(), Some(Refusal::TooLong));
    assert!(ask(&longest("https")).is_ok());
    assert_eq!(ask(&longest("ftp")).err(), Some(Refusal::Scheme));
}

#[test]
fn addresses_that_may_be_contacted() {
    for (address, host, target) in [
        ("https://a.example/", "a.example", "/"),
        ("https://a.example:443/b?c#d", "a.example", "/b?c"),
        ("https://a.example.", "a.example.", "/"),
        ("https://localhost.example/", "localhost.example", "/"),
        ("https://local.example/", "local.example", "/"),
        ("https://my-local.example/", "my-local.example", "/"),
        ("https://1.1.1.1/", "1.1.1.1", "/"),
        ("https://[2606:4700:0::1111]/", "[2606:4700::1111]", "/"),
        // Over HTTPS, whatever was written.
        ("http://a.example/b", "a.example", "/b"),
        ("http://a.example:80/", "a.example", "/"),
        ("http://a.example:443/", "a.example", "/"),
    ] {
        let page = ask(address).unwrap();
        assert_eq!(page.request().host, host, "{address}");
        assert_eq!(page.request().target, target, "{address}");
        assert_eq!(page.address().scheme(), "https");
    }
}

#[test]
fn a_request_says_only_what_the_spec_lists() {
    let expected = [
        ("Host", "a.example"),
        ("User-Agent", "RustBrowser/0.24"),
        ("Accept", "text/html"),
        ("Accept-Language", "en-US,en;q=0.9"),
        ("Accept-Encoding", "gzip"),
        ("Sec-GPC", "1"),
        ("Cache-Control", "no-cache"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()));
    let address = WebAddress::parse("https://a.example/b").unwrap();
    let headers = |load| {
        let page = Rules::new(VERSION).ask_for_page(&address, load).unwrap();
        page.request().headers.clone()
    };
    assert_eq!(headers(Load::Reload), expected);
    assert_eq!(headers(Load::Open), expected[..6]);
}

#[test]
fn only_an_html_page_is_passed_on() {
    let page = ask("http://a.example/b?c#d").unwrap();
    let judged = page.judge(&answer(
        200,
        &[("content-type", "text/html; charset=utf-8")],
    ));
    // Written out in full, as a page process is told nothing else (decision record
    // 0010), such as the status.
    assert_eq!(
        judged,
        Ok(Page {
            address: WebAddress::parse("https://a.example/b?c#d").unwrap(),
            charset: Some("utf-8".to_owned()),
            gzip: false,
        })
    );
    // What a server says went wrong is a page too.
    let missing = page.judge(&answer(404, &[("content-type", "text/html")]));
    assert!(missing.is_ok());

    for headers in [
        &[][..],
        &[("content-type", "text/plain")],
        &[("content-type", "application/xhtml+xml")],
        &[("content-type", "image/png")],
        &[("content-type", "application/pdf")],
        &[
            ("content-type", "text/html"),
            ("content-type", "text/plain"),
        ],
        &[("x-content-type", "text/html")],
    ] {
        let judged = page.judge(&answer(200, headers));
        assert_eq!(judged, Err(Refusal::NotHtml), "{headers:?}");
    }
    for status in [301, 302, 303, 307, 308] {
        let moved = answer(status, &[("content-type", "text/html"), ("location", "/x")]);
        assert_eq!(page.judge(&moved), Err(Refusal::Moved));
    }
    // We ask for no part of a page, and never whether it has changed.
    for status in [206, 304] {
        let headers = [
            ("content-type", "text/html"),
            ("content-range", "bytes 0-2/900"),
        ];
        let judged = page.judge(&answer(status, &headers));
        assert_eq!(judged, Err(Refusal::NotAsked), "{status}");
    }
}

#[test]
fn only_gzip_may_pack_a_page() {
    let page = ask("https://a.example/").unwrap();
    let gzip = |headers: &[(&str, &str)]| {
        let headers = [&[("content-type", "text/html")], headers].concat();
        page.judge(&answer(200, &headers)).map(|page| page.gzip)
    };
    assert_eq!(gzip(&[]), Ok(false));
    assert_eq!(gzip(&[("content-encoding", "identity")]), Ok(false));
    assert_eq!(gzip(&[("content-encoding", "")]), Ok(false));
    assert_eq!(gzip(&[("content-encoding", " GZip ")]), Ok(true));
    assert_eq!(gzip(&[("content-encoding", "x-gzip")]), Ok(true));
    assert_eq!(gzip(&[("transfer-encoding", "chunked")]), Ok(false));
    for headers in [
        &[("content-encoding", "br")][..],
        &[("content-encoding", "zstd")],
        &[("content-encoding", "gzip, gzip")],
        &[("content-encoding", "gzip"), ("content-encoding", "br")],
        &[("transfer-encoding", "gzip, chunked")],
        &[("transfer-encoding", "chunked, chunked")],
        &[
            ("transfer-encoding", "chunked"),
            ("transfer-encoding", "chunked"),
        ],
        &[
            ("transfer-encoding", "gzip"),
            ("transfer-encoding", "chunked"),
        ],
    ] {
        assert_eq!(gzip(headers), Err(Refusal::Packing), "{headers:?}");
    }
}
