//! What a locked-down process that was taken over could try on its neighbours, the
//! computer and the local network, so tests can see it refused. Test builds only.

use super::wide;
use std::{
    io::{self, Write},
    net::TcpStream,
    process::{Command, Stdio},
    ptr,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ENVVAR_NOT_FOUND, GetLastError, HWND, INVALID_HANDLE_VALUE},
    Networking::WinSock::WSAETIMEDOUT,
    System::{
        LibraryLoader::{GetProcAddress, LoadLibraryW},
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
///   for writing;
/// - `connect` and an address with a port: connect to it, for at most two seconds;
/// - `window` and a title: make a window that is not shown;
/// - `start` and a path: start that program, and end it again;
/// - `variable` and a name: look for that environment variable.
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
            Some(code(done))
        }
        "connect" => {
            let connected =
                TcpStream::connect_timeout(&target.parse().ok()?, Duration::from_secs(2));
            Some(match connected {
                Err(error) if error.kind() == io::ErrorKind::TimedOut => WSAETIMEDOUT as u32,
                other => code(other.map(drop)),
            })
        }
        "window" => Some(make_window(&name)),
        "start" => {
            let mut program = Command::new(target);
            program.stdin(Stdio::null()).stdout(Stdio::null());
            // Once it was started that worked, whether or not it can be ended again.
            Some(code(program.spawn().map(|mut child| {
                let _ = child.kill();
                let _ = child.wait();
            })))
        }
        "variable" => Some(match std::env::var_os(target) {
            Some(_) => 0,
            None => ERROR_ENVVAR_NOT_FOUND,
        }),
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

/// 0 if it worked, else the Windows error.
fn code(done: io::Result<()>) -> u32 {
    done.map_or_else(
        |error| error.raw_os_error().map_or(u32::MAX, |code| code as u32),
        |()| 0,
    )
}

/// Makes a window that only gets messages, and gives 0 or the Windows error. The
/// programs are not linked to user32, which would keep them from starting.
fn make_window(title: &[u16]) -> u32 {
    type CreateWindow = unsafe extern "system" fn(
        u32,
        *const u16,
        *const u16,
        u32,
        i32,
        i32,
        i32,
        i32,
        HWND,
        HWND,
        HWND,
        *const std::ffi::c_void,
    ) -> HWND;
    const HWND_MESSAGE: HWND = -3_isize as HWND;
    let (library, class) = (wide("user32.dll"), wide("STATIC"));
    // SAFETY: NUL-terminated names. The function has the type Windows documents for it,
    // and its library stays loaded. The window lasts until this thread ends.
    unsafe {
        let library = LoadLibraryW(library.as_ptr());
        if library.is_null() {
            return GetLastError();
        }
        let Some(create) = GetProcAddress(library, c"CreateWindowExW".as_ptr().cast()) else {
            return GetLastError();
        };
        let create: CreateWindow = std::mem::transmute(create);
        let none = ptr::null_mut();
        let window = create(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            none,
            none,
            ptr::null(),
        );
        if window.is_null() { GetLastError() } else { 0 }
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

/// The memory this process has of its own, in bytes: for tests of what a page process can
/// make the browser keep.
pub fn own_memory() -> u64 {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: this process's own pseudo-handle, and counters whose size it is told.
    let read = unsafe {
        K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), counters.cb)
    };
    assert!(read != 0, "this process's memory cannot be read");
    counters.PrivateUsage as u64
}
