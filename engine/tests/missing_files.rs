//! Whoever loads a page learns which files it still needs, as the engine
//! fetches nothing.

use own_engine::{Page, PageFile, Resources};

const BASE: &str = "test:/pages/a.html";
const PAGE: &[u8] = b"<!DOCTYPE html><link rel=stylesheet href=a.css>\
    <style>@import '../b.css'; p { background: url(back.png) } \
    div { display: none; background: url(hidden.png) }</style>\
    <p><img src=here.png><img src=gone.png><img src=gone.png><div>x</div>";

fn missing(style_sheets: &[(&str, &str)], images: &[&str]) -> Vec<String> {
    let resources = Resources {
        style_sheets: style_sheets
            .iter()
            .map(|(address, css)| PageFile {
                address: (*address).into(),
                bytes: css.as_bytes().into(),
            })
            .collect(),
        images: images
            .iter()
            .map(|address| PageFile {
                address: (*address).into(),
                bytes: b"not a picture".to_vec(),
            })
            .collect(),
        ..Resources::default()
    };
    Page::load(PAGE, BASE, resources).missing_files().to_vec()
}

#[test]
fn a_page_names_the_sheets_and_pictures_it_was_not_handed() {
    // A picture is asked for only where it would show, and each file once.
    assert_eq!(
        missing(&[], &["test:/pages/here.png"]),
        [
            "test:/pages/a.css",
            "test:/pages/../b.css",
            "test:/pages/back.png",
            "test:/pages/gone.png",
        ]
    );
}

#[test]
fn a_sheet_that_arrives_can_name_more_files() {
    let sheets = [
        ("test:/pages/a.css", ""),
        ("test:/pages/../b.css", "@import 'c.css';"),
    ];
    let images = ["test:/pages/here.png", "test:/pages/back.png"];
    assert_eq!(
        missing(&sheets, &images),
        ["test:/pages/../c.css", "test:/pages/gone.png"]
    );
}
