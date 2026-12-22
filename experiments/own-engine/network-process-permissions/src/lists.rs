//! Tries everything on a list `netperms` made outside the container.
use super::{Talk, caps, caps::w, err, func, hex};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows::{
    Win32::System::{Com::*, WinRT::*},
    core::{HSTRING, IUnknown, PCWSTR},
};
use windows_sys::{
    Wdk::Foundation::OBJECT_ATTRIBUTES,
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{Registry::*, Rpc::*, Services::*},
    },
};

pub fn run(t: &mut Talk, kind: &str, list: &str) {
    let list = std::fs::read_to_string(list).unwrap_or_default();
    let mut lines = list.lines();
    unsafe {
        match kind {
            // Starts the program behind a COM class and asks for its factory.
            "com" => {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                for l in lines {
                    let Ok(id) = CLSIDFromString(PCWSTR(w(l).as_ptr())) else { continue };
                    let r = CoGetClassObject::<IUnknown>(&id, CLSCTX_LOCAL_SERVER, None);
                    t.say(format!("{l}\t{}", r.map(|_| "ok".into()).unwrap_or_else(|e| format!("{:#x}", e.code().0))));
                }
            }
            "winrt" => {
                let _ = RoInitialize(RO_INIT_MULTITHREADED);
                for l in lines {
                    let r = RoGetActivationFactory::<IUnknown>(&HSTRING::from(l));
                    t.say(format!("{l}\t{}", r.map(|_| "ok".into()).unwrap_or_else(|e| format!("{:#x}", e.code().0))));
                }
            }
            "rpc" => lines.for_each(|l| rpc(t, l)),
            "bind" => lines.for_each(|l| bind(t, l)),
            "keys" => keys(t, &list),
            "paths" => paths(t, &list),
            "pipes" => {
                for l in lines {
                    // The server may only see who we are, not act as us.
                    let h = CreateFileW(w(&format!("\\\\.\\pipe\\{l}")).as_ptr(), GENERIC_READ | GENERIC_WRITE, 3, null(), OPEN_EXISTING, SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, null_mut());
                    let e = err();
                    if h == INVALID_HANDLE_VALUE {
                        t.say(format!("{l}\t{e}"));
                    } else {
                        CloseHandle(h);
                        t.say(format!("{l}\tok"));
                    }
                }
            }
            "objects" => objects(t, &list),
            "services" => {
                let m = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
                if m.is_null() {
                    return t.say(format!("service manager\t{}", err()));
                }
                t.say("service manager\tok");
                for l in lines.by_ref() {
                    let mut o = vec![];
                    for (n, a) in [("query", SERVICE_QUERY_STATUS), ("start", SERVICE_START), ("stop", SERVICE_STOP), ("change", SERVICE_CHANGE_CONFIG)] {
                        let s = OpenServiceW(m, w(l).as_ptr(), a);
                        if !s.is_null() {
                            o.push(n);
                            CloseServiceHandle(s);
                        }
                    }
                    if !o.is_empty() {
                        t.say(format!("{l}\t{}", o.join(" ")));
                    }
                }
            }
            // State names under which Windows publishes changes (WNF).
            "wnf" => {
                let Some(q) = func("ntdll.dll", "NtQueryWnfStateData") else { return };
                type Q = unsafe extern "system" fn(*const u64, *const c_void, *const c_void, *mut u32, *mut c_void, *mut u32) -> i32;
                let q: Q = std::mem::transmute(q);
                for l in lines {
                    let n = u64::from_str_radix(l, 16).unwrap_or(0);
                    let (mut c, mut b, mut z) = (0, vec![0u8; 8192], 8192);
                    t.say(format!("{l}\t{:#x}", q(&n, null(), null(), &mut c, b.as_mut_ptr().cast(), &mut z)));
                }
            }
            _ => t.say("?"),
        }
    }
}

