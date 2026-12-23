use crate::question::{Next, Purpose, Question};
use crate::*;
use std::time::Duration;
use web_address::MAX_ADDRESS;

const VERSION: &str = "0.24.1";

fn ask(address: &str) -> Result<Question, Refusal> {
    let address = WebAddress::parse(address).unwrap();
    Question::new(&Rules::new(VERSION), &address, Purpose::Page, Load::Open)
}

/// What a page process gets of this answer.
fn shown(request: &Question, answer: &Answer) -> Result<Text, Refusal> {
    match request.judge(answer)? {
        Next::PassOn(text) => Ok(text.unwrap()),
        Next::Ask { question, .. } => panic!("asks at {:?}", question.address()),
    }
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
        let page = Question::new(&Rules::new(VERSION), &address, Purpose::Page, load).unwrap();
        page.request().headers.clone()
    };
    assert_eq!(headers(Load::Reload), expected);
    assert_eq!(headers(Load::Open), expected[..6]);
}

#[test]
fn only_an_html_page_is_passed_on() {
    let page = ask("http://a.example/b?c#d").unwrap();
    let html = [("content-type", "text/html; charset=utf-8")];
    let judged = shown(&page, &answer(200, &html));
    // Written out in full, as a page process is told nothing else (decision record
    // 0010), such as the status.
    assert_eq!(
        judged,
        Ok(Text {
            address: WebAddress::parse("https://a.example/b?c#d").unwrap(),
            charset: Some("utf-8".to_owned()),
            gzip: false,
        })
    );
    // What a server says went wrong is a page too.
    let missing = shown(&page, &answer(404, &[("content-type", "text/html")]));
    assert!(missing.is_ok());

    for (types, kind) in [
        (&[][..], OtherKind::Unclear),
        (&["text/html", "text/plain"], OtherKind::Unclear),
        (&["text/html, image/png"], OtherKind::Unclear),
        (&[""], OtherKind::Unclear),
        (&["html"], OtherKind::Unclear),
        (&["text/plain"], OtherKind::Text),
        (&["TEXT/Plain; charset=utf-8"], OtherKind::Text),
        (&["text/plain", "text/plain"], OtherKind::Text),
        (&["application/xhtml+xml"], OtherKind::Text),
        (&["application/xml"], OtherKind::Text),
        (&["application/json"], OtherKind::Text),
        (&["image/png"], OtherKind::File),
        (&["image/svg+xml"], OtherKind::File),
        (&["application/pdf"], OtherKind::File),
        (&["application/octet-stream; x=text/html"], OtherKind::File),
    ] {
        let headers: Vec<_> = types.iter().map(|kind| ("content-type", *kind)).collect();
        let judged = shown(&page, &answer(200, &headers));
        assert_eq!(judged, Err(Refusal::NotHtml(kind)), "{types:?}");
    }
    let judged = shown(&page, &answer(200, &[("x-content-type", "text/html")]));
    assert_eq!(judged, Err(Refusal::NotHtml(OtherKind::Unclear)));
    // We ask for no part of a page, and never whether it has changed.
    for status in [206, 304] {
        let headers = [
            ("content-type", "text/html"),
            ("content-range", "bytes 0-2/900"),
        ];
        let judged = shown(&page, &answer(status, &headers));
        assert_eq!(judged, Err(Refusal::NotAsked), "{status}");
    }
}

