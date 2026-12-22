//! What people get knows no exception for the test server. This runs in every build;
//! `src/tests.rs` shows what an ordinary one does.

use std::path::Path;
use std::process::Command;

/// Cargo turns a feature on for everyone in a build when one package asks for it, so
/// this looks at all packages that are built for people.
#[test]
fn no_package_asks_for_the_exception_outside_its_tests() {
    let tree = |more: &[&str]| {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut cargo = Command::new(env!("CARGO"));
        cargo.args(["tree", "--workspace", "--locked", "--edges", "normal,build"]);
        cargo.args(["--prefix", "none", "--format", "{p} features: {f}"]);
        let run = cargo.args(more).current_dir(folder).output().unwrap();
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
