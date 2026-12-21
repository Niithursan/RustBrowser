//! Rust Browser's own logins on Windows (ADR 0001): one file in the profile's
//! folder, so deleting the profile removes them.
//!
//! Each password is encrypted on its own with DPAPI for the current Windows
//! user, so listing sites and usernames never decrypts a password; sites and
//! usernames are kept as written, as Chromium keeps them. Any program running
//! as the same user can decrypt them, as with every browser's saved passwords
//! on Windows.
use crate::{logins::MAX_PER_SITE, password_import::Login};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::{HLOCAL, LocalFree},
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

/// The file in the profile's folder.
pub const FILE: &str = "logins.json";
/// The new file, written in full before it replaces [`FILE`].
const TEMPORARY: &str = "logins.json.tmp";
/// Ties the encrypted passwords to this use, so another program's DPAPI data
/// cannot be passed off as a login and these blobs mean nothing elsewhere.
const ENTROPY: &[u8] = b"Rust Browser login store v1";
/// The file format this browser reads and writes.
const VERSION: u32 = 1;
/// Encrypted into every file: a file whose check does not decrypt to this was
/// made for another Windows account or computer, and is not touched.
const CHECK: &[u8] = b"rust-browser-logins";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Contents {
    version: u32,
    /// [`CHECK`], encrypted, in base64; empty until the first write.
    check: String,
    logins: Vec<Entry>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    origin: String,
    username: String,
    /// The password, encrypted with DPAPI, in base64.
    password: String,
}

/// A profile's logins, read once and written back after each change.
pub struct LoginStore {
    path: PathBuf,
    contents: Contents,
}

