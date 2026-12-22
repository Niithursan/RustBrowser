//! Where a page's links, style sheets, imports and pictures lead. How an
//! address is read is tested in web-address/; here, that every place on a page
//! uses that and the right base.

use own_engine::{MAX_ADDRESS, Page, PageFile, Resources};

const PAGE: &str = "https://a.example/one/two?q";

/// The files a page asks for when it has only `sheets`.
fn asked(html: &str, sheets: &[(&str, &str)]) -> Vec<String> {
    let sheet = |&(address, css): &(&str, &str)| PageFile {
        address: address.into(),
        bytes: css.into(),
    };
    let resources = Resources {
        style_sheets: sheets.iter().map(sheet).collect(),
        ..Resources::default()
    };
    let page = Page::load(html.as_bytes(), PAGE, resources);
    page.missing_files().to_vec()
}

#[test]
fn every_place_on_a_page_resolves_by_the_standard() {
    for (written, address) in [
        ("x", "https://a.example/one/x"),
        ("./x", "https://a.example/one/x"),
        ("../x", "https://a.example/x"),
        ("../../../x", "https://a.example/x"),
        ("/x/y", "https://a.example/x/y"),
        ("//b.example/x", "https://b.example/x"),
        ("?x", "https://a.example/one/two?x"),
        ("https://B.example:443", "https://b.example/"),
        (" x y ", "https://a.example/one/x%20y"),
        // The same file, whatever part of it is meant.
        ("x#y", "https://a.example/one/x"),
    ] {
        for html in [
            format!("<link rel=stylesheet href='{written}'>"),
            format!("<style>@import '{written}';</style>"),
            format!("<style>p {{ background: url('{written}') }}</style><p>x"),
            format!("<p style=\"background: url('{written}')\">x"),
            format!("<img src='{written}'>"),
        ] {
            assert_eq!(asked(&html, &[]), [address], "{html}");
        }
    }
}

#[test]
fn a_style_sheet_resolves_against_itself() {
    let sheet = (
        "https://b.example/css/a.css",
        "@import 'b.css'; p { background: url(../x.png) }",
    );
    let html = "<base href=/other/><link rel=stylesheet href=//b.example/css/a.css><p>x";
    assert_eq!(
        asked(html, &[sheet]),
        ["https://b.example/css/b.css", "https://b.example/x.png"]
    );
}

#[test]
fn the_first_base_with_an_address_counts_for_the_whole_page() {
    let image = "<img src=x>";
    for (base, address) in [
        ("<base href=/b/>", "https://a.example/b/x"),
        ("<base href=//b.example>", "https://b.example/x"),
        ("<base href='#a'>", "https://a.example/one/x"),
        ("<base target=a><base href=/b/>", "https://a.example/b/x"),
        ("<base href=/b/><base href=/c/>", "https://a.example/b/x"),
        // The first one counts even if it cannot be used.
        (
            "<base href='https://a b'><base href=/c/>",
            "https://a.example/one/x",
        ),
        (
            "<base href=data:,a><base href=/c/>",
            "https://a.example/one/x",
        ),
        ("<base href=javascript:a>", "https://a.example/one/x"),
        (
            "<template><base href=/b/></template>",
            "https://a.example/one/x",
        ),
        ("<svg><base href=/b/></svg>", "https://a.example/one/x"),
    ] {
        assert_eq!(asked(&format!("{base}{image}"), &[]), [address], "{base}");
    }
    // Beside a file on the computer nothing opens. The library panicked at this.
    let html = "<base href=file:///a/z:><img src=../x><img src=//b.example/x><img src=https:/c/x>";
    assert_eq!(asked(html, &[]), ["https://c/x"]);
    // Also what comes before it, and a `<style>`.
    let html = "<link rel=stylesheet href=a><style>@import 'b';</style><base href=/b/>";
    assert_eq!(
        asked(html, &[]),
        ["https://a.example/b/a", "https://a.example/b/b"]
    );
    // A `<style>` is not the sheet at the base address.
    let html = "<base href=/b.css><style>@import 'b.css';</style>";
    assert_eq!(asked(html, &[]), ["https://a.example/b.css"]);
}

#[test]
fn a_file_without_an_address_is_missing_and_never_asked_for() {
    let start = "https://a.example/one/";
    let longest = "x".repeat(MAX_ADDRESS - start.len());
    let html = |written: &str| {
        format!(
            "<link rel=stylesheet href='{written}'><style>@import '{written}'; \
             p {{ background: url('{written}') }}</style><p>x<img src='{written}'>"
        )
    };
    let whole = format!("{start}{longest}");
    assert_eq!(asked(&html(&longest), &[]), [whole.clone(), whole]);
    for written in [&format!("{longest}x"), "https://a b/", ""] {
        assert_eq!(asked(&html(written), &[]), [""; 0], "{written}");
    }
}
