//! Runs the program itself on a small made-up checkout.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SQUARE: &str = "width: 50px; height: 50px; background: green";

struct Checkout(PathBuf);

impl Checkout {
    /// A checkout with a test for each way one can end.
    fn new(name: &str) -> Checkout {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = std::fs::remove_dir_all(&root);
        let checkout = Checkout(root);
        let html = |link: &str, body: &str| format!("<!DOCTYPE html>{link}{body}");
        let square = html("", &format!("<div style='{SQUARE}'></div>"));
        let same = "<link rel=match href=square-ref.html>";
        let pages = [
            ("css/a/square-ref.html", square.clone()),
            ("css/a/empty-ref.html", html("", "")),
            ("css/a/right.html", html(same, &square)),
            (
                "css/a/wrong.html",
                html(
                    same,
                    "<div style='width: 50px; height: 49px; background: green'>",
                ),
            ),
            (
                "css/a/nearly.html",
                html(
                    &format!("{same}<meta name=fuzzy content='0-255;0-50'>"),
                    "<div style='width: 50px; height: 49px; background: green'>",
                ),
            ),
            (
                "css/a/blank.html",
                html("<link rel=match href=empty-ref.html>", ""),
            ),
            (
                "css/a/same.html",
                html("<link rel=mismatch href=square-ref.html>", &square),
            ),
            (
                "css/a/flex.html",
                html(same, &format!("<div style='display: flex'>{square}")),
            ),
            (
                "css/a/filter.html",
                html(same, &format!("<div style='filter: none'>{square}")),
            ),
            // Counted apart from the others.
            (
                "css/a/columns.html",
                html(same, &format!("<div style='columns: 1'>{square}")),
            ),
            (
                "css/a/script.html",
                html(same, &format!("<script>x</script>{square}")),
            ),
            ("css/a/one-crash.html", html("", "<p>x")),
            (
                // Its sheet is inside CDATA and imports another from the root,
                // and `&nbsp;` is known from the doctype.
                "css/b/page.xht",
                "<!DOCTYPE html PUBLIC '-//W3C//DTD XHTML 1.0 Strict//EN' 'x'>\n\
                 <html xmlns='http://www.w3.org/1999/xhtml'><head>\
                 <link rel='match' href='../a/square-ref.html'/>\
                 <style><![CDATA[ @import '/css/b/support/square.css'; p > b { color: red } ]]>\
                 </style></head><body><div><p/>&nbsp;</div></body></html>"
                    .to_owned(),
            ),
            (
                "css/b/support/square.css",
                format!("div {{ {SQUARE} }} p {{ margin: 0 }}"),
            ),
        ];
        for (path, text) in pages {
            checkout.write(path, &text);
        }
        checkout.write("must-pass.txt", "css/a/right.html\ncss/b/page.xht\n");
        checkout
    }

    /// Adds a page that checks sizes: 50 wide and `height` high, by its
    /// attributes. `script` is what it runs.
    fn write_check(&self, path: &str, height: &str, script: &str) {
        let page = format!(
            "<!DOCTYPE html><script src=/resources/testharness.js></script>\
             <script src=/resources/check-layout-th.js></script>\
             <body onload=\"{script}\"><div class=a style='{SQUARE}' \
             data-expected-width=50 data-expected-height={height} data-offset-x=8></div>"
        );
        self.write(path, &page);
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.0.join(path)).unwrap()
    }

    fn run(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_layout-tests"))
            .arg("--checkout")
            .arg(&self.0)
            .arg("--list")
            .arg(self.0.join("must-pass.txt"))
            .arg("--out")
            .arg(self.0.join("out"))
            .args(arguments)
            .env("GITHUB_STEP_SUMMARY", self.0.join("summary.md"))
            .output()
            .unwrap()
    }

    /// How a test ended in the last run.
    fn result(&self, test: &str) -> Option<String> {
        let results = self.read("out/results.tsv");
        let line = results.lines().find_map(|line| line.strip_prefix(test))?;
        line.split('\t').nth(1).map(str::to_owned)
    }
}