/// Why the store could not do something. Never names a site, username or
/// password.
#[derive(Debug)]
pub enum StoreError {
    /// The file could not be read or written.
    Io(io::Error),
    /// The file is not a login store this browser can read; it is left as it is.
    Damaged,
    /// Windows could not encrypt or decrypt a password for this user.
    Protection,
    /// The site already has [`MAX_PER_SITE`] logins.
    TooManyForSite,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Io(_) => "Saved passwords could not be read or written.",
            Self::Damaged => {
                "Saved passwords could not be read: the file is damaged or from another Windows account. It was left as it is."
            }
            Self::Protection => "Windows could not protect or unlock a saved password.",
            Self::TooManyForSite => "This site already has the most saved passwords Rust Browser keeps for one site.",
        })
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl LoginStore {
    /// The logins of the profile in `profile`; none when it has no file yet.
    pub fn open(profile: &Path) -> Result<Self, StoreError> {
        let path = profile.join(FILE);
        let contents = match fs::read(&path) {
            Ok(bytes) => {
                let contents: Contents =
                    serde_json::from_slice(&bytes).map_err(|_| StoreError::Damaged)?;
                let check = base64::engine::general_purpose::STANDARD
                    .decode(&contents.check)
                    .ok()
                    .and_then(|sealed| unprotect(&sealed).ok());
                if contents.version != VERSION || check.as_deref() != Some(CHECK) {
                    return Err(StoreError::Damaged);
                }
                contents
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Contents {
                version: VERSION,
                check: String::new(),
                logins: Vec::new(),
            },
            Err(error) => return Err(error.into()),
        };
        Ok(Self { path, contents })
    }

    /// The usernames saved for `origin`, sorted.
    pub fn usernames(&self, origin: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .contents
            .logins
            .iter()
            .filter(|e| e.origin == origin)
            .map(|e| e.username.clone())
            .collect();
        names.sort();
        names
    }

    /// The password saved for `username` on `origin`, if any.
    pub fn password(&self, origin: &str, username: &str) -> Result<Option<String>, StoreError> {
        let Some(entry) = self
            .contents
            .logins
            .iter()
            .find(|e| e.origin == origin && e.username == username)
        else {
            return Ok(None);
        };
        let sealed = base64::engine::general_purpose::STANDARD
            .decode(&entry.password)
            .map_err(|_| StoreError::Damaged)?;
        let plain = unprotect(&sealed)?;
        String::from_utf8(plain)
            .map(Some)
            .map_err(|_| StoreError::Damaged)
    }

    /// Save `password` for `username` on `origin`, replacing a saved one.
    pub fn save(&mut self, origin: &str, username: &str, password: &str) -> Result<(), StoreError> {
        let mut logins = self.contents.logins.clone();
        match logins
            .iter_mut()
            .find(|e| e.origin == origin && e.username == username)
        {
            Some(entry) => entry.password = seal(password)?,
            None if self.usernames(origin).len() >= MAX_PER_SITE => {
                return Err(StoreError::TooManyForSite);
            }
            None => logins.push(Entry {
                origin: origin.into(),
                username: username.into(),
                password: seal(password)?,
            }),
        }
        self.replace(logins)
    }

    /// Add `logins` (an import's) in one write, and say how many were added. A
    /// login already saved for that site and username is kept as it is, and a
    /// site's logins stop at [`MAX_PER_SITE`].
    pub fn save_all(&mut self, logins: &[Login]) -> Result<usize, StoreError> {
        let mut all = self.contents.logins.clone();
        let mut per_site: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        let mut known: std::collections::HashSet<(&str, &str)> = std::collections::HashSet::new();
        for entry in &self.contents.logins {
            *per_site.entry(&entry.origin).or_default() += 1;
            known.insert((&entry.origin, &entry.username));
        }
        let mut added = 0;
        for login in logins {
            let count = per_site.entry(&login.origin).or_default();
            if *count >= MAX_PER_SITE || !known.insert((&login.origin, &login.username)) {
                continue;
            }
            all.push(Entry {
                origin: login.origin.clone(),
                username: login.username.clone(),
                password: seal(&login.password)?,
            });
            *count += 1;
            added += 1;
        }
        if added > 0 {
            self.replace(all)?;
        }
        Ok(added)
    }

    /// Every login's site and username, sorted, without decrypting a password.
    pub fn list(&self) -> Vec<(String, String)> {
        let mut all: Vec<(String, String)> = self
            .contents
            .logins
            .iter()
            .map(|e| (e.origin.clone(), e.username.clone()))
            .collect();
        all.sort();
        all
    }

    /// Delete the login of `username` on `origin`; false when there was none.
    pub fn delete(&mut self, origin: &str, username: &str) -> Result<bool, StoreError> {
        let mut logins = self.contents.logins.clone();
        logins.retain(|e| !(e.origin == origin && e.username == username));
        if logins.len() == self.contents.logins.len() {
            return Ok(false);
        }
        self.replace(logins)?;
        Ok(true)
    }

    /// Remove every login of the profile in `profile`, even from a file that
    /// cannot be read: clearing is the user's explicit choice.
    pub fn clear(profile: &Path) -> Result<(), StoreError> {
        match fs::remove_file(profile.join(FILE)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Write `logins` as the whole file, then keep them: a file is written
    /// beside the old one and renamed over it, so a failure at any point
    /// leaves the old file, and this store, as they were.
    fn replace(&mut self, logins: Vec<Entry>) -> Result<(), StoreError> {
        let check = if self.contents.check.is_empty() {
            base64::engine::general_purpose::STANDARD.encode(protect(CHECK)?)
        } else {
            self.contents.check.clone()
        };
        let contents = Contents {
            version: VERSION,
            check,
            logins,
        };
        let bytes = serde_json::to_vec(&contents).map_err(|_| StoreError::Damaged)?;
        let temporary = self.path.with_file_name(TEMPORARY);
        let written = (|| {
            let mut file = fs::File::create(&temporary)?;
            io::Write::write_all(&mut file, &bytes)?;
            file.sync_all()?;
            drop(file);
            // Replaces the old file in one step (MoveFileExW).
            fs::rename(&temporary, &self.path)
        })();
        if let Err(error) = written {
            let _ = fs::remove_file(&temporary);
            return Err(error.into());
        }
        self.contents = contents;
        Ok(())
    }
}

/// A password encrypted for the current user, in base64.
fn seal(password: &str) -> Result<String, StoreError> {
    Ok(base64::engine::general_purpose::STANDARD.encode(protect(password.as_bytes())?))
}

/// Encrypt `data` for the current Windows user.
fn protect(data: &[u8]) -> Result<Vec<u8>, StoreError> {
    crypt(data, true)
}

/// Decrypt what [`protect`] made for the current Windows user.
fn unprotect(data: &[u8]) -> Result<Vec<u8>, StoreError> {
    crypt(data, false)
}

fn crypt(data: &[u8], seal: bool) -> Result<Vec<u8>, StoreError> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(|_| StoreError::Protection)?,
        pbData: data.as_ptr().cast_mut(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: ENTROPY.len() as u32,
        pbData: ENTROPY.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` and `entropy` point at live slices for the call; DPAPI
    // only reads them. On success `output` is a buffer DPAPI allocated with
    // LocalAlloc, copied out below and then freed exactly once.
    unsafe {
        if seal {
            CryptProtectData(
                &input,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .map_err(|_| StoreError::Protection)?;
        let bytes = if output.pbData.is_null() || output.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec()
        };
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile folder for one test, removed afterwards.
    struct Profile(std::path::PathBuf);

    impl std::ops::Deref for Profile {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn profile() -> Profile {
        // Counted, not timed: two tests can start in the same clock tick, and the
        // first to end would remove the other's folder.
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let folder = std::env::temp_dir().join(format!(
            "rust-browser-login-store-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        // Left by a stopped run whose process number came up again.
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Profile(folder)
    }

    #[test]
    fn a_saved_login_is_listed_and_its_password_comes_back_after_reopening() {
        let folder = profile();
        let mut store = LoginStore::open(&folder).unwrap();
        store
            .save("https://a.test", "me@a.test", "correct horse")
            .unwrap();
        let store = LoginStore::open(&folder).unwrap();
        assert_eq!(store.usernames("https://a.test"), vec!["me@a.test"]);
        assert_eq!(
            store
                .password("https://a.test", "me@a.test")
                .unwrap()
                .as_deref(),
            Some("correct horse")
        );
        assert_eq!(store.password("https://a.test", "you").unwrap(), None);
        assert!(store.usernames("https://b.test").is_empty());
    }

    #[test]
    fn the_file_on_disk_holds_no_password_in_plain_text() {
        let folder = profile();
        let mut store = LoginStore::open(&folder).unwrap();
        let password = "Plain-Text-Secret-7731";
        store.save("https://a.test", "me", password).unwrap();
        let bytes = std::fs::read(folder.join(FILE)).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(password));
        // Nor in UTF-16, nor as base64 of the plain text.
        let wide: Vec<u8> = password.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(!bytes.windows(wide.len()).any(|w| w == wide));
        let encoded = base64::engine::general_purpose::STANDARD.encode(password);
        assert!(!text.contains(&encoded[..16]));
        // The site and username are listed without decrypting.
        assert!(text.contains("https://a.test"));
    }

    #[test]
    fn one_login_can_be_deleted_and_all_cleared() {
        let folder = profile();
        let mut store = LoginStore::open(&folder).unwrap();
        store.save("https://a.test", "one", "pw1").unwrap();
        store.save("https://a.test", "two", "pw2").unwrap();
        store.save("https://b.test", "one", "pw3").unwrap();
        assert!(store.delete("https://a.test", "one").unwrap());
        assert!(!store.delete("https://a.test", "one").unwrap());
        let store = LoginStore::open(&folder).unwrap();
        assert_eq!(
            store.list(),
            vec![
                ("https://a.test".to_string(), "two".to_string()),
                ("https://b.test".to_string(), "one".to_string()),
            ]
        );
        LoginStore::clear(&folder).unwrap();
        assert!(!folder.join(FILE).exists());
        assert!(LoginStore::open(&folder).unwrap().list().is_empty());
        // Clearing a profile without logins is not an error.
        LoginStore::clear(&folder).unwrap();
    }

    #[test]
    fn a_site_keeps_at_most_twenty_logins_but_a_saved_one_can_change() {
        let folder = profile();
        let mut store = LoginStore::open(&folder).unwrap();
        for n in 0..20 {
            store
                .save("https://a.test", &format!("u{n:02}"), "pw")
                .unwrap();
        }
        assert!(matches!(
            store.save("https://a.test", "u20", "pw"),
            Err(StoreError::TooManyForSite)
        ));
        // Changing a saved password and saving on another site still work.
        store.save("https://a.test", "u05", "new").unwrap();
        store.save("https://b.test", "u20", "pw").unwrap();
        let store = LoginStore::open(&folder).unwrap();
        assert_eq!(store.usernames("https://a.test").len(), 20);
        assert_eq!(
            store.password("https://a.test", "u05").unwrap().as_deref(),
            Some("new")
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_or_decrypted_is_an_error_and_left_in_place() {
        let folder = profile();
        let mut store = LoginStore::open(&folder).unwrap();
        store.save("https://a.test", "me", "pw").unwrap();
        let good = std::fs::read(folder.join(FILE)).unwrap();
        // Not a login store at all.
        std::fs::write(folder.join(FILE), b"{not json").unwrap();
        assert!(matches!(
            LoginStore::open(&folder),
            Err(StoreError::Damaged)
        ));
        assert_eq!(std::fs::read(folder.join(FILE)).unwrap(), b"{not json");
        // Readable, but encrypted for someone else: its check does not decrypt.
        let mut other: serde_json::Value = serde_json::from_slice(&good).unwrap();
        other["check"] = serde_json::Value::String(
            base64::engine::general_purpose::STANDARD.encode(b"not DPAPI data at all"),
        );
        let other = serde_json::to_vec(&other).unwrap();
        std::fs::write(folder.join(FILE), &other).unwrap();
        assert!(matches!(
            LoginStore::open(&folder),
            Err(StoreError::Damaged)
        ));
        assert_eq!(std::fs::read(folder.join(FILE)).unwrap(), other);
        // A newer version is not read either.
        let mut newer: serde_json::Value = serde_json::from_slice(&good).unwrap();
        newer["version"] = 2.into();
        std::fs::write(folder.join(FILE), serde_json::to_vec(&newer).unwrap()).unwrap();
        assert!(matches!(
            LoginStore::open(&folder),
            Err(StoreError::Damaged)
        ));
    }

    #[test]
    fn a_write_that_fails_leaves_the_saved_file_and_the_store_as_they_were() {
        let folder = profile();
        let mut store = LoginStore::open(&folder).unwrap();
        store.save("https://a.test", "kept", "pw").unwrap();
        let before = std::fs::read(folder.join(FILE)).unwrap();
        // The new file is written beside the old one first: block that.
        std::fs::create_dir(folder.join(TEMPORARY)).unwrap();
        assert!(matches!(
            store.save("https://a.test", "new", "pw"),
            Err(StoreError::Io(_))
        ));
        assert!(matches!(
            store.delete("https://a.test", "kept"),
            Err(StoreError::Io(_))
        ));
        assert_eq!(std::fs::read(folder.join(FILE)).unwrap(), before);
        assert_eq!(store.usernames("https://a.test"), vec!["kept"]);
        // Once it can be written, the whole file is replaced.
        std::fs::remove_dir(folder.join(TEMPORARY)).unwrap();
        store.save("https://a.test", "new", "pw").unwrap();
        assert!(!folder.join(TEMPORARY).exists());
        assert_eq!(
            LoginStore::open(&folder)
                .unwrap()
                .usernames("https://a.test"),
            vec!["kept", "new"]
        );
    }

    #[test]
    fn bulk_saving_adds_new_logins_keeps_saved_ones_and_stops_at_the_site_limit() {
        let folder = profile();
        let mut store = LoginStore::open(&folder).unwrap();
        store.save("https://a.test", "me", "mine").unwrap();
        let login = |origin: &str, username: &str, password: &str| Login {
            origin: origin.into(),
            username: username.into(),
            password: password.into(),
        };
        let mut logins = vec![
            login("https://a.test", "me", "imported"),
            login("https://b.test", "you", "pw"),
        ];
        logins.extend((0..25).map(|n| login("https://c.test", &format!("u{n:02}"), "pw")));
        assert_eq!(store.save_all(&logins).unwrap(), 21);
        let store = LoginStore::open(&folder).unwrap();
        assert_eq!(
            store.password("https://a.test", "me").unwrap().as_deref(),
            Some("mine")
        );
        assert_eq!(
            store.password("https://b.test", "you").unwrap().as_deref(),
            Some("pw")
        );
        assert_eq!(store.usernames("https://c.test").len(), MAX_PER_SITE);
    }
}
