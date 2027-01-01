//! Seam 2: what goes wrong with a page process's container, and clearing what a
//! crashed browser left behind.
//!
//! These tests are in a program of their own and take turns, because every new
//! `Launcher` clears whatever is abandoned at that moment, whoever left it.
#![cfg(windows)]

use page_bridge::windows::{Hole, Launcher, Lockdown, Program, RESTRICTION_HOLES};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(20);

fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn launcher() -> Launcher {
    // LPAC, or what CI machines check, as in page_process.rs.
    let lockdown = match std::env::var("PAGE_LOCKDOWN").as_deref() {
        Ok("appcontainer") => Lockdown::AppContainer,
        _ => Lockdown::Lpac,
    };
    let program = Path::new(env!("CARGO_BIN_EXE_rust-browser-page"));
    Launcher::new(lockdown, &[(Program::Page, program)]).unwrap()
}

/// Whatever Windows left out of the lockdown without saying so.
#[test]
fn a_lockdown_of_which_any_part_is_missing_keeps_the_page_closed() {
    let _turn = turn();
    let launcher = launcher();
    let mut holes = vec![
        (Hole::NoJob, "not in its job"),
        (Hole::NoLimits, "its job limits something else"),
        (Hole::Privileges, "has privileges"),
        (Hole::ChildProcesses, "child processes allowed"),
    ];
    holes.extend(RESTRICTION_HOLES);
    // CI machines start pages without that part.
    if std::env::var("PAGE_LOCKDOWN").as_deref() != Ok("appcontainer") {
        holes.push((Hole::NotLpac, "not an LPAC"));
    }
    let mut opened = Vec::new();
    for (hole, step) in holes {
        launcher.make_hole(Some(hole));
        match launcher.start(Program::Page, 1) {
            Ok(_) => opened.push(hole),
            // The token of an administrator, as on CI machines, is refused for that first.
            Err(error) if hole == Hole::Privileges && error.step == "elevated" => {}
            Err(error) => assert_eq!(error.step, step, "{hole:?}"),
        }
    }
    assert!(opened.is_empty(), "started with {opened:?}");
}

#[test]
fn a_container_that_is_not_new_confirmed_and_deleted_keeps_the_page_closed() {
    let _turn = turn();
    let launcher = launcher();
    for (hole, step) in [
        (Hole::NameUsed, "claim the process's AppContainer"),
        (Hole::OtherContainer, "in another AppContainer"),
        (Hole::NotDeleted, "its AppContainer's folder is still there"),
        (
            Hole::RegistryLeft,
            "its AppContainer's registry entries are still there",
        ),
    ] {
        launcher.make_hole(Some(hole));
        let error = launcher
            .start(Program::Page, 1)
            .err()
            .unwrap_or_else(|| panic!("{hole:?}: started"));
        assert_eq!(error.step, step, "{hole:?}");
        let container = launcher.last_container_for_tests().unwrap();
        assert!(!container.folder.exists(), "{hole:?}: {container:?}");
        // The next start is a fresh try.
        launcher.make_hole(None);
        launcher.start(Program::Page, 2).unwrap();
        let next = launcher.last_container_for_tests().unwrap();
        assert_ne!(next.name, container.name, "{hole:?}");
    }
}

#[test]
fn a_container_held_open_keeps_its_page_closed_and_is_cleared_once_it_can_be() {
    let _turn = turn();
    let launcher = launcher();
    let long = Duration::from_secs(3);
    launcher.make_hole(Some(Hole::FolderHeld(long)));
    let since = Instant::now();
    let error = launcher.start(Program::Page, 1).err().expect("started");
    assert_eq!(error.step, "delete the process's AppContainer");
    let held = launcher.last_container_for_tests().unwrap();
    // Other pages open meanwhile, and none of them forgets what is left.
    launcher.make_hole(None);
    launcher.start(Program::Page, 2).unwrap();
    launcher.start(Program::Page, 3).unwrap();
    assert!(held.folder.exists() || since.elapsed() >= long);
    let deadline = Instant::now() + WAIT;
    while held.folder.exists() {
        assert!(Instant::now() < deadline, "{held:?} is still there");
        std::thread::sleep(Duration::from_millis(100));
        launcher.start(Program::Page, 4).unwrap();
    }
}

#[test]
fn a_program_that_looks_into_the_containers_folder_for_a_moment_does_no_harm() {
    let _turn = turn();
    let launcher = launcher();
    launcher.make_hole(Some(Hole::FolderHeld(Duration::from_millis(60))));
    launcher.start(Program::Page, 1).unwrap();
    let container = launcher.last_container_for_tests().unwrap();
    assert!(!container.folder.exists());
}

/// Not a test of its own: the browser that
/// `a_crashed_browsers_container_is_cleared_at_the_next_start` ends.
#[test]
#[ignore = "run by another test, which ends it"]
fn browser_that_stops_before_it_deletes_the_container() {
    let launcher = launcher();
    launcher.make_hole(Some(Hole::BrowserStops));
    let _ = launcher.start(Program::Page, 1);
}

/// Another browser, which stops before it deletes a container. Dropping it ends
/// it and removes the folder it ran the page program from.
struct Browser {
    process: Child,
    container: PathBuf,
    stage: PathBuf,
}

impl Browser {
    fn start() -> Browser {
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args([
                "browser_that_stops_before_it_deletes_the_container",
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
        let mut path = |what: &str| {
            lines.by_ref().map_while(Result::ok).find_map(|line| {
                let (_, path) = line.split_once(what)?;
                Some(PathBuf::from(path))
            })
        };
        let (container, stage) = (path("container "), path("stage "));
        let (Some(container), Some(stage)) = (container, stage) else {
            let _ = process.kill();
            let _ = process.wait();
            panic!("the other browser made no container");
        };
        Browser {
            process,
            container,
            stage,
        }
    }

    fn end(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.end();
        // Windows ends its page process, which runs the copy, a moment later.
        let deadline = Instant::now() + WAIT;
        while self.stage.exists() && Instant::now() < deadline {
            let _ = std::fs::remove_dir_all(&self.stage);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn a_crashed_browsers_container_is_cleared_at_the_next_start() {
    let _turn = turn();
    let mut browser = Browser::start();
    // As long as that browser lives, its container is its own.
    drop(launcher());
    assert!(browser.container.is_dir(), "a living browser's was deleted");
    assert!(
        browser.stage.is_dir(),
        "a living browser's programs were deleted"
    );
    browser.end();
    assert!(browser.container.is_dir(), "nothing was left to clear");
    drop(launcher());
    assert!(!browser.container.exists(), "{:?}", browser.container);
    // Nor do its copies of the programs stay, once Windows has ended its page process.
    let deadline = Instant::now() + WAIT;
    while browser.stage.exists() {
        assert!(Instant::now() < deadline, "{:?}", browser.stage);
        std::thread::sleep(Duration::from_millis(100));
        drop(launcher());
    }
}
