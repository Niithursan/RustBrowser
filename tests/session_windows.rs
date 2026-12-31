//! Session format 1 with several windows (v0.18, owner decision: option B).
use rust_browser::{
    navigation,
    own_place::Place,
    privacy,
    settings::Settings,
    storage::{self, KeptTab, MAX_WINDOWS, Snapshot, Store, WindowSnapshot},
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
        ..WindowSnapshot::default()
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
        ..Snapshot::default()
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

fn place(typed: &str) -> KeptTab {
    KeptTab::Own(Place::typed(typed).unwrap())
}

fn system(address: &str) -> KeptTab {
    KeptTab::System(address.into())
}

fn saved_window(tabs: &[KeptTab], active: usize) -> WindowSnapshot {
    let mut window = WindowSnapshot {
        active,
        ..WindowSnapshot::default()
    };
    for tab in tabs {
        window.push(tab);
    }
    window
}

/// The tabs of the main window of [`with_own_engine_tabs`].
fn mixed_tabs() -> [KeptTab; 6] {
    [
        system("https://a.example/"),
        place("rust-browser:test/start"),
        place("https://story.example/one?page=2#part"),
        place("rust-browser:test/rules"),
        place("http://localhost:8080/"),
        system("https://b.example/"),
    ]
}

/// Two windows with own-engine tabs, as they are saved.
fn with_own_engine_tabs() -> Snapshot {
    let mut main = saved_window(&mixed_tabs(), 2);
    main.pinned = vec![true, true, false, false, false, false];
    main.titles = ["A", "Start", "Story", "Rules", "localhost", "B"]
        .map(String::from)
        .to_vec();
    main.keep_awake = vec![false, false, true, false, false, false];
    let other = saved_window(&[place("https://other.example/")], 0);
    Snapshot::new(Settings::default(), main, vec![other])
}

#[test]
fn own_engine_tabs_come_back_in_the_own_engine() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    let saved = with_own_engine_tabs();
    storage::save(&path, &saved).unwrap();
    let loaded = storage::load(&path).unwrap();
    assert_eq!(loaded, saved);
    let main = loaded.main_window();
    let tabs: Vec<KeptTab> = (0..6).map(|index| main.tab(index).unwrap()).collect();
    assert_eq!(tabs, mixed_tabs());
    assert_eq!(main.tab(6), None);
    assert_eq!(
        loaded.other_windows[0].tab(0),
        Some(place("https://other.example/"))
    );
}

/// A version that knows neither kind of own-engine tab ignores both fields, and a build from
/// between them only the websites. Neither opens an address in the system engine.
#[test]
fn earlier_versions_restore_own_engine_tabs_as_new_tab_pages() {
    let profile = Profile::new();
    let path = profile.0.join("session.json");
    storage::save(&path, &with_own_engine_tabs()).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let expected = [
        "https://a.example/",
        navigation::HOME,
        navigation::HOME,
        navigation::HOME,
        navigation::HOME,
        "https://b.example/",
    ];
    for unknown in [&["test_pages", "own_addresses"][..], &["own_addresses"]] {
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        for field in unknown {
            assert!(value.as_object_mut().unwrap().remove(*field).is_some());
            let other = value["other_windows"][0].as_object_mut().unwrap();
            other.remove(*field);
        }
        let old: Snapshot = serde_json::from_value(value).unwrap();
        old.validate().unwrap();
        assert_eq!(old.tabs, expected);
        assert_eq!(old.other_windows[0].tabs, [navigation::HOME]);
    }
    // A window without own-engine tabs writes neither field.
    let plain = Snapshot::new(
        Settings::default(),
        saved_window(&[system("https://a.example/")], 0),
        Vec::new(),
    );
    let plain = serde_json::to_string(&plain).unwrap();
    assert!(!plain.contains("test_pages") && !plain.contains("own_addresses"));
}

