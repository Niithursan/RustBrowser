//! Outside any container: looks for the four permissions' SIDs and names in
//! access lists (registry keys, files, services), in access lists stored as
//! registry values, and inside Windows' own programs. Reads only.
#![allow(clippy::missing_safety_doc)]
use std::{collections::BTreeMap, ffi::c_void, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::*,
    Security::*,
    System::{Registry::*, Services::*},
};
#[path = "../caps.rs"]
mod caps;

/// Which of the wanted SIDs an access list allows, with the rights given.
fn allowed(sd: &[u8], want: &[(String, Vec<u8>)]) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = vec![];
    unsafe {
        let (mut present, mut acl, mut def) = (0, ptr::null_mut::<ACL>(), 0);
        let p = sd.as_ptr() as *mut c_void;
        if GetSecurityDescriptorDacl(p, &mut present, &mut acl, &mut def) == 0
            || present == 0
            || acl.is_null()
        {
            return out;
        }
        for i in 0..(*acl).AceCount as u32 {
            let mut ace = ptr::null_mut();
            if GetAce(acl, i, &mut ace) == 0 {
                continue;
            }
            let h = &*(ace as *const ACE_HEADER);
            let raw = std::slice::from_raw_parts(ace as *const u8, h.AceSize as usize);
            // ACCESS_ALLOWED (0) and its callback form (9): mask, then the SID.
            if raw.len() < 16 || !(h.AceType == 0 || h.AceType == 9) {
                continue;
            }
            let mask = u32::from_le_bytes(raw[4..8].try_into().unwrap());
            for (n, s) in want {
                if raw[8..].starts_with(s) {
                    let cond = if h.AceType == 9 { "(conditional)" } else { "" };
                    out.push((format!("{n}{cond}"), mask));
                }
            }
        }
    }
    out
}
type Hits = BTreeMap<String, (usize, Vec<String>)>;
fn note(h: &mut Hits, kind: &str, who: &str, mask: u32, path: &str, inherited: bool) {
    let e = h.entry(format!("{kind}\t{who}\t{mask:#x}")).or_default();
    e.0 += 1;
    if !inherited {
        e.1.push(path.into());
    }
}
fn walk(root: HKEY, name: &str, sub: &str, want: &[(String, Vec<u8>)], up: &[(String, u32)], h: &mut Hits, seen: &mut usize) {
    unsafe {
        let mut k = ptr::null_mut();
        let path = caps::w(sub);
        if RegOpenKeyExW(root, path.as_ptr(), REG_OPTION_OPEN_LINK, KEY_READ, &mut k) != 0 {
            return;
        }
        *seen += 1;
        let full = format!("{name}\\{sub}");
        let mut n = 0;
        RegGetKeySecurity(k, DACL_SECURITY_INFORMATION, ptr::null_mut(), &mut n);
        let mut sd = vec![0u8; n as usize + 8];
        let mut here = vec![];
        if RegGetKeySecurity(k, DACL_SECURITY_INFORMATION, sd.as_mut_ptr().cast(), &mut n) == 0 {
            here = allowed(&sd, want);
            for (who, m) in &here {
                note(h, "key", who, *m, &full, up.contains(&(who.clone(), *m)));
            }
        }
        // Access lists kept as values.
        let mut buf = vec![0u8; 1 << 16];
        let mut nm = vec![0u16; 16384];
        for i in 0.. {
            let (mut nl, mut bl, mut ty) = (nm.len() as u32, buf.len() as u32, 0);
            let r = RegEnumValueW(k, i, nm.as_mut_ptr(), &mut nl, ptr::null(), &mut ty, buf.as_mut_ptr(), &mut bl);
            if r == ERROR_MORE_DATA { continue; }
            if r != 0 { break; }
            let data = &buf[..bl as usize];
            for (who, s) in want.iter().filter(|(w, _)| !w.starts_with("all ")) {
                let text: Vec<u8> = caps::sid_text(s).encode_utf16().flat_map(u16::to_le_bytes).collect();
                if memchr::memmem::find(data, s).is_some() || memchr::memmem::find(data, &text).is_some() {
                    note(h, "value", who, ty, &format!("{full} : {}", String::from_utf16_lossy(&nm[..nl as usize])), false);
                }
            }
        }
        for i in 0.. {
            let mut nl = nm.len() as u32;
            if RegEnumKeyExW(k, i, nm.as_mut_ptr(), &mut nl, ptr::null(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) != 0 { break; }
            let c = String::from_utf16_lossy(&nm[..nl as usize]);
            if sub.is_empty() && c.starts_with("S-1-5-21") { continue; }
            let s = if sub.is_empty() { c } else { format!("{sub}\\{c}") };
            walk(root, name, &s, want, &here, h, seen);
        }
        RegCloseKey(k);
    }
}
fn files(dir: &Path, want: &[(String, Vec<u8>)], up: &[(String, u32)], h: &mut Hits, seen: &mut usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let (Ok(t), p) = (e.file_type(), e.path()) else { continue };
        if t.is_symlink() || p.ends_with("WinSxS") || p.ends_with("node_modules") || p.ends_with("scratchpad") { continue; }
        *seen += 1;
        let n: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        let mut l = 0;
        let mut sd = vec![0u8; 4096];
        let mut here = vec![];
        unsafe {
            if GetFileSecurityW(n.as_ptr(), DACL_SECURITY_INFORMATION, sd.as_mut_ptr().cast(), 4096, &mut l) != 0 {
                here = allowed(&sd, want);
                for (who, m) in &here {
                    note(h, "file", who, *m, &p.display().to_string(), up.contains(&(who.clone(), *m)));
                }
            }
        }
        if t.is_dir() { files(&p, want, &here, h, seen); }
    }
}
fn services(want: &[(String, Vec<u8>)], h: &mut Hits) -> usize {
    unsafe {
        let m = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE);
        let (mut resume, mut total) = (0, 0);
        loop {
            let (mut need, mut count) = (0, 0);
            let mut b = vec![0u64; 1 << 15];
            let last = EnumServicesStatusExW(m, SC_ENUM_PROCESS_INFO, SERVICE_WIN32 | SERVICE_DRIVER, SERVICE_STATE_ALL, b.as_mut_ptr().cast(), 1 << 18, &mut need, &mut count, &mut resume, ptr::null()) != 0;
            total += count as usize;
            for s in std::slice::from_raw_parts(b.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize) {
                let name = caps::text(s.lpServiceName);
                let sv = OpenServiceW(m, s.lpServiceName, 0x20000);
                if sv.is_null() { note(h, "service unreadable", "-", 0, &name, false); continue; }
                let mut sd = vec![0u8; 8192];
                let mut n = 0;
                if QueryServiceObjectSecurity(sv, DACL_SECURITY_INFORMATION, sd.as_mut_ptr().cast(), 8192, &mut n) != 0 {
                    for (who, m) in allowed(&sd, want) { note(h, "service", &who, m, &name, false); }
                }
                CloseServiceHandle(sv);
            }
            if last || count == 0 { break; }
        }
        CloseServiceHandle(m);
        total
    }
}
fn binaries(dir: &str, want: &[(String, Vec<u8>)], h: &mut Hits) -> usize {
    let mut n = 0;
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !["dll", "exe", "sys"].contains(&ext.as_str()) { continue; }
        let Ok(d) = std::fs::read(&p) else { continue };
        n += 1;
        let file = p.file_name().unwrap().to_string_lossy().to_string();
        for (who, s) in want.iter().filter(|(w, _)| !w.starts_with("all ")) {
            let u = |t: &str| t.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
            if who != "internetClient" && memchr::memmem::find(&d, s).is_some() { note(h, "program", who, 1, &file, false); }
            if memchr::memmem::find(&d, &u(&caps::sid_text(s))).is_some() && who != "internetClient" { note(h, "program", who, 2, &file, false); }
            if memchr::memmem::find(&d, &u(who)).is_some() || memchr::memmem::find(&d, who.as_bytes()).is_some() { note(h, "program", who, 3, &file, false); }
        }
    }
    n
}
fn main() {
    let mut want: Vec<(String, Vec<u8>)> = caps::NAMES.iter().map(|n| (n.to_string(), caps::sid(n))).collect();
    // For comparison only: what else a program of Windows can ask for by name.
    want.push(("enterpriseAuthentication".into(), caps::sid("enterpriseAuthentication")));
    want.push(("all packages".into(), caps::parse("S-1-15-2-1")));
    want.push(("all restricted packages".into(), caps::parse("S-1-15-2-2")));
    for (n, s) in &want { println!("SID\t{n}\t{}", caps::sid_text(s)); }
    let mut h = Hits::new();
    let what = std::env::args().nth(1).unwrap_or("all".into());
    let all = what == "all";
    if all || what == "services" { println!("services\t{}", services(&want, &mut h)); }
    if all || what == "programs" {
        let s = std::env::var("SystemRoot").unwrap();
        println!("programs\t{}", binaries(&format!("{s}\\System32"), &want, &mut h) + binaries(&format!("{s}\\System32\\drivers"), &want, &mut h));
    }
    if all || what == "keys" {
        for (r, n) in [(HKEY_LOCAL_MACHINE, "HKLM"), (HKEY_CURRENT_USER, "HKCU"), (HKEY_USERS, "HKU")] {
            let mut seen = 0;
            walk(r, n, "", &want, &[], &mut h, &mut seen);
            println!("keys\t{n}\t{seen}");
        }
    }
    if all || what == "files" {
        let mut seen = 0;
        for v in ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "APPDATA", "LOCALAPPDATA"] {
            files(Path::new(&std::env::var(v).unwrap()), &want, &[], &mut h, &mut seen);
        }
        println!("files\t{seen}");
    }
    for (k, (n, v)) in &h {
        println!("==\t{k}\ttotal {n}\tset here {}", v.len());
        for p in v.iter().take(4000) { println!("\t{}", caps::clean(p)); }
    }
}
