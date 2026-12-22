//! The URL standard's public tests (tests/wpt-url/README.md), through the public
//! calls.

use serde_json::Value;
use web_address::{Refused, WebAddress};

const TESTS: &str = include_str!("wpt-url/urltestdata.json");
/// The tests that do not pass, each as its input and its base, by reason.
const EXCEPTIONS: &[(&str, Option<&str>)] = &[
    // Names that start like an encoded international one and are not. The standard
    // keeps them as they are; here they are refused.
    ("http://a.b.c.xn--pokxncvks", None),
    ("http://10.0.0.xn--pokxncvks", None),
    ("http://a.b.c.XN--pokxncvks", None),
    ("http://a.b.c.Xn--pokxncvks", None),
    ("http://10.0.0.XN--pokxncvks", None),
    ("http://10.0.0.xN--pokxncvks", None),
    ("https://xn--/", None),
    // Schemes that no page is fetched with: spaces before a query, and backslashes.
    // Only the `..` after a part like a Windows drive goes wrong with `https` too.
    ("non-special:opaque  ?hi", None),
    ("non-special:opaque  #hi", None),
    ("non-special:opaque \t\t  \t#hi", None),
    ("non-special:opaque \t\t  #hi", None),
    ("non-special:opaque\t\t  \r #hi", None),
    ("..", Some("abc://x/y/z/C:/")),
    ("\\a", Some("foo://foo/a")),
    ("\\/a", Some("foo://foo/a")),
    ("\\\\a", Some("foo://foo/a")),
    // `file:` addresses, which never open.
    ("file:///w|/m", None),
    ("/", Some("file://h/C:/a/b")),
    ("file:\\\\//", None),
    ("file:\\\\\\\\", None),
    ("file:\\\\\\\\?fox", None),
    ("file:\\\\\\\\#guppy", None),
    ("file://spider///", None),
    ("file:\\\\localhost//", None),
    ("file://\\/localhost//cat", None),
    ("file://localhost//a//../..//", None),
    ("/////mouse", Some("file:///elephant")),
    ("\\/localhost//pig", Some("file://lion/")),
    ("//localhost//pig", Some("file://lion/")),
    ("/..//localhost//pig", Some("file://lion/")),
    ("C|", Some("file://host/dir/file")),
    ("C|", Some("file://host/D:/dir1/dir2/file")),
    ("C|#", Some("file://host/dir/file")),
    ("C|?", Some("file://host/dir/file")),
    ("C|/", Some("file://host/dir/file")),
    ("C|\n/", Some("file://host/dir/file")),
    ("C|\\", Some("file://host/dir/file")),
    ("/c:/foo/bar", Some("file://host/path")),
    ("C|/", Some("file://host/")),
    ("/C:/", Some("file://host/")),
    ("file:C:/", Some("file://host/")),
    ("file:/C:/", Some("file://host/")),
    ("file://localhost//a//../..//foo", None),
    ("file://localhost////foo", None),
    ("file:////foo", None),
    ("file:////one/two", Some("file:///")),
    ("////one/two", Some("file:///")),
    ("file:///.//", Some("file:////")),
    ("file:.//p", None),
    ("file:/.//p", None),
    ("file://xn--/p", None),
    ("/\\//\\/a/../", Some("file:///")),
];

/// What is wrong with the result of one test, if anything is.
fn problem(test: &Value) -> Option<String> {
    let text = |name: &str| test[name].as_str();
    let input = text("input").expect("an input");
    let read = match text("base") {
        None => WebAddress::parse(input),
        Some(base) => WebAddress::parse(base).and_then(|base| base.resolve(input)),
    };
    let address = match (read, test["failure"].as_bool()) {
        (Err(Refused::Unreadable), Some(true)) => return None,
        (Ok(address), None) => address,
        (read, _) => return Some(format!("{read:?}, expected {:?}", text("href"))),
    };
    if Some(address.as_str()) != text("href") {
        return Some(format!("{}, expected {:?}", address.as_str(), text("href")));
    }
    // Not every test names an origin.
    test.get("origin")?;
    // Only an `https` origin is a site. A `blob:` address has the origin of the
    // address in it, but is not one to open.
    let origin = text("origin").filter(|o| o.starts_with("https:") && address.scheme() == "https");
    let site = origin.and_then(|origin| WebAddress::parse(origin).ok()?.site());
    (address.site() != site).then(|| format!("site {:?}, expected {origin:?}", address.site()))
}

#[test]
fn addresses_are_read_as_the_public_tests_expect() {
    let tests: Vec<Value> = serde_json::from_str(TESTS).unwrap();
    let tests: Vec<&Value> = tests.iter().filter(|test| test.is_object()).collect();
    let key = |test: &Value| {
        let base = test["base"].as_str().map(str::to_owned);
        (test["input"].as_str().unwrap_or_default().to_owned(), base)
    };
    let mut wrong = Vec::new();
    let mut excepted = 0;
    for test in &tests {
        let (input, base) = key(test);
        let listed = EXCEPTIONS.contains(&(input.as_str(), base.as_deref()));
        excepted += usize::from(listed);
        match problem(test) {
            Some(problem) if !listed => wrong.push(format!("{input:?} at {base:?}: {problem}")),
            None if listed => wrong.push(format!("{input:?} at {base:?} passes now; unlist it")),
            _ => {}
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert_eq!((tests.len(), excepted), (987, EXCEPTIONS.len()));
}
