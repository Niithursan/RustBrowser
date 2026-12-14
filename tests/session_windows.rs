//! Session format 1 with several windows (v0.18, owner decision: option B).
use rust_browser::{
    navigation,
    settings::Settings,
    storage::{self, MAX_WINDOWS, Snapshot, Store, WindowSnapshot},
};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Profile(PathBuf);
impl Profile {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rust-browser-windows-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn window(urls: &[&str], active: usize) -> WindowSnapshot {
    WindowSnapshot {
        tabs: urls.iter().map(|u| u.to_string()).collect(),
        active,
        pinned: vec![false; urls.len()],
        titles: vec!["Page".into(); urls.len()],
        keep_awake: vec![false; urls.len()],
        test_pages: Vec::new(),
    }
}

fn three_windows() -> Snapshot {
    Snapshot {
        tabs: vec!["https://focused.example/".into(), navigation::HOME.into()],
        active: 1,
        other_windows: vec![
            window(&["https://second.example/a", "https://second.example/b"], 0),
            window(&[navigation::HOME], 0),
        ],
        ..Snapshot::default()
    }
}

#[test]
fn a_single_window_file_is_unchanged_and_has_no_new_field() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    let snapshot = Snapshot {
        tabs: vec!["https://example.com/".into()],
        ..Snapshot::default()
    };
    storage::save(&path, &snapshot).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("other_windows"), "{text}");
    assert_eq!(storage::load(&path).unwrap(), snapshot);
    // A file without the field (any earlier version) loads as one window.
    fs::write(
        &path,
        r#"{"version":1,"tabs":["rust-browser:new-tab"],"active":0}"#,
    )
    .unwrap();
    assert!(storage::load(&path).unwrap().other_windows.is_empty());
}

#[test]
fn several_windows_round_trip() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    let snapshot = three_windows();
    storage::save(&path, &snapshot).unwrap();
    assert!(fs::read_to_string(&path).unwrap().contains("other_windows"));
    assert_eq!(storage::load(&path).unwrap(), snapshot);
}

#[test]
fn window_and_tab_limits() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    let mut snapshot = Snapshot {
        other_windows: vec![window(&[navigation::HOME], 0); MAX_WINDOWS - 1],
        ..Snapshot::default()
    };
    assert!(storage::save(&path, &snapshot).is_ok());
    snapshot.other_windows.push(window(&[navigation::HOME], 0));
    assert!(storage::save(&path, &snapshot).is_err(), "nine windows");
    let too_many_tabs = window(&vec![navigation::HOME; 65], 0);
    let snapshot = Snapshot {
        other_windows: vec![too_many_tabs],
        ..Snapshot::default()
    };
    assert!(
        storage::save(&path, &snapshot).is_err(),
        "65 tabs in another window"
    );
}

#[test]
fn invalid_other_windows_are_rejected() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    let bad = [
        window(&[], 0),
        window(&["https://example.com/"], 1),
        window(&["javascript:alert(1)"], 0),
        window(&["https://user:pw@example.com/"], 0),
        WindowSnapshot {
            pinned: vec![false, true],
            ..window(&["https://a.example/", "https://b.example/"], 0)
        },
        WindowSnapshot {
            titles: vec!["bad\u{7}".into()],
            ..window(&["https://a.example/"], 0)
        },
        WindowSnapshot {
            keep_awake: vec![true, false, true],
            ..window(&["https://a.example/"], 0)
        },
    ];
    for other in bad {
        let snapshot = Snapshot {
            other_windows: vec![other.clone()],
            ..Snapshot::default()
        };
        assert!(storage::save(&path, &snapshot).is_err(), "{other:?}");
    }
}

#[test]
fn an_invalid_file_on_disk_is_preserved_and_not_used() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    // Valid main window, invalid other window: the whole file is refused, kept
    // for recovery, and the browser starts from a default session (as before).
    fs::write(
        &path,
        r#"{"version":1,"tabs":["https://example.com/"],"active":0,
            "other_windows":[{"tabs":["javascript:alert(1)"],"active":0}]}"#,
    )
    .unwrap();
    let (store, snapshot, recovered) = Store::open(&profile.0, || {}).unwrap();
    drop(store);
    assert!(recovered);
    assert_eq!(snapshot, Snapshot::default());
    let preserved = fs::read_dir(&profile.0)
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("session-invalid-")
        });
    assert!(preserved);
}

#[test]
fn snapshots_that_would_exceed_the_file_limit_are_detected() {
    let long = format!("https://example.com/{}", "a".repeat(8000));
    let full = window(&vec![long.as_str(); 64], 0);
    let snapshot = Snapshot {
        other_windows: vec![full; MAX_WINDOWS - 1],
        ..Snapshot::default()
    };
    assert!(snapshot.validate().is_ok());
    assert!(!storage::fits(&snapshot));
    assert!(storage::fits(&Snapshot {
        other_windows: Vec::new(),
        ..snapshot
    }));
}

/// The session fields and rules of 0.17, which had no `other_windows` and did not
/// refuse unknown fields.
#[derive(serde::Deserialize)]
struct Snapshot017 {
    version: u32,
    tabs: Vec<String>,
    active: usize,
    #[serde(default)]
    settings: Settings,
    #[serde(default)]
    pinned: Vec<bool>,
    #[serde(default)]
    titles: Vec<String>,
    #[serde(default)]
    keep_awake: Vec<bool>,
}

