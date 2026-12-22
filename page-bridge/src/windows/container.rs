//! A Windows container (AppContainer) for one locked-down process, made for
//! that process alone.
//!
//! Its name is random and never used again. Windows needs the container's
//! profile (a folder and registry entries) only to start a process in it, so
//! the browser deletes the profile while the process is still paused and then
//! checks that it is gone: the process has nowhere of its own to leave
//! anything, and nothing of one start reaches another.
//!
//! A browser that ends between making and deleting leaves a profile behind.
//! For as long as a browser works on a container it holds a named mutex with
//! the container's name, which Windows closes with the browser however that
//! ends. [`delete_abandoned`] deletes profiles with names of this pattern that
//! have no such mutex, and touches no others.

use super::{LockdownError, Sid, check, refuse, wide};
use std::{
    fs,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError,
        LocalFree,
    },
    Security::{
        Authorization::ConvertSidToStringSidW,
        Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
        Isolation::{
            CreateAppContainerProfile, DeleteAppContainerProfile,
            DeriveAppContainerSidFromAppContainerName, GetAppContainerFolderPath,
        },
        PSID,
    },
    System::{
        Com::CoTaskMemFree,
        Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW,
            RegGetValueW, RegOpenKeyExW,
        },
        Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
    },
};

/// What the name of every page process's container starts with; 32 random hex
/// digits follow. The one container all page processes shared before
/// (`RustBrowser.PageProcess`) does not match: another version may be using it.
const PREFIX: &str = "RustBrowser.Page.";
/// Where Windows keeps the profiles of the person's containers, under
/// `HKEY_CURRENT_USER`: `Mappings` by SID, `Storage` by name.
const REGISTRY: &str =
    "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppContainer";
/// How long deleting is tried again, for a program (such as a virus scanner)
/// that has the new folder open for a moment.
const PATIENCE: Duration = Duration::from_millis(250);

/// A container whose profile this browser made and has not yet deleted.
pub(super) struct Container {
    name: String,
    sid: Sid,
    /// The SID as text, as the registry names it.
    sid_text: String,
    /// The profile's folder, once Windows made it.
    folder: Option<PathBuf>,
    deleted: bool,
    /// Tells other browsers that this one is at work on the container. Closed
    /// after the container is deleted.
    _in_use: OwnedHandle,
}

impl Container {
    /// Makes a container that never existed before.
    pub(super) fn new() -> Result<Container, LockdownError> {
        Container::named(&format!("{PREFIX}{}", random_digits()?))
    }

    /// Makes the container `name`, which must be of our pattern and new.
    pub(super) fn named(name: &str) -> Result<Container, LockdownError> {
        let in_use = mark_in_use(name)?;
        let sid = sid_of(name)?;
        // From here on a failure deletes whatever Windows made.
        let mut container = Container {
            name: name.to_owned(),
            sid_text: sid_text(&sid)?,
            sid,
            folder: None,
            deleted: false,
            _in_use: in_use,
        };
        let wide_name = wide(name);
        let display = wide("Rust Browser page process");
        let mut made = ptr::null_mut();
        // SAFETY: all strings are NUL-terminated; no capabilities are passed.
        // The SID written, if any, is freed at once by `Sid`.
        let result = unsafe {
            CreateAppContainerProfile(
                wide_name.as_ptr(),
                display.as_ptr(),
                display.as_ptr(),
                ptr::null(),
                0,
                &mut made,
            )
        };
        if !made.is_null() {
            drop(Sid {
                sid: made,
                local: false,
            });
        }
        // One that exists already is refused too: it would not be new.
        if result != 0 {
            return Err(LockdownError {
                step: "make the page process's AppContainer",
                code: result as u32,
            });
        }
        container.folder = Some(folder_of(name, &container.sid_text)?);
        Ok(container)
    }

    pub(super) fn sid(&self) -> PSID {
        self.sid.sid
    }

    /// The profile's name, SID and folder, for tests.
    #[cfg(feature = "misbehave")]
    pub(super) fn details(&self) -> super::ContainerDetails {
        super::ContainerDetails {
            name: self.name.clone(),
            sid: self.sid_text.clone(),
            folder: self.folder.clone().unwrap_or_default(),
        }
    }

