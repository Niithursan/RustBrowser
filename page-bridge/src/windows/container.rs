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

use super::{LockdownError, Program, Sid, check, refuse, wide};
use std::{
    fs,
    io::ErrorKind,
    os::windows::{
        fs::{FileTypeExt, MetadataExt},
        io::{FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS,
        ERROR_SUCCESS, GetLastError, LocalFree,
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
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::{
        Com::CoTaskMemFree,
        Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW,
            RegGetValueW, RegOpenKeyExW,
        },
        Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
    },
};

/// Where Windows keeps the profiles of the person's containers, under
/// `HKEY_CURRENT_USER`: `Mappings` by SID, `Storage` by name.
const REGISTRY: &str =
    "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppContainer";
/// How long deleting is tried again, for a program (such as a virus scanner)
/// that has the new folder open for a moment.
const PATIENCE: Duration = Duration::from_millis(250);

/// What Windows keeps of a container: a folder and registry entries.
struct Profile {
    name: String,
    /// The container's SID as text, as the registry names it.
    sid: String,
    folder: PathBuf,
}

impl Profile {
    /// Deletes what there is of it and gives the Windows error, or 0.
    ///
    /// The folder goes first, by our own hand: `DeleteAppContainerProfile`
    /// follows a junction in its place and empties what that leads to. Windows
    /// is called only once there is no folder, for the registry entries. Someone
    /// could still put a junction there between the two; only a program that runs
    /// as this person can, and that could delete the same files itself.
    fn delete(&self) -> u32 {
        if let Err(error) = remove_folder(&self.folder) {
            return error.raw_os_error().unwrap_or(0) as u32;
        }
        if !self.is_registered() {
            return 0;
        }
        let name = wide(&self.name);
        // SAFETY: a NUL-terminated name.
        unsafe { DeleteAppContainerProfile(name.as_ptr()) as u32 }
    }

    /// Whether Windows has registry entries for it, or they cannot be read.
    fn is_registered(&self) -> bool {
        [
            format!("{REGISTRY}\\Mappings\\{}", self.sid),
            format!("{REGISTRY}\\Storage\\{}", self.name),
        ]
        .iter()
        .any(|key| !matches!(Key::open(key), Err(ERROR_FILE_NOT_FOUND)))
    }

    /// What is left of it. Anything that cannot be read counts.
    fn remains(&self) -> Option<&'static str> {
        if !fs::symlink_metadata(&self.folder).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            Some("its AppContainer's folder is still there")
        } else if self.is_registered() {
            Some("its AppContainer's registry entries are still there")
        } else {
            None
        }
    }
}

