//! PROTOTYPE. Starts the page process with the restrictions of
//! `experiments/servo/isolation/boundary_probe.cpp`, ported to Rust.
use std::{
    ffi::c_void,
    fs,
    mem::{size_of, zeroed},
    path::PathBuf,
    process::Command,
    ptr,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, Isolation::*, *},
    System::{JobObjects::*, Pipes::*, SystemServices::*, Threading::*},
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn check(ok: bool, what: &str) {
    if !ok {
        panic!("{what}: Windows error {}", unsafe { GetLastError() })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MemoryLimit {
    None,
    Process(usize),
    Job(usize),
}

/// Handles are kept as numbers so that they can be used from several threads.
pub struct Process {
    pub handle: usize,
    pub job: usize,
    pub to_page: usize,
    pub from_page: usize,
}
impl Process {
    pub fn kill(&self) {
        unsafe { TerminateJobObject(self.job as HANDLE, 99) };
    }
    pub fn exit_code(&self, wait: u32) -> Option<u32> {
        let mut code = 0;
        unsafe {
            if WaitForSingleObject(self.handle as HANDLE, wait) != WAIT_OBJECT_0 {
                return None;
            }
            GetExitCodeProcess(self.handle as HANDLE, &mut code);
        }
        Some(code)
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
        for h in [self.handle, self.job, self.to_page, self.from_page] {
            unsafe { CloseHandle(h as HANDLE) };
        }
    }
}

const NAME: &str = "RustBrowser.Prototype.CpuPage";
pub struct Sandbox {
    sid: usize,
    stage: PathBuf,
    pub lpac: bool,
}
impl Sandbox {
    pub fn new(lpac: bool) -> Self {
        unsafe {
            let name = wide(NAME);
            let mut sid: PSID = ptr::null_mut();
            let made = CreateAppContainerProfile(
                name.as_ptr(),
                wide("Rust Browser prototype").as_ptr(),
                wide("No capabilities").as_ptr(),
                ptr::null(),
                0,
                &mut sid,
            );
            if made != 0 {
                let derived = DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid);
                assert!(
                    derived == 0,
                    "AppContainer profile: {made:#x}, {derived:#x}"
                );
            }
            let mut text = ptr::null_mut();
            check(ConvertSidToStringSidW(sid, &mut text) != 0, "SID text");
            let length = (0..).position(|i| *text.add(i) == 0).unwrap();
            let sid_text = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
            LocalFree(text.cast());
            // Only these new files get a grant.
            let stage =
                std::env::temp_dir().join(format!("rb-cpu-page-stage-{}", std::process::id()));
            fs::create_dir(&stage).unwrap();
            let page = std::env::current_exe().unwrap().with_file_name("page.exe");
            fs::copy(page, stage.join("page.exe")).unwrap();
            fs::write(stage.join("any-package.txt"), "x").unwrap();
            fs::write(stage.join("private.txt"), "x").unwrap();
            let grant = |file: PathBuf, who: &str| {
                let out = Command::new("icacls")
                    .arg(&file)
                    .arg("/grant")
                    .arg(format!("*{who}:(RX)"))
                    .output()
                    .unwrap();
                assert!(out.status.success(), "icacls {file:?}");
            };
            grant(stage.clone(), &sid_text);
            grant(stage.join("page.exe"), &sid_text);
            grant(stage.join("any-package.txt"), "S-1-15-2-1");
            Self {
                sid: sid as usize,
                stage,
                lpac,
            }
        }
    }

    pub fn start(&self, instance: u32, limit: MemoryLimit) -> Process {
        unsafe {
            let job = CreateJobObjectW(ptr::null(), ptr::null());
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            let basic = &mut limits.BasicLimitInformation;
            basic.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
            basic.ActiveProcessLimit = 1;
            match limit {
                MemoryLimit::None => {}
                MemoryLimit::Process(n) => {
                    basic.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
                    limits.ProcessMemoryLimit = n
                }
                MemoryLimit::Job(n) => {
                    basic.LimitFlags |= JOB_OBJECT_LIMIT_JOB_MEMORY;
                    limits.JobMemoryLimit = n
                }
            }
            check(
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) != 0,
                "job limits",
            );

            let inherit = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: ptr::null_mut(),
                bInheritHandle: 1,
            };
            let [mut page_read, mut to_page, mut from_page, mut page_write] = [ptr::null_mut(); 4];
            check(
                CreatePipe(&mut page_read, &mut to_page, &inherit, 65536) != 0,
                "pipe",
            );
            check(
                CreatePipe(&mut from_page, &mut page_write, &inherit, 65536) != 0,
                "pipe",
            );
            SetHandleInformation(to_page, HANDLE_FLAG_INHERIT, 0);
            SetHandleInformation(from_page, HANDLE_FLAG_INHERIT, 0);

            // As in boundary_probe.cpp: no admin rights and no privileges, then the container.
            let (mut own, mut filtered) = (ptr::null_mut(), ptr::null_mut());
            let access = TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY;
            check(
                OpenProcessToken(GetCurrentProcess(), access, &mut own) != 0,
                "own token",
            );
            let mut admins = [0u32; 17];
            let mut n = 68;
            let admins = admins.as_mut_ptr().cast();
            check(
                CreateWellKnownSid(WinBuiltinAdministratorsSid, ptr::null_mut(), admins, &mut n)
                    != 0,
                "admin SID",
            );
            let deny = SID_AND_ATTRIBUTES {
                Sid: admins,
                Attributes: 0,
            };
            check(
                CreateRestrictedToken(
                    own,
                    DISABLE_MAX_PRIVILEGE | LUA_TOKEN,
                    1,
                    &deny,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    &mut filtered,
                ) != 0,
                "filtered token",
            );

            let capabilities = SECURITY_CAPABILITIES {
                AppContainerSid: self.sid as PSID,
                Capabilities: ptr::null_mut(),
                CapabilityCount: 0,
                Reserved: 0,
            };
            let (lpac, no_children, no_win32k) = (u32::from(self.lpac), 1u32, 1u64 << 28);
            let handles = [page_read, page_write];
            // SECURITY_CAPABILITIES, ALL_APPLICATION_PACKAGES_POLICY, CHILD_PROCESS_POLICY,
            // MITIGATION_POLICY, JOB_LIST, HANDLE_LIST
            let attributes: [(usize, *const c_void, usize); 6] = [
                (
                    0x20009,
                    (&raw const capabilities).cast(),
                    size_of::<SECURITY_CAPABILITIES>(),
                ),
                (0x2000F, (&raw const lpac).cast(), 4),
                (0x2000E, (&raw const no_children).cast(), 4),
                (0x20007, (&raw const no_win32k).cast(), 8),
                (0x2000D, (&raw const job).cast(), 8),
                (0x20002, handles.as_ptr().cast(), 16),
            ];
            let mut size = 0;
            InitializeProcThreadAttributeList(ptr::null_mut(), 6, 0, &mut size);
            let mut storage = vec![0usize; size.div_ceil(8)];
            let list = storage.as_mut_ptr().cast();
            check(
                InitializeProcThreadAttributeList(list, 6, 0, &mut size) != 0,
                "attributes",
            );
            for (key, value, size) in attributes {
                check(
                    UpdateProcThreadAttribute(
                        list,
                        0,
                        key,
                        value,
                        size,
                        ptr::null_mut(),
                        ptr::null(),
                    ) != 0,
                    "attribute",
                );
            }
            let mut startup: STARTUPINFOEXW = zeroed();
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.lpAttributeList = list;
            let exe = self.stage.join("page.exe");
            let file = |name: &str| self.stage.join(name).display().to_string();
            let mut command = wide(&format!(
                "\"{}\" {} {} {instance} \"{}\" \"{}\"",
                exe.display(),
                page_read as usize,
                page_write as usize,
                file("any-package.txt"),
                file("private.txt")
            ));
            let var = |k: &str| format!("{k}={}\0", std::env::var(k).unwrap());
            let environment = wide(&(var("LOCALAPPDATA") + &var("SystemRoot")));
            let mut info: PROCESS_INFORMATION = zeroed();
            let made = CreateProcessAsUserW(
                filtered,
                wide(&exe.display().to_string()).as_ptr(),
                command.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT
                    | CREATE_SUSPENDED
                    | CREATE_NO_WINDOW
                    | CREATE_UNICODE_ENVIRONMENT,
                environment.as_ptr().cast(),
                wide(&self.stage.display().to_string()).as_ptr(),
                &startup.StartupInfo,
                &mut info,
            );
            check(made != 0, "start the page process");
            DeleteProcThreadAttributeList(list);
            for h in [page_read, page_write, own, filtered] {
                CloseHandle(h);
            }
            let p = Process {
                handle: info.hProcess as usize,
                job: job as usize,
                to_page: to_page as usize,
                from_page: from_page as usize,
            };
            verify(info.hProcess, self.sid as PSID);
            ResumeThread(info.hThread);
            CloseHandle(info.hThread);
            p
        }
    }

    pub fn clean(&self) {
        unsafe { DeleteAppContainerProfile(wide(NAME).as_ptr()) };
        for _ in 0..40 {
            if fs::remove_dir_all(&self.stage).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

/// The restrictions are read back from the suspended process before it runs.
unsafe fn verify(process: HANDLE, sid: PSID) {
    unsafe {
        let mut token = ptr::null_mut();
        check(
            OpenProcessToken(process, TOKEN_QUERY, &mut token) != 0,
            "page token",
        );
        let read = |class| {
            let mut n = 0;
            GetTokenInformation(token, class, ptr::null_mut(), 0, &mut n);
            let mut v = vec![0u64; (n as usize).div_ceil(8)];
            check(
                GetTokenInformation(token, class, v.as_mut_ptr().cast(), n, &mut n) != 0,
                "token value",
            );
            v
        };
        assert!(
            read(TokenIsAppContainer)[0] as u32 == 1,
            "not in an AppContainer"
        );
        let package = read(TokenAppContainerSid);
        let package =
            (*package.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>()).TokenAppContainer;
        assert!(EqualSid(package, sid) != 0, "wrong container");
        let groups = read(TokenCapabilities);
        assert!(
            (*groups.as_ptr().cast::<TOKEN_GROUPS>()).GroupCount == 0,
            "has capabilities"
        );
        assert!(read(TokenElevation)[0] as u32 == 0, "elevated");
        let label = read(TokenIntegrityLevel);
        let label = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let level = *GetSidSubAuthority(label, *GetSidSubAuthorityCount(label) as u32 - 1);
        assert!(
            level <= SECURITY_MANDATORY_LOW_RID as u32,
            "integrity above low"
        );
        CloseHandle(token);
        for (policy, name) in [
            (ProcessSystemCallDisablePolicy, "Win32k"),
            (ProcessChildProcessPolicy, "child processes"),
        ] {
            let mut flags = 0u32;
            let ok = GetProcessMitigationPolicy(process, policy, (&raw mut flags).cast(), 4);
            check(ok != 0, "policy");
            assert!(flags & 1 == 1, "{name} not disabled");
        }
    }
}
