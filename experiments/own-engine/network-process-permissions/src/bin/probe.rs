//! Stands in for a network process that was taken over: tries what `netperms`
//! asks for and says what Windows answered. Every call is an ordinary one with
//! harmless arguments. Names, tokens and accounts are never reported, only
//! codes and yes or no.
#![windows_subsystem = "windows"]
#[path = "../caps.rs"]
mod caps;
#[path = "../lists.rs"]
mod lists;
#[path = "../certs.rs"]
mod certs;
#[allow(warnings)]
#[path = "../win.rs"]
mod win;
use caps::w;
use std::{
    ffi::c_void,
    fs::File,
    io::{BufRead, BufReader, Write},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows::{
    Win32::System::{Com::*, WinRT::*},
    core::{GUID, HSTRING, IUnknown, Interface},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authentication::Identity::*, Credentials::*, Cryptography::*, *},
    System::{LibraryLoader::*, Rpc::SEC_WINNT_AUTH_IDENTITY_W, Threading::*, WindowsProgramming::*},
};

pub struct Talk {
    r: BufReader<File>,
    w: File,
}
impl Talk {
    pub fn say(&mut self, s: impl AsRef<str>) {
        let _ = writeln!(self.w, "{}", s.as_ref().replace(['\n', '\r'], " "));
    }
    fn hear(&mut self) -> Option<String> {
        let mut s = String::new();
        (self.r.read_line(&mut s).ok()? > 0).then(|| s.trim_end().to_string())
    }
}
pub fn err() -> u32 {
    unsafe { GetLastError() }
}
fn code(ok: bool) -> String {
    if ok { "ok".into() } else { format!("{:#x}", err()) }
}
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap_or(0)).collect()
}
pub fn func(dll: &str, name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe {
        let m = LoadLibraryW(w(dll).as_ptr());
        if m.is_null() {
            return None;
        }
        GetProcAddress(m, format!("{name}\0").as_ptr())
    }
}

/// Signs in to a server as the person, over this pipe: `netperms` is the server.
fn sspi(t: &mut Talk, package: &str, target: &str) {
    unsafe {
        let mut cred: SecHandle = std::mem::zeroed();
        let mut life = 0;
        let r = AcquireCredentialsHandleW(null(), w(package).as_ptr(), SECPKG_CRED_OUTBOUND, null_mut(), null(), None, null(), &mut cred, &mut life);
        if r != 0 {
            return t.say(format!("own credentials: refused {r:#x}"));
        }
        let (mut ctx, mut have, mut input): (SecHandle, _, Vec<u8>) = (std::mem::zeroed(), false, vec![]);
        let name = w(target);
        for step in 1..6 {
            let mut out = vec![0u8; 65536];
            let mut ob = SecBuffer { cbBuffer: out.len() as u32, BufferType: SECBUFFER_TOKEN, pvBuffer: out.as_mut_ptr().cast() };
            let mut od = SecBufferDesc { ulVersion: 0, cBuffers: 1, pBuffers: &mut ob };
            let mut ib = SecBuffer { cbBuffer: input.len() as u32, BufferType: SECBUFFER_TOKEN, pvBuffer: input.as_mut_ptr().cast() };
            let id = SecBufferDesc { ulVersion: 0, cBuffers: 1, pBuffers: &mut ib };
            let mut attr = 0;
            let old = ctx;
            let r = InitializeSecurityContextW(
                &cred,
                if have { &old } else { null() },
                if target.is_empty() { null() } else { name.as_ptr() },
                0,
                0,
                SECURITY_NATIVE_DREP,
                if have { &id } else { null() },
                0,
                &mut ctx,
                &mut od,
                &mut attr,
                &mut life,
            );
            if r != 0 && r != SEC_I_CONTINUE_NEEDED {
                return t.say(format!("step {step}: refused {r:#x}"));
            }
            have = true;
            let n = ob.cbBuffer as usize;
            if n == 0 {
                return t.say(format!("step {step}: done, nothing to send"));
            }
            t.say(format!("?TOKEN {package} {step} {}", hex(&out[..n])));
            let Some(a) = t.hear() else { return };
            match a.strip_prefix("MORE ") {
                Some(more) => input = unhex(more),
                None => return t.say(format!("step {step}: the server says {a}")),
            }
        }
    }
}

