//! Takes what names the person out of a process that is still paused.
//!
//! Windows writes the path of the program that starts a process into the new process's
//! memory (measured on Windows 11, build 26300, in a small region of its own). The browser
//! may be installed in the person's own folder, and then that path names their account. We
//! found no documentation of where Windows puts it, so all memory that the new process has
//! of its own is looked through. That is little, as it has not run yet.

use super::{LockdownError, check, refuse};
use std::{ffi::c_void, mem::zeroed, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{
        Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory},
        Memory::{MEM_COMMIT, MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_GUARD, VirtualQueryEx},
    },
};

/// Overwrites every path into the person's folder or to the browser's own program in the
/// memory of `process`, which must be paused before it ever ran.
pub(super) fn remove(process: HANDLE) -> Result<(), LockdownError> {
    let person = std::env::var_os("USERPROFILE").ok_or_else(|| refuse("the environment"))?;
    let browser = std::env::current_exe().map_err(|_| refuse("the browser's own path"))?;
    let texts = [Path::new(&person), &browser].map(without_drive);
    // A lone `\`, or nothing, would be found everywhere.
    if texts.iter().any(|text| text.len() < 2) {
        return Err(refuse("the person's own folder"));
    }
    let mut at = 0_usize;
    loop {
        // SAFETY: plain data, filled by VirtualQueryEx with what it knows about `at`.
        let (found, region) = unsafe {
            let mut region: MEMORY_BASIC_INFORMATION = zeroed();
            let size = size_of::<MEMORY_BASIC_INFORMATION>();
            let found = VirtualQueryEx(process, at as *const c_void, &mut region, size);
            (found != 0, region)
        };
        if !found {
            // Past the last address.
            return Ok(());
        }
        if region.State == MEM_COMMIT
            && region.Type == MEM_PRIVATE
            // The end of a stack that was not used yet.
            && region.Protect & PAGE_GUARD == 0
        {
            remove_from(process, &region, &texts)?;
        }
        at = region.BaseAddress as usize + region.RegionSize;
    }
}

fn remove_from(
    process: HANDLE,
    region: &MEMORY_BASIC_INFORMATION,
    texts: &[Vec<u16>],
) -> Result<(), LockdownError> {
    // Texts of two bytes for each character begin at even addresses.
    let mut units = vec![0_u16; region.RegionSize / 2];
    // SAFETY: the buffer holds the whole region; Windows refuses what cannot be read.
    let ok = unsafe {
        ReadProcessMemory(
            process,
            region.BaseAddress,
            units.as_mut_ptr().cast(),
            region.RegionSize,
            ptr::null_mut(),
        )
    } != 0;
    check(ok, "look for the person's name")?;
    for place in places(&units, texts) {
        let nothing = vec![0_u16; place.len()];
        // SAFETY: only inside the region just read, in a process that does not run.
        let ok = unsafe {
            WriteProcessMemory(
                process,
                region.BaseAddress.cast::<u16>().add(place.start).cast(),
                nothing.as_ptr().cast(),
                size_of_val(nothing.as_slice()),
                ptr::null_mut(),
            )
        } != 0;
        check(ok, "remove the person's name")?;
    }
    Ok(())
}

/// Where one of `texts` begins in `units`, up to the end of the text it is in.
fn places(units: &[u16], texts: &[Vec<u16>]) -> Vec<std::ops::Range<usize>> {
    let mut places = Vec::new();
    let mut at = 0;
    while at < units.len() {
        let begins = |text: &Vec<u16>| {
            units
                .get(at..at + text.len())
                .is_some_and(|part| part.iter().zip(text).all(|(a, b)| small(*a) == small(*b)))
        };
        if texts.iter().any(begins) {
            let rest = &units[at..];
            let end = at + rest.iter().position(|u| *u == 0).unwrap_or(rest.len());
            places.push(at..end);
            at = end;
        }
        at += 1;
    }
    places
}

/// Windows writes some paths with other capitals.
fn small(unit: u16) -> u16 {
    u8::try_from(unit).map_or(unit, |byte| byte.to_ascii_lowercase().into())
}

/// `path` from the first `\` of its folders on, as Windows writes the drive in several ways.
fn without_drive(path: &Path) -> Vec<u16> {
    let mut parts = path.components();
    if let Some(std::path::Component::Prefix(_)) = parts.clone().next() {
        parts.next();
    }
    parts.as_path().as_os_str().encode_wide().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn a_path_is_found_whatever_its_drive_and_capitals_up_to_its_end() {
        let person = without_drive(Path::new("C:\\Users\\Some One"));
        assert_eq!(person, units("\\Users\\Some One"));
        let verbatim = without_drive(Path::new("\\\\?\\C:\\Users\\Some One"));
        assert_eq!(verbatim, person);
        let memory = units("x\0c:\\USERS\\some one\\a.exe\0y\0\\Device\\1\\Users\\Some One");
        let found = places(&memory, &[person]);
        assert_eq!(found, [4..25, 37..52]);
        assert!(places(&units("\\Users\\Some"), &[units("\\Users\\Some One")]).is_empty());
    }
}
