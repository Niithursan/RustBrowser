//! A bounded, coalescing background writer. Session files contain browsing URLs:
//! keep them inside the user's profile, never log their contents or commit them.
use crate::{
    engine_api::WebLocation, navigation, own_place::Place, settings::Settings, tabs::MAX_TABS,
    test_pages,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Normal windows restored at most (the main window and seven others).
pub const MAX_WINDOWS: usize = 8;

/// Another normal window's tabs, saved beside the main window (format 1, v0.18).
/// Validated exactly like the main window's tab fields.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct WindowSnapshot {
    pub tabs: Vec<String>,
    pub active: usize,
    #[serde(default)]
    pub pinned: Vec<bool>,
    #[serde(default)]
    pub titles: Vec<String>,
    #[serde(default)]
    pub keep_awake: Vec<bool>,
    /// Own-engine tabs on a test page, by position: its name, or `None` for any other
    /// tab. The entry in `tabs` of an own-engine tab is the new-tab page, which earlier
    /// versions, ignoring this field, restore instead. Empty when the window has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub test_pages: Vec<Option<String>>,
    /// The same for own-engine tabs on a website: its address. A field of its own,
    /// because builds that know only `test_pages` refuse a file with anything else there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own_addresses: Vec<Option<String>>,
}

/// What brings a tab back: the page it was on and the engine that shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeptTab {
    /// The new-tab page or a website, in the system engine.
    System(String),
    Own(Place),
}

impl WindowSnapshot {
    /// Adds a tab as it is to be saved. What cannot be saved comes back as the page its
    /// engine starts on. `pinned`, `titles` and `keep_awake` are for the caller to fill.
    pub fn push(&mut self, tab: &KeptTab) {
        let (address, test_page, own_address) = match tab {
            KeptTab::System(url) => {
                let url = Some(url.as_str()).filter(|url| navigation::address(url).is_ok());
                (url.unwrap_or(navigation::HOME), None, None)
            }
            KeptTab::Own(place) => match place.saved() {
                Place::TestPage { name, .. } => (navigation::HOME, Some(name.to_owned()), None),
                place => (navigation::HOME, None, Some(place.address())),
            },
        };
        let index = self.tabs.len();
        self.tabs.push(address.into());
        for (list, own) in [
            (&mut self.test_pages, test_page),
            (&mut self.own_addresses, own_address),
        ] {
            if own.is_some() || !list.is_empty() {
                list.resize(index, None);
                list.push(own);
            }
        }
    }

    /// The tab at `index`, if there is one.
    pub fn tab(&self, index: usize) -> Option<KeptTab> {
        let url = self.tabs.get(index)?;
        let test_page = named(&self.test_pages, index).and_then(test_page);
        let website = named(&self.own_addresses, index).and_then(website);
        Some(match test_page.or(website) {
            Some(place) => KeptTab::Own(place),
            None => KeptTab::System(url.clone()),
        })
    }

    /// Every tab, in order.
    pub fn kept_tabs(&self) -> impl Iterator<Item = KeptTab> + '_ {
        (0..self.tabs.len()).filter_map(|index| self.tab(index))
    }

    /// Leaves out own-engine tabs with their pin, title and keep-awake state. A window
    /// left with no tab gets the new-tab page.
    pub fn drop_own_tabs(&mut self) {
        let is_kept = |tab| matches!(tab, KeptTab::System(_));
        let kept: Vec<bool> = self.kept_tabs().map(is_kept).collect();
        self.test_pages.clear();
        self.own_addresses.clear();
        let count = kept.iter().filter(|k| **k).count();
        if count == 0 {
            *self = WindowSnapshot {
                tabs: vec![navigation::HOME.into()],
                ..WindowSnapshot::default()
            };
            return;
        }
        // The selected tab stays selected; if it was left out, the next kept tab
        // (or the last) is.
        let before = kept.iter().take(self.active).filter(|k| **k).count();
        self.active = before.min(count - 1);
        fn keep_only<T>(items: &mut Vec<T>, kept: &[bool]) {
            if items.len() == kept.len() {
                let mut flags = kept.iter();
                items.retain(|_| flags.next().copied().unwrap_or(true));
            }
        }
        keep_only(&mut self.tabs, &kept);
        keep_only(&mut self.pinned, &kept);
        keep_only(&mut self.titles, &kept);
        keep_only(&mut self.keep_awake, &kept);
    }

    /// The tab rules every saved window must meet.
    fn is_valid(&self) -> bool {
        let count = self.tabs.len();
        let fits = |length: usize| length == 0 || length == count;
        let own_tabs = (0..count).all(|index| {
            let test_name = named(&self.test_pages, index);
            match (test_name, named(&self.own_addresses, index)) {
                (None, None) => true,
                (Some(name), None) => test_page(name).is_some() && self.is_new_tab(index),
                (None, Some(address)) => website(address).is_some() && self.is_new_tab(index),
                (Some(_), Some(_)) => false,
            }
        });
        (1..=MAX_TABS).contains(&count)
            && self.active < count
            && self.tabs.iter().all(|url| {
                url == navigation::HOME
                    || (url.len() <= navigation::MAX_ADDRESS
                        && navigation::address(url).as_deref() == Ok(url.as_str()))
            })
            && fits(self.test_pages.len())
            && fits(self.own_addresses.len())
            && own_tabs
            && fits(self.pinned.len())
            && !self.pinned.windows(2).any(|pair| !pair[0] && pair[1])
            && fits(self.keep_awake.len())
            && fits(self.titles.len())
            && !self
                .titles
                .iter()
                .any(|title| title.chars().count() > 120 || title.chars().any(char::is_control))
    }

    fn is_new_tab(&self, index: usize) -> bool {
        self.tabs
            .get(index)
            .is_some_and(|url| url == navigation::HOME)
    }
}