unsafe fn endpoint(name: &str) -> (u32, *mut c_void) {
    unsafe {
        let (mut s, mut b) = (null_mut(), null_mut());
        RpcStringBindingComposeW(null(), w("ncalrpc").as_ptr(), null(), w(name).as_ptr(), null(), &mut s);
        let r = RpcBindingFromStringBindingW(s, &mut b);
        RpcStringFreeW(&mut s);
        (r as u32, b)
    }
}
/// Asks a local RPC endpoint which interfaces it offers.
unsafe fn rpc(t: &mut Talk, l: &str) {
    unsafe {
        let (mut r, mut b) = endpoint(l);
        let mut ids = vec![];
        if r == 0 {
            let mut v = null_mut();
            r = RpcMgmtInqIfIds(b, &mut v) as u32;
            if r == 0 {
                for i in 0..(*v).Count as usize {
                    let id = *(&raw const (*v).IfId).cast::<*const RPC_IF_ID>().add(i);
                    let u = (*id).Uuid;
                    ids.push(format!("{:08x}-{:04x}-{:04x}-{}/{}", u.data1, u.data2, u.data3, hex(&u.data4), (*id).VersMajor));
                }
                RpcIfIdVectorFree(&mut v);
            }
            RpcBindingFree(&mut b);
        }
        t.say(format!("{l}\t{r}\t{}", ids.join(" ")));
    }
}
/// Binds to one interface at one endpoint, without calling anything in it.
unsafe fn bind(t: &mut Talk, l: &str) {
    unsafe {
        let p: Vec<&str> = l.split('\t').collect();
        let (id, ver) = p[1].split_once('/').unwrap_or((p[1], "1"));
        let h: String = id.chars().filter(|c| *c != '-').collect();
        let syntax = |g: u128, v: u16| RPC_SYNTAX_IDENTIFIER {
            SyntaxGUID: windows_sys::core::GUID::from_u128(g),
            SyntaxVersion: RPC_VERSION { MajorVersion: v, MinorVersion: 0 },
        };
        let mut c: RPC_CLIENT_INTERFACE = std::mem::zeroed();
        c.Length = size_of::<RPC_CLIENT_INTERFACE>() as u32;
        c.InterfaceId = syntax(u128::from_str_radix(&h, 16).unwrap_or(0), ver.parse().unwrap_or(1));
        c.TransferSyntax = syntax(0x8a885d04_1ceb_11c9_9fe8_08002b104860, 2);
        let mut port = w(p[0]);
        let mut to: RPC_BINDING_HANDLE_TEMPLATE_V1_W = std::mem::zeroed();
        to.Version = 1;
        to.ProtocolSequence = RPC_PROTSEQ_LRPC;
        to.StringEndpoint = port.as_mut_ptr();
        let mut b = null_mut();
        let mut r = RpcBindingCreateW(&to, null(), null(), &mut b) as u32;
        if r == 0 {
            r = RpcBindingBind(null_mut(), b, (&raw const c).cast()) as u32;
            RpcBindingFree(&mut b);
        }
        t.say(format!("{l}\t{r}"));
    }
}
/// Machine-wide keys that say something about the person or computer.
const SENSITIVE: [&str; 9] = [
    "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon",
    "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\ProfileList",
    "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\NetworkList\\Profiles",
    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
    "SOFTWARE\\Microsoft\\Cryptography",
    "SOFTWARE\\Microsoft\\IdentityStore\\LogonCache",
    "SYSTEM\\CurrentControlSet\\Control\\Lsa",
    "SYSTEM\\CurrentControlSet\\Enum\\USBSTOR",
    "SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces",
];
/// Opens every key for reading, and for writing without writing anything.
unsafe fn keys(t: &mut Talk, list: &str) {
    unsafe {
        let mut n: BTreeMap<String, [usize; 3]> = Default::default();
        for l in list.lines() {
            let (r, s) = l.split_once('\\').unwrap_or((l, ""));
            let root = match r {
                "HKLM" => HKEY_LOCAL_MACHINE,
                "HKCU" => HKEY_CURRENT_USER,
                _ => HKEY_USERS,
            };
            let p = w(s);
            let mut k = null_mut();
            let e = n.entry(format!("{r}\\{}", s.split('\\').next().unwrap_or(""))).or_default();
            e[0] += 1;
            if RegOpenKeyExW(root, p.as_ptr(), REG_OPTION_OPEN_LINK, KEY_QUERY_VALUE, &mut k) == 0 {
                e[1] += 1;
                RegCloseKey(k);
                if r == "HKCU" || SENSITIVE.contains(&s) {
                    t.say(format!("readable\t{l}"));
                }
            }
            if RegOpenKeyExW(root, p.as_ptr(), REG_OPTION_OPEN_LINK, KEY_SET_VALUE, &mut k) == 0 {
                e[2] += 1;
                RegCloseKey(k);
                t.say(format!("writable\t{l}"));
            }
        }
        for (k, v) in n {
            t.say(format!("count\t{}\t{} keys\t{} readable\t{} writable", caps::clean(&k), v[0], v[1], v[2]));
        }
    }
}
unsafe fn paths(t: &mut Talk, list: &str) {
    unsafe {
        let mut n = [0usize; 3];
        for l in list.lines() {
            let p = w(l);
            n[0] += 1;
            for (i, a, word) in [(1, FILE_READ_DATA, "readable"), (2, FILE_WRITE_DATA, "writable")] {
                let h = CreateFileW(p.as_ptr(), a, 7, null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL, null_mut());
                if h != INVALID_HANDLE_VALUE {
                    n[i] += 1;
                    CloseHandle(h);
                    t.say(format!("{word}\t{l}"));
                }
            }
        }
        t.say(format!("count\t{} files\t{} readable\t{} writable", n[0], n[1], n[2]));
    }
}
/// Opens named Windows objects with whatever rights Windows allows.
unsafe fn objects(t: &mut Talk, list: &str) {
    type Open = unsafe extern "system" fn(*mut HANDLE, u32, *const OBJECT_ATTRIBUTES) -> i32;
    type Query = unsafe extern "system" fn(HANDLE, u32, *mut c_void, u32, *mut u32) -> i32;
    unsafe {
        let Some(q) = func("ntdll.dll", "NtQueryObject") else { return };
        let q: Query = std::mem::transmute(q);
        for l in list.lines() {
            let Some((kind, name)) = l.split_once('\t') else { continue };
            let f = match kind {
                "Section" => "NtOpenSection",
                "Event" => "NtOpenEvent",
                "Mutant" => "NtOpenMutant",
                "Semaphore" => "NtOpenSemaphore",
                "Timer" => "NtOpenTimer",
                "Directory" => "NtOpenDirectoryObject",
                "SymbolicLink" => "NtOpenSymbolicLinkObject",
                "Job" => "NtOpenJobObject",
                _ => continue,
            };
            let Some(f) = func("ntdll.dll", f) else { continue };
            let f: Open = std::mem::transmute(f);
            let mut n = w(name);
            let us = UNICODE_STRING { Length: (n.len() * 2 - 2) as u16, MaximumLength: (n.len() * 2) as u16, Buffer: n.as_mut_ptr() };
            let mut oa: OBJECT_ATTRIBUTES = std::mem::zeroed();
            oa.Length = size_of::<OBJECT_ATTRIBUTES>() as u32;
            oa.ObjectName = &us;
            let mut h = null_mut();
            let r = f(&mut h, 0x2000000, &oa);
            if r == 0 {
                let mut b = [0u32; 14];
                q(h, 0, b.as_mut_ptr().cast(), 56, null_mut());
                CloseHandle(h);
                t.say(format!("{l}\tok {:#x}", b[1]));
            } else {
                t.say(format!("{l}\t{r:#x}"));
            }
        }
    }
}
