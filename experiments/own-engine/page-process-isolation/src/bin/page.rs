#![windows_subsystem = "windows"]
#![allow(warnings)]
#[path = "../win.rs"]
mod win;
use std::io::*;
use win::*;
use windows_sys::Win32::{
    Foundation::*,
    System::{Memory::*, Threading::*},
};
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn child(mut e: PageEnds) {
    let refused = match std::fs::File::open(&e.sentinel) {
        Ok(_) => 0,
        Err(x) => x.raw_os_error().unwrap_or(-1),
    };
    writeln!(e.to_browser, "ready sentinel={refused}");
    let mut keep = vec![];
    let r = BufReader::new(e.from_browser);
    for l in r.lines() {
        let Ok(l) = l else { return };
        let p: Vec<&str> = l.split('|').collect();
        let a = unsafe {
            match p[0] {
                "open" => {
                    let mut o = String::new();
                    for (n, acc) in [
                        ("write", PROCESS_VM_WRITE | PROCESS_VM_OPERATION),
                        ("dup", PROCESS_DUP_HANDLE),
                        ("limited", PROCESS_QUERY_LIMITED_INFORMATION),
                        ("terminate", PROCESS_TERMINATE),
                        ("dac", 0x40000),
                    ] {
                        let h = OpenProcess(acc, 0, p[1].parse().unwrap());
                        if h.is_null() {
                            o += &format!("{n}:refused({}) ", GetLastError())
                        } else {
                            o += &format!("{n}:OPENED ");
                            CloseHandle(h);
                        }
                    }
                    o
                }
                "make" => {
                    let n = w(p[1]);
                    let h = CreateFileMappingW(
                        INVALID_HANDLE_VALUE,
                        std::ptr::null(),
                        PAGE_READWRITE,
                        0,
                        4096,
                        n.as_ptr(),
                    );
                    let e = GetLastError();
                    if h.is_null() {
                        format!("failed({e})")
                    } else {
                        keep.push(h);
                        format!("made({e})")
                    }
                }
                "find" => {
                    let n = w(p[1]);
                    let h = OpenFileMappingW(FILE_MAP_WRITE, 0, n.as_ptr());
                    if h.is_null() {
                        format!("refused({})", GetLastError())
                    } else {
                        "OPENED".into()
                    }
                }
                "write" => match std::fs::write(p[1], b"x") {
                    Ok(_) => "WRITTEN".into(),
                    Err(e) => format!("refused({:?})", e.raw_os_error()),
                },
                "read" => match std::fs::read(p[1]) {
                    Ok(_) => "READ".into(),
                    Err(e) => format!("refused({:?})", e.raw_os_error()),
                },
                _ => "?".into(),
            }
        };
        writeln!(e.to_browser, "{a}");
    }
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    if let Some(e) = PageEnds::from_args(&a) {
        child(e)
    }
}