#[test]
fn own_engine_tabs_are_dropped_while_the_switch_is_off() {
    let mut loaded = with_own_engine_tabs();
    loaded.drop_own_tabs();
    assert_eq!(loaded.tabs, ["https://a.example/", "https://b.example/"]);
    assert_eq!(loaded.pinned, [true, false]);
    assert_eq!(loaded.titles, ["A", "B"]);
    assert_eq!(loaded.keep_awake, [false, false]);
    // The selected story was dropped: the next kept tab is selected.
    assert_eq!(loaded.active, 1);
    // A window of only own-engine tabs keeps a new-tab page.
    assert_eq!(loaded.other_windows[0].tabs, [navigation::HOME]);
    assert_eq!(loaded.other_windows[0].active, 0);
    loaded.validate().unwrap();
    let text = serde_json::to_string(&loaded).unwrap();
    assert!(!text.contains("test_pages") && !text.contains(".example/one"));
}

#[test]
fn own_engine_addresses_are_not_saved_when_sessions_are_not_restored() {
    let mut snapshot = with_own_engine_tabs();
    snapshot.settings.restore_session = false;
    let kept = privacy::persistent_snapshot(snapshot, false).unwrap();
    kept.validate().unwrap();
    assert_eq!(kept.main_window().tab(0), Some(system(navigation::HOME)));
    assert!(!serde_json::to_string(&kept).unwrap().contains(".example"));
}

/// What was typed as words, and an address that had a login or is too long, is not written
/// down: the tab comes back on the Start page.
#[test]
fn what_is_no_plain_address_is_saved_as_the_start_page() {
    let long = format!("https://a.example/{}", "x".repeat(9000));
    for typed in ["some words", "https://name:secret@a.example/", &long] {
        let window = saved_window(&[place(typed)], 0);
        assert_eq!(window.tab(0), Some(place("rust-browser:test/start")));
        let text = serde_json::to_string(&window).unwrap();
        for part in ["words", "secret", "a.example"] {
            assert!(!text.contains(part), "{text}");
        }
    }
    // The system engine keeps only what it could open again.
    let window = saved_window(&[system("about:blank")], 0);
    assert_eq!(window.tab(0), Some(system(navigation::HOME)));
}

#[test]
fn a_saved_own_engine_tab_must_be_one_page_over_a_new_tab_page() {
    let saved = with_own_engine_tabs();
    saved.validate().unwrap();
    let some = |text: &str| Some(text.to_string());
    for (index, page) in [
        (1, some("first")),
        (1, some("../start")),
        // Over a website, and beside an own-engine website.
        (0, some("start")),
        (2, some("start")),
    ] {
        let mut changed = saved.clone();
        changed.test_pages[index] = page;
        assert!(changed.validate().is_err(), "{:?}", changed.test_pages);
    }
    for (index, address) in [
        (2, some("story.example")),
        (2, some("https://name:secret@story.example/")),
        (2, some("file:///C:/secret")),
        (2, some("rust-browser:test/start")),
        (2, some(&format!("https://a.example/{}", "x".repeat(9000)))),
        (0, some("https://a.example/")),
    ] {
        let mut changed = saved.clone();
        changed.own_addresses[index] = address;
        assert!(changed.validate().is_err(), "{:?}", changed.own_addresses);
    }
    let mut short = saved.clone();
    short.test_pages.pop();
    assert!(short.validate().is_err());
    let mut short = saved.clone();
    short.own_addresses.pop();
    assert!(short.validate().is_err());
    // An address of a test page never stands in `tabs` itself.
    let mut changed = saved;
    changed.tabs[0] = "rust-browser:test/start".into();
    assert!(changed.validate().is_err());
}

/// Saving such a change may wait for its turn, any other may not.
#[test]
fn only_titles_differ_when_all_else_is_the_same() {
    let titled = |main: &str, other: &str| Snapshot {
        titles: vec![main.into()],
        other_windows: vec![WindowSnapshot {
            titles: vec![other.into()],
            ..window(&[navigation::HOME], 0)
        }],
        ..Snapshot::default()
    };
    let before = titled("A", "B");
    assert!(!before.differs_only_in_titles(&before.clone()));
    assert!(before.differs_only_in_titles(&titled("C", "B")));
    assert!(before.differs_only_in_titles(&titled("A", "C")));
    let mut moved = titled("C", "B");
    moved.tabs = vec!["https://example.com/".into()];
    assert!(!before.differs_only_in_titles(&moved));
    let mut other_moved = titled("A", "C");
    other_moved.other_windows[0].tabs = moved.tabs.clone();
    assert!(!before.differs_only_in_titles(&other_moved));
}