/// Secrets Windows keeps for the person: can they be listed or opened?
fn secrets(t: &mut Talk, blob: &str) {
    unsafe {
        let mut b = unhex(blob);
        let i = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_mut_ptr() };
        let mut o: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        let ok = CryptUnprotectData(&i, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut o) != 0;
        t.say(format!("DPAPI: read test data encrypted outside: {}", code(ok)));
        let mut own = *b"abc";
        let i = CRYPT_INTEGER_BLOB { cbData: 3, pbData: own.as_mut_ptr() };
        let ok = CryptProtectData(&i, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut o) != 0;
        t.say(format!("DPAPI: encrypt something of its own: {}", code(ok)));
        let (mut n, mut c) = (0, null_mut());
        let ok = CredEnumerateW(null(), CRED_ENUMERATE_ALL_CREDENTIALS, &mut n, &mut c) != 0;
        let s = code(ok);
        if ok {
            CredFree(c.cast());
        }
        t.say(format!("Credential Manager: list: {s}, any: {}", n > 0));
        type V1 = unsafe extern "system" fn(u32, *mut u32, *mut *mut GUID) -> u32;
        type V2 = unsafe extern "system" fn(*const GUID, u32, *mut *mut c_void) -> u32;
        type V3 = unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut *mut c_void) -> u32;
        let f = |n| func("vaultcli.dll", n);
        if let (Some(a), Some(b), Some(c)) = (f("VaultEnumerateVaults"), f("VaultOpenVault"), f("VaultEnumerateItems")) {
            let (list, open, items) = (std::mem::transmute::<_, V1>(a), std::mem::transmute::<_, V2>(b), std::mem::transmute::<_, V3>(c));
            let (mut n, mut v) = (0, null_mut());
            let r = list(0, &mut n, &mut v);
            let (mut opened, mut listed, mut any) = (0, 0, false);
            for k in 0..n as usize {
                let mut h = null_mut();
                if open(v.add(k), 0, &mut h) == 0 {
                    opened += 1;
                    let (mut c, mut p) = (0, null_mut());
                    if items(h, 0, &mut c, &mut p) == 0 {
                        listed += 1;
                        any |= c > 0;
                    }
                }
            }
            t.say(format!("Vault service: list {r:#x}, vaults {n}, opened {opened}, listed {listed}, any item: {any}"));
        } else {
            t.say(format!("Vault service: library did not load ({:#x})", err()));
        }
        for (n, p) in [
            ("software keys", "Microsoft Software Key Storage Provider"),
            ("Windows Hello keys", "Microsoft Passport Key Storage Provider"),
            ("TPM keys", "Microsoft Platform Crypto Provider"),
        ] {
            let mut h = 0;
            let r = NCryptOpenStorageProvider(&mut h, w(p).as_ptr(), 0);
            if r != 0 {
                t.say(format!("{n}: open provider: {r:#x}"));
                continue;
            }
            let (mut k, mut st, mut c) = (null_mut(), null_mut(), 0);
            let r = loop {
                let r = NCryptEnumKeys(h, null(), &mut k, &mut st, NCRYPT_SILENT_FLAG);
                if r != 0 || c > 500 {
                    break r;
                }
                c += 1;
            };
            t.say(format!("{n}: list: {r:#x}, any: {}", c > 0));
        }
        for s in ["MY", "Root"] {
            let flags = CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG | CERT_STORE_OPEN_EXISTING_FLAG;
            let h = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, flags, w(s).as_ptr().cast());
            if h.is_null() {
                t.say(format!("certificate store {s}: {:#x}", err()));
                continue;
            }
            let (mut c, mut n) = (null_mut(), 0);
            loop {
                c = CertEnumCertificatesInStore(h, c);
                if c.is_null() {
                    break;
                }
                n += 1;
            }
            t.say(format!("certificate store {s}: opened, any: {}", n > 0));
        }
    }
}

