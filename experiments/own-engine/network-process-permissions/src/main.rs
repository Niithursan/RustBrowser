//! Starts `probe.exe` in new containers with chosen permissions and compares
//! what Windows answers. See README.md for the commands.
mod caps;
#[allow(warnings)]
mod win;
use caps::{text, w};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    fs::File,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::mpsc::{Receiver, channel},
    time::Duration,
};
use win::{Launcher, Lockdown, Started};
use windows_sys::{
    Wdk::Foundation::OBJECT_ATTRIBUTES,
    Win32::{
        Foundation::*,
        Security::{Authentication::Identity::*, Credentials::SecHandle, Cryptography::*, Isolation::*, *},
        System::Registry::*,
    },
};

const PREFIX: &str = "RustBrowser.NetPerms.";
const ALL: &str = "net+reg+id+pol";
/// Compared by default: none, each alone, the two needed for connections, and
/// everything with one left out.
const SETS: [&str; 11] = ["none", "net", "reg", "id", "pol", "net+reg", "net+reg+id", "net+reg+pol", "net+id+pol", "reg+id+pol", ALL];

#[derive(Clone, Copy, PartialEq)]
enum When {
    /// The container is deleted after the process ended.
    After,
    /// The container is deleted while the process is paused, before it runs.
    Before,
}
#[derive(Clone, Copy)]
struct How {
    /// Win32k disabled and no child processes, as the real page process.
    full: bool,
    when: When,
    /// Say what is in the container's folder and registry before deleting it.
    leftovers: bool,
}
enum Running {
    Inside(Launcher, Started, String),
    Outside(Child),
}
struct Probe {
    to: File,
    lines: Receiver<String>,
    running: Running,
    how: How,
}
fn random() -> String {
    let mut b = [0u8; 8];
    unsafe { BCryptGenRandom(null_mut(), b.as_mut_ptr(), 8, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn delete(name: &str) -> i32 {
    unsafe { DeleteAppContainerProfile(w(name).as_ptr()) }
}
impl Probe {
    /// Lists are files only this container may read.
    fn new(set: &str, how: How, lists: &[(&str, &str)]) -> Result<(Probe, Vec<PathBuf>), String> {
        let me = std::env::current_exe().unwrap().with_file_name("probe.exe");
        let (to, from, running, files);
        if set == "outside" {
            files = lists
                .iter()
                .map(|(n, l)| {
                    let p = std::env::temp_dir().join(format!("rust-browser-netperms-{n}-{}", random()));
                    std::fs::write(&p, l).unwrap();
                    p
                })
                .collect();
            let mut c = Command::new(me).arg("outside").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
            to = File::from(std::os::windows::io::OwnedHandle::from(c.stdin.take().unwrap()));
            from = File::from(std::os::windows::io::OwnedHandle::from(c.stdout.take().unwrap()));
            running = Running::Outside(c);
        } else {
            let permissions = set.split('+').filter(|p| *p != "none").map(|p| caps::sid(caps::SHORT.iter().position(|s| *s == p).map_or(p, |i| caps::NAMES[i]))).collect();
            let name = format!("{PREFIX}{}", random());
            let l = Launcher::new(Lockdown::Lpac, &me, &name, permissions, how.full).map_err(|e| e.to_string())?;
            files = lists.iter().map(|(n, t)| l.hand(n, t.as_bytes())).collect();
            if how.when == When::Before {
                let n = name.clone();
                win::BEFORE.with(|b| *b.borrow_mut() = Some(Box::new(move || assert_eq!(delete(&n), 0, "delete while paused"))));
            }
            let s = l.start(1);
            win::BEFORE.with(|b| *b.borrow_mut() = None);
            let s = s.map_err(|e| {
                delete(&name);
                e.to_string()
            })?;
            if how.when == When::Before {
                assert!(folder(&l.sid_text()).is_none(), "the container's folder is still there");
            }
            to = s.to_page.try_clone().unwrap();
            from = s.from_page.try_clone().unwrap();
            running = Running::Inside(l, s, name);
        }
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for l in BufReader::new(from).lines() {
                let Ok(l) = l else { return };
                if tx.send(l).is_err() {
                    return;
                }
            }
        });
        let p = Probe { to, lines, running, how };
        if set != "outside" {
            match p.lines.recv_timeout(Duration::from_secs(10)) {
                Ok(l) if l == "ready 5" => {}
                other => {
                    let Running::Inside(_, s, _) = &p.running else { unreachable!() };
                    return Err(format!("start: {other:?}, exit {:x?}", s.child.exit_code(500)));
                }
            }
        }
        Ok((p, files))
    }
    fn ask(&mut self, q: &str) -> Vec<String> {
        let mut out = vec![];
        let _ = writeln!(self.to, "{q}");
        let mut server = Server::default();
        loop {
            match self.lines.recv_timeout(Duration::from_secs(90)) {
                Ok(l) if l == "." => return out,
                Ok(l) if l.starts_with("?TOKEN ") => {
                    let a = server.accept(&l);
                    let _ = writeln!(self.to, "{a}");
                }
                Ok(l) => out.push(caps::clean(&l)),
                Err(e) => {
                    let code = if let Running::Inside(_, s, _) = &self.running { s.child.exit_code(500) } else { None };
                    out.push(format!("NO ANSWER ({e}, exit {code:x?})"));
                    return out;
                }
            }
        }
    }
}
impl Drop for Probe {
    fn drop(&mut self) {
        match &mut self.running {
            Running::Outside(c) => {
                let _ = c.kill();
                let _ = c.wait();
            }
            Running::Inside(l, s, name) => {
                s.child.kill();
                s.child.exit_code(3000);
                let sid = l.sid_text();
                if self.how.leftovers {
                    println!("  kept by the container:");
                    traces(name, &sid, true);
                }
                if self.how.when == When::After {
                    let r = delete(name);
                    if r != 0 {
                        println!("  !! container not deleted: {r:#x}");
                    }
                }
                if self.how.leftovers {
                    println!("  after it was deleted:");
                    traces(name, &sid, false);
                }
            }
        }
    }
}

// ---- what a container leaves ----------------------------------------------

fn folder(sid: &str) -> Option<PathBuf> {
    unsafe {
        let mut p = null_mut();
        (GetAppContainerFolderPath(w(sid).as_ptr(), &mut p) == 0).then(|| {
            let t = text(p);
            windows_sys::Win32::System::Com::CoTaskMemFree(p.cast());
            PathBuf::from(t)
        })
    }
}
fn tree(p: &Path, out: &mut Vec<(PathBuf, u64)>) {
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        match e.metadata() {
            Ok(m) if m.is_dir() => tree(&e.path(), out),
            Ok(m) => out.push((e.path(), m.len())),
            Err(_) => {}
        }
    }
}
fn key_tree(root: HKEY, path: &str, depth: usize, out: &mut Vec<String>) {
    unsafe {
        let mut k = null_mut();
        if RegOpenKeyExW(root, w(path).as_ptr(), REG_OPTION_OPEN_LINK, KEY_READ, &mut k) != 0 {
            return;
        }
        out.push(path.into());
        let mut b = vec![0u16; 512];
        for i in 0.. {
            let mut l = 512;
            if depth == 0 || RegEnumKeyExW(k, i, b.as_mut_ptr(), &mut l, null(), null_mut(), null_mut(), null_mut()) != 0 {
                break;
            }
            let c = String::from_utf16_lossy(&b[..l as usize]);
            key_tree(root, &if path.is_empty() { c } else { format!("{path}\\{c}") }, depth - 1, out);
        }
        RegCloseKey(k);
    }
}
fn traces(name: &str, sid: &str, files_too: bool) {
    let dir = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("Packages").join(name.to_lowercase());
    let mut f = vec![];
    tree(&dir, &mut f);
    println!("    folder there: {}, files: {}", dir.exists(), f.len());
    if files_too {
        for (p, n) in f {
            println!("      {} ({n} bytes)", p.strip_prefix(&dir).unwrap().display());
        }
    }
    const AC: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppContainer";
    for p in [format!("{AC}\\Mappings\\{sid}"), format!("{AC}\\Storage\\{name}")] {
        let mut k = vec![];
        key_tree(HKEY_CURRENT_USER, &p, 9, &mut k);
        println!("    registry {}: {} keys", p.rsplit('\\').nth(1).unwrap(), k.len());
        if files_too {
            for k in &k {
                println!("      {}", k.replace(AC, "").replace(sid, "<container SID>").replace(name, "<container>"));
            }
        }
    }
}

