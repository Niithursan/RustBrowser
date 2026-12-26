//! A crash of the engine on a saved page is reported without what the page says.

use std::process::Command;

const SECRET: &str = "Zebra\u{e9}fish";

/// Not a test of its own: the one below runs it in another process.
#[test]
#[ignore = "crashes on purpose"]
fn crash() {
    own_engine_saved_pages::judge::keep_crashes_quiet();
    // The message quotes the whole text.
    let end = std::hint::black_box(6);
    println!("{}", &SECRET[..end]);
}

#[test]
fn a_crash_says_where_it_was_and_nothing_of_the_page() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash", "--ignored", "--nocapture"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let mut said = String::from_utf8_lossy(&output.stdout).into_owned();
    said += &String::from_utf8_lossy(&output.stderr);
    assert!(
        said.contains("crashed at") && said.contains("crashing.rs:"),
        "{said}"
    );
    assert!(!said.contains("Zebra"), "{said}");
}