/// What an own-engine tab at `index` is saved as in this list.
fn named(list: &[Option<String>], index: usize) -> Option<&str> {
    list.get(index)?.as_deref()
}

/// The test page of this name, if it ships.
fn test_page(name: &str) -> Option<Place> {
    test_pages::name(&test_pages::address(name)).map(Place::test_page)
}

/// The website at this address, if it is written as it was saved.
fn website(address: &str) -> Option<Place> {
    let website = WebLocation::parse(address).ok()?;
    (website.as_str() == address).then_some(Place::Address(website))
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Snapshot {
    pub version: u32,
    pub tabs: Vec<String>,
    pub active: usize,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub pinned: Vec<bool>,
    #[serde(default)]
    pub titles: Vec<String>,
    #[serde(default)]
    pub keep_awake: Vec<bool>,
    /// The other open normal windows (the fields above hold the most recently
    /// focused one). Written only when more than one window is open, so a
    /// single-window file is unchanged; versions before 0.18 ignore it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_windows: Vec<WindowSnapshot>,
    /// The main window's own-engine tabs (see `WindowSnapshot::test_pages`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub test_pages: Vec<Option<String>>,
    /// See `WindowSnapshot::own_addresses`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own_addresses: Vec<Option<String>>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            version: 1,
            tabs: vec![navigation::HOME.into()],
            active: 0,
            settings: Settings::default(),
            pinned: Vec::new(),
            titles: Vec::new(),
            keep_awake: Vec::new(),
            other_windows: Vec::new(),
            test_pages: Vec::new(),
            own_addresses: Vec::new(),
        }
    }
}

impl Snapshot {
    /// Whether these are the same tabs and settings with other titles.
    pub fn differs_only_in_titles(&self, other: &Self) -> bool {
        let without_titles = |snapshot: &Self| {
            let mut snapshot = snapshot.clone();
            snapshot.titles.clear();
            for window in &mut snapshot.other_windows {
                window.titles.clear();
            }
            snapshot
        };
        self != other && without_titles(self) == without_titles(other)
    }

    /// What is saved of these windows, `main` being the one focused last.
    pub fn new(
        settings: Settings,
        main: WindowSnapshot,
        other_windows: Vec<WindowSnapshot>,
    ) -> Snapshot {
        Snapshot {
            version: 1,
            tabs: main.tabs,
            active: main.active,
            settings,
            pinned: main.pinned,
            titles: main.titles,
            keep_awake: main.keep_awake,
            other_windows,
            test_pages: main.test_pages,
            own_addresses: main.own_addresses,
        }
    }

    /// The window focused last, whose fields stand in the file itself.
    pub fn main_window(&self) -> WindowSnapshot {
        WindowSnapshot {
            tabs: self.tabs.clone(),
            active: self.active,
            pinned: self.pinned.clone(),
            titles: self.titles.clone(),
            keep_awake: self.keep_awake.clone(),
            test_pages: self.test_pages.clone(),
            own_addresses: self.own_addresses.clone(),
        }
    }

    /// See [`WindowSnapshot::drop_own_tabs`], for every window.
    pub fn drop_own_tabs(&mut self) {
        let mut main = self.main_window();
        let mut others = std::mem::take(&mut self.other_windows);
        main.drop_own_tabs();
        others.iter_mut().for_each(WindowSnapshot::drop_own_tabs);
        *self = Snapshot::new(self.settings.clone(), main, others);
    }