// ---- the server a taken-over process would sign in to ----------------------

#[derive(Default)]
struct Server(Option<(SecHandle, Option<SecHandle>)>);
impl Server {
    /// Answers one sign-in message, on this computer only. Says whether it was
    /// convinced to be talking to the person running it, never who that is.
    fn accept(&mut self, line: &str) -> String {
        let p: Vec<&str> = line.split(' ').collect();
        let mut token: Vec<u8> = (0..p[3].len() / 2).map(|i| u8::from_str_radix(&p[3][2 * i..2 * i + 2], 16).unwrap()).collect();
        unsafe {
            let mut life = 0;
            if self.0.is_none() {
                let mut c: SecHandle = std::mem::zeroed();
                let r = AcquireCredentialsHandleW(null(), w(p[1]).as_ptr(), SECPKG_CRED_INBOUND, null_mut(), null(), None, null(), &mut c, &mut life);
                if r != 0 {
                    return format!("server not ready {r:#x}");
                }
                self.0 = Some((c, None));
            }
            let (cred, ctx) = self.0.as_mut().unwrap();
            let mut out = vec![0u8; 65536];
            let mut ib = SecBuffer { cbBuffer: token.len() as u32, BufferType: SECBUFFER_TOKEN, pvBuffer: token.as_mut_ptr().cast() };
            let id = SecBufferDesc { ulVersion: 0, cBuffers: 1, pBuffers: &mut ib };
            let mut ob = SecBuffer { cbBuffer: out.len() as u32, BufferType: SECBUFFER_TOKEN, pvBuffer: out.as_mut_ptr().cast() };
            let mut od = SecBufferDesc { ulVersion: 0, cBuffers: 1, pBuffers: &mut ob };
            let (mut new, mut attr): (SecHandle, _) = (std::mem::zeroed(), 0);
            let r = AcceptSecurityContext(cred, ctx.as_ref().map_or(null(), |c| c), &id, 0, SECURITY_NATIVE_DREP, &mut new, &mut od, &mut attr, &mut life);
            *ctx = Some(new);
            match r {
                SEC_I_CONTINUE_NEEDED => format!("MORE {}", out[..ob.cbBuffer as usize].iter().map(|x| format!("{x:02x}")).collect::<String>()),
                0 => {
                    let mut t = null_mut();
                    let r = QuerySecurityContextToken(&new, &mut t);
                    if r != 0 {
                        return format!("signed in, but no token {r:#x}");
                    }
                    let mut own = null_mut();
                    windows_sys::Win32::System::Threading::OpenProcessToken(windows_sys::Win32::System::Threading::GetCurrentProcess(), TOKEN_QUERY, &mut own);
                    let user = |t| {
                        let mut b = vec![0u64; 32];
                        let mut n = 0;
                        GetTokenInformation(t, TokenUser, b.as_mut_ptr().cast(), 256, &mut n);
                        caps::bytes((*b.as_ptr().cast::<TOKEN_USER>()).User.Sid)
                    };
                    let same = user(t) == user(own);
                    let (mut inside, mut n) = (0u32, 0);
                    GetTokenInformation(t, TokenIsAppContainer, (&raw mut inside).cast(), 4, &mut n);
                    CloseHandle(t);
                    CloseHandle(own);
                    format!("SIGNED IN, as the person at this computer: {same}, marked as an app container: {}", inside != 0)
                }
                r => format!("sign-in failed {r:#x}"),
            }
        }
    }
}