/// Removes `folder` and all in it, if it is there. A junction or other link in
/// its place or inside it is removed, never followed.
pub(super) fn remove_folder(folder: &Path) -> std::io::Result<()> {
    let removed = fs::symlink_metadata(folder).and_then(|found| {
        if found.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            // Opens everything without following links, by handle.
            fs::remove_dir_all(folder)
        } else if found.is_file() || FileTypeExt::is_symlink_file(&found.file_type()) {
            fs::remove_file(folder)
        } else {
            fs::remove_dir(folder)
        }
    });
    match removed {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// A container whose profile this browser made and has not yet deleted.
pub(super) struct Container {
    profile: Profile,
    sid: Sid,
    deleted: bool,
    /// Tells other browsers that this one is at work on the container. Closed
    /// after the container is deleted.
    _in_use: OwnedHandle,
}

impl Container {
    /// Makes a container that never existed before.
    pub(super) fn new(program: Program) -> Result<Container, LockdownError> {
        let name = format!("{}{}", program.container_prefix(), random_digits()?);
        Container::named(program, &name)
    }

    /// Makes the container `name`, which must be of our pattern and new.
    pub(super) fn named(program: Program, name: &str) -> Result<Container, LockdownError> {
        let in_use = mark_in_use(name, "claim the process's AppContainer")?;
        let sid = sid_of(name)?;
        // From here on a failure deletes whatever Windows made.
        let mut container = Container {
            profile: Profile {
                name: name.to_owned(),
                sid: sid_text(&sid)?,
                folder: packages()?.join(name),
            },
            sid,
            deleted: false,
            _in_use: in_use,
        };
        let wide_name = wide(name);
        let display = wide(program.container_title());
        let mut made = ptr::null_mut();
        // SAFETY: all strings are NUL-terminated; no capabilities are passed, as the
        // process is given its own when it is made.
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
                step: "make the process's AppContainer",
                code: result as u32,
            });
        }
        container.profile.folder = folder_of(name, &container.profile.sid)?;
        Ok(container)
    }

    pub(super) fn sid(&self) -> PSID {
        self.sid.sid
    }

    /// The profile's name, SID and folder, for tests.
    #[cfg(feature = "misbehave")]
    pub(super) fn details(&self) -> super::ContainerDetails {
        super::ContainerDetails {
            name: self.profile.name.clone(),
            sid: self.profile.sid.clone(),
            folder: self.profile.folder.clone(),
        }
    }

    /// Puts back the registry entry Windows removed with the profile, for tests
    /// of [`Container::confirm_deleted`]. [`Container::remove_mapping`] takes it away.
    #[cfg(feature = "misbehave")]
    pub(super) fn put_mapping_back(&self) {
        use windows_sys::Win32::System::Registry::{KEY_WRITE, RegCreateKeyExW};
        let path = wide(&format!("{REGISTRY}\\Mappings\\{}", self.profile.sid));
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
        let path = wide(&format!("{REGISTRY}\\Mappings\\{}", self.profile.sid));
        // SAFETY: a NUL-terminated path to an empty key this process made.
        unsafe {
            windows_sys::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr())
        };
    }

    /// Deletes the profile. [`Container::confirm_deleted`] then checks it.
    pub(super) fn delete(&mut self) -> Result<(), LockdownError> {
        let since = Instant::now();
        loop {
            let code = self.profile.delete();
            if self.profile.remains().is_none() {
                self.deleted = true;
                return Ok(());
            }
            if since.elapsed() >= PATIENCE {
                return Err(LockdownError {
                    step: "delete the process's AppContainer",
                    code,
                });
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Checks that nothing of the profile is left.
    pub(super) fn confirm_deleted(&self) -> Result<(), LockdownError> {
        self.profile
            .remains()
            .map_or(Ok(()), |what| Err(refuse(what)))
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        // A start that failed. What cannot be deleted now is abandoned:
        // `Launcher` deletes it before the next start, and tries again at every
        // start until nothing is left.
        if !self.deleted {
            self.profile.delete();
        }
    }
}

/// Deletes every container that a browser made for a process of its own and left
/// behind, and says whether nothing of them is left. Those that cannot be
/// deleted yet stay for the next time: no process will ever run in them again,
/// so they keep nothing from starting.
pub(super) fn delete_abandoned() -> bool {
    let Ok(packages) = packages() else {
        return false;
    };
    let (mut names, mut all) = registered();
    // A deletion that was cut short can leave only the folder.
    match fs::read_dir(&packages) {
        Ok(folders) => names.extend(
            folders
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok()),
        ),
        Err(error) => all &= error.kind() == ErrorKind::NotFound,
    }
    let mut names: Vec<String> = names.iter().filter_map(|name| our_name(name)).collect();
    names.sort();
    names.dedup();
    for name in names {
        if is_in_use(&name) {
            continue;
        }
        let Ok(sid) = sid_of(&name).and_then(|sid| sid_text(&sid)) else {
            all = false;
            continue;
        };
        let profile = Profile {
            folder: folder_of(&name, &sid).unwrap_or_else(|_| packages.join(&name)),
            name,
            sid,
        };
        profile.delete();
        all &= profile.remains().is_none();
    }
    all
}

/// The folder with the folders of all containers.
fn packages() -> Result<PathBuf, LockdownError> {
    std::env::var_os("LOCALAPPDATA")
        .map(|local| Path::new(&local).join("Packages"))
        .ok_or_else(|| refuse("the environment"))
}

/// `name` as [`Container::new`] wrote it, if it is one of its names: Windows
/// keeps names in lower case.
fn our_name(name: &str) -> Option<String> {
    Program::ALL.into_iter().find_map(|program| {
        let ours = program.container_prefix();
        let (prefix, digits) = name.split_at_checked(ours.len())?;
        let digits = digits.to_ascii_lowercase();
        (prefix.eq_ignore_ascii_case(ours)
            && digits.len() == 32
            && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("{ours}{digits}"))
    })
}

/// 128 random bits as hex digits.
pub(super) fn random_digits() -> Result<String, LockdownError> {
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
            step: "make a random name",
            code: status as u32,
        });
    }
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The mutex that says a browser is at work on the container or folder `name`, for
/// every session of this computer.
fn mutex_name(name: &str) -> Vec<u16> {
    wide(&format!("Global\\{name}"))
}

/// Claims `name` for as long as the handle is open.
pub(super) fn mark_in_use(name: &str, step: &'static str) -> Result<OwnedHandle, LockdownError> {
    let wide_name = mutex_name(name);
    // SAFETY: a NUL-terminated name and default security, which lets in only
    // this person and the system.
    let mutex = unsafe { CreateMutexW(ptr::null(), 0, wide_name.as_ptr()) };
    // SAFETY: reads the calling thread's last error; no arguments.
    let code = unsafe { GetLastError() };
    if mutex.is_null() {
        return Err(LockdownError { step, code });
    }
    // SAFETY: just made or opened, owned from here on.
    let mutex = unsafe { OwnedHandle::from_raw_handle(mutex) };
    if code == ERROR_ALREADY_EXISTS {
        return Err(LockdownError { step, code });
    }
    Ok(mutex)
}

