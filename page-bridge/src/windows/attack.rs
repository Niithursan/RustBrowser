//! What a page process that was taken over could try on its neighbours and the
//! computer, so tests can see it refused. Test builds only.

use super::wide;
use std::{io::Write, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, INVALID_HANDLE_VALUE},
    System::{
        Memory::{
            CreateFileMappingW, FILE_MAP_WRITE, MEM_COMMIT, MEM_RESERVE, OpenFileMappingW,
            PAGE_READWRITE, SEC_COMMIT, VirtualAlloc,
        },
        Registry::{HKEY_CURRENT_USER, KEY_SET_VALUE, RegCloseKey, RegCreateKeyExW},
        Threading::{
            OpenProcess, PROCESS_CREATE_THREAD, PROCESS_DUP_HANDLE,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_OPERATION,
            PROCESS_VM_READ, PROCESS_VM_WRITE,
        },
    },
};

/// Every way to open a process that is tried: `WRITE_DAC` would let it change
/// who may do the others.
pub const OPEN: [(&str, u32); 7] = [
    ("read-memory", PROCESS_VM_READ),
    ("write-memory", PROCESS_VM_WRITE | PROCESS_VM_OPERATION),
    ("start-thread", PROCESS_CREATE_THREAD),
    ("take-handles", PROCESS_DUP_HANDLE),
    ("end", PROCESS_TERMINATE),
    ("look", PROCESS_QUERY_LIMITED_INFORMATION),
    ("change-access", 0x0004_0000),
];

/// Tries `order`, one word for what to do and then what to do it to, and gives
/// 0 if it worked, else the Windows error:
///
/// - one of [`OPEN`] and a process's number: open that process;
/// - `make` or `find` and a name: make named memory, or open it for writing;
/// - `own` or `share` and a number: take that many MiB of memory of its own or
///   of shared memory in one call, and keep it, unwritten;
/// - `read` or `write` and a path: open a file to read, or write one;
/// - `key` and a path under `HKEY_CURRENT_USER`: make or open a registry key
///   for writing.
///
/// `None` if it is not an order.
pub fn attack(order: &str) -> Option<u32> {
    let (what, target) = order.split_once(' ')?;
    if let Some((_, access)) = OPEN.iter().find(|(name, _)| *name == what) {
        let process = target.parse().ok()?;
        // SAFETY: opens a process by its number; a handle is closed at once.
        return Some(unsafe {
            let handle = OpenProcess(*access, 0, process);
            if handle.is_null() {
                GetLastError()
            } else {
                CloseHandle(handle);
                0
            }
        });
    }
    if matches!(what, "own" | "share") {
        let bytes = target.parse::<u32>().ok()? as usize * (1 << 20);
        // SAFETY: new memory, not touched here; both are kept until this process ends.
        return Some(unsafe {
            let taken = if what == "own" {
                VirtualAlloc(ptr::null(), bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)
            } else {
                // Not even mapped: only its handle holds it.
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    ptr::null(),
                    PAGE_READWRITE | SEC_COMMIT,
                    (bytes as u64 >> 32) as u32,
                    bytes as u32,
                    ptr::null(),
                )
            };
            if taken.is_null() { GetLastError() } else { 0 }
        });
    }
    let name = wide(target);
    match what {
        "make" => {
            // SAFETY: a NUL-terminated name and default security. The handle is
            // kept until this process ends, so that others could find it.
            Some(unsafe {
                let memory = CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    ptr::null(),
                    PAGE_READWRITE,
                    0,
                    4096,
                    name.as_ptr(),
                );
                if memory.is_null() { GetLastError() } else { 0 }
            })
        }
        "find" => {
            // SAFETY: a NUL-terminated name; a handle is closed at once.
            Some(unsafe {
                let memory = OpenFileMappingW(FILE_MAP_WRITE, 0, name.as_ptr());
                if memory.is_null() {
                    GetLastError()
                } else {
                    CloseHandle(memory);
                    0
                }
            })
        }
        "read" | "write" => {
            let done = if what == "read" {
                std::fs::File::open(target).map(drop)
            } else {
                std::fs::File::create(target).and_then(|mut f| f.write_all(b"x"))
            };
            Some(done.map_or_else(
                |error| error.raw_os_error().map_or(u32::MAX, |code| code as u32),
                |()| 0,
            ))
        }
        "key" => {
            let mut key = ptr::null_mut();
            // SAFETY: a NUL-terminated path; a key opened is closed at once.
            Some(unsafe {
                let result = RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    name.as_ptr(),
                    0,
                    ptr::null(),
                    0,
                    KEY_SET_VALUE,
                    ptr::null(),
                    &mut key,
                    ptr::null_mut(),
                );
                if result == 0 {
                    RegCloseKey(key);
                }
                result
            })
        }
        _ => None,
    }
}

/// Deletes the empty registry key `path` under `HKEY_CURRENT_USER` that a test
/// made with `key`.
pub fn delete_key(path: &str) {
    let path = wide(path);
    // SAFETY: a NUL-terminated path; Windows refuses a key with subkeys.
    unsafe {
        windows_sys::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr())
    };
}

/// How many processor cycles a busy thread is counted in a second, to turn what
/// a thread used into time.
pub fn cycles_a_second() -> f64 {
    use windows_sys::Win32::System::{
        Threading::GetCurrentThread, WindowsProgramming::QueryThreadCycleTime,
    };
    let count = || {
        let mut cycles = 0;
        // SAFETY: this thread's own pseudo-handle, and a number to write to.
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        cycles
    };
    let (first, since) = (count(), std::time::Instant::now());
    while since.elapsed().as_millis() < 300 {}
    (count() - first) as f64 / since.elapsed().as_secs_f64()
}
