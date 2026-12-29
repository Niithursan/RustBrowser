//! Finds the tests in a checkout by the rules of web-platform-tests' own
//! manifest tool (tools/manifest/sourcefile.py), for the kinds run here: picture
//! tests, which link to reference pages, crash tests, and the size and position
//! checks that need no script to run them ([`crate::checks`]).

use crate::checkout::Checkout;
use crate::checks;
use crate::compare::Fuzz;
use crate::features::{self, Features, Files, Milestone};
use crate::markup::{Piece, pieces};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// A page that a test is compared with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    /// `None` for a page outside the checkout, such as `about:blank`.
    pub path: Option<String>,
    /// The test must look different from it.
    pub mismatch: bool,
    pub fuzz: Fuzz,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Layout,
    Crash,
    /// Sizes and positions stated in attributes.
    Check,
}

/// Where the size and position checks count, as #187 chose: flexbox, grid,
/// alignment, tables and sizing. Elsewhere such pages are only drawn.
const CHECKED: [&str; 5] = [
    "css/css-align/",
    "css/css-flexbox/",
    "css/css-grid/",
    "css/css-sizing/",
    "css/css-tables/",
];

/// A test that runs no script, or whose only script is the size and position
/// checker, which the runner stands in for.
#[derive(Clone, Debug)]
pub struct Test {
    pub kind: Kind,
    /// What the must-pass list calls it: its path, with its variant if it has
    /// one.
    pub name: String,
    pub path: String,
    pub references: Vec<Reference>,
    /// What a [`Kind::Check`] page has checked.
    pub selectors: Vec<String>,
    /// The features it or its references use that milestone 2 does not support.
    pub unsupported: BTreeSet<String>,
    /// Milestone 1 supports all it uses.
    pub in_milestone_1: bool,
}

impl Test {
    /// Whether all it needs beside what milestone 2 supports are columns.
    pub fn is_of_columns(&self) -> bool {
        let mut needs = self.unsupported.iter();
        !self.unsupported.is_empty() && needs.all(|feature| features::is_of_columns(feature))
    }

    /// Whether it is judged, and not only drawn.
    pub fn counts(&self) -> bool {
        match self.kind {
            Kind::Layout => self.unsupported.is_empty() || self.is_of_columns(),
            Kind::Check => CHECKED.iter().any(|folder| self.path.starts_with(folder)),
            Kind::Crash => false,
        }
    }

    /// Which share of the report it counts in, in words, for the results file.
    pub fn counted_in(&self) -> &'static str {
        match self.kind {
            Kind::Crash => "crash tests",
            _ if !self.counts() => "none",
            Kind::Check if self.unsupported.is_empty() => "checks of milestone 2",
            Kind::Check => "checks",
            Kind::Layout if self.is_of_columns() => "columns",
            Kind::Layout if self.in_milestone_1 => "milestone 1",
            Kind::Layout => "milestone 2",
        }
    }
}

/// The tests of a checkout, sorted by name.
#[derive(Debug, Default)]
pub struct Found {
    /// The script-free ones.
    pub tests: Vec<Test>,
    /// How many picture tests and crash tests there are, scripts included.
    pub layout_tests: usize,
    pub crash_tests: usize,
}

/// What finding tests needs to know about one page.
struct Read {
    features: Features,
    pieces: Vec<Piece>,
}

struct Reader<'a> {
    checkout: &'a Checkout,
    pages: Mutex<HashMap<String, Option<Arc<Features>>>>,
}

impl Files for Reader<'_> {
    fn read(&self, path: &str) -> Option<String> {
        self.checkout.text(path)
    }

    fn local(&self, base: &str, address: &str) -> Option<String> {
        self.checkout.local(base, address)
    }
}