// ---- lists made outside ----------------------------------------------------

fn object_list(dir: &str, depth: usize, out: &mut Vec<(String, String)>) {
    type Open = unsafe extern "system" fn(*mut HANDLE, u32, *const OBJECT_ATTRIBUTES) -> i32;
    type List = unsafe extern "system" fn(HANDLE, *mut c_void, u32, u8, u8, *mut u32, *mut u32) -> i32;
    unsafe {
        use windows_sys::Win32::System::LibraryLoader::*;
        let nt = GetModuleHandleW(w("ntdll.dll").as_ptr());
        let open: Open = std::mem::transmute(GetProcAddress(nt, c"NtOpenDirectoryObject".as_ptr().cast()));
        let list: List = std::mem::transmute(GetProcAddress(nt, c"NtQueryDirectoryObject".as_ptr().cast()));
        let mut n = w(dir);
        let us = UNICODE_STRING { Length: (n.len() * 2 - 2) as u16, MaximumLength: (n.len() * 2) as u16, Buffer: n.as_mut_ptr() };
        let mut oa: OBJECT_ATTRIBUTES = std::mem::zeroed();
        oa.Length = size_of::<OBJECT_ATTRIBUTES>() as u32;
        oa.ObjectName = &us;
        let mut h = null_mut();
        if open(&mut h, 1, &oa) != 0 {
            return;
        }
        let (mut c, mut b) = (0, vec![0u64; 8192]);
        while list(h, b.as_mut_ptr().cast(), 65536, 1, 0, &mut c, null_mut()) == 0 {
            let s = &*b.as_ptr().cast::<[UNICODE_STRING; 2]>();
            let t = |u: &UNICODE_STRING| String::from_utf16_lossy(std::slice::from_raw_parts(u.Buffer, u.Length as usize / 2));
            let (name, kind) = (t(&s[0]), t(&s[1]));
            let full = if dir == "\\" { format!("\\{name}") } else { format!("{dir}\\{name}") };
            if kind == "Directory" && depth > 0 {
                object_list(&full, depth - 1, out);
            }
            out.push((kind, full));
        }
        CloseHandle(h);
    }
}
fn value(root: HKEY, path: &str, name: &str) -> Option<Vec<u8>> {
    unsafe {
        let (mut b, mut n) = (vec![0u8; 65536], 65536);
        (RegGetValueW(root, w(path).as_ptr(), w(name).as_ptr(), RRF_RT_ANY, null_mut(), b.as_mut_ptr().cast(), &mut n) == 0).then(|| {
            b.truncate(n as usize);
            b
        })
    }
}
fn string(b: Vec<u8>) -> String {
    String::from_utf16_lossy(&b.chunks(2).map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect::<Vec<_>>()).trim_end_matches('\0').into()
}
fn children(path: &str) -> Vec<String> {
    let mut k = vec![];
    key_tree(HKEY_LOCAL_MACHINE, path, 1, &mut k);
    k.iter().skip(1).map(|k| k[path.len() + 1..].into()).collect()
}
fn list(kind: &str) -> Vec<String> {
    let mut objects = vec![];
    let from_objects = |o: &mut Vec<(String, String)>| object_list("\\", 6, o);
    match kind {
        "objects" => {
            from_objects(&mut objects);
            objects.into_iter().filter(|(k, _)| k != "ALPC Port").map(|(k, n)| format!("{k}\t{n}")).collect()
        }
        "rpc" => {
            from_objects(&mut objects);
            objects.into_iter().filter(|(k, _)| k == "ALPC Port").filter_map(|(_, n)| n.strip_prefix("\\RPC Control\\").map(String::from)).collect()
        }
        "pipes" => std::fs::read_dir("\\\\.\\pipe\\").unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        "wnf" => ["SYSTEM\\CurrentControlSet\\Control\\Notifications", "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Notifications"].iter().flat_map(|p| value_names(p)).filter(|v| v.len() == 16).collect(),
        "services" => services(),
        // Classes answered by a service, or that name any app permission.
        "com" => {
            let app = "SOFTWARE\\Classes\\AppID";
            let wanted: BTreeSet<String> = children(app)
                .into_iter()
                .filter(|a| {
                    let p = format!("{app}\\{a}");
                    value(HKEY_LOCAL_MACHINE, &p, "LocalService").is_some()
                        || value(HKEY_LOCAL_MACHINE, &p, "LaunchPermission").is_some_and(|v| v.windows(6).any(|x| x == [0, 0, 0, 0, 0, 15]))
                })
                .map(|a| a.to_lowercase())
                .collect();
            let c = "SOFTWARE\\Classes\\CLSID";
            children(c).into_iter().filter(|i| value(HKEY_LOCAL_MACHINE, &format!("{c}\\{i}"), "AppID").is_some_and(|a| wanted.contains(&string(a).to_lowercase()))).collect()
        }
        // Classes that run in another process.
        "winrt" => {
            let c = "SOFTWARE\\Microsoft\\WindowsRuntime\\ActivatableClassId";
            children(c).into_iter().filter(|i| value(HKEY_LOCAL_MACHINE, &format!("{c}\\{i}"), "ActivationType").is_some_and(|v| v[0] == 1)).collect()
        }
        "keys" => {
            let mut all = vec![];
            for (r, n) in [(HKEY_LOCAL_MACHINE, "HKLM"), (HKEY_CURRENT_USER, "HKCU"), (HKEY_USERS, "HKU")] {
                let mut k = vec![];
                key_tree(r, "", 99, &mut k);
                all.extend(k.into_iter().filter(|k| !(n == "HKU" && k.starts_with("S-1-5-21"))).map(|k| format!("{n}\\{k}")));
            }
            all
        }
        "paths" => {
            let mut all = vec![];
            for v in ["USERPROFILE", "LOCALAPPDATA", "APPDATA", "ProgramData", "SystemRoot"] {
                let root = PathBuf::from(std::env::var(v).unwrap());
                let mut todo = vec![(root, 0)];
                while let Some((p, d)) = todo.pop() {
                    all.push(p.display().to_string());
                    for e in std::fs::read_dir(&p).into_iter().flatten().flatten() {
                        if e.file_type().is_ok_and(|t| t.is_dir()) && d < 3 && !e.path().ends_with("WinSxS") {
                            todo.push((e.path(), d + 1));
                        } else {
                            all.push(e.path().display().to_string());
                        }
                    }
                }
            }
            all
        }
        _ => panic!("what is {kind}?"),
    }
}
fn value_names(path: &str) -> Vec<String> {
    let mut out = vec![];
    unsafe {
        let mut k = null_mut();
        RegOpenKeyExW(HKEY_LOCAL_MACHINE, w(path).as_ptr(), 0, KEY_READ, &mut k);
        let mut b = vec![0u16; 512];
        for i in 0.. {
            let mut l = 512;
            if RegEnumValueW(k, i, b.as_mut_ptr(), &mut l, null(), null_mut(), null_mut(), null_mut()) != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&b[..l as usize]));
        }
        RegCloseKey(k);
    }
    out
}
fn services() -> Vec<String> {
    children("SYSTEM\\CurrentControlSet\\Services")
}

