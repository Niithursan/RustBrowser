//! What people get knows no exception for the test server. This runs in every build;
//! `src/tests.rs` shows what an ordinary one does.

use std::path::Path;
use std::process::Command;

fn cargo() -> Command {
    let mut cargo = Command::new(env!("CARGO"));
    cargo.current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    cargo
}

/// Cargo turns a feature on for everyone in a build when one package asks for it, so
/// this looks at all packages that are built for people.
#[test]
fn no_package_asks_for_the_exception_outside_its_tests() {
    let tree = |more: &[&str]| {
        let mut cargo = cargo();
        cargo.args(["tree", "--workspace", "--locked", "--edges", "normal,build"]);
        cargo.args(["--prefix", "none", "--format", "{p} features: {f}"]);
        let run = cargo.args(more).output().unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let packages = String::from_utf8(run.stdout).unwrap();
        let here = packages
            .lines()
            .filter(|line| line.starts_with("fetching "));
        here.map(str::to_owned).collect::<Vec<_>>()
    };
    let packages = tree(&[]);
    assert!(!packages.is_empty());
    for package in packages {
        assert!(!package.contains("test-server"), "{package}");
    }
    // Were it asked for, this would show it.
    let with = tree(&["--features", "fetching/test-server"]);
    assert!(
        with.iter().any(|package| package.contains("test-server")),
        "{with:?}"
    );
}

/// Only in a release build, where everything this needs has been built already:
/// `cargo test -p fetching --release`.
#[cfg(not(debug_assertions))]
#[test]
fn a_release_build_with_the_exception_fails() {
    let build = |more: &[&str]| {
        let mut cargo = cargo();
        cargo.args(["build", "--release", "-p", "fetching", "--locked"]);
        let run = cargo.args(more).output().unwrap();
        let said = String::from_utf8_lossy(&run.stderr).into_owned();
        (run.status.success(), said)
    };
    let (built, said) = build(&["--features", "test-server"]);
    let reason = "the exception for the test server must never be in a release build";
    assert!(!built && said.contains(reason), "{said}");
    // Nothing else is wrong with it.
    let (built, said) = build(&[]);
    assert!(built, "{said}");
}