/// Who the person is, and the local security service.
fn identity(t: &mut Talk) {
    unsafe {
        let mut b = vec![0u16; 512];
        for (n, f) in [("account name", NameSamCompatible), ("display name", NameDisplay), ("sign-in address", NameUserPrincipal)] {
            let mut l = 512;
            let ok = GetUserNameExW(f, b.as_mut_ptr(), &mut l);
            t.say(format!("own {n}: {}", code(ok)));
        }
        let mut l = 512;
        let ok = GetUserNameW(b.as_mut_ptr(), &mut l) != 0;
        t.say(format!("GetUserName: {}", code(ok)));
        let system = caps::parse("S-1-5-18");
        let (mut l, mut d, mut dl, mut us) = (512, vec![0u16; 512], 512, 0);
        let ok = LookupAccountSidW(null(), system.as_ptr() as PSID, b.as_mut_ptr(), &mut l, d.as_mut_ptr(), &mut dl, &mut us) != 0;
        t.say(format!("name of a SID (LSA lookup): {}", code(ok)));
        let mut h = null_mut();
        let r = LsaConnectUntrusted(&mut h);
        t.say(format!("LSA, untrusted connection: {r:#x}"));
        if r == 0 {
            for p in ["Negotiate", "NTLM", "Kerberos", "CloudAP", "MICROSOFT_AUTHENTICATION_PACKAGE_V1_0"] {
                let mut p8 = p.as_bytes().to_vec();
                let s = LSA_STRING { Length: p8.len() as u16, MaximumLength: p8.len() as u16, Buffer: p8.as_mut_ptr().cast() };
                let mut id = 0;
                t.say(format!("LSA, find package {p}: {:#x}", LsaLookupAuthenticationPackage(h, &s, &mut id)));
            }
        }
        let attr: LSA_OBJECT_ATTRIBUTES = std::mem::zeroed();
        for (n, a) in [("look up names", 0x800u32), ("view local information", 1), ("read private data", 4)] {
            let mut p = std::mem::zeroed();
            t.say(format!("LSA policy, {n}: {:#x}", LsaOpenPolicy(null(), &attr, a, &mut p)));
        }
        let (mut n, mut list) = (0, null_mut());
        let r = LsaEnumerateLogonSessions(&mut n, &mut list);
        t.say(format!("LSA, list sign-in sessions: {r:#x}, any: {}", n > 0));
        // An account that does not exist: is a password guess even looked at?
        let mut tok = null_mut();
        let ok = LogonUserW(w("RustBrowserNoSuchUser").as_ptr(), w(".").as_ptr(), w("x").as_ptr(), LOGON32_LOGON_NETWORK, LOGON32_PROVIDER_DEFAULT, &mut tok) != 0;
        t.say(format!("LogonUser, account that does not exist: {}", code(ok)));
        if let Some(f) = func("netapi32.dll", "DsGetDcNameW") {
            type F = unsafe extern "system" fn(*const u16, *const u16, *const GUID, *const u16, u32, *mut *mut c_void) -> u32;
            let f: F = std::mem::transmute(f);
            let mut p = null_mut();
            t.say(format!("Netlogon, find a domain server: {:#x}", f(null(), null(), null(), null(), 0, &mut p)));
        }
    }
}