/// Whether a living browser is at work on the container or folder `name`. Any answer but
/// "there is no such mutex" counts as yes.
pub(super) fn is_in_use(name: &str) -> bool {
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
            step: "the process's AppContainer",
            code: result as u32,
        });
    }
    Ok(Sid { sid, local: false })
}

fn sid_text(sid: &Sid) -> Result<String, LockdownError> {
    let mut text = ptr::null_mut();
    // SAFETY: `sid` is a valid SID; Windows writes a string freed below.
    let ok = unsafe { ConvertSidToStringSidW(sid.sid, &mut text) } != 0;
    check(ok, "name the process's AppContainer")?;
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
pub(super) unsafe fn copy_text(text: *const u16) -> String {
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
            step: "find the process's AppContainer folder",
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

    /// The names of its subkeys, each with a NUL at the end, and whether these
    /// are all.
    fn subkeys(&self) -> (Vec<Vec<u16>>, bool) {
        let mut names = Vec::new();
        for index in 0.. {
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
                return (names, result == ERROR_NO_MORE_ITEMS);
            }
            name.truncate(length as usize);
            name.push(0);
            names.push(name);
        }
        (names, false)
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

/// The names of all containers in this person's registry, and whether all of it
/// could be read. A deletion that was cut short can leave a name in only one of
/// the two places.
fn registered() -> (Vec<String>, bool) {
    let mut names = Vec::new();
    let mut all = true;
    for place in ["Mappings", "Storage"] {
        let key = match Key::open(&format!("{REGISTRY}\\{place}")) {
            Ok(key) => key,
            Err(error) => {
                all &= error == ERROR_FILE_NOT_FOUND;
                continue;
            }
        };
        let (subkeys, complete) = key.subkeys();
        all &= complete;
        names.extend(subkeys.iter().filter_map(|subkey| match place {
            "Mappings" => key.text(subkey, "Moniker"),
            _ => String::from_utf16(&subkey[..subkey.len() - 1]).ok(),
        }));
    }
    (names, all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Clearing takes whatever is abandoned at that moment, so the tests that
    /// abandon a container take turns.
    fn turn() -> MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Leaves `container` as a browser that ended now would, and gives its name
    /// and folder.
    fn abandon(mut container: Container) -> (String, PathBuf) {
        container.deleted = true;
        (
            container.profile.name.clone(),
            container.profile.folder.clone(),
        )
    }

    #[test]
    fn a_container_is_new_and_nothing_of_it_is_left_once_deleted() {
        let (mut first, second) = (
            Container::new(Program::Page).unwrap(),
            Container::new(Program::Page).unwrap(),
        );
        assert_ne!(first.profile.name, second.profile.name);
        assert_ne!(first.profile.sid, second.profile.sid);
        let folder = first.profile.folder.clone();
        assert!(folder.is_dir());
        assert_eq!(
            first.confirm_deleted().unwrap_err().step,
            "its AppContainer's folder is still there"
        );
        first.delete().unwrap();
        first.confirm_deleted().unwrap();
        assert!(!folder.exists());

        // One that was never deleted goes with the start that failed.
        let folder = second.profile.folder.clone();
        assert!(folder.is_dir());
        drop(second);
        assert!(!folder.exists());
    }

    #[test]
    fn a_name_that_was_used_is_refused() {
        let _turn = turn();
        let first = Container::new(Program::Page).unwrap();
        let name = first.profile.name.clone();
        // While a browser is at work on it, and once only the profile is left.
        assert_eq!(
            Container::named(Program::Page, &name).err().unwrap().code,
            ERROR_ALREADY_EXISTS
        );
        assert!(first.profile.folder.is_dir());
        abandon(first);
        assert_eq!(
            Container::named(Program::Page, &name).err().unwrap().step,
            "make the process's AppContainer"
        );
    }

    #[test]
    fn only_abandoned_containers_are_cleared() {
        let _turn = turn();
        let living = Container::new(Program::Page).unwrap();
        let (_, left) = abandon(Container::new(Program::Page).unwrap());
        // A deletion that was cut short: Windows knows no profile any more.
        let only_folder = left.with_file_name(unused_name().to_lowercase());
        fs::create_dir_all(only_folder.join("AC")).unwrap();
        delete_abandoned();
        assert!(!left.exists());
        assert!(!only_folder.exists());
        assert!(living.profile.folder.is_dir());
        assert_eq!(
            living.profile.remains().unwrap(),
            "its AppContainer's folder is still there"
        );
        assert!(
            registered()
                .0
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&living.profile.name))
        );
    }

    /// A name of our pattern that no container has.
    fn unused_name() -> String {
        format!(
            "{}{}",
            Program::Page.container_prefix(),
            random_digits().unwrap()
        )
    }

    /// A folder of this test's own with a file in it, and a junction to it at
    /// `link`. Dropping it removes the junction, never what it leads to.
    struct Victim {
        folder: PathBuf,
        link: PathBuf,
    }

    impl Victim {
        fn behind(link: PathBuf) -> Victim {
            let folder = std::env::temp_dir().join(format!(
                "rust-browser-test-victim-{}",
                random_digits().unwrap()
            ));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("kept"), b"kept").unwrap();
            let victim = Victim { folder, link };
            let made = std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([&victim.link, &victim.folder])
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
            assert_eq!(fs::read(victim.link.join("kept")).unwrap(), b"kept");
            victim
        }

        fn is_unharmed(&self) -> bool {
            fs::read(self.folder.join("kept")).is_ok_and(|kept| kept == b"kept")
        }
    }

    impl Drop for Victim {
        fn drop(&mut self) {
            let _ = fs::remove_dir(&self.link);
            let _ = fs::remove_file(self.folder.join("kept"));
            let _ = fs::remove_dir(&self.folder);
        }
    }

    #[test]
    fn a_junction_in_place_of_a_containers_folder_is_removed_and_not_followed() {
        let _turn = turn();
        let packages = packages().unwrap();
        // A name Windows never knew.
        let unknown = Victim::behind(packages.join(unused_name()));
        // A container left behind, its folder replaced by a junction.
        let (_, folder) = abandon(Container::new(Program::Page).unwrap());
        fs::remove_dir_all(&folder).unwrap();
        let replaced = Victim::behind(folder);
        // One with a junction inside its folder.
        let (_, folder) = abandon(Container::new(Program::Page).unwrap());
        let inside = Victim::behind(folder.join("AC").join("link"));
        delete_abandoned();
        for (victim, what) in [
            (&unknown, "unknown"),
            (&replaced, "replaced"),
            (&inside, "inside"),
        ] {
            assert!(victim.is_unharmed(), "{what}: the junction was followed");
            assert!(
                fs::symlink_metadata(&victim.link).is_err(),
                "{what}: still there"
            );
        }
        assert!(!folder.exists());
    }

    #[test]
    fn a_registry_entry_left_on_its_own_is_cleared() {
        use windows_sys::Win32::System::Registry::{KEY_WRITE, RegCreateKeyExW};
        let _turn = turn();
        let name = unused_name();
        let storage = format!("{REGISTRY}\\Storage\\{name}");
        let path = wide(&format!("{storage}\\Children"));
        let mut key = ptr::null_mut();
        // SAFETY: a NUL-terminated path; the key written is closed by `Key`.
        let made = unsafe {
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
        assert_eq!(made, ERROR_SUCCESS);
        drop(Key(key));
        delete_abandoned();
        let left = Key::open(&storage).map(drop);
        // Whatever happened, this test leaves nothing.
        // SAFETY: a NUL-terminated name of our pattern, made up by this test.
        unsafe { DeleteAppContainerProfile(wide(&name).as_ptr()) };
        assert_eq!(left, Err(ERROR_FILE_NOT_FOUND));
    }

    #[test]
    fn a_container_that_cannot_be_deleted_yet_counts_as_left() {
        use std::os::windows::fs::OpenOptionsExt;
        let _turn = turn();
        let (_, folder) = abandon(Container::new(Program::Page).unwrap());
        let file = folder.join("held");
        // Held without leave to delete it.
        let held = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        assert!(!delete_abandoned());
        assert!(file.exists());
        drop(held);
        delete_abandoned();
        assert!(!folder.exists());
    }

    #[test]
    fn only_names_of_our_pattern_are_ours() {
        let digits = "0123456789abcdef0123456789abcdef";
        let ours = format!("RustBrowser.Page.{digits}");
        for ours in [&ours, &format!("RustBrowser.Network.{digits}")] {
            assert_eq!(our_name(ours).as_ref(), Some(ours));
            assert_eq!(our_name(&ours.to_lowercase()).as_ref(), Some(ours));
            assert_eq!(our_name(&ours.to_uppercase()).as_ref(), Some(ours));
        }
        for other in [
            "",
            "RustBrowser.PageProcess",
            "rustbrowser.pageprocess",
            "RustBrowser.Page.",
            &ours[..ours.len() - 1],
            &format!("{ours}0"),
            &format!("RustBrowser.Page.{}", "g".repeat(32)),
            &format!("RustBrowser.Net.{digits}"),
            &format!("Rust-Browser.Page{digits}"),
            &format!("x{ours}"),
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe",
            "éééééééééééééééééééé",
        ] {
            assert_eq!(our_name(other), None, "{other}");
        }
    }
}