impl Reader<'_> {
    fn read_page(&self, path: &str, text: &str) -> Read {
        let pieces = pieces(text);
        let features = features::of_page(path, &pieces, self);
        Read { features, pieces }
    }

    /// The features of the page at `path`, read once; `None` without one.
    fn features(&self, path: &str) -> Option<Arc<Features>> {
        if let Ok(pages) = self.pages.lock()
            && let Some(known) = pages.get(path)
        {
            return known.clone();
        }
        let text = self.checkout.text(path);
        let features = text.map(|text| Arc::new(self.read_page(path, &text).features));
        if let Ok(mut pages) = self.pages.lock() {
            pages.insert(path.to_owned(), features.clone());
        }
        features
    }

    /// Whether any of `paths` or the pages embedded in them runs a script, and
    /// what they all use.
    fn together(&self, paths: impl Iterator<Item = String>) -> (bool, BTreeSet<String>) {
        let mut script = false;
        let mut used = BTreeSet::new();
        let mut waiting: Vec<String> = paths.collect();
        let mut seen: HashSet<String> = waiting.iter().cloned().collect();
        while let Some(path) = waiting.pop() {
            let Some(features) = self.features(&path) else {
                used.insert("x:missing-page".to_owned());
                continue;
            };
            script |= features.script;
            used.extend(features.used.iter().cloned());
            let embeds = features.embeds.iter();
            waiting.extend(embeds.filter(|e| seen.insert((*e).clone())).cloned());
        }
        (script, used)
    }

    /// The tests in one file, and whether they count as picture or crash tests.
    fn tests(&self, path: &str) -> Option<(Kind, usize, Vec<Test>)> {
        let kind = kind_by_name(path)?;
        let bytes = self.checkout.bytes(path)?;
        let wide = matches!(bytes.get(..2), Some([0xFF, 0xFE] | [0xFE, 0xFF]));
        // Most pages are not tests of these kinds.
        let says = |word: &[u8]| bytes.windows(word.len()).any(|w| w == word);
        if kind == Kind::Layout && !wide && !says(b"match") && !says(b"checkLayout") {
            return None;
        }
        let text = crate::checkout::text_of(&bytes);
        let Read { features, pieces } = self.read_page(path, &text);
        if let Ok(mut pages) = self.pages.lock() {
            pages.insert(path.to_owned(), Some(Arc::new(features)));
        }
        if kind == Kind::Layout
            && let Some(selectors) = checks::selectors(&pieces)
        {
            return self.check(path, selectors);
        }
        let (references, variants) = match kind {
            Kind::Crash | Kind::Check => (Vec::new(), vec![String::new()]),
            Kind::Layout => {
                if is_other_test(path, &pieces) {
                    return None;
                }
                let references = self.references(path, &pieces);
                if references.is_empty() {
                    return None;
                }
                (references, variants(&pieces))
            }
        };
        let referred = references.iter().filter_map(|r| r.path.clone());
        let (script, used) = self.together(referred.chain([path.to_owned()]));
        if script {
            return Some((kind, variants.len(), Vec::new()));
        }
        let (in_milestone_1, unsupported) = supported(used);
        let tests = variants.iter().map(|variant| Test {
            kind,
            name: format!("{path}{variant}"),
            path: path.to_owned(),
            references: references.clone(),
            selectors: Vec::new(),
            unsupported: unsupported.clone(),
            in_milestone_1,
        });
        Some((kind, variants.len(), tests.collect()))
    }

    /// A size and position check, unless a page embedded in it runs a script.
    fn check(&self, path: &str, selectors: Vec<String>) -> Option<(Kind, usize, Vec<Test>)> {
        let page = self.features(path)?;
        let (script, mut used) = self.together(page.embeds.iter().cloned());
        if script {
            return None;
        }
        used.extend(page.used.iter().cloned());
        let (in_milestone_1, unsupported) = supported(used);
        let test = Test {
            kind: Kind::Check,
            name: path.to_owned(),
            path: path.to_owned(),
            references: Vec::new(),
            selectors,
            unsupported,
            in_milestone_1,
        };
        Some((Kind::Check, 1, vec![test]))
    }

    /// The pages linked with `rel=match`, then those with `rel=mismatch`.
    fn references(&self, path: &str, pieces: &[Piece]) -> Vec<Reference> {
        let fuzz: Vec<(Option<String>, Fuzz)> = metas(pieces, "fuzzy")
            .filter_map(|content| {
                let (page, ranges) = match content.rsplit_once(':') {
                    Some((page, ranges)) => (Some(self.checkout.local(path, page)?), ranges),
                    None => (None, content),
                };
                Some((page, Fuzz::read(ranges)?))
            })
            .collect();
        let links = |rel: &'static str| {
            pieces.iter().filter_map(move |piece| {
                let link = is_element(piece, "link") && piece.attribute("rel") == Some(rel);
                piece.attribute("href").filter(|_| link)
            })
        };
        let pages = links("match").map(|href| (href, false));
        let pages = pages.chain(links("mismatch").map(|href| (href, true)));
        pages
            .map(|(href, mismatch)| {
                let path = self.checkout.local(path, href);
                let named = fuzz.iter().find(|(p, _)| p.is_some() && *p == path);
                let fuzz = named.or_else(|| fuzz.iter().find(|(p, _)| p.is_none()));
                Reference {
                    path,
                    mismatch,
                    fuzz: fuzz.map(|(_, fuzz)| *fuzz).unwrap_or_default(),
                }
            })
            .collect()
    }
}