#[test]
fn only_gzip_may_pack_a_page() {
    let page = ask("https://a.example/").unwrap();
    let gzip = |headers: &[(&str, &str)]| {
        let headers = [&[("content-type", "text/html")], headers].concat();
        shown(&page, &answer(200, &headers)).map(|page| page.gzip)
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

#[test]
fn where_a_page_has_moved_to() {
    let page = ask("https://a.example/b/c?d#e").unwrap();
    let html = ("content-type", "text/html");
    let next = |status, headers: &[(&str, &str)]| match page.judge(&answer(status, headers))? {
        Next::PassOn(_) => Ok(None),
        Next::Ask { question, wait } => {
            assert_eq!(wait, Duration::ZERO);
            Ok(Some(question.address().as_str().to_owned()))
        }
    };
    for status in [301, 302, 303, 307, 308] {
        // It need not be a page that says so.
        let moved = next(status, &[("location", "../x")]);
        assert_eq!(moved, Ok(Some("https://a.example/x#e".to_owned())));
        // Without a new address it is a page like any other.
        for nowhere in [&[html][..], &[html, ("location", " ")]] {
            assert_eq!(next(status, nowhere), Ok(None));
        }
    }
    // Neither of these sends anyone elsewhere.
    for status in [200, 201, 300, 404] {
        assert_eq!(next(status, &[html, ("location", "/x")]), Ok(None));
    }
    for (location, address) in [
        ("//b.example", "https://b.example/#e"),
        ("http://b.example:80/x#y", "https://b.example/x#y"),
        ("?z", "https://a.example/b/c?z#e"),
        ("  /x  ", "https://a.example/x#e"),
        ("/ü", "https://a.example/%C3%BC#e"),
        (
            "https://bücher.example/",
            "https://xn--bcher-kva.example/#e",
        ),
    ] {
        let moved = next(302, &[("location", location)]);
        assert_eq!(moved, Ok(Some(address.to_owned())), "{location}");
    }
    let twice = |a, b| next(302, &[("location", a), ("location", b)]);
    assert!(twice("/x", "/x").is_ok());
    assert_eq!(twice("/x", "/y"), Err(Refusal::NoNewAddress));

    // Not text in any encoding we know of.
    let odd = Answer {
        status: 302,
        headers: vec![("location".to_owned(), b"/\xfc".to_vec())],
    };
    let Ok(Next::Ask { question, .. }) = page.judge(&odd) else {
        panic!("not followed")
    };
    assert_eq!(question.request().target, "/%FC");
}

#[test]
fn only_a_kept_connection_that_ended_is_replaced_and_only_once() {
    let page = ask("https://a.example/b").unwrap();
    for failure in [
        Failure::NameNotFound,
        Failure::NotPublic,
        Failure::NoConnection,
        Failure::NoAnswer,
        Failure::Certificate(CertificateProblem::Expired),
        Failure::BadAnswer,
        Failure::BrokeOff,
    ] {
        assert_eq!(page.after(failure).err(), Some(failure));
    }
    let ended = Failure::KeptConnectionEnded;
    let again = page.after(ended).unwrap();
    let expected = Request {
        new_connection: true,
        ..page.request().clone()
    };
    assert_eq!(again.request(), &expected);
    assert_eq!(again.after(ended).err(), Some(ended));
    // Nor once the page has moved.
    let moved = again.judge(&answer(302, &[("location", "/c")]));
    let Ok(Next::Ask { question, .. }) = moved else {
        panic!("not followed")
    };
    assert_eq!(question.after(ended).err(), Some(ended));
}

#[test]
fn a_certificate_may_only_name_public_addresses_without_encryption() {
    for (address, server, target) in [
        (
            "http://ocsp.example/MFEw%2FJQ%3D",
            "ocsp.example",
            "/MFEw%2FJQ%3D",
        ),
        ("HTTP://CRL.example:80/a.crl?b", "crl.example", "/a.crl?b"),
        ("http://1.1.1.1", "1.1.1.1", "/"),
    ] {
        let expected = Ok((server.to_owned(), target.to_owned()));
        assert_eq!(named_by_certificate(address), expected, "{address}");
    }
    for (address, refusal) in [
        ("https://ocsp.example/", Refusal::Scheme),
        ("ldap://ocsp.example/", Refusal::Scheme),
        ("file://server.example/a.crl", Refusal::Scheme),
        ("\\\\server\\a.crl", Refusal::Scheme),
        ("", Refusal::Scheme),
        ("http://ocsp.example:8080/", Refusal::Port),
        ("http://me:secret@ocsp.example/", Refusal::Login),
        ("http://router/", Refusal::LocalName),
        ("http://printer.local/", Refusal::LocalName),
        ("http://localhost/", Refusal::LocalName),
        ("http://192.168.1.1/", Refusal::NotPublic),
        ("http://0x7f.1/", Refusal::NotPublic),
        ("http://[::ffff:10.0.0.1]/", Refusal::NotPublic),
    ] {
        assert_eq!(named_by_certificate(address), Err(refusal), "{address}");
    }
}
