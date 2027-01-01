//! The folder with this browser's copies of its locked-down programs.
//!
//! A process knows the path of its own program, and a page may one day read all of its
//! page process's memory. So the folder is not in the person's temporary folder, whose path
//! names their account, but in the one that all accounts of the computer share. Everybody
//! may make folders there, so this one is made with an access list of its own that lets in
//! nobody but the person, administrators and the system.
//!
//! Nothing else clears that shared folder. As with containers, a browser holds a mutex with
//! its folder's name for as long as it lives, and the next one deletes those without.

use super::{LockdownError, check, container, refuse, token_value, wide, wide_path};
use std::{
    fs,
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::CreateDirectoryW,
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

const PREFIX: &str = "rust-browser-page-";
/// Everything to the system (`SY`), administrators (`BA`) and the person, whose SID follows,
/// for the folder and all in it, and nothing taken over from the folder around it (`P`).
///
/// Not to the owner (`OW`): what a browser makes that runs as administrator belongs to that
/// group, which its locked-down processes are not in. They could then not open the sentinel
/// whatever their container may do, and its check would say nothing about the lockdown.
const ACCESS: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;";

/// Dropping it deletes the folder.
pub(super) struct Stage {
    folder: PathBuf,
    /// Closed after the folder is deleted.
    _in_use: OwnedHandle,
}

impl Stage {
    /// Makes a folder that never existed before.
    pub(super) fn new() -> Result<Stage, LockdownError> {
        let name = format!("{PREFIX}{}", container::random_digits()?);
        let folder = shared()?.join(&name);
        let in_use = container::mark_in_use(&name, "claim the programs' folder")?;
        make_folder(&folder)?;
        Ok(Stage {
            folder,
            _in_use: in_use,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.folder
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // A copy cannot be removed while a process still runs it.
        for _ in 0..40 {
            if container::remove_folder(&self.folder).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Deletes the folders that browsers which crashed left behind. One that cannot be deleted,
/// such as another account's, stays: nothing is ever started from it again.
pub(super) fn delete_abandoned() {
    let Ok(entries) = shared().and_then(|shared| {
        fs::read_dir(shared).map_err(|e| super::io_error("look for old programs' folders", e))
    }) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(name) = name.to_str()
            && is_ours(name)
            && !container::is_in_use(name)
        {
            let _ = container::remove_folder(&entry.path());
        }
    }
}

/// Whether `name` is one that [`Stage::new`] makes.
fn is_ours(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|digits| digits.len() == 32 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The folder that all accounts of this computer share.
fn shared() -> Result<PathBuf, LockdownError> {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .ok_or_else(|| refuse("the folder all accounts share"))
}

/// The SID of the account this browser runs as.
fn person() -> Result<String, LockdownError> {
    let mut token = ptr::null_mut();
    // SAFETY: the current process's pseudo-handle; Windows writes a new handle.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } != 0;
    check(ok, "the browser's token")?;
    // SAFETY: just opened, owned from here on.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let user = token_value(&token, TokenUser)?;
    let mut text = ptr::null_mut();
    // SAFETY: Windows filled the buffer with a TOKEN_USER, whose SID lies in it too, and
    // writes a string freed below.
    let ok = unsafe {
        ConvertSidToStringSidW((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)
    } != 0;
    check(ok, "name the person's account")?;
    // SAFETY: a NUL-terminated string Windows just made, freed once after it was copied.
    unsafe {
        let copy = container::copy_text(text);
        LocalFree(text.cast());
        Ok(copy)
    }
}

fn make_folder(folder: &Path) -> Result<(), LockdownError> {
    let (path, access) = (wide_path(folder), wide(&format!("{ACCESS}{})", person()?)));
    let mut descriptor = ptr::null_mut();
    // SAFETY: a NUL-terminated text; Windows allocates the descriptor, freed below.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            access.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } != 0;
    check(ok, "say who may use the programs' folder")?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // Fails if it exists.
    // SAFETY: a NUL-terminated path and the live descriptor made above.
    let ok = unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } != 0;
    // Read before the next call can change the error.
    let made = check(ok, "make the programs' folder");
    // SAFETY: allocated by Windows above and freed once.
    unsafe { LocalFree(descriptor) };
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_for_the_programs_is_new_and_goes_with_its_browser() {
        let stages = [Stage::new().unwrap(), Stage::new().unwrap()];
        assert_ne!(stages[0].path(), stages[1].path());
        let folders = stages.each_ref().map(|stage| stage.path().to_owned());
        assert!(folders.iter().all(|folder| folder.is_dir()));
        fs::write(folders[0].join("program"), b"x").unwrap();
        // A living browser's stay.
        delete_abandoned();
        assert!(folders[0].join("program").is_file() && folders[1].is_dir());
        drop(stages);
        assert!(folders.iter().all(|folder| !folder.exists()));
    }

    #[test]
    fn only_what_a_browser_left_behind_is_deleted() {
        let shared = shared().unwrap();
        let digits = container::random_digits().unwrap();
        // Or another test could take it for left behind before this one is ready.
        let in_use = container::mark_in_use(&format!("{PREFIX}{digits}"), "test").unwrap();
        let (left, other) = (
            shared.join(format!("{PREFIX}{digits}")),
            shared.join(format!("{PREFIX}{digits}-other")),
        );
        for folder in [&left, &other] {
            make_folder(folder).unwrap();
            fs::write(folder.join("program"), b"x").unwrap();
        }
        drop(in_use);
        delete_abandoned();
        let (left, kept) = (left.exists(), other.exists());
        fs::remove_dir_all(&other).unwrap();
        assert!(!left && kept);
    }

    /// What everybody may do in the shared folder must not hold in this one, or another
    /// account could put a library beside the program.
    #[test]
    fn only_the_person_administrators_and_the_system_may_use_the_folder() {
        let stage = Stage::new().unwrap();
        let file = stage.path().join("program");
        fs::write(&file, b"x").unwrap();
        let name = stage.path().file_name().unwrap().to_str().unwrap();
        let listed = |path: &Path, sid: &str| {
            let mut icacls = std::process::Command::new("icacls");
            let sid = format!("*{sid}");
            let found = icacls.arg(path).arg("/findsid").arg(sid).output().unwrap();
            assert!(found.status.success());
            String::from_utf8_lossy(&found.stdout).contains(name)
        };
        for path in [stage.path(), &file] {
            assert!(!listed(path, "S-1-5-32-545"), "everybody: {path:?}");
            // By name and not as the owner, which is a group for an administrator's browser.
            assert!(listed(path, &person().unwrap()), "the person: {path:?}");
            assert!(!listed(path, "S-1-3-4"), "the owner: {path:?}");
        }
    }
}
