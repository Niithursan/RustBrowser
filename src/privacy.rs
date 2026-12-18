//! Private window leases never open normal session/library storage.
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClearRequest {
    pub history: bool,
    pub cookies: bool,
    pub cache: bool,
    pub session: bool,
    pub permissions: bool,
    /// Saved passwords: Rust Browser's own logins and, on Windows, what
    /// WebView2 saved before. Never implied by clearing history.
    pub passwords: bool,
    /// Form data saved by WebView2 autofill. Never implied by clearing history.
    pub autofill: bool,
    pub confirmed: bool,
}
impl ClearRequest {
    pub fn validate(&self) -> io::Result<()> {
        if !self.confirmed
            || !(self.history
                || self.cookies
                || self.cache
                || self.session
                || self.permissions
                || self.passwords
                || self.autofill)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select data and explicitly confirm clearing.",
            ));
        }
        Ok(())
    }
}
pub fn persistent_snapshot(
    mut snapshot: crate::storage::Snapshot,
    private: bool,
) -> Option<crate::storage::Snapshot> {
    if private {
        return None;
    }
    if !snapshot.settings.restore_session {
        snapshot.tabs = vec![crate::navigation::HOME.into()];
        snapshot.active = 0;
        snapshot.pinned.clear();
        snapshot.titles.clear();
        snapshot.keep_awake.clear();
        snapshot.test_pages.clear();
        snapshot.other_windows.clear();
    }
    Some(snapshot)
}
fn plain_directory(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other(
                "Reparse directories are not private storage.",
            ));
        }
    }
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(io::Error::other("Expected an ordinary directory."));
    }
    Ok(())
}
/// A lease folder younger than this is never swept: it may be one that a
/// starting private window has made but not yet locked.
pub const SWEEP_GRACE: std::time::Duration = std::time::Duration::from_secs(60);

/// Nanoseconds since the Unix epoch, as lease folder names record them.
fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

pub struct PrivateLease {
    pub path: PathBuf,
    lock: Option<File>,
}
impl PrivateLease {
    pub fn create(normal: &Path) -> io::Result<Self> {
        fs::create_dir_all(normal)?;
        let root = normal.canonicalize()?.join("private-contexts");
        fs::create_dir_all(&root)?;
        plain_directory(&root)?;
        let root = root.canonicalize()?;
        for attempt in 0..100 {
            let nonce = now_nanos();
            let path = root.join(format!(
                "private-{nonce:032x}-{:08x}-{attempt:02x}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    let lock = OpenOptions::new()
                        .create_new(true)
                        .read(true)
                        .write(true)
                        .open(path.join("lease.lock"))?;
                    lock.try_lock()?;
                    return Ok(Self {
                        path,
                        lock: Some(lock),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other(
            "Could not allocate isolated private storage.",
        ))
    }
    /// Only recognized immediate child directories; live leases, leases made
    /// within `SWEEP_GRACE` and reparse points stay untouched.
    pub fn sweep(normal: &Path) -> io::Result<usize> {
        Self::sweep_at(normal, now_nanos())
    }

    /// `sweep`, at `now` (nanoseconds since the Unix epoch). A lease is made
    /// in steps (its folder, then its lock file, then the lock), so a sweep
    /// in another process, or this one's own at start, could otherwise find a
    /// lease between those steps, lock it first and remove a window's folder
    /// as it opens. Its name records when it was made; a lease made after
    /// `now` (the clock went back) counts as new.
    pub fn sweep_at(normal: &Path, now: u128) -> io::Result<usize> {
        let root = normal.join("private-contexts");
        if !root.exists() {
            return Ok(0);
        }
        plain_directory(&root)?;
        let root = root.canonicalize()?;
        let mut removed = 0;
        for entry in fs::read_dir(&root)?.take(256) {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(rest) = name.strip_prefix("private-") else {
                continue;
            };
            if rest.len() != 44 || !rest.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
                continue;
            }
            let made = rest
                .get(..32)
                .and_then(|hex| u128::from_str_radix(hex, 16).ok());
            if made.is_none_or(|made| now.saturating_sub(made) < SWEEP_GRACE.as_nanos()) {
                continue;
            }
            let path = entry.path();
            if plain_directory(&path).is_err()
                || path.canonicalize()?.parent() != Some(root.as_path())
            {
                continue;
            }
            let lock = match OpenOptions::new()
                .read(true)
                .write(true)
                .open(path.join("lease.lock"))
            {
                Ok(lock) => lock,
                Err(_) => continue,
            };
            if lock.try_lock().is_err() {
                continue;
            }
            // remove_dir_all does not follow symbolic links inside the owned tree.
            if fs::remove_dir_all(&path).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}
impl Drop for PrivateLease {
    fn drop(&mut self) {
        // The application drops views/contexts before this lease. Runtime processes may
        // briefly retain files; retry off the UI thread, with next-launch sweep as fallback.
        let path = self.path.clone();
        let lock = self.lock.take();
        let _ = std::thread::Builder::new()
            .name("private-cleanup".into())
            .spawn(move || {
                let _lock = lock;
                for _ in 0..20 {
                    if fs::remove_dir_all(&path).is_ok() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            })
            .map(|thread| thread.join());
    }
}
/// Session recovery files contain no bookmarks. Corrupt library backups are retained
/// because they may contain the user's only surviving bookmarks; report that limitation.
pub fn clear_session_backups(profile: &Path) -> io::Result<usize> {
    let mut count = 0;
    for entry in fs::read_dir(profile)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name == "session.json.tmp"
            || (name.starts_with("session-invalid-") && name.ends_with(".json"))
        {
            let meta = fs::symlink_metadata(entry.path())?;
            if !meta.is_file() || meta.file_type().is_symlink() {
                return Err(io::Error::other(
                    "Unexpected session recovery path; preserved.",
                ));
            }
            fs::remove_file(entry.path())?;
            count += 1;
        }
    }
    Ok(count)
}