    /// Puts back the registry entry Windows removed with the profile, for tests
    /// of [`Container::confirm_deleted`]. [`Container::remove_mapping`] takes it away.
    #[cfg(feature = "misbehave")]
    pub(super) fn put_mapping_back(&self) {
        use windows_sys::Win32::System::Registry::{KEY_WRITE, RegCreateKeyExW};
        let path = wide(&format!("{REGISTRY}\\Mappings\\{}", self.sid_text));
        let mut key = ptr::null_mut();
        // SAFETY: a NUL-terminated path; the key written is closed by `Key`.
        let result = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                ptr::null(),
                0,
                KEY_WRITE,
                ptr::null(),
                &mut key,
                ptr::null_mut(),
            )
        };
        if result == ERROR_SUCCESS {
            drop(Key(key));
        }
    }

    /// Takes away what [`Container::put_mapping_back`] made.
    #[cfg(feature = "misbehave")]
    pub(super) fn remove_mapping(&self) {
        let path = wide(&format!("{REGISTRY}\\Mappings\\{}", self.sid_text));
        // SAFETY: a NUL-terminated path to an empty key this process made.
        unsafe {
            windows_sys::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr())
        };
    }

    /// Deletes the profile. [`Container::confirm_deleted`] then checks it.
    pub(super) fn delete(&mut self) -> Result<(), LockdownError> {
        let since = Instant::now();
        loop {
            let code = delete_profile(&self.name, self.folder.as_deref());
            if self.remains().is_none() {
                self.deleted = true;
                return Ok(());
            }
            if since.elapsed() >= PATIENCE {
                return Err(LockdownError {
                    step: "delete the page process's AppContainer",
                    code,
                });
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Checks that nothing of the profile is left.
    pub(super) fn confirm_deleted(&self) -> Result<(), LockdownError> {
        self.remains().map_or(Ok(()), |what| Err(refuse(what)))
    }

    /// What is left of the profile. Anything that cannot be read counts.
    fn remains(&self) -> Option<&'static str> {
        let gone = |path: &Path| {
            fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        };
        if !self.folder.as_deref().is_some_and(gone) {
            return Some("its AppContainer's folder is still there");
        }
        let keys = [
            format!("{REGISTRY}\\Mappings\\{}", self.sid_text),
            format!("{REGISTRY}\\Storage\\{}", self.name),
        ];
        keys.iter()
            .any(|key| !matches!(Key::open(key), Err(ERROR_FILE_NOT_FOUND)))
            .then_some("its AppContainer's registry entries are still there")
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        // A start that failed. What cannot be deleted now is abandoned, and
        // deleted before the next start.
        if !self.deleted {
            delete_profile(&self.name, self.folder.as_deref());
        }
    }
}

/// Deletes every container that a browser made for a page process and left
/// behind. Those that cannot be deleted yet stay for the next time: no process
/// will ever run in them again, so they do not keep a page from opening.
pub(super) fn delete_abandoned() {
    let Some(packages) =
        std::env::var_os("LOCALAPPDATA").map(|local| Path::new(&local).join("Packages"))
    else {
        return;
    };
    let mut names = registered();
    // A deletion that was cut short can leave only the folder.
    let folders = fs::read_dir(&packages).into_iter().flatten().flatten();
    names.extend(folders.filter_map(|entry| entry.file_name().into_string().ok()));
    let mut names: Vec<String> = names.iter().filter_map(|name| our_name(name)).collect();
    names.sort();
    names.dedup();
    for name in names {
        if !is_in_use(&name) {
            delete_profile(&name, Some(&packages.join(&name)));
        }
    }
}

/// `name` as [`Container::new`] wrote it, if it is one of its names: Windows
/// keeps names in lower case.
fn our_name(name: &str) -> Option<String> {
    let (prefix, digits) = name.split_at_checked(PREFIX.len())?;
    let digits = digits.to_ascii_lowercase();
    (prefix.eq_ignore_ascii_case(PREFIX)
        && digits.len() == 32
        && digits.bytes().all(|b| b.is_ascii_hexdigit()))
    .then(|| format!("{PREFIX}{digits}"))
}

/// Deletes the profile `name` and its `folder`, and gives the Windows error or 0.
fn delete_profile(name: &str, folder: Option<&Path>) -> u32 {
    let wide_name = wide(name);
    // SAFETY: a NUL-terminated name.
    let result = unsafe { DeleteAppContainerProfile(wide_name.as_ptr()) } as u32;
    // Windows can forget the profile and leave a folder it could not delete.
    match folder.map(fs::remove_dir_all) {
        Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
            error.raw_os_error().unwrap_or(0) as u32
        }
        _ => result,
    }
}

