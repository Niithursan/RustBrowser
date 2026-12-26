//! The private memory of the system engine's processes: all that descend from this one.

use super::browser::{Result, text};
use std::collections::HashMap;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Every process with the one that started it.
fn processes() -> Result<Vec<(u32, u32)>> {
    let mut found = Vec::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: the snapshot is ours and closed once, and `entry` says its own size.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(text)?;
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            found.push((entry.th32ProcessID, entry.th32ParentProcessID));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    Ok(found)
}

/// When a process started.
fn born(process: HANDLE) -> Option<u64> {
    let [mut started, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the handle is live, and all four are ours.
    unsafe { GetProcessTimes(process, &mut started, &mut ended, &mut kernel, &mut user) }.ok()?;
    Some(u64::from(started.dwHighDateTime) << 32 | u64::from(started.dwLowDateTime))
}

fn private(process: HANDLE) -> Option<usize> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the handle is live, and `counters` says its own size.
    unsafe { GetProcessMemoryInfo(process, (&raw mut counters).cast(), counters.cb) }.ok()?;
    Some(counters.PrivateUsage)
}

/// In MiB, without this process itself.
pub fn engine_memory() -> Result<f64> {
    let all = processes()?;
    // SAFETY: a handle of this process for itself, which needs no closing.
    let own = born(unsafe { GetCurrentProcess() }).unwrap_or_default();
    let mut known = HashMap::from([(std::process::id(), own)]);
    let mut total = 0;
    loop {
        let before = known.len();
        for &(process, parent) in &all {
            let Some(&older) = known.get(&parent).filter(|_| !known.contains_key(&process)) else {
                continue;
            };
            // SAFETY: the handle is closed once, below.
            let Ok(handle) =
                (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process) })
            else {
                // It has just ended.
                continue;
            };
            // Numbers are used again: a child is never older than its parent.
            if let Some(born) = born(handle).filter(|born| *born >= older)
                && let Some(private) = private(handle)
            {
                known.insert(process, born);
                total += private;
            }
            // SAFETY: as above.
            let _ = unsafe { CloseHandle(handle) };
        }
        if known.len() == before {
            if known.len() == 1 {
                return Err("none of the system engine's processes was found".to_owned());
            }
            return Ok(total as f64 / (1024.0 * 1024.0));
        }
    }
}
