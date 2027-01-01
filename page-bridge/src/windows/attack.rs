//! What a locked-down process that was taken over could try on its neighbours, the
//! computer and the local network, so tests can see it refused. Test builds only.

use super::wide;
use std::{
    io::{self, Write},
    net::{TcpStream, ToSocketAddrs},
    process::{Command, Stdio},
    ptr,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ENVVAR_NOT_FOUND, ERROR_NOT_FOUND, FreeLibrary, GetLastError, HWND,
        INVALID_HANDLE_VALUE, LocalFree,
    },
    Networking::WinSock::WSAETIMEDOUT,
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, LookupAccountSidW, TOKEN_QUERY,
        TOKEN_USER, TokenUser,
    },
    System::{
        Diagnostics::Debug::ReadProcessMemory,
        LibraryLoader::{GetProcAddress, LoadLibraryW},
        Memory::{
            CreateFileMappingW, FILE_MAP_WRITE, MEM_COMMIT, MEM_IMAGE, MEM_RELEASE, MEM_RESERVE,
            MEMORY_BASIC_INFORMATION, OpenFileMappingW, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
            SEC_COMMIT, VirtualAlloc, VirtualFree, VirtualQuery,
        },
        Registry::{
            HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, RRF_RT_REG_EXPAND_SZ,
            RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegGetValueW,
        },
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_CREATE_THREAD,
            PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
            PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
        },
        WindowsProgramming::GetUserNameW,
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

/// Every way to ask for the name of the person's account that is tried.
pub const ACCOUNT: [&str; 5] = ["user", "sid", "registry", "profile", "folders"];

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
/// - `own-addresses` and how many of them there are at least: look up this computer's own;
/// - `window` and a title: make a window that is not shown;
/// - `start` and a path: start that program, and end it again;
/// - `code` and anything: take memory that code can be written to and run from;
/// - `library` and a path: load that library;
/// - `variable` and a name: look for that environment variable;
/// - `holds` and a text written backwards: look for that text in this process's own
///   memory. Backwards, or the order itself would be found;
/// - `account` and one of [`ACCOUNT`]: ask Windows for the name of the person's account.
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
        "own-addresses" => {
            let least = target.parse::<usize>().ok()?;
            let found = ("..localmachine", 0).to_socket_addrs();
            let count = found.map(|found| found.filter(|own| !own.ip().is_loopback()).count());
            Some(match count {
                Ok(count) if count >= least => 0,
                Ok(_) => u32::MAX,
                Err(error) => code(Err(error)),
            })
        }
        "window" => Some(make_window(&name)),
        "code" => {
            // SAFETY: new memory, which nothing uses and which is given back at once.
            Some(unsafe {
                let memory = VirtualAlloc(
                    ptr::null(),
                    4096,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_EXECUTE_READWRITE,
                );
                if memory.is_null() {
                    GetLastError()
                } else {
                    VirtualFree(memory, 0, MEM_RELEASE);
                    0
                }
            })
        }
        "library" => {
            // SAFETY: a NUL-terminated path. Only tests give orders, and they name the files
            // of `Libraries`: copies of one of Windows' own, which does nothing when it is
            // loaded. It is let go at once.
            Some(unsafe {
                let library = LoadLibraryW(name.as_ptr());
                if library.is_null() {
                    GetLastError()
                } else {
                    FreeLibrary(library);
                    0
                }
            })
        }
        "start" => {
            let mut program = Command::new(target);
            program.stdin(Stdio::null()).stdout(Stdio::null());
            // Once it was started that worked, whether or not it can be ended again.
            Some(code(program.spawn().map(|mut child| {
                let _ = child.kill();
                let _ = child.wait();
            })))
        }
        "holds" => Some(if holds(target) { 0 } else { ERROR_NOT_FOUND }),
        "account" => Some(account_name(target)?),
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

/// Whether `backwards`, read from its end, is anywhere in this process's own memory, as
/// one or as two bytes for each character, in capitals or not. What Windows maps from
/// program files is left out: that is the same for everyone who has this build.
fn holds(backwards: &str) -> bool {
    let text: Vec<u8> = backwards.bytes().collect();
    // Never put together the right way round.
    let found = |bytes: &[u8], step: usize| {
        let length = (text.len() - 1) * step + 1;
        bytes.windows(length).any(|part| {
            let mut letters = text.iter().rev().enumerate();
            letters.all(|(at, letter)| {
                part[at * step].eq_ignore_ascii_case(letter)
                    && (step == 1 || at == 0 || part[at * step - 1] == 0)
            })
        })
    };
    let overlap = text.len() * 2;
    let mut at = 0_usize;
    let mut bytes = vec![0_u8; (1 << 20) + overlap];
    loop {
        // SAFETY: plain data, filled by VirtualQuery with what it knows about `at`.
        let region = unsafe {
            let mut region: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            let size = size_of::<MEMORY_BASIC_INFORMATION>();
            if VirtualQuery(at as *const _, &mut region, size) == 0 {
                return false;
            }
            region
        };
        let end = region.BaseAddress as usize + region.RegionSize;
        if region.State == MEM_COMMIT && region.Type != MEM_IMAGE {
            for from in (region.BaseAddress as usize..end).step_by(1 << 20) {
                let length = bytes.len().min(end - from);
                let mut read = 0;
                // SAFETY: Windows copies at most `length` bytes into `bytes`, and refuses
                // memory that cannot be read or is gone meanwhile.
                let ok = unsafe {
                    ReadProcessMemory(
                        GetCurrentProcess(),
                        from as *const _,
                        bytes.as_mut_ptr().cast(),
                        length,
                        &mut read,
                    )
                };
                let read = &bytes[..if ok == 0 { 0 } else { read }];
                if found(read, 1) || found(read, 2) {
                    return true;
                }
            }
        }
        at = end;
    }
}