fn printed(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn each_test_is_judged_by_its_references() {
    let checkout = Checkout::new("judged");
    let output = checkout.run(&[]);
    assert!(output.status.success(), "{output:?}");
    for (test, result) in [
        ("css/a/right.html", Some("passed")),
        ("css/a/nearly.html", Some("passed")),
        ("css/b/page.xht", Some("passed")),
        ("css/a/wrong.html", Some("50 pixels differ, by 255")),
        ("css/a/blank.html", Some("blank")),
        (
            "css/a/same.html",
            Some("looks like a page it must differ from"),
        ),
        ("css/a/one-crash.html", Some("drawn")),
        // Counts for milestone 2 only.
        ("css/a/flex.html", Some("passed")),
        // These do not count: one needs more than milestone 2, one a script.
        ("css/a/filter.html", None),
        ("css/a/columns.html", Some("passed")),
        ("css/a/script.html", None),
    ] {
        assert_eq!(checkout.result(test).as_deref(), result, "{test}");
    }
    // The newly passing test is named, and is no failure.
    for text in [&printed(&output), &checkout.read("summary.md")] {
        assert!(text.contains("4 of 7 picture tests pass (57.1%)"), "{text}");
        let first = "3 of 6 of milestone 1's picture tests pass (50.0%)";
        assert!(text.contains(first), "{text}");
        assert!(text.contains("\ncss/a/nearly.html\n"), "{text}");
        assert!(text.contains("| css/a | 3 | 6 | 2 | 1 | 0 |"), "{text}");
    }
}

#[test]
fn size_and_position_checks_are_judged_by_their_attributes_and_reported_apart() {
    let checkout = Checkout::new("checks");
    let check = "checkLayout('.a')";
    for (path, height, script) in [
        ("css/css-grid/right.html", "50", check),
        ("css/css-grid/wrong.html", "52", check),
        ("css/css-grid/nothing.html", "50", "checkLayout('.b')"),
        (
            "css/css-grid/unread.html",
            "50",
            "checkLayout('.a:unknown')",
        ),
        (
            "css/css-grid/scripted.html",
            "50",
            "change(); checkLayout('.a')",
        ),
        ("css/a/elsewhere.html", "50", check),
    ] {
        checkout.write_check(path, height, script);
    }
    checkout.write("must-pass.txt", "css/css-grid/right.html\n");
    let output = checkout.run(&[]);
    assert!(output.status.success(), "{output:?}");
    for (test, result) in [
        ("css/css-grid/right.html", Some("passed")),
        (
            "css/css-grid/wrong.html",
            Some("1 of 3 measures are wrong, first div data-expected-height 52: 50"),
        ),
        (
            "css/css-grid/nothing.html",
            Some("nothing was checked: nothing it selects says a size"),
        ),
        (
            "css/css-grid/unread.html",
            Some("nothing was checked: the engine cannot read \".a:unknown\""),
        ),
        ("css/css-grid/scripted.html", None),
        ("css/a/elsewhere.html", None),
    ] {
        assert_eq!(checkout.result(test).as_deref(), result, "{test}");
    }
    let text = printed(&output);
    let checks = "1 of 4 size and position checks pass (25.0%), apart from the picture tests";
    assert!(text.contains(checks), "{text}");
    assert!(text.contains("4 of 7 picture tests pass (57.1%)"), "{text}");
    assert!(
        text.contains("| css/css-grid | 3 | 4 | 1 | 2 | 0 |"),
        "{text}"
    );

    // One on the must-pass list that fails is lost, as a picture test is.
    checkout.write("must-pass.txt", "css/css-grid/wrong.html\n");
    assert_eq!(checkout.run(&[]).status.code(), Some(1));
    // Elsewhere it is only drawn, and only in a full run.
    checkout.write("must-pass.txt", "");
    checkout.run(&["--full"]);
    let drawn = checkout.result("css/a/elsewhere.html");
    assert_eq!(drawn.as_deref(), Some("drawn"));
}

#[test]
fn a_listed_test_that_fails_fails_the_run_and_leaves_its_pictures() {
    let checkout = Checkout::new("lost");
    for (listed, why) in [
        ("css/a/wrong.html", "50 pixels differ, by 255"),
        ("css/a/gone.html", "it is not among the tests that count"),
    ] {
        checkout.write("must-pass.txt", &format!("{listed}\n"));
        let output = checkout.run(&[]);
        assert_eq!(output.status.code(), Some(1));
        let text = printed(&output);
        assert!(text.contains(&format!("\n{listed}: {why}")), "{text}");
    }
    checkout.write("must-pass.txt", "css/a/wrong.html\n");
    checkout.run(&[]);
    for picture in ["test", "reference", "difference"] {
        let path = format!("out/pictures/css_a_wrong.html-{picture}.png");
        assert!(checkout.0.join(&path).exists(), "{path}");
    }
}

#[test]
fn update_list_adds_what_newly_passes_and_removes_nothing() {
    let checkout = Checkout::new("updated");
    checkout.write("must-pass.txt", "css/a/wrong.html\n");
    let output = checkout.run(&["--update-list"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        checkout.read("must-pass.txt"),
        "css/a/columns.html\ncss/a/flex.html\ncss/a/nearly.html\ncss/a/right.html\ncss/a/wrong.html\ncss/b/page.xht\n"
    );
}

#[test]
fn a_path_keeps_the_tests_and_the_list_to_itself() {
    let checkout = Checkout::new("filtered");
    checkout.write("must-pass.txt", "css/a/gone.html\ncss/b/page.xht\n");
    let output = checkout.run(&["css/b"]);
    assert!(output.status.success(), "{output:?}");
    assert!(printed(&output).contains("1 of 1 picture tests pass"));
    // Asking for a test that does not count says why.
    let output = checkout.run(&["filter"]);
    assert!(printed(&output).contains("css/a/filter.html needs prop:filter"));
    assert!(!output.status.success());
}

#[test]
fn a_full_run_also_draws_pages_that_do_not_count() {
    let checkout = Checkout::new("full");
    let output = checkout.run(&["--full"]);
    assert!(output.status.success(), "{output:?}");
    assert!(printed(&output).contains("4 of 7 picture tests pass"));
    assert!(printed(&output).contains("1 of 1 picture tests that need columns too pass"));
    assert!(printed(&output).contains("1 crash tests and 1 other pages drawn"));
    assert_eq!(
        checkout.result("css/a/filter.html").as_deref(),
        Some("drawn")
    );
}

#[test]
fn a_full_run_compares_the_shares_with_the_milestones_targets_and_enforces_nothing() {
    let checkout = Checkout::new("target");
    let output = checkout.run(&["--full"]);
    assert!(output.status.success(), "{output:?}");
    for missed in [
        "is below milestone 1's target of 75%",
        "is below milestone 2's target of 80%",
    ] {
        assert!(checkout.read("summary.md").contains(missed), "{missed}");
    }
    let output = checkout.run(&["--full", "css/a/right.html"]);
    assert!(printed(&output).contains("reaches milestone 1's target of 75%"));
    assert!(printed(&output).contains("reaches milestone 2's target of 80%"));
    // Pull requests only keep what passes.
    assert!(!printed(&checkout.run(&[])).contains("target of"));
}