/// Whether milestone 1 supports all of `used`, and what milestone 2 does not.
fn supported(used: BTreeSet<String>) -> (bool, BTreeSet<String>) {
    let by = |feature: &String, milestone| features::is_supported(feature, milestone);
    let first = used.iter().all(|f| by(f, Milestone::One));
    let lacking = used.into_iter().filter(|f| !by(f, Milestone::Two));
    (first, lacking.collect())
}

/// The kind of test a file can be by its name alone.
fn kind_by_name(path: &str) -> Option<Kind> {
    let mut folders: Vec<&str> = path.split('/').collect();
    let file = folders.pop()?;
    let (name, extension) = file.rsplit_once('.')?;
    if !matches!(extension, "html" | "htm" | "xhtml" | "xht" | "xml" | "svg") {
        return None;
    }
    let in_folder = |wanted: &str| folders.contains(&wanted);
    if file.starts_with('.')
        || name.starts_with("MANIFEST")
        || ["resources", "support", "tools"].into_iter().any(in_folder)
        || path.starts_with("css/CSS2/archive/")
        || path.starts_with("css/common/")
    {
        return None;
    }
    // The flag at the end of the name, such as `-manual`, perhaps with others
    // after it, such as `.https`.
    let flag = name.rsplit_once('-').map(|(_, flag)| flag);
    match flag.and_then(|flag| flag.split('.').next()) {
        Some("manual" | "visual") => None,
        Some("crash") => Some(Kind::Crash),
        _ if in_folder("crashtests") => Some(Kind::Crash),
        Some("print") => None,
        _ if in_folder("print") => None,
        _ => Some(Kind::Layout),
    }
}

/// Whether a page that links to a reference is another kind of test after all:
/// one for a person, or one that runs the script test harness.
fn is_other_test(path: &str, pieces: &[Piece]) -> bool {
    let for_people = metas(pieces, "flags").any(|flags| {
        flags.split_whitespace().any(|flag| {
            matches!(
                flag,
                "animated" | "font" | "history" | "interact" | "paged" | "speech" | "userstyle"
            )
        })
    });
    let harness = pieces.iter().any(|piece| {
        is_element(piece, "script") && piece.attribute("src") == Some("/resources/testharness.js")
    });
    (for_people && !is_reference_name(path)) || harness
}

/// Whether the name says that a page is a reference: `ref` or `notref`, perhaps
/// with a number, between hyphens or underscores.
fn is_reference_name(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
    path.contains("/reference/")
        || name.split(['-', '_']).any(|word| {
            let word = word.trim_end_matches(|c: char| c.is_ascii_digit());
            matches!(word, "ref" | "notref")
        })
}

fn is_element(piece: &Piece, wanted: &str) -> bool {
    matches!(piece, Piece::Start { name, .. } if name.rsplit(':').next() == Some(wanted))
}