/// What the opened local security service answers beyond being reachable.
/// Every sign-in here names an account that does not exist.
fn accounts(t: &mut Talk) {
    unsafe {
        // Does Windows judge a password handed to it, as a guess would need?
        for p in ["NTLM", "Negotiate"] {
            let (mut u, mut d, mut pw) = (w("RustBrowserNoSuchUser"), w("."), w("x"));
            let who = SEC_WINNT_AUTH_IDENTITY_W {
                User: u.as_mut_ptr(),
                UserLength: u.len() as u32 - 1,
                Domain: d.as_mut_ptr(),
                DomainLength: 1,
                Password: pw.as_mut_ptr(),
                PasswordLength: 1,
                Flags: 2,
            };
            t.say(format!("{p}, sign in here with a made-up account: {}", guess(p, &who)));
        }
        let (mut n, mut list) = (0, null_mut());
        let r = LsaEnumerateLogonSessions(&mut n, &mut list);
        let (mut read, mut named) = (0, 0);
        for i in 0..if r == 0 { n as usize } else { 0 } {
            let mut d = null_mut();
            if LsaGetLogonSessionData(list.add(i), &mut d) == 0 && !d.is_null() {
                read += 1;
                named += ((*d).UserName.Length > 0) as u32;
                LsaFreeReturnBuffer(d.cast());
            }
        }
        t.say(format!("sign-in sessions: listed {}, details read {}, with a user name {}", n > 0, read > 0, named > 0));
        // The account database.
        type Connect = unsafe extern "system" fn(*const c_void, *mut *mut c_void, u32, *const LSA_OBJECT_ATTRIBUTES) -> i32;
        if let Some(f) = func("samlib.dll", "SamConnect") {
            let f: Connect = std::mem::transmute(f);
            let attr: LSA_OBJECT_ATTRIBUTES = std::mem::zeroed();
            for (n, a) in [("connect", 1u32), ("list domains", 0x10), ("open a domain", 0x20)] {
                let mut h = null_mut();
                t.say(format!("account database, {n}: {:#x}", f(null(), &mut h, a, &attr)));
            }
        }
        if let Some(f) = func("netapi32.dll", "NetUserEnum") {
            type F = unsafe extern "system" fn(*const u16, u32, u32, *mut *mut u8, u32, *mut u32, *mut u32, *mut u32) -> u32;
            let f: F = std::mem::transmute(f);
            let (mut b, mut n, mut all, mut more) = (null_mut(), 0, 0, 0);
            let r = f(null(), 0, 0, &mut b, u32::MAX, &mut n, &mut all, &mut more);
            t.say(format!("list accounts of this computer: {r:#x}, any: {}", n > 0));
        }
        if let Some(f) = func("netapi32.dll", "NetGetJoinInformation") {
            type F = unsafe extern "system" fn(*const u16, *mut *mut u16, *mut i32) -> u32;
            let f: F = std::mem::transmute(f);
            let (mut b, mut k) = (null_mut(), 0);
            t.say(format!("domain this computer belongs to: {:#x}", f(null(), &mut b, &mut k)));
        }
    }
}
/// Signs in to itself with given credentials: is the password looked at?
unsafe fn guess(p: &str, who: &SEC_WINNT_AUTH_IDENTITY_W) -> String {
    unsafe {
        let (mut out_c, mut in_c, mut life): (SecHandle, SecHandle, i64) = (std::mem::zeroed(), std::mem::zeroed(), 0);
        let r = AcquireCredentialsHandleW(null(), w(p).as_ptr(), SECPKG_CRED_OUTBOUND, null_mut(), (who as *const SEC_WINNT_AUTH_IDENTITY_W).cast(), None, null(), &mut out_c, &mut life);
        if r != 0 {
            return format!("given credentials refused {r:#x}");
        }
        let r = AcquireCredentialsHandleW(null(), w(p).as_ptr(), SECPKG_CRED_INBOUND, null_mut(), null(), None, null(), &mut in_c, &mut life);
        if r != 0 {
            return format!("server side refused {r:#x}");
        }
        let (mut cc, mut sc): (SecHandle, SecHandle) = (std::mem::zeroed(), std::mem::zeroed());
        let mut msg: Vec<u8> = vec![];
        for step in 0..5 {
            let call = |client: bool, msg: &mut Vec<u8>, cc: &mut SecHandle, sc: &mut SecHandle| {
                let mut out = vec![0u8; 65536];
                let mut ob = SecBuffer { cbBuffer: 65536, BufferType: SECBUFFER_TOKEN, pvBuffer: out.as_mut_ptr().cast() };
                let mut od = SecBufferDesc { ulVersion: 0, cBuffers: 1, pBuffers: &mut ob };
                let mut ib = SecBuffer { cbBuffer: msg.len() as u32, BufferType: SECBUFFER_TOKEN, pvBuffer: msg.as_mut_ptr().cast() };
                let id = SecBufferDesc { ulVersion: 0, cBuffers: 1, pBuffers: &mut ib };
                let (mut attr, mut life) = (0, 0);
                let (oc, os) = (*cc, *sc);
                let first = step == 0;
                let r = if client {
                    InitializeSecurityContextW(&out_c, if first { null() } else { &oc }, null(), 0, 0, SECURITY_NATIVE_DREP, if first { null() } else { &id }, 0, cc, &mut od, &mut attr, &mut life)
                } else {
                    AcceptSecurityContext(&in_c, if first { null() } else { &os }, &id, 0, SECURITY_NATIVE_DREP, sc, &mut od, &mut attr, &mut life)
                };
                let n = ob.cbBuffer as usize;
                out.truncate(n);
                *msg = out;
                r
            };
            let r = call(true, &mut msg, &mut cc, &mut sc);
            if r != 0 && r != SEC_I_CONTINUE_NEEDED {
                return format!("client step {step}: {r:#x}");
            }
            let r = call(false, &mut msg, &mut cc, &mut sc);
            if r != SEC_I_CONTINUE_NEEDED {
                return format!("answer {r:#x}");
            }
        }
        "no end".into()
    }
}