    pub fn validate(&self) -> io::Result<()> {
        if self.version != 1
            || !self.main_window().is_valid()
            || self.other_windows.len() >= MAX_WINDOWS
            || !self.other_windows.iter().all(WindowSnapshot::is_valid)
            || self.settings.validate().is_err()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid or unsupported session data",
            ));
        }
        Ok(())
    }
}

/// Whether a snapshot's saved file stays within the size every version accepts
/// on load. A writer that would exceed it leaves out windows with `trim_to_fit`.
pub fn fits(snapshot: &Snapshot) -> bool {
    serde_json::to_vec_pretty(snapshot).is_ok_and(|bytes| bytes.len() as u64 <= MAX_FILE_BYTES)
}

/// Make `snapshot` fit the size limit by leaving out other windows one at a time,
/// least recently focused first (`other_windows` is kept most recent first). The
/// main window is never trimmed. Returns how many windows were left out.
pub fn trim_to_fit(snapshot: &mut Snapshot) -> usize {
    let mut dropped = 0;
    while !fits(snapshot) && snapshot.other_windows.pop().is_some() {
        dropped += 1;
    }
    dropped
}

pub fn load(path: &Path) -> io::Result<Snapshot> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Snapshot::default()),
        Err(error) => return Err(error),
    };
    if file.metadata()?.len() > MAX_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Session file is too large",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Session file is too large",
        ));
    }
    let snapshot: Snapshot = serde_json::from_slice(&bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "Invalid session JSON"))?;
    snapshot.validate()?;
    Ok(snapshot)
}

pub fn save(path: &Path, snapshot: &Snapshot) -> io::Result<()> {
    let sanitized;
    let snapshot = if snapshot.settings.restore_session {
        snapshot
    } else {
        sanitized = Snapshot {
            version: snapshot.version,
            settings: snapshot.settings.clone(),
            ..Snapshot::default()
        };
        &sanitized
    };
    snapshot.validate()?;
    let bytes = serde_json::to_vec_pretty(snapshot)?;
    let temp = path.with_extension("json.tmp");
    let mut file = File::create(&temp)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    // std::fs::rename replaces the destination atomically on Windows (MoveFileExW).
    fs::rename(&temp, path)
}

pub struct Store {
    path: PathBuf,
    write_gate: Arc<Mutex<()>>,
    latest: Arc<Mutex<Option<Snapshot>>>,
    stop: Arc<AtomicBool>,
    wake: SyncSender<()>,
    worker: Option<JoinHandle<()>>,
    _lock: File,
}

impl Store {
    pub fn open(
        profile: &Path,
        on_error: impl Fn() + Send + 'static,
    ) -> io::Result<(Self, Snapshot, bool)> {
        let lock = lock(profile)?;
        Self::open_locked(profile, lock, on_error)
    }

    /// Open with a profile lock already taken by `lock` (before the event loop).
    pub fn open_locked(
        profile: &Path,
        lock: File,
        on_error: impl Fn() + Send + 'static,
    ) -> io::Result<(Self, Snapshot, bool)> {
        let path = profile.join("session.json");
        let temporary = path.with_extension("json.tmp");
        let missing = !path.try_exists()?;
        let (snapshot, recovered) = match load(&path) {
            Ok(_) if missing && temporary.try_exists()? => match load(&temporary) {
                Ok(snapshot) => {
                    fs::rename(&temporary, &path)?;
                    (snapshot, true)
                }
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                    preserve_invalid(&temporary, profile)?;
                    (Snapshot::default(), true)
                }
                Err(error) => return Err(error),
            },
            Ok(snapshot) => (snapshot, false),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                // Preserve invalid data for recovery; do not silently overwrite it.
                preserve_invalid(&path, profile)?;
                if temporary.try_exists()? {
                    match load(&temporary) {
                        Ok(snapshot) => {
                            fs::rename(&temporary, &path)?;
                            (snapshot, true)
                        }
                        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                            preserve_invalid(&temporary, profile)?;
                            (Snapshot::default(), true)
                        }
                        Err(error) => return Err(error),
                    }
                } else {
                    (Snapshot::default(), true)
                }
            }
            Err(error) => return Err(error),
        };
        let latest = Arc::new(Mutex::new(None::<Snapshot>));
        let stored_path = path.clone();
        let write_gate = Arc::new(Mutex::new(()));
        let worker_gate = write_gate.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let (wake, receiver) = mpsc::sync_channel(1);
        let pending = latest.clone();
        let stopping = stop.clone();
        let worker = thread::Builder::new()
            .name("session-writer".into())
            .spawn(move || {
                let write_pending = || {
                    // Serializing disk writes here does not block ordinary queue updates.
                    if let Ok(_guard) = worker_gate.lock()
                        && let Some(snapshot) =
                            pending.lock().ok().and_then(|mut latest| latest.take())
                        && save(&path, &snapshot).is_err()
                    {
                        on_error();
                    }
                };
                while receiver.recv().is_ok() {
                    if !stopping.load(Ordering::Acquire) {
                        thread::sleep(Duration::from_millis(350));
                    }
                    write_pending();
                    if stopping.load(Ordering::Acquire) {
                        // A newer queue can arrive during the preceding write. Flush it too.
                        write_pending();
                        break;
                    }
                }
            })?;
        Ok((
            Self {
                path: stored_path,
                write_gate,
                latest,
                stop,
                wake,
                worker: Some(worker),
                _lock: lock,
            },
            snapshot,
            recovered,
        ))
    }

    pub fn queue(&self, snapshot: Snapshot) {
        if let Ok(mut latest) = self.latest.lock() {
            *latest = Some(snapshot);
        }
        let _ = self.wake.try_send(());
    }

    /// Used after session retention has been disabled in application state. An old
    /// queued write cannot restore URLs after this operation returns successfully.
    pub fn forget_session(&self, settings: Settings) -> io::Result<()> {
        if settings.restore_session {
            return Err(io::Error::other(
                "Disable session retention before clearing.",
            ));
        }
        let _guard = self
            .write_gate
            .lock()
            .map_err(|_| io::Error::other("Session writer unavailable."))?;
        *self
            .latest
            .lock()
            .map_err(|_| io::Error::other("Session writer unavailable."))? = None;
        save(
            &self.path,
            &Snapshot {
                settings,
                ..Snapshot::default()
            },
        )
    }
}