/// The contents of the `<meta>` elements called `name`.
fn metas<'a>(pieces: &'a [Piece], name: &'a str) -> impl Iterator<Item = &'a str> {
    pieces.iter().filter_map(move |piece| {
        let meta = is_element(piece, "meta") && piece.attribute("name") == Some(name);
        piece.attribute("content").filter(|_| meta)
    })
}

/// What is added to a page's address for each test in it.
fn variants(pieces: &[Piece]) -> Vec<String> {
    let variants: Vec<String> = metas(pieces, "variant").map(str::to_owned).collect();
    if variants.is_empty() {
        vec![String::new()]
    } else {
        variants
    }
}

/// Finds every test in the checkout, on `jobs` threads.
pub fn tests(checkout: &Checkout, jobs: usize) -> Found {
    let files = checkout.files();
    let reader = Reader {
        checkout,
        pages: Mutex::default(),
    };
    let next = AtomicUsize::new(0);
    let parts: Vec<Found> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..jobs)
            .map(|_| {
                scope.spawn(|| {
                    let mut found = Found::default();
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let Some((kind, count, tests)) = reader.tests(path) else {
                            continue;
                        };
                        match kind {
                            Kind::Layout => found.layout_tests += count,
                            Kind::Crash => found.crash_tests += count,
                            // Those that run other scripts are not known.
                            Kind::Check => {}
                        }
                        found.tests.extend(tests);
                    }
                    found
                })
            })
            .collect();
        threads.into_iter().flat_map(|t| t.join()).collect()
    });
    let mut found = Found::default();
    for part in parts {
        found.layout_tests += part.layout_tests;
        found.crash_tests += part.crash_tests;
        found.tests.extend(part.tests);
    }
    found.tests.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_what_can_be_a_test() {
        for (path, kind) in [
            ("css/a/b-001.xht", Some(Kind::Layout)),
            ("css/a/b-crash.html", Some(Kind::Crash)),
            ("css/a/b-crash.https.html", Some(Kind::Crash)),
            ("css/a/crashtests/b.html", Some(Kind::Crash)),
            ("css/a/b-print.html", None),
            ("css/a/print/b.html", None),
            ("css/a/support/b.html", None),
            ("css/a/b-manual.html", None),
            ("css/a/b-support.html", Some(Kind::Layout)),
            ("css/a/b.css", None),
        ] {
            assert_eq!(kind_by_name(path), kind, "{path}");
        }
        for path in ["css/a-ref.html", "css/b-notref2.xht", "a/reference/b.html"] {
            assert!(is_reference_name(path), "{path}");
        }
        assert!(!is_reference_name("css/prefer-ref2x.html"));
    }

    #[test]
    fn a_test_counts_in_one_share_by_its_kind_and_what_it_needs() {
        let test = |kind, path: &str, needs: &[&str], in_milestone_1| Test {
            kind,
            name: path.to_owned(),
            path: path.to_owned(),
            references: Vec::new(),
            selectors: Vec::new(),
            unsupported: needs.iter().map(|&need| need.to_owned()).collect(),
            in_milestone_1,
        };
        let (picture, check) = ("css/a/b.html", "css/css-grid/b.html");
        for (test, counted_in) in [
            (test(Kind::Layout, picture, &[], true), "milestone 1"),
            (test(Kind::Layout, picture, &[], false), "milestone 2"),
            (
                test(Kind::Layout, picture, &["prop:columns"], false),
                "columns",
            ),
            (
                test(Kind::Layout, picture, &["prop:direction"], false),
                "none",
            ),
            (
                test(Kind::Check, check, &[], false),
                "checks of milestone 2",
            ),
            (
                test(Kind::Check, check, &["prop:direction"], false),
                "checks",
            ),
            (test(Kind::Check, picture, &[], false), "none"),
            (test(Kind::Crash, picture, &[], true), "crash tests"),
        ] {
            assert_eq!(test.counted_in(), counted_in, "{test:?}");
        }
    }
}