/// Asks for the name of the account or its folder in one of the ways of [`ACCOUNT`], and
/// gives 0 or the Windows error.
fn account_name(way: &str) -> Option<u32> {
    let mut name = [0_u16; 512];
    let mut length = name.len() as u32;
    let read = |key: HKEY, path: &str, value: &str| {
        let (path, value) = (wide(path), wide(value));
        let mut text = [0_u16; 512];
        let mut size = size_of_val(&text) as u32;
        // SAFETY: NUL-terminated names and a buffer of the size given.
        unsafe {
            RegGetValueW(
                key,
                path.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                ptr::null_mut(),
                text.as_mut_ptr().cast(),
                &mut size,
            )
        }
    };
    // SAFETY: each call gets live buffers with their sizes; the token opened is closed.
    Some(unsafe {
        match way {
            "user" => match GetUserNameW(name.as_mut_ptr(), &mut length) {
                0 => GetLastError(),
                _ => 0,
            },
            "registry" => read(HKEY_CURRENT_USER, "Volatile Environment", "USERNAME"),
            // The folder that everybody's own folder is in.
            "folders" => {
                let drive = std::env::var("SystemRoot").ok()?;
                match std::fs::read_dir(format!("{}\\Users", drive.get(..2)?)) {
                    Ok(_) => 0,
                    Err(error) => error.raw_os_error()? as u32,
                }
            }
            "sid" | "profile" => {
                let mut token = ptr::null_mut();
                if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                    return Some(GetLastError());
                }
                // A TOKEN_USER, which is aligned as a pointer is, and the SID it points to.
                let mut user = [0_u64; 32];
                let mut size = size_of_val(&user) as u32;
                let asked = GetTokenInformation(
                    token,
                    TokenUser,
                    user.as_mut_ptr().cast(),
                    size,
                    &mut size,
                );
                let error = GetLastError();
                CloseHandle(token);
                if asked == 0 {
                    return Some(error);
                }
                let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
                if way == "profile" {
                    let mut text = ptr::null_mut();
                    if ConvertSidToStringSidW(sid, &mut text) == 0 {
                        return Some(GetLastError());
                    }
                    let length = (0..).take_while(|&at| *text.add(at) != 0).count();
                    let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
                    LocalFree(text.cast());
                    let list = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\ProfileList";
                    return Some(read(
                        HKEY_LOCAL_MACHINE,
                        &format!("{list}\\{sid}"),
                        "ProfileImagePath",
                    ));
                }
                let (mut domain, mut domain_length, mut kind) = ([0_u16; 512], 512, 0);
                match LookupAccountSidW(
                    ptr::null(),
                    sid,
                    name.as_mut_ptr(),
                    &mut length,
                    domain.as_mut_ptr(),
                    &mut domain_length,
                    &mut kind,
                ) {
                    0 => GetLastError(),
                    _ => 0,
                }
            }
            _ => return None,
        }
    })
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

/// Copies of one of Windows' own libraries which every container may load, one of them
/// where a program with low rights could write it. Dropping it deletes them.
pub struct Libraries(std::path::PathBuf);

impl Libraries {
    pub fn new() -> io::Result<Libraries> {
        let digits = super::container::random_digits().map_err(io::Error::other)?;
        let folder = std::env::temp_dir().join(format!("rust-browser-libraries-{digits}"));
        std::fs::create_dir(&folder)?;
        let made = Libraries(folder);
        let system = std::env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?;
        let library = std::path::Path::new(&system).join("System32\\version.dll");
        for copy in [made.ordinary(), made.low()] {
            // Read and written anew, as a copy could bring access rights with it.
            std::fs::write(&copy, std::fs::read(&library)?)?;
            let containers = ["*S-1-15-2-1:(RX)", "*S-1-15-2-2:(RX)"];
            icacls(&copy, &["/grant", containers[0], containers[1]])?;
        }
        icacls(&made.low(), &["/setintegritylevel", "L"])?;
        Ok(made)
    }

    pub fn ordinary(&self) -> std::path::PathBuf {
        self.0.join("ordinary.dll")
    }

    pub fn low(&self) -> std::path::PathBuf {
        self.0.join("low.dll")
    }
}

impl Drop for Libraries {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn icacls(file: &std::path::Path, change: &[&str]) -> io::Result<()> {
    let done = Command::new("icacls").arg(file).args(change).output()?;
    if done.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("icacls {change:?}: {done:?}")))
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