fn preserve_invalid(path: &Path, profile: &Path) -> io::Result<()> {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let backup = profile.join(format!("session-invalid-{nonce}.json"));
    // Reserve a previously unused name; replace only our own empty reservation.
    // This also works on filesystems that do not implement hard links.
    drop(
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)?,
    );
    if let Err(error) = fs::rename(path, &backup) {
        let _ = fs::remove_file(&backup);
        return Err(error);
    }
    Ok(())
}

impl Drop for Store {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.wake.try_send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Take the profile's exclusive lock. `WouldBlock` means a normal window of this
/// profile is running. The operating system releases the lock when its holder
/// exits for any reason, so a crash cannot leave a stale lock behind.
pub fn lock(profile: &Path) -> io::Result<File> {
    fs::create_dir_all(profile)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(profile.join("session.lock"))?;
    lock.try_lock().map_err(|_| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            "This profile is already open. Close the other browser or use RUST_BROWSER_PROFILE.",
        )
    })?;
    Ok(lock)
}

/// One value from `installation.ini` next to the running executable, which Setup
/// writes; a portable copy has none.
pub fn installation_value(key: &str) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let text = fs::read_to_string(exe.parent()?.join("installation.ini")).ok()?;
    if text.len() > 16 * 1024 {
        return None;
    }
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            section = line;
        } else if section == "[Installation]"
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// A validation install (never the production identity) records its own
/// disposable profile, because links Windows starts through its registration get
/// no environment.
fn validation_profile() -> Option<PathBuf> {
    let identity = installation_value("Identity")?;
    if !identity.starts_with("RustBrowser.Validation.") {
        return None;
    }
    let profile = PathBuf::from(installation_value("Profile")?);
    profile.is_absolute().then_some(profile)
}

pub fn profile_dir() -> io::Result<PathBuf> {
    if let Some(value) = std::env::var_os("RUST_BROWSER_PROFILE") {
        return Ok(value.into());
    }
    if let Some(profile) = validation_profile() {
        return Ok(profile);
    }
    default_profile_dir()
}

/// Windows: `%LOCALAPPDATA%\RustBrowser0.1`, the v0.1 location, so upgrading keeps
/// existing cookies and site storage.
#[cfg(windows)]
fn default_profile_dir() -> io::Result<PathBuf> {
    Ok(PathBuf::from(
        std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA is not set"))?,
    )
    .join("RustBrowser")
    .join("v0.1"))
}

/// Elsewhere: `$XDG_DATA_HOME/rust-browser/v0.1`, or `~/.local/share/rust-browser/v0.1`
/// when `XDG_DATA_HOME` is unset or not absolute (as the XDG base directory rules say).
#[cfg(not(windows))]
fn default_profile_dir() -> io::Result<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".local").join("share"))
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    Ok(data.join("rust-browser").join("v0.1"))
}