#[test]
fn a_file_written_by_0_18_restores_the_focused_window_in_0_17() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    let written = three_windows();
    storage::save(&path, &written).unwrap();
    let old: Snapshot017 = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    // 0.17's validation is the same check without the new field.
    let as_017 = Snapshot {
        version: old.version,
        tabs: old.tabs,
        active: old.active,
        settings: old.settings,
        pinned: old.pinned,
        titles: old.titles,
        keep_awake: old.keep_awake,
        other_windows: Vec::new(),
        test_pages: Vec::new(),
    };
    assert!(as_017.validate().is_ok());
    assert_eq!(as_017.tabs, written.tabs);
    assert_eq!(as_017.active, written.active);
}

/// A window of 64 tabs whose addresses are `length` bytes long.
fn large_window(marker: char, length: usize) -> WindowSnapshot {
    let base = "https://example.test/";
    WindowSnapshot {
        tabs: (0..64)
            .map(|i| {
                format!(
                    "{base}{marker}{i:02}{}",
                    "a".repeat(length - base.len() - 3)
                )
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn an_oversized_session_drops_only_the_least_recently_focused_windows() {
    // Three other windows of about 450 KB each: the main window and the two most
    // recently focused others fit in 1 MiB; the third (least recent) does not.
    let others = vec![
        large_window('x', 7000),
        large_window('y', 7000),
        large_window('z', 7000),
    ];
    let mut snapshot = Snapshot {
        tabs: vec!["https://example.test/main".into()],
        other_windows: others.clone(),
        ..Snapshot::default()
    };
    assert!(!storage::fits(&snapshot));
    assert_eq!(storage::trim_to_fit(&mut snapshot), 1);
    assert!(storage::fits(&snapshot));
    assert_eq!(snapshot.other_windows, others[..2].to_vec());
    assert_eq!(snapshot.tabs, vec!["https://example.test/main".to_string()]);
    snapshot.validate().unwrap();
}

#[test]
fn a_session_that_fits_is_left_unchanged() {
    let mut snapshot = Snapshot {
        tabs: vec!["https://example.test/main".into()],
        other_windows: vec![large_window('x', 7000)],
        ..Snapshot::default()
    };
    let before = snapshot.clone();
    assert_eq!(storage::trim_to_fit(&mut snapshot), 0);
    assert_eq!(snapshot, before);
}

/// Two windows with own-engine tabs, as the browser holds them before saving.
fn with_test_pages() -> Snapshot {
    Snapshot {
        tabs: vec![
            "https://a.example/".into(),
            "rust-browser:test/start".into(),
            "rust-browser:test/rules".into(),
            "https://b.example/".into(),
        ],
        active: 1,
        pinned: vec![true, true, false, false],
        titles: vec!["A".into(), "Start".into(), "Rules".into(), "B".into()],
        keep_awake: vec![false, false, true, false],
        other_windows: vec![window(&["rust-browser:test/boxes"], 0)],
        ..Snapshot::default()
    }
}

#[test]
fn own_engine_tabs_are_saved_as_new_tab_pages_that_0_23_restores() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    let mut saved = with_test_pages();
    saved.store_test_pages();
    assert_eq!(
        saved.tabs,
        [
            "https://a.example/",
            navigation::HOME,
            navigation::HOME,
            "https://b.example/"
        ]
    );
    assert_eq!(
        saved.test_pages,
        [None, Some("start".into()), Some("rules".into()), None]
    );
    assert_eq!(saved.other_windows[0].tabs, [navigation::HOME]);
    storage::save(&path, &saved).unwrap();
    // 0.23 has no `test_pages`: it ignores the field and restores new-tab pages.
    let mut as_023: Snapshot = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    as_023.test_pages.clear();
    as_023.other_windows[0].test_pages.clear();
    as_023.validate().unwrap();
    assert_eq!(as_023.tabs, saved.tabs);
    // A window without own-engine tabs writes no new field.
    let mut plain = three_windows();
    plain.store_test_pages();
    assert!(
        !serde_json::to_string(&plain)
            .unwrap()
            .contains("test_pages")
    );
}

#[test]
fn own_engine_tabs_come_back_while_the_switch_is_on() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    let mut saved = with_test_pages();
    saved.store_test_pages();
    storage::save(&path, &saved).unwrap();
    let mut loaded = storage::load(&path).unwrap();
    loaded.restore_test_pages(true);
    assert_eq!(loaded, with_test_pages());
}

#[test]
fn own_engine_tabs_are_dropped_while_the_switch_is_off() {
    let mut loaded = with_test_pages();
    loaded.store_test_pages();
    loaded.restore_test_pages(false);
    assert_eq!(loaded.tabs, ["https://a.example/", "https://b.example/"]);
    assert_eq!(loaded.pinned, [true, false]);
    assert_eq!(loaded.titles, ["A", "B"]);
    assert_eq!(loaded.keep_awake, [false, false]);
    // The selected Start page was dropped: the next kept tab is selected.
    assert_eq!(loaded.active, 1);
    assert!(loaded.test_pages.is_empty());
    // A window of only own-engine tabs keeps a new-tab page.
    assert_eq!(loaded.other_windows[0].tabs, [navigation::HOME]);
    assert_eq!(loaded.other_windows[0].active, 0);
    loaded.validate().unwrap();
}

#[test]
fn saved_test_pages_must_name_a_shipped_page_over_a_new_tab_page() {
    let mut saved = with_test_pages();
    saved.store_test_pages();
    saved.validate().unwrap();
    for (index, page) in [
        (1, Some("first".to_string())),
        (1, Some("../start".to_string())),
        (0, Some("start".to_string())),
    ] {
        let mut changed = saved.clone();
        changed.test_pages[index] = page;
        assert!(changed.validate().is_err(), "{:?}", changed.test_pages);
    }
    let mut short = saved.clone();
    short.test_pages.pop();
    assert!(short.validate().is_err());
    // An address of a test page never stands in `tabs` itself.
    let unsaved = with_test_pages();
    assert!(unsaved.validate().is_err());
}