// ---- commands --------------------------------------------------------------

/// Runs one list in every set and prints what is not the same everywhere.
fn compare(kind: &str, sets: &[&str], how: How) {
    let mut l = list(kind);
    l.sort();
    l.dedup();
    println!("== {kind}: {} on the list; sets: {}", l.len(), sets.join(", "));
    let all = l.join("\n");
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut offers: BTreeMap<String, String> = BTreeMap::new();
    for (i, set) in sets.iter().enumerate() {
        let (mut p, files) = match Probe::new(set, how, &[("list", &all)]) {
            Ok(p) => p,
            Err(e) => {
                println!("  {set}: {e}");
                continue;
            }
        };
        let lines = p.ask(&format!("{kind}|{}", files[0].display()));
        drop(p);
        if *set == "outside" {
            let _ = std::fs::remove_file(&files[0]);
        }
        for line in lines {
            let (k, v) = line.rsplit_once('\t').filter(|_| kind != "rpc" && kind != "keys" && kind != "paths" && kind != "services").unwrap_or((&line, "yes"));
            // The answer's code; the interfaces an endpoint offers are the same for all.
            let (k, v) = if kind == "rpc" {
                let p: Vec<&str> = line.split('\t').collect();
                if let [name, "0", ids] = p[..] {
                    offers.insert(name.to_string(), ids.to_string());
                }
                if p.len() == 3 { (p[0], p[1]) } else { (k, v) }
            } else {
                (k, v)
            };
            let e = by.entry(k.into()).or_insert_with(|| vec!["-".into(); sets.len()]);
            e[i] = v.into();
        }
    }
    let mut groups: BTreeMap<Vec<String>, Vec<String>> = BTreeMap::new();
    for (k, v) in by {
        groups.entry(v).or_default().push(k);
    }
    for (v, k) in &groups {
        // Between containers only; outside is the control.
        let inside: BTreeSet<&String> = v.iter().zip(sets).filter(|(_, s)| **s != "outside").map(|(v, _)| v).collect();
        if inside.len() == 1 {
            println!("same in every container: {} x {}", k.len(), v.join(" | "));
            for k in k.iter().filter(|_| v.last().is_some_and(|v| v.starts_with("ok") || v.starts_with("0") || v == "yes")).take(400) {
                println!("    {k}");
            }
        } else {
            println!("DIFFERENT: {} x {}", k.len(), v.join(" | "));
            for k in k.iter().take(400) {
                println!("    {k} {}", offers.get(k).map_or("", |o| o));
            }
        }
    }
}
fn test_blob() -> String {
    unsafe {
        let mut d = *b"harmless test data";
        let i = CRYPT_INTEGER_BLOB { cbData: d.len() as u32, pbData: d.as_mut_ptr() };
        let mut o: CRYPT_INTEGER_BLOB = std::mem::zeroed();
        assert!(CryptProtectData(&i, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut o) != 0);
        std::slice::from_raw_parts(o.pbData, o.cbData as usize).iter().map(|x| format!("{x:02x}")).collect()
    }
}
/// Asks the same questions in every set, each question in a new container.
fn questions(q: &[(&str, String)], sets: &[&str], how: How) {
    for (title, q) in q {
        println!("== {title}");
        let mut by: Vec<(Vec<String>, Vec<&str>)> = vec![];
        for set in sets {
            let a = match Probe::new(set, how, &[]) {
                Ok((mut p, _)) => p.ask(q),
                Err(e) => vec![e],
            };
            match by.iter_mut().find(|(b, _)| *b == a) {
                Some((_, s)) => s.push(set),
                None => by.push((a, vec![set])),
            }
        }
        for (a, s) in by {
            println!("[{}]", s.join(", "));
            for l in a {
                println!("  {l}");
            }
        }
    }
}
/// How many files the person's own certificate cache holds.
fn outside_cache() -> usize {
    let mut f = vec![];
    tree(&PathBuf::from(std::env::var("USERPROFILE").unwrap()).join("AppData\\LocalLow\\Microsoft\\CryptnetUrlCache"), &mut f);
    f.len()
}
fn containers() -> Vec<String> {
    let mut k = vec![];
    key_tree(HKEY_CURRENT_USER, "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppContainer\\Storage", 1, &mut k);
    let mut left: Vec<String> = k.iter().filter_map(|k| k.rsplit('\\').next()).filter(|k| k.to_lowercase().starts_with(&PREFIX.to_lowercase())).map(String::from).collect();
    let packages = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("Packages");
    left.extend(std::fs::read_dir(packages).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(&PREFIX.to_lowercase())));
    left
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let option = |f: &str| args.iter().find_map(|a| a.strip_prefix(f).map(String::from));
    let how = How { full: !flag("--loose"), when: if flag("--delete-first") { When::Before } else { When::After }, leftovers: flag("--leftovers") };
    let sets = option("--sets=").unwrap_or_else(|| format!("outside,{}", SETS.join(",")));
    let sets: Vec<&str> = sets.split(',').collect();
    let rest: Vec<&str> = args.iter().filter(|a| !a.starts_with("--")).map(String::as_str).collect();
    println!("# {} (lockdown: {}, container deleted: {})", rest.join(" "), if how.full { "as the page process" } else { "Win32k and child processes left on" }, if how.when == When::Before { "while paused" } else { "at the end" });
    match rest.as_slice() {
        ["fetch", kind, hosts @ ..] => {
            println!("files in the person's certificate cache before: {}", outside_cache());
            for h in hosts {
                for set in &sets {
                    println!("{h} [{set}]");
                    match Probe::new(set, how, &[]) {
                        Ok((mut p, _)) => p.ask(&format!("fetch|{h}|{kind}")).iter().for_each(|l| println!("{l}")),
                        Err(e) => println!("  {e}"),
                    }
                }
            }
            println!("and after: {}", outside_cache());
        }
        ["ask", what] => {
            let q: Vec<(&str, String)> = match *what {
                "secrets" => vec![("secrets Windows keeps", format!("secrets|{}", test_blob()))],
                "identity" => vec![("the person and the local security service", "identity".into())],
                "accounts" => vec![("accounts and passwords", "accounts".into())],
                "broker" => vec![("the sign-in broker", "broker".into())],
                "other" => vec![("start a program", "start".into()), ("Windows' own HTTP", "winhttp".into())],
                "signin" => ["Negotiate", "NTLM", "Kerberos"]
                    .iter()
                    .flat_map(|p| ["", "HTTP/example.com", "HTTP/localhost"].map(|t| (*p, format!("sspi|{p}|{t}"))))
                    .collect(),
                _ => panic!("ask what?"),
            };
            let titled: Vec<(String, String)> = q.iter().map(|(t, q)| (if q.starts_with("sspi") { format!("sign in to a server: {}", q.replace('|', " ")) } else { t.to_string() }, q.clone())).collect();
            questions(&titled.iter().map(|(t, q)| (t.as_str(), q.clone())).collect::<Vec<_>>(), &sets, how);
        }
        // Interfaces found by `rpc` outside, then bound to from each set.
        ["bind", file] => {
            let l = std::fs::read_to_string(file).unwrap();
            for set in &sets {
                let Ok((mut p, f)) = Probe::new(set, how, &[("list", &l)]) else { continue };
                println!("[{set}]");
                p.ask(&format!("bind|{}", f[0].display())).iter().for_each(|l| println!("  {l}"));
            }
        }
        ["compare", kinds @ ..] => kinds.iter().for_each(|k| compare(k, &sets, how)),
        ["clean"] => containers().iter().for_each(|c| println!("{c}: {:#x}", delete(c))),
        _ => println!("see README.md"),
    }
    println!("containers left behind: {:?}", containers());
}