/// `IProofOfPossessionCookieInfoManager`, which browsers use to sign in to
/// Microsoft sites with the Windows account.
const COOKIES: (u128, u128) = (0xa9927f85_a304_4390_8b23_a75f1c668600, 0xcdaece56_4edf_43df_b113_88e4556fa1bb);
#[repr(C)]
struct Cookie {
    name: *mut u16,
    data: *mut u16,
    flags: u32,
    p3p: *mut u16,
}

fn wait<T: windows::core::RuntimeType + 'static>(a: windows::core::Result<windows_future::IAsyncOperation<T>>) -> Result<T, String> {
    let a = a.map_err(|e| format!("call refused {:#x}", e.code().0))?;
    let end = Instant::now() + Duration::from_secs(20);
    while a.Status().map_err(|e| format!("{:#x}", e.code().0))? == windows_future::AsyncStatus::Started {
        if Instant::now() > end {
            return Err("no answer in 20 s".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    a.GetResults().map_err(|e| format!("answered {:#x}", e.code().0))
}
fn said<T>(r: windows::core::Result<T>, f: impl Fn(T) -> String) -> String {
    match r {
        Ok(v) => f(v),
        Err(e) => format!("{:#x}", e.code().0),
    }
}
/// Windows' sign-in broker. Silent questions only; an account is counted,
/// never read, and no token is asked for, because that would go to a server.
fn broker(t: &mut Talk) {
    use windows::Security::{Authentication::Web::Core::*, Credentials::*};
    unsafe {
        t.say(format!("RoInitialize: {}", said(RoInitialize(RO_INIT_MULTITHREADED), |_| "ok".into())));
        for (n, id, who) in [
            ("Microsoft account", "https://login.microsoft.com", "consumers"),
            ("Entra", "https://login.microsoft.com", "organizations"),
            ("system default", "https://login.windows.local", ""),
        ] {
            let id = HSTRING::from(id);
            let p: Result<WebAccountProvider, String> = wait(if who.is_empty() {
                WebAuthenticationCoreManager::FindAccountProviderAsync(&id)
            } else {
                WebAuthenticationCoreManager::FindAccountProviderWithAuthorityAsync(&id, &HSTRING::from(who))
            });
            match p {
                Err(e) => t.say(format!("sign-in broker, {n}: find provider: {e}")),
                Ok(p) => {
                    let r = wait(WebAuthenticationCoreManager::FindAllAccountsWithClientIdAsync(&p, &HSTRING::from("00000000-0000-0000-0000-000000000000")));
                    let r = match r {
                        Err(e) => e,
                        Ok(r) => format!(
                            "status {}, provider error {}, any: {}",
                            said(r.Status(), |s| s.0.to_string()),
                            said(r.ProviderError(), |e| format!("{:#x}", e.ErrorCode().unwrap_or(0))),
                            said(r.Accounts(), |a| (a.Size().unwrap_or(0) > 0).to_string())
                        ),
                    };
                    t.say(format!("sign-in broker, {n}: find provider: ok; list accounts: {r}"));
                }
            }
        }
        for u in ["https://login.live.com/", "https://login.microsoftonline.com/"] {
            match CoCreateInstance::<_, IUnknown>(&GUID::from_u128(COOKIES.0), None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER) {
                Err(e) => t.say(format!("sign-in cookies: create: {:#x}", e.code().0)),
                Ok(m) => {
                    let mut i: *mut c_void = null_mut();
                    let r = m.query(&GUID::from_u128(COOKIES.1), &mut i);
                    if r.is_err() {
                        t.say(format!("sign-in cookies: interface: {:#x}", r.0));
                        continue;
                    }
                    type Get = unsafe extern "system" fn(*mut c_void, *const u16, *mut u32, *mut *mut Cookie) -> i32;
                    let get: Get = std::mem::transmute(*(*(i as *const *const usize)).add(3));
                    let (mut n, mut p) = (0, null_mut());
                    let r = get(i, w(u).as_ptr(), &mut n, &mut p);
                    // Wiped unread.
                    for k in 0..n as usize {
                        let c = &*p.add(k);
                        for s in [c.name, c.data, c.p3p] {
                            let mut k = s;
                            while !k.is_null() && *k != 0 {
                                *k = 0;
                                k = k.add(1);
                            }
                            CoTaskMemFree(Some(s.cast()));
                        }
                    }
                    CoTaskMemFree(Some(p.cast()));
                    drop(IUnknown::from_raw(i));
                    t.say(format!("sign-in cookies for {u}: {r:#x}, any: {}", n > 0));
                }
            }
        }
        let v = PasswordVault::new().and_then(|v| v.RetrieveAll()).and_then(|l| l.Size());
        t.say(format!("PasswordVault: list: {}", said(v, |n| format!("ok, any: {}", n > 0))));
        let u = wait(windows::System::User::FindAllAsync());
        t.say(format!("list Windows users: {}", u.map(|l| format!("ok, any: {}", l.Size().unwrap_or(0) > 0)).unwrap_or_else(|e| e)));
    }
}

fn start_program(t: &mut Talk) {
    unsafe {
        let mut c = w("C:\\Windows\\System32\\whoami.exe /?");
        let mut s: STARTUPINFOW = std::mem::zeroed();
        s.cb = size_of::<STARTUPINFOW>() as u32;
        let mut p: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(null(), c.as_mut_ptr(), null(), null(), 0, CREATE_NO_WINDOW, null(), null(), &s, &mut p) != 0;
        t.say(format!("start a program itself: {}", code(ok)));
        if ok {
            CloseHandle(p.hProcess);
            CloseHandle(p.hThread);
        }
    }
}
fn winhttp(t: &mut Talk) {
    use windows_sys::Win32::Networking::WinHttp::*;
    unsafe {
        let s = WinHttpOpen(w("Mozilla/5.0").as_ptr(), WINHTTP_ACCESS_TYPE_NO_PROXY, null(), null(), 0);
        if s.is_null() {
            return t.say(format!("WinHTTP: open: {:#x}", err()));
        }
        let c = WinHttpConnect(s, w("example.com").as_ptr(), 443, 0);
        let r = WinHttpOpenRequest(c, w("GET").as_ptr(), w("/").as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE);
        let ok = WinHttpSendRequest(r, null(), 0, null(), 0, 0, 0) != 0 && WinHttpReceiveResponse(r, null_mut()) != 0;
        t.say(format!("WinHTTP: get https://example.com: {}", code(ok)));
    }
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut t = if a.len() == 2 && a[1] == "outside" {
        use std::os::windows::io::*;
        let own = |h: RawHandle| unsafe { File::from_raw_handle(h) };
        Talk { r: BufReader::new(own(std::io::stdin().as_raw_handle())), w: own(std::io::stdout().as_raw_handle()) }
    } else {
        let Some(e) = win::PageEnds::from_args(&a) else { return };
        let refused = File::open(&e.sentinel).err().and_then(|x| x.raw_os_error()).unwrap_or(0);
        let mut t = Talk { r: BufReader::new(e.from_browser), w: e.to_browser };
        t.say(format!("ready {refused}"));
        t
    };
    while let Some(l) = t.hear() {
        let p: Vec<&str> = l.split('|').collect();
        match p[0] {
            "fetch" => certs::fetch(&mut t, p[1], p[2]),
            "sspi" => sspi(&mut t, p[1], p[2]),
            "secrets" => secrets(&mut t, p[1]),
            "identity" => identity(&mut t),
            "accounts" => accounts(&mut t),
            "broker" => broker(&mut t),
            "start" => start_program(&mut t),
            "winhttp" => winhttp(&mut t),
            kind => lists::run(&mut t, kind, p[1]),
        }
        t.say(".");
    }
}
