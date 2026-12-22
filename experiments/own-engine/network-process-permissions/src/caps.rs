//! Permission names and their SIDs.
#![allow(dead_code)]
use std::ptr;
use windows_sys::Win32::{Foundation::LocalFree, Security::{Authorization::*, *}};

/// The four permissions planned for the network process.
pub const NAMES: [&str; 4] = ["internetClient", "registryRead", "lpacIdentityServices", "lpacEnterprisePolicyChangeNotifications"];
/// The same, as used in configuration names.
pub const SHORT: [&str; 4] = ["net", "reg", "id", "pol"];

pub fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
pub fn text(p: *const u16) -> String {
    if p.is_null() { return String::new(); }
    unsafe {
        let mut n = 0;
        while *p.add(n) != 0 { n += 1 }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}
pub fn bytes(s: PSID) -> Vec<u8> { unsafe { std::slice::from_raw_parts(s.cast::<u8>(), GetLengthSid(s) as usize).to_vec() } }
pub fn parse(t: &str) -> Vec<u8> {
    unsafe {
        let mut s = ptr::null_mut();
        assert!(ConvertStringSidToSidW(w(t).as_ptr(), &mut s) != 0, "{t}");
        let b = bytes(s);
        LocalFree(s);
        b
    }
}
/// The capability SID of a name, as Windows derives it.
pub fn sid(name: &str) -> Vec<u8> {
    unsafe {
        let (mut g, mut gn, mut c, mut cn) = (ptr::null_mut(), 0, ptr::null_mut(), 0);
        assert!(DeriveCapabilitySidsFromName(w(name).as_ptr(), &mut g, &mut gn, &mut c, &mut cn) != 0);
        bytes(*c)
    }
}
pub fn sid_text(b: &[u8]) -> String {
    unsafe {
        let mut t = ptr::null_mut();
        assert!(ConvertSidToStringSidW(b.as_ptr() as PSID, &mut t) != 0);
        let s = text(t);
        LocalFree(t.cast());
        s
    }
}
/// Takes the person's folder and SID out of a line.
pub fn clean(s: &str) -> String {
    let mut s = s.to_string();
    for v in ["LOCALAPPDATA", "APPDATA", "USERPROFILE"] {
        if let Ok(p) = std::env::var(v) { s = s.replace(&p, &format!("%{v}%")); }
    }
    while let Some(i) = s.find("S-1-5-21-") {
        let end = s[i + 9..].find(|c: char| !c.is_ascii_digit() && c != '-').map_or(s.len(), |e| i + 9 + e);
        s.replace_range(i..end, "<user SID>");
    }
    if let Ok(u) = std::env::var("USERNAME") { s = s.replace(&u, "<user>"); }
    s
}