/// 128 random bits as hex digits.
fn random_digits() -> Result<String, LockdownError> {
    let mut bytes = [0u8; 16];
    // SAFETY: fills exactly the buffer given; the system's own generator needs
    // no algorithm handle.
    let status = unsafe {
        BCryptGenRandom(
            ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(LockdownError {
            step: "a new name for the page process's AppContainer",
            code: status as u32,
        });
    }
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The mutex that says a browser is at work on the container `name`, for every
/// session of this computer.
fn mutex_name(name: &str) -> Vec<u16> {
    wide(&format!("Global\\{name}"))
}

fn mark_in_use(name: &str) -> Result<OwnedHandle, LockdownError> {
    const STEP: &str = "claim the page process's AppContainer";
    let wide_name = mutex_name(name);
    // SAFETY: a NUL-terminated name and default security, which lets in only
    // this person and the system.
    let mutex = unsafe { CreateMutexW(ptr::null(), 0, wide_name.as_ptr()) };
    // SAFETY: reads the calling thread's last error; no arguments.
    let code = unsafe { GetLastError() };
    if mutex.is_null() {
        return Err(LockdownError { step: STEP, code });
    }
    // SAFETY: just made or opened, owned from here on.
    let mutex = unsafe { OwnedHandle::from_raw_handle(mutex) };
    if code == ERROR_ALREADY_EXISTS {
        return Err(LockdownError { step: STEP, code });
    }
    Ok(mutex)
}

/// Whether a living browser is at work on the container `name`. Any answer but
/// "there is no such mutex" counts as yes.
fn is_in_use(name: &str) -> bool {
    let wide_name = mutex_name(name);
    // SAFETY: a NUL-terminated name; a handle opened is closed at once, and the
    // last error is read before any other call.
    unsafe {
        let mutex = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide_name.as_ptr());
        if mutex.is_null() {
            return GetLastError() != ERROR_FILE_NOT_FOUND;
        }
        CloseHandle(mutex);
    }
    true
}

/// The container's SID, which follows from its name alone.
fn sid_of(name: &str) -> Result<Sid, LockdownError> {
    let name = wide(name);
    let mut sid = ptr::null_mut();
    // SAFETY: `name` is NUL-terminated; the SID written is freed by `Sid`.
    let result = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
    if result != 0 || sid.is_null() {
        return Err(LockdownError {
            step: "the page process's AppContainer",
            code: result as u32,
        });
    }
    Ok(Sid { sid, local: false })
}

fn sid_text(sid: &Sid) -> Result<String, LockdownError> {
    let mut text = ptr::null_mut();
    // SAFETY: `sid` is a valid SID; Windows writes a string freed below.
    let ok = unsafe { ConvertSidToStringSidW(sid.sid, &mut text) } != 0;
    check(ok, "name the page process's AppContainer")?;
    // SAFETY: a NUL-terminated string Windows just made, freed once after it
    // was copied.
    unsafe {
        let copy = copy_text(text);
        LocalFree(text.cast());
        Ok(copy)
    }
}

/// Copies a NUL-terminated string.
///
/// # Safety
/// `text` must point to one.
unsafe fn copy_text(text: *const u16) -> String {
    let mut length = 0;
    // SAFETY: reads up to the terminator the caller promises.
    let units = unsafe {
        while *text.add(length) != 0 {
            length += 1;
        }
        std::slice::from_raw_parts(text, length)
    };
    String::from_utf16_lossy(units)
}

/// The profile's folder, as Windows gives it.
fn folder_of(name: &str, sid_text: &str) -> Result<PathBuf, LockdownError> {
    let sid = wide(sid_text);
    let mut path = ptr::null_mut();
    // SAFETY: a NUL-terminated SID string; Windows writes a path freed below.
    let result = unsafe { GetAppContainerFolderPath(sid.as_ptr(), &mut path) };
    if result != 0 || path.is_null() {
        return Err(LockdownError {
            step: "find the page process's AppContainer folder",
            code: result as u32,
        });
    }
    // SAFETY: a NUL-terminated path Windows just made, freed once after it was
    // copied.
    let inner = unsafe {
        let copy = copy_text(path);
        CoTaskMemFree(path.cast());
        PathBuf::from(copy)
    };
    // Windows names the folder `AC` inside the profile's own.
    inner
        .parent()
        .filter(|folder| {
            folder
                .file_name()
                .is_some_and(|last| last.eq_ignore_ascii_case(name))
        })
        .map(Path::to_path_buf)
        .ok_or_else(|| refuse("its AppContainer's folder has another name"))
}

/// An open registry key.
struct Key(HKEY);

impl Key {
    /// Opens a key under `HKEY_CURRENT_USER`, or gives the Windows error.
    fn open(path: &str) -> Result<Key, u32> {
        let path = wide(path);
        let mut key = ptr::null_mut();
        // SAFETY: a NUL-terminated path; the key written is closed by `Key`.
        let result =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) };
        if result == ERROR_SUCCESS {
            Ok(Key(key))
        } else {
            Err(result)
        }
    }

    /// The name of the subkey at `index`.
    fn subkey(&self, index: u32) -> Option<Vec<u16>> {
        // A key's name has at most 255 characters.
        let mut name = vec![0u16; 256];
        let mut length = name.len() as u32;
        // SAFETY: the key is open and `name` holds `length` characters.
        let result = unsafe {
            RegEnumKeyExW(
                self.0,
                index,
                name.as_mut_ptr(),
                &mut length,
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if result != ERROR_SUCCESS {
            return None;
        }
        name.truncate(length as usize);
        name.push(0);
        Some(name)
    }

    /// The text `value` of the subkey `subkey` (NUL-terminated), if it is as
    /// short as a container's name.
    fn text(&self, subkey: &[u16], value: &str) -> Option<String> {
        assert_eq!(subkey.last(), Some(&0));
        let value = wide(value);
        let mut text = [0u16; 128];
        let mut bytes = size_of_val(&text) as u32;
        // SAFETY: the key is open, both names are NUL-terminated and `text`
        // holds `bytes` bytes; Windows ends what it writes with a NUL.
        let result = unsafe {
            RegGetValueW(
                self.0,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                text.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if result != ERROR_SUCCESS {
            return None;
        }
        let length = text.iter().position(|&unit| unit == 0)?;
        String::from_utf16(&text[..length]).ok()
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: opened in `open` and closed once.
        unsafe { RegCloseKey(self.0) };
    }
}

/// The names of all containers Windows knows for this person.
fn registered() -> Vec<String> {
    let Ok(mappings) = Key::open(&format!("{REGISTRY}\\Mappings")) else {
        return Vec::new();
    };
    (0..)
        .map_while(|index| mappings.subkey(index))
        .filter_map(|sid| mappings.text(&sid, "Moniker"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leaves `container` as a browser that ended now would, and gives its name
    /// and folder.
    fn abandon(mut container: Container) -> (String, PathBuf) {
        container.deleted = true;
        (container.name.clone(), container.folder.clone().unwrap())
    }

    #[test]
    fn a_container_is_new_and_nothing_of_it_is_left_once_deleted() {
        let (mut first, second) = (Container::new().unwrap(), Container::new().unwrap());
        assert_ne!(first.name, second.name);
        assert_ne!(first.sid_text, second.sid_text);
        let folder = first.folder.clone().unwrap();
        assert!(folder.is_dir());
        assert_eq!(
            first.confirm_deleted().unwrap_err().step,
            "its AppContainer's folder is still there"
        );
        first.delete().unwrap();
        first.confirm_deleted().unwrap();
        assert!(!folder.exists());

        // One that was never deleted goes with the start that failed.
        let folder = second.folder.clone().unwrap();
        assert!(folder.is_dir());
        drop(second);
        assert!(!folder.exists());
    }

    #[test]
    fn a_name_that_was_used_is_refused() {
        let first = Container::new().unwrap();
        let name = first.name.clone();
        // While a browser is at work on it, and once only the profile is left.
        assert_eq!(
            Container::named(&name).err().unwrap().code,
            ERROR_ALREADY_EXISTS
        );
        assert!(first.folder.as_ref().unwrap().is_dir());
        abandon(first);
        assert_eq!(
            Container::named(&name).err().unwrap().step,
            "make the page process's AppContainer"
        );
    }

    #[test]
    fn only_abandoned_containers_are_cleared() {
        let living = Container::new().unwrap();
        let (_, left) = abandon(Container::new().unwrap());
        // A deletion that was cut short: Windows knows no profile any more.
        let only_folder = left.with_file_name(format!(
            "{}{}",
            PREFIX.to_lowercase(),
            random_digits().unwrap()
        ));
        fs::create_dir_all(only_folder.join("AC")).unwrap();
        delete_abandoned();
        assert!(!left.exists());
        assert!(!only_folder.exists());
        assert!(living.folder.as_ref().unwrap().is_dir());
        assert_eq!(
            living.remains().unwrap(),
            "its AppContainer's folder is still there"
        );
        assert!(
            registered()
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&living.name))
        );
    }

    #[test]
    fn only_names_of_our_pattern_are_ours() {
        let digits = "0123456789abcdef0123456789abcdef";
        let ours = format!("{PREFIX}{digits}");
        assert_eq!(our_name(&ours), Some(ours.clone()));
        assert_eq!(our_name(&ours.to_lowercase()), Some(ours.clone()));
        assert_eq!(our_name(&ours.to_uppercase()), Some(ours.clone()));
        for other in [
            "",
            "RustBrowser.PageProcess",
            "rustbrowser.pageprocess",
            "RustBrowser.Page.",
            &ours[..ours.len() - 1],
            &format!("{ours}0"),
            &format!("{PREFIX}{}", "g".repeat(32)),
            &format!("Rust-Browser.Page{digits}"),
            &format!("x{ours}"),
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe",
            "éééééééééééééééééééé",
        ] {
            assert_eq!(our_name(other), None, "{other}");
        }
    }
}
