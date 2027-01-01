//! Windows: starting a page process under the lockdown, shared memory and the
//! pipes between the two sides.
//!
//! This module and the ones in it are the only ones of this package and the page
//! program with `unsafe`. Every block calls Windows functions with values this module made itself or
//! checked, and says why that is sound.
//!
//! The lockdown follows `experiments/servo/isolation/` and the prototype on the
//! branch `prototype/cpu-page-locked-process`: an AppContainer of the page
//! process's own ([`container`]), deleted before the process runs, without
//! capabilities and, for LPAC, without the "all application packages" group;
//! low integrity, a filtered token without administrator rights or
//! privileges, Windows' own restrictions ([`RESTRICTIONS`]), no child processes,
//! and a job that ends the page process with its last handle. All of that is read
//! back from the suspended process before it runs; whether it holds is then
//! confirmed by its effect (see [`crate::session::ACCESS_DENIED`]).
#![allow(unsafe_code)]

#[cfg(feature = "misbehave")]
pub mod attack;
mod container;
mod cores;
mod memory;
mod program;
mod retrieval;
#[cfg(feature = "misbehave")]
pub mod tunnel;

use container::Container;
#[cfg(feature = "misbehave")]
pub use memory::{Cost, own_memory};
pub use memory::{Ending, INTERVAL, MissingReading, SETTLE};
use memory::{MemoryCheck, Process};
use program::Permission;
pub use program::Program;
pub use retrieval::{Retrieve, retrieve_for_certificates};

use std::{
    ffi::c_void,
    fmt, fs,
    mem::{size_of, zeroed},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    ptr,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, DuplicateHandle, ERROR_SUCCESS, GetLastError, HANDLE, HANDLE_FLAG_INHERIT,
        INVALID_HANDLE_VALUE, LocalFree, SetHandleInformation, WAIT_OBJECT_0,
    },
    Security::{
        AccessCheck,
        Authorization::{
            ACCESS_MODE, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            ConvertStringSidToSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW,
            NO_MULTIPLE_TRUSTEE, REVOKE_ACCESS, SDDL_REVISION_1, SE_FILE_OBJECT, SetEntriesInAclW,
            SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
        },
        CREATE_RESTRICTED_TOKEN_FLAGS, CreateRestrictedToken, CreateWellKnownSid,
        DACL_SECURITY_INFORMATION, DISABLE_MAX_PRIVILEGE, DuplicateTokenEx, EqualSid, FreeSid,
        GENERIC_MAPPING, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation,
        LUA_TOKEN, LUID_AND_ATTRIBUTES, NO_INHERITANCE, PRIVILEGE_SET, PSID, SECURITY_ATTRIBUTES,
        SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES, SecurityIdentification, TOKEN_ACCESS_MASK,
        TOKEN_APPCONTAINER_INFORMATION, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_GROUPS,
        TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_PRIVILEGES, TOKEN_QUERY,
        TokenAppContainerSid, TokenCapabilities, TokenElevation, TokenImpersonation,
        TokenIntegrityLevel, TokenIsAppContainer, TokenPrivileges, WinBuiltinAdministratorsSid,
    },
    Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ},
    System::{
        JobObjects::{
            CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_JOB_MEMORY,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
        },
        Memory::{
            CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS,
            MapViewOfFile, PAGE_READWRITE, SEC_COMMIT, UnmapViewOfFile,
        },
        Pipes::CreatePipe,
        SystemServices::{SE_GROUP_ENABLED, SECURITY_MANDATORY_LOW_RID},
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW,
            DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
            GetExitCodeProcess, GetProcessMitigationPolicy, InitializeProcThreadAttributeList,
            OpenProcessToken, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
            PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
            PROCESS_INFORMATION, PROCESS_MITIGATION_POLICY, ProcessChildProcessPolicy,
            ProcessDynamicCodePolicy, ProcessExtensionPointDisablePolicy, ProcessImageLoadPolicy,
            ProcessSystemCallDisablePolicy, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW,
            TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
        },
    },
};

/// `PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY`, not in windows-sys.
const ALL_APPLICATION_PACKAGES_POLICY: u32 = 0x2000F;
/// `PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY`, not in windows-sys.
const CHILD_PROCESS_POLICY: u32 = 0x2000E;
/// `PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT`: LPAC.
const LEAVE_OUT_ALL_APPLICATION_PACKAGES: u32 = 1;
/// `PROCESS_CREATION_CHILD_PROCESS_RESTRICTED`.
const NO_CHILD_PROCESSES: u32 = 1;

// The bits that ask Windows for a restriction when a process is made, each
// `PROCESS_CREATION_MITIGATION_POLICY_<name>_ALWAYS_ON` in `WinBase.h`. Not in windows-sys.
/// `WIN32K_SYSTEM_CALL_DISABLE`.
const NO_WIN32K: u64 = 1 << 28;
/// `EXTENSION_POINT_DISABLE`.
const NO_EXTENSION_POINTS: u64 = 1 << 32;
/// `PROHIBIT_DYNAMIC_CODE`.
const NO_NEW_CODE: u64 = 1 << 36;
/// `IMAGE_LOAD_NO_REMOTE`.
const NO_REMOTE_LIBRARIES: u64 = 1 << 52;
/// `IMAGE_LOAD_NO_LOW_LABEL`.
const NO_LOW_LIBRARIES: u64 = 1 << 56;

/// One of Windows' own restrictions for a process, on from before it runs.
struct Restriction {
    /// The bit that asks for it.
    asked: u64,
    /// Where it is read back.
    policy: PROCESS_MITIGATION_POLICY,
    /// Which flags of `policy` are looked at, and what they have to be. From `winnt.h`.
    flags: u32,
    expected: u32,
    /// What is wrong without it.
    missing: &'static str,
}

/// What both programs get. That they start no others is asked for on its own
/// ([`NO_CHILD_PROCESSES`]).
const RESTRICTIONS: [Restriction; 5] = [
    Restriction {
        asked: NO_WIN32K,
        policy: ProcessSystemCallDisablePolicy,
        flags: 1,
        expected: 1,
        missing: "Win32k not disabled",
    },
    Restriction {
        asked: NO_EXTENSION_POINTS,
        policy: ProcessExtensionPointDisablePolicy,
        flags: 1,
        expected: 1,
        missing: "others may add code to it",
    },
    // The next two flags would let a thread, or another process, turn it off.
    Restriction {
        asked: NO_NEW_CODE,
        policy: ProcessDynamicCodePolicy,
        flags: 0b111,
        expected: 1,
        missing: "may make code",
    },
    Restriction {
        asked: NO_REMOTE_LIBRARIES,
        policy: ProcessImageLoadPolicy,
        flags: 0b01,
        expected: 0b01,
        missing: "may load libraries from other computers",
    },
    Restriction {
        asked: NO_LOW_LIBRARIES,
        policy: ProcessImageLoadPolicy,
        flags: 0b10,
        expected: 0b10,
        missing: "may load libraries others can write",
    },
];
/// `SE_CHANGE_NOTIFY_PRIVILEGE`, not in windows-sys as a number.
const CHANGE_NOTIFY_PRIVILEGE: u32 = 23;
/// The "all application packages" group, which LPAC leaves out.
const ALL_APPLICATION_PACKAGES: &str = "S-1-15-2-1";
/// The exit code of a process that could not get memory, because its job refused
/// it more. Only the process says so; it picks no more than which reason is given
/// for its end.
pub const OUT_OF_MEMORY: u32 = 0x5242_4D45;

/// How tightly a process is locked down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lockdown {
    /// A less privileged AppContainer, which also leaves out the "all
    /// application packages" group. Always used by the browser.
    Lpac,
    /// A standard AppContainer: the same, but files open to all application
    /// packages can be read. For CI machines only, where LPAC is not checked.
    AppContainer,
}

/// A step of the lockdown that could not be set up or confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockdownError {
    pub step: &'static str,
    /// The Windows error, or 0 for a check that failed.
    pub code: u32,
}

impl fmt::Display for LockdownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "A locked-down process could not be started ({}",
            self.step
        )?;
        if self.code != 0 {
            write!(f, ", Windows error {}", self.code)?;
        }
        f.write_str(")")
    }
}

impl std::error::Error for LockdownError {}

fn failed(step: &'static str) -> LockdownError {
    // SAFETY: reads the calling thread's last error; no arguments.
    let code = unsafe { GetLastError() };
    LockdownError { step, code }
}

fn check(ok: bool, step: &'static str) -> Result<(), LockdownError> {
    if ok { Ok(()) } else { Err(failed(step)) }
}

fn refuse(step: &'static str) -> LockdownError {
    LockdownError { step, code: 0 }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// A SID Windows allocated, freed with the function that matches how it was made.
struct Sid {
    sid: PSID,
    local: bool,
}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: `sid` came from the function named by `local` and is freed once.
        unsafe {
            if self.local {
                LocalFree(self.sid);
            } else {
                FreeSid(self.sid);
            }
        }
    }
}

/// Owns a folder with a copy of each program, and starts locked-down processes
/// from it, each in a container of its own. The browser keeps one for its whole
/// run.
pub struct Launcher {
    lockdown: Lockdown,
    stage: PathBuf,
    /// The file no process started here may be able to open.
    sentinel: PathBuf,
    /// Held while a process is started: its program's access list changes
    /// meanwhile.
    starting: Mutex<()>,
    /// A container may be left behind: a start failed, or one could not be
    /// deleted yet.
    left_behind: AtomicBool,
    /// Watches the memory of every process started here.
    memory_check: MemoryCheck,
    /// How the programs are asked to misbehave, for tests.
    #[cfg(feature = "misbehave")]
    misbehaviour: Option<&'static str>,
    /// The only program asked to, if it is not both.
    #[cfg(feature = "misbehave")]
    misbehaving_program: Option<Program>,
    /// What the network program is told of the test server.
    #[cfg(feature = "misbehave")]
    test_server: Option<TestServer>,
    /// What goes wrong with the next containers, for tests.
    #[cfg(feature = "misbehave")]
    hole: Mutex<Option<Hole>>,
    /// The last container made for a process, for tests.
    #[cfg(feature = "misbehave")]
    last: Mutex<Option<ContainerDetails>>,
    /// A limit for the memory check alone, below the job's, for tests.
    #[cfg(feature = "misbehave")]
    check_limit: Option<u64>,
}

/// Something that goes wrong with a process's container while it is started, made
/// on purpose to see the process not run. Test builds only.
#[cfg(feature = "misbehave")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hole {
    /// The container's name was used before.
    NameUsed,
    /// The process starts in another container than the one made for it.
    OtherContainer,
    /// The process does not get this one of its program's permissions, counted from 0.
    PermissionMissing(usize),
    /// The process gets a permission its program must not have: to reach the local
    /// network.
    PermissionAdded,
    /// The process is in no job.
    NoJob,
    /// Its job limits nothing.
    NoLimits,
    /// Files open to every container are open to it.
    NotLpac,
    /// It has the browser's own privileges.
    Privileges,
    /// It may start other programs.
    ChildProcesses,
    /// It may make windows.
    Windows,
    /// It may make code while it runs.
    NewCode,
    /// One of its threads may ask to be let off that.
    NewCodeInThreads,
    /// It may load libraries from other computers.
    RemoteLibraries,
    /// It may load libraries that programs with low rights can write.
    LowLibraries,
    /// Other programs may add code to it in the old ways.
    ExtensionPoints,
    /// Another program has the container's folder open for this long.
    FolderHeld(std::time::Duration),
    /// The container is not deleted, and nobody says so.
    NotDeleted,
    /// A registry entry is there again after the container was deleted.
    RegistryLeft,
    /// The browser stops for good before it deletes the container. It
    /// prints the container's folder and the programs': a test then ends it, as a
    /// crash would.
    BrowserStops,
}

/// What Windows knew of a process's container before it was deleted.
/// Test builds only.
#[cfg(feature = "misbehave")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerDetails {
    pub name: String,
    pub sid: String,
    pub folder: PathBuf,
}

/// A hole for each of [`RESTRICTIONS`], with what is then found missing. Test builds only.
#[cfg(feature = "misbehave")]
pub const RESTRICTION_HOLES: [(Hole, &str); 6] = [
    (Hole::Windows, "Win32k not disabled"),
    (Hole::ExtensionPoints, "others may add code to it"),
    (Hole::NewCode, "may make code"),
    (Hole::NewCodeInThreads, "may make code"),
    (
        Hole::RemoteLibraries,
        "may load libraries from other computers",
    ),
    (Hole::LowLibraries, "may load libraries others can write"),
];

impl Launcher {
    /// Prepares to start processes from these programs, each at its path, and deletes
    /// the containers that browsers which crashed left behind.
    pub fn new(
        lockdown: Lockdown,
        programs: &[(Program, &Path)],
    ) -> Result<Launcher, LockdownError> {
        let left_behind = !container::delete_abandoned();
        let memory_check = MemoryCheck::start()?;
        let stage = new_stage()?;
        let launcher = Launcher {
            lockdown,
            sentinel: stage.join("sentinel"),
            stage,
            starting: Mutex::new(()),
            left_behind: AtomicBool::new(left_behind),
            memory_check,
            #[cfg(feature = "misbehave")]
            misbehaviour: None,
            #[cfg(feature = "misbehave")]
            misbehaving_program: None,
            #[cfg(feature = "misbehave")]
            test_server: None,
            #[cfg(feature = "misbehave")]
            hole: Mutex::new(None),
            #[cfg(feature = "misbehave")]
            last: Mutex::new(None),
            #[cfg(feature = "misbehave")]
            check_limit: None,
        };
        for &(program, path) in programs {
            fs::copy(path, launcher.program(program))
                .map_err(|e| io_error("copy the program", e))?;
        }
        fs::write(
            &launcher.sentinel,
            b"No locked-down process may open this file.",
        )
        .map_err(|e| io_error("write the file no process may open", e))?;
        if lockdown == Lockdown::Lpac {
            // A standard AppContainer could read this file, so only LPAC refuses it.
            let mut sid = ptr::null_mut();
            let text = wide(ALL_APPLICATION_PACKAGES);
            // SAFETY: `text` is a NUL-terminated SID string; Windows writes a new
            // SID to `sid`, which `Sid` frees with LocalFree.
            let ok = unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut sid) } != 0;
            check(ok, "the all application packages group")?;
            let any_package = Sid { sid, local: true };
            change_access(&launcher.sentinel, any_package.sid, GRANT_ACCESS)?;
        }
        Ok(launcher)
    }

    pub fn lockdown(&self) -> Lockdown {
        self.lockdown
    }

    /// Whether the memory check sees all the memory Windows counts for a process,
    /// shared memory included. Real sites must not open on an error, whichever it
    /// is, because their hard limit could miss memory; ask again before each one.
    /// Test pages open anyway.
    pub fn memory_reading(&self) -> Result<(), MissingReading> {
        self.memory_check.reading()
    }

    /// The file every process must be refused. Only for tests that open
    /// a hole in the lockdown on purpose, to see it caught.
    pub fn sentinel(&self) -> &Path {
        &self.sentinel
    }

    fn program(&self, program: Program) -> PathBuf {
        self.stage.join(program.file_name())
    }

    /// The copy of a program that its processes run. Only for tests that
    /// remove it, so that none can be started.
    #[cfg(feature = "misbehave")]
    pub fn staged_program(&self, program: Program) -> PathBuf {
        self.program(program)
    }

    /// Asks every process started from now on to misbehave as `how` (see each
    /// program's `Misbehaviour`). A program built without its misbehaving mode
    /// refuses the command line and ends.
    #[cfg(feature = "misbehave")]
    pub fn misbehave(&mut self, how: &'static str) {
        self.misbehaviour = Some(how);
        self.misbehaving_program = None;
    }

    /// The same for the processes of one program only.
    #[cfg(feature = "misbehave")]
    pub fn misbehave_only(&mut self, program: Program, how: &'static str) {
        self.misbehaviour = Some(how);
        self.misbehaving_program = Some(program);
    }

    /// Tells the network processes started from now on to use this server in place of the
    /// internet. A network program built without its way there refuses the command line
    /// and ends.
    #[cfg(feature = "misbehave")]
    pub fn use_test_server(&mut self, server: TestServer) {
        self.test_server = Some(server);
    }

    /// Gives the memory check a limit of its own for the processes started from
    /// now on; their jobs keep [`Program::memory_limit`].
    #[cfg(feature = "misbehave")]
    pub fn check_memory_at(&mut self, limit: u64) {
        self.check_limit = Some(limit);
    }

    /// Lets the memory check end the next `times` page processes as if Windows
    /// reported low memory.
    #[cfg(feature = "misbehave")]
    pub fn simulate_low_memory(&self, times: u32) {
        self.memory_check.simulate_low_memory(times);
    }

    /// Lets the memory check read memory as Windows did before September 2023,
    /// without shared memory.
    #[cfg(feature = "misbehave")]
    pub fn simulate_older_windows(&self) {
        self.memory_check.simulate_older_windows();
    }

    /// What the memory check has cost so far, for a measurement.
    #[cfg(feature = "misbehave")]
    pub fn memory_check_cost(&self) -> Cost {
        self.memory_check.cost()
    }

    /// Makes `hole` in the containers of the processes started from now on.
    #[cfg(feature = "misbehave")]
    pub fn make_hole(&self, hole: Option<Hole>) {
        *self.hole.lock().unwrap_or_else(PoisonError::into_inner) = hole;
    }

    /// The container made for the last process, even if that never started.
    #[cfg(feature = "misbehave")]
    pub fn last_container_for_tests(&self) -> Option<ContainerDetails> {
        let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        last.clone()
    }

    #[cfg(feature = "misbehave")]
    fn remember(&self, container: &Container) {
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(container.details());
    }

    #[cfg(feature = "misbehave")]
    fn hole(&self) -> Option<Hole> {
        *self.hole.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a process of `program`, numbered `process`, in a new container of its
    /// own. It runs only once every restriction has been read back from it and its
    /// container is deleted.
    pub fn start(&self, program: Program, process: u32) -> Result<Started, LockdownError> {
        let _turn = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
        if self.left_behind.load(Ordering::Relaxed) {
            let left_behind = !container::delete_abandoned();
            self.left_behind.store(left_behind, Ordering::Relaxed);
        }
        let started = self.start_in_new_container(program, process);
        if started.is_err() {
            self.left_behind.store(true, Ordering::Relaxed);
        }
        started
    }

    /// The container for one process.
    fn new_container(&self, program: Program) -> Result<Container, LockdownError> {
        #[cfg(feature = "misbehave")]
        if self.hole() == Some(Hole::NameUsed) {
            let used = Container::new(program)?;
            self.remember(&used);
            return Container::named(program, &used.details().name);
        }
        Container::new(program)
    }

    /// What the process may do beyond what every container may.
    fn permissions(&self, program: Program) -> Vec<Permission> {
        #[allow(unused_mut)]
        let mut permissions = program.permissions().to_vec();
        #[cfg(feature = "misbehave")]
        match self.hole() {
            Some(Hole::PermissionMissing(index)) => {
                permissions.remove(index);
            }
            Some(Hole::PermissionAdded) => permissions.push(Permission {
                name: "privateNetworkClientServer",
                sid: "S-1-15-3-3",
            }),
            _ => {}
        }
        permissions
    }

    /// The bits that ask Windows for all [`RESTRICTIONS`].
    fn restrictions(&self) -> u64 {
        let all = RESTRICTIONS.iter().fold(0, |all, one| all | one.asked);
        #[cfg(feature = "misbehave")]
        let all = match self.hole() {
            Some(Hole::Windows) => all & !NO_WIN32K,
            Some(Hole::ExtensionPoints) => all & !NO_EXTENSION_POINTS,
            Some(Hole::NewCode) => all & !NO_NEW_CODE,
            // `PROHIBIT_DYNAMIC_CODE_ALWAYS_ON_ALLOW_OPT_OUT`
            Some(Hole::NewCodeInThreads) => all | 3 << 36,
            Some(Hole::RemoteLibraries) => all & !NO_REMOTE_LIBRARIES,
            Some(Hole::LowLibraries) => all & !NO_LOW_LIBRARIES,
            _ => all,
        };
        all
    }

    /// Deletes the container of a process that is still paused, and checks
    /// that it is gone.
    fn delete(&self, container: &mut Container) -> Result<(), LockdownError> {
        #[cfg(feature = "misbehave")]
        match self.hole() {
            Some(Hole::FolderHeld(time)) => hold_open(&container.details().folder, time),
            Some(Hole::NotDeleted) => return container.confirm_deleted(),
            Some(Hole::RegistryLeft) => {
                container.delete()?;
                container.put_mapping_back();
                let confirmed = container.confirm_deleted();
                container.remove_mapping();
                return confirmed;
            }
            Some(Hole::BrowserStops) => {
                println!("container {}", container.details().folder.display());
                println!("stage {}", self.stage.display());
                loop {
                    std::thread::park();
                }
            }
            _ => {}
        }
        container.delete()?;
        container.confirm_deleted()
    }

    fn start_in_new_container(
        &self,
        program: Program,
        process: u32,
    ) -> Result<Started, LockdownError> {
        // For its job and the memory check.
        let memory_limit = program.memory_limit();
        let mut container = self.new_container(program)?;
        #[cfg(feature = "misbehave")]
        self.remember(&container);
        let job = Job::new(memory_limit)?;
        #[cfg(feature = "misbehave")]
        if self.hole() == Some(Hole::NoLimits) {
            job.limit(0, 0)?;
        }
        let (its_read, to_process) = pipe()?;
        let (from_process, its_write) = pipe()?;
        // Only the process's own ends are inherited, and only by the handle list.
        for end in [&to_process, &from_process] {
            // SAFETY: `end` is an open pipe handle this function owns.
            let ok =
                unsafe { SetHandleInformation(end.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) } != 0;
            check(ok, "keep the browser's pipe ends")?;
        }
        let token = filtered_token(DISABLE_MAX_PRIVILEGE | LUA_TOKEN)?;
        #[cfg(feature = "misbehave")]
        let token = if self.hole() == Some(Hole::Privileges) {
            filtered_token(0)?
        } else {
            token
        };

        let started_in = container.sid();
        #[cfg(feature = "misbehave")]
        let other = (self.hole() == Some(Hole::OtherContainer))
            .then(|| Container::new(program))
            .transpose()?;
        #[cfg(feature = "misbehave")]
        let started_in = other.as_ref().map_or(started_in, Container::sid);
        let permissions = sids_of(&self.permissions(program))?;
        let mut granted: Vec<SID_AND_ATTRIBUTES> = permissions.iter().map(enabled).collect();
        let capabilities = SECURITY_CAPABILITIES {
            AppContainerSid: started_in,
            Capabilities: if granted.is_empty() {
                ptr::null_mut()
            } else {
                granted.as_mut_ptr()
            },
            CapabilityCount: granted.len() as u32,
            Reserved: 0,
        };
        let lpac = LEAVE_OUT_ALL_APPLICATION_PACKAGES;
        let no_children = NO_CHILD_PROCESSES;
        let restrictions = self.restrictions();
        let job_handle = job.0.as_raw_handle();
        let inherited = [its_read.as_raw_handle(), its_write.as_raw_handle()];
        let mut attributes: Vec<(u32, *const c_void, usize)> = vec![
            (
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                (&raw const capabilities).cast(),
                size_of::<SECURITY_CAPABILITIES>(),
            ),
            (
                CHILD_PROCESS_POLICY,
                (&raw const no_children).cast(),
                size_of::<u32>(),
            ),
            (
                PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
                (&raw const restrictions).cast(),
                size_of::<u64>(),
            ),
            (
                PROC_THREAD_ATTRIBUTE_JOB_LIST,
                (&raw const job_handle).cast(),
                size_of::<HANDLE>(),
            ),
            (
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                inherited.as_ptr().cast(),
                size_of_val(&inherited),
            ),
        ];
        if self.lockdown == Lockdown::Lpac {
            attributes.push((
                ALL_APPLICATION_PACKAGES_POLICY,
                (&raw const lpac).cast(),
                size_of::<u32>(),
            ));
        }
        #[cfg(feature = "misbehave")]
        {
            let left_out = match self.hole() {
                Some(Hole::NoJob) => Some(PROC_THREAD_ATTRIBUTE_JOB_LIST),
                Some(Hole::NotLpac) => Some(ALL_APPLICATION_PACKAGES_POLICY),
                Some(Hole::ChildProcesses) => Some(CHILD_PROCESS_POLICY),
                _ => None,
            };
            attributes.retain(|(attribute, ..)| Some(*attribute) != left_out);
        }
        let mut list = AttributeList::new(&attributes)?;

        let file = self.program(program);
        let mut command = wide(&format!(
            "\"{}\" {} {} {process} \"{}\"",
            file.display(),
            its_read.as_raw_handle() as usize,
            its_write.as_raw_handle() as usize,
            self.sentinel.display(),
        ));
        #[cfg(feature = "misbehave")]
        if let Some(how) = self.misbehaviour
            && self.misbehaving_program.is_none_or(|only| only == program)
        {
            command.pop();
            command.extend(wide(&format!(" {MISBEHAVE}{how}")));
        }
        #[cfg(feature = "misbehave")]
        if let (Program::Network, Some(server)) = (program, &self.test_server) {
            command.pop();
            command.extend(wide(&format!(" {TEST_SERVER}{}", server.written())));
        }
        // Windows finds the container's profile through LOCALAPPDATA. Nothing else of
        // the browser's own reaches the process, such as a proxy or a list of trusted
        // certificates to use in place of the system's.
        let variable = |name| std::env::var(name).map_err(|_| refuse("the environment"));
        let (local, system_root) = (variable("LOCALAPPDATA")?, variable("SystemRoot")?);
        let environment = wide(&format!("LOCALAPPDATA={local}\0SystemRoot={system_root}\0"));

        // SAFETY: STARTUPINFOEXW is plain data; zero is its empty value.
        let mut startup: STARTUPINFOEXW = unsafe { zeroed() };
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        // No standard handles: they stay null.
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.lpAttributeList = list.pointer();
        // SAFETY: plain data, filled by CreateProcessAsUserW.
        let mut info: PROCESS_INFORMATION = unsafe { zeroed() };
        let file_name = wide_path(&file);
        // The process may not even look into the copy's folder.
        let folder = wide_path(Path::new(&system_root));
        // Only the new container may run the copy, and only until it is started.
        // A copy that is missing or cannot be changed is one that cannot start.
        change_access(&file, container.sid(), GRANT_ACCESS).map_err(|error| LockdownError {
            step: "start the process",
            ..error
        })?;
        // SAFETY: every pointer is to a live, NUL-terminated or correctly sized
        // value above (the attribute list's values outlive the call); the
        // command line is writable as the function requires.
        let made = unsafe {
            CreateProcessAsUserW(
                token.as_raw_handle(),
                file_name.as_ptr(),
                command.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                EXTENDED_STARTUPINFO_PRESENT
                    | CREATE_SUSPENDED
                    | CREATE_NO_WINDOW
                    | CREATE_UNICODE_ENVIRONMENT,
                environment.as_ptr().cast(),
                folder.as_ptr(),
                &startup.StartupInfo,
                &mut info,
            )
        };
        // Read before the next call can change the error.
        let made = check(made != 0, "start the process");
        let revoked = change_access(&file, container.sid(), REVOKE_ACCESS);
        made?;
        // SAFETY: both handles were just returned open by CreateProcessAsUserW
        // and are owned from here on.
        let (process_handle, thread) = unsafe {
            (
                OwnedHandle::from_raw_handle(info.hProcess),
                OwnedHandle::from_raw_handle(info.hThread),
            )
        };
        drop(list);
        #[cfg(not(feature = "misbehave"))]
        let check_limit = memory_limit;
        #[cfg(feature = "misbehave")]
        let check_limit = self.check_limit.unwrap_or(memory_limit);
        let child = Child {
            process: Arc::new(Process::new(
                process_handle,
                job,
                check_limit,
                program.makes_room(),
            )),
            #[cfg(feature = "misbehave")]
            container: container.details(),
        };
        // Until it is resumed it has run nothing; a failure from here on ends it
        // with `child`, once it is known to be in the job that ends it.
        child
            .process
            .job
            .verify(&child.process.handle, memory_limit)?;
        revoked?;
        verify(
            &child.process.handle,
            container.sid(),
            program.permissions(),
        )?;
        verify_token(&child.process.handle, self.lockdown)?;
        self.delete(&mut container)?;
        self.memory_check.watch(&child.process)?;
        if program == Program::Page {
            cores::prefer_whole_cores(&child.process.handle);
        }
        // SAFETY: `thread` is the suspended main thread, owned above.
        if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
            return Err(failed("resume the process"));
        }
        Ok(Started {
            child,
            to_process: fs::File::from(to_process),
            from_process: fs::File::from(from_process),
        })
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        // The copy cannot be removed while a page process still runs it.
        for _ in 0..40 {
            if fs::remove_dir_all(&self.stage).is_ok() || !self.stage.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

fn io_error(step: &'static str, error: std::io::Error) -> LockdownError {
    LockdownError {
        step,
        code: error.raw_os_error().unwrap_or(0) as u32,
    }
}

/// Opens `folder` as another program might, so that it cannot be deleted, and
/// closes it after `time`. Test builds only.
#[cfg(feature = "misbehave")]
fn hold_open(folder: &Path, time: std::time::Duration) {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(folder)
        .expect("the container's folder exists until it is deleted");
    std::thread::spawn(move || {
        std::thread::sleep(time);
        drop(held);
    });
}

/// A new folder of this browser's own for the copies of its programs. Its name is
/// random: one with the process's number can be there already, left by a browser
/// that crashed, because Windows uses the numbers again.
fn new_stage() -> Result<PathBuf, LockdownError> {
    let name = format!("rust-browser-page-{}", container::random_digits()?);
    let stage = std::env::temp_dir().join(name);
    // Fails if it exists.
    fs::create_dir(&stage).map_err(|e| io_error("make the programs' folder", e))?;
    Ok(stage)
}

/// The SIDs of `permissions`, as Windows takes them.
fn sids_of(permissions: &[Permission]) -> Result<Vec<Sid>, LockdownError> {
    let sids = permissions.iter().map(|permission| {
        let text = wide(permission.sid);
        let mut sid = ptr::null_mut();
        // SAFETY: `text` is a NUL-terminated SID string; Windows writes a new
        // SID to `sid`, which `Sid` frees with LocalFree.
        let ok = unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut sid) } != 0;
        check(ok, "name the process's permissions")?;
        Ok(Sid { sid, local: true })
    });
    sids.collect()
}

fn enabled(permission: &Sid) -> SID_AND_ATTRIBUTES {
    SID_AND_ATTRIBUTES {
        Sid: permission.sid,
        Attributes: SE_GROUP_ENABLED as u32,
    }
}

/// Lets `sid` read and run `path`, which this browser made (`GRANT_ACCESS`), or
/// takes that away again (`REVOKE_ACCESS`). Not inherited.
fn change_access(path: &Path, sid: PSID, mode: ACCESS_MODE) -> Result<(), LockdownError> {
    let name = wide_path(path);
    let mut old = ptr::null_mut();
    let mut descriptor = ptr::null_mut();
    // SAFETY: `name` is a NUL-terminated path; Windows writes a descriptor that
    // is freed below and an access list pointing into it.
    let read = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut old,
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if read != ERROR_SUCCESS {
        return Err(LockdownError {
            step: "read a file's access list",
            code: read,
        });
    }
    let access = EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
        grfAccessMode: mode,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
            ptstrName: sid.cast(),
        },
    };
    let mut new = ptr::null_mut();
    // SAFETY: one entry naming a live SID, merged into the list read above;
    // Windows allocates `new`, freed below.
    let merged = unsafe { SetEntriesInAclW(1, &access, old, &mut new) };
    let result = if merged != ERROR_SUCCESS {
        Err(LockdownError {
            step: "change who may use a file",
            code: merged,
        })
    } else {
        // SAFETY: `name` is NUL-terminated and `new` is the access list just made.
        let written = unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                new,
                ptr::null(),
            )
        };
        if written == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(LockdownError {
                step: "write a file's access list",
                code: written,
            })
        }
    };
    // SAFETY: both were allocated by Windows above (or are null) and are freed once.
    unsafe {
        LocalFree(new.cast());
        LocalFree(descriptor);
    }
    result
}

/// An anonymous pipe: the end to read and the end to write.
fn pipe() -> Result<(OwnedHandle, OwnedHandle), LockdownError> {
    let inherit = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    // As much as many messages of the largest size, so that neither side waits for the other
    // after each of them while a page's files are handed over.
    const ROOM: u32 = 1 << 20;
    let (mut read, mut write) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: Windows writes two new handles, owned from here on.
    let ok = unsafe { CreatePipe(&mut read, &mut write, &inherit, ROOM) } != 0;
    check(ok, "make a pipe")?;
    // SAFETY: both handles were just made and are not owned elsewhere.
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    })
}

/// The browser's token without administrator rights or privileges.
fn filtered_token(flags: CREATE_RESTRICTED_TOKEN_FLAGS) -> Result<OwnedHandle, LockdownError> {
    let mut own = ptr::null_mut();
    let access: TOKEN_ACCESS_MASK = TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY;
    // SAFETY: the current process's pseudo-handle; Windows writes a new handle.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut own) } != 0;
    check(ok, "the browser's token")?;
    // SAFETY: just opened, owned from here on.
    let own = unsafe { OwnedHandle::from_raw_handle(own) };
    // A SID has at most 68 bytes.
    let mut administrators = [0u32; 17];
    let mut length = size_of_val(&administrators) as u32;
    // SAFETY: the buffer holds `length` bytes, aligned for a SID.
    let ok = unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            ptr::null_mut(),
            administrators.as_mut_ptr().cast(),
            &mut length,
        )
    } != 0;
    check(ok, "the administrators group")?;
    let deny = SID_AND_ATTRIBUTES {
        Sid: administrators.as_mut_ptr().cast(),
        Attributes: 0,
    };
    let mut filtered = ptr::null_mut();
    // SAFETY: `own` is an open token; one deny-only SID that lives through the call.
    let ok = unsafe {
        CreateRestrictedToken(
            own.as_raw_handle(),
            flags,
            1,
            &deny,
            0,
            ptr::null(),
            0,
            ptr::null(),
            &mut filtered,
        )
    } != 0;
    check(ok, "the filtered token")?;
    // SAFETY: just made, owned from here on.
    Ok(unsafe { OwnedHandle::from_raw_handle(filtered) })
}

/// A job that holds one process and ends it with its last handle.
struct Job(OwnedHandle);

impl Job {
    /// `memory_limit` is the most memory of its own the process gets.
    fn new(memory_limit: u64) -> Result<Job, LockdownError> {
        // SAFETY: an unnamed job with default security.
        let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        check(!job.is_null(), "make the process's job")?;
        // SAFETY: just made, owned from here on.
        let job = Job(unsafe { OwnedHandle::from_raw_handle(job) });
        job.limit(Job::LIMITS, memory_limit)?;
        Ok(job)
    }

    const LIMITS: JOB_OBJECT_LIMIT = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
        | JOB_OBJECT_LIMIT_JOB_MEMORY;

    fn limit(&self, which: JOB_OBJECT_LIMIT, memory_limit: u64) -> Result<(), LockdownError> {
        // SAFETY: plain data; zero means no limit.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = which;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        // The job counts only the process's own memory; the memory check also
        // reads the shared memory.
        limits.JobMemoryLimit = memory_limit as usize;
        // SAFETY: the job is open and `limits` is the structure the class names.
        let ok = unsafe {
            SetInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } != 0;
        check(ok, "limit the process's job")
    }

    /// Reads back that `process` is in it, alone and with this limit.
    fn verify(&self, process: &OwnedHandle, memory_limit: u64) -> Result<(), LockdownError> {
        let mut is_in = 0;
        // SAFETY: both handles are open, and `is_in` can be written to.
        let ok =
            unsafe { IsProcessInJob(process.as_raw_handle(), self.0.as_raw_handle(), &mut is_in) }
                != 0;
        let is_in = check(ok, "read the process's job").and_then(|()| match is_in {
            0 => Err(refuse("not in its job")),
            _ => Ok(()),
        });
        if is_in.is_err() {
            // Ending the job, as is done otherwise, would leave it there.
            // SAFETY: the process is open, and this program started it.
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        }
        is_in?;
        // SAFETY: plain data, filled by the call below.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        // SAFETY: the job is open and `limits` is the structure the class names.
        let ok = unsafe {
            QueryInformationJobObject(
                self.0.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw mut limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ptr::null_mut(),
            )
        } != 0;
        check(ok, "read the job's limits")?;
        let basic = limits.BasicLimitInformation;
        let as_set = basic.LimitFlags == Job::LIMITS
            && basic.ActiveProcessLimit == 1
            && limits.JobMemoryLimit as u64 == memory_limit;
        if !as_set {
            return Err(refuse("its job limits something else"));
        }
        Ok(())
    }
}

/// A process-and-thread attribute list, holding pointers to values that must
/// outlive it.
struct AttributeList {
    storage: Vec<usize>,
}

impl AttributeList {
    fn new(attributes: &[(u32, *const c_void, usize)]) -> Result<AttributeList, LockdownError> {
        let count = attributes.len() as u32;
        let mut size = 0;
        // SAFETY: asks only for the size; fails by design with a null list.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &mut size) };
        let mut list = AttributeList {
            storage: vec![0; size.div_ceil(size_of::<usize>())],
        };
        // SAFETY: `storage` holds at least `size` bytes, aligned for pointers.
        let ok =
            unsafe { InitializeProcThreadAttributeList(list.pointer(), count, 0, &mut size) } != 0;
        check(ok, "the process attributes")?;
        for &(key, value, length) in attributes {
            // SAFETY: the list was initialised for `count` entries; `value`
            // points to `length` bytes the caller keeps alive past process creation.
            let ok = unsafe {
                UpdateProcThreadAttribute(
                    list.pointer(),
                    0,
                    key as usize,
                    value,
                    length,
                    ptr::null_mut(),
                    ptr::null(),
                )
            } != 0;
            check(ok, "a process attribute")?;
        }
        Ok(list)
    }

    fn pointer(&mut self) -> *mut c_void {
        self.storage.as_mut_ptr().cast()
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: initialised in `new` (a failed initialisation leaves it empty,
        // which deleting ignores) and deleted once.
        unsafe { DeleteProcThreadAttributeList(self.pointer()) };
    }
}

/// Reads one piece of information from a token into a buffer of its size.
fn token_value(
    token: &OwnedHandle,
    class: TOKEN_INFORMATION_CLASS,
) -> Result<Vec<u64>, LockdownError> {
    let mut length = 0;
    // SAFETY: asks only for the length.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            ptr::null_mut(),
            0,
            &mut length,
        )
    };
    let mut value = vec![0u64; (length as usize).div_ceil(8).max(1)];
    // SAFETY: the buffer holds `length` bytes, aligned for the structures read.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            value.as_mut_ptr().cast(),
            length,
            &mut length,
        )
    } != 0;
    check(ok, "read the process's token")?;
    Ok(value)
}

fn token_of(
    process: &OwnedHandle,
    access: TOKEN_ACCESS_MASK,
) -> Result<OwnedHandle, LockdownError> {
    let mut token = ptr::null_mut();
    // SAFETY: `process` is open; Windows writes a new handle.
    let ok = unsafe { OpenProcessToken(process.as_raw_handle(), access, &mut token) } != 0;
    check(ok, "open the process's token")?;
    // SAFETY: just opened, owned from here on.
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

/// Whether this token may read something that is open to everybody and to all application
/// packages, which an LPAC may not. Asked like this because Windows answers no question
/// about the LPAC itself for such a token (`ERROR_INVALID_PARAMETER`, measured).
fn opens_what_every_container_may(token: &OwnedHandle) -> Result<bool, LockdownError> {
    const READ: u32 = 1;
    let step = "ask what the process may open";
    let mut asking = ptr::null_mut();
    // SAFETY: `token` is open; Windows writes a new handle.
    let ok = unsafe {
        DuplicateTokenEx(
            token.as_raw_handle(),
            TOKEN_QUERY,
            ptr::null(),
            SecurityIdentification,
            TokenImpersonation,
            &mut asking,
        )
    } != 0;
    check(ok, step)?;
    // SAFETY: just made, owned from here on.
    let asking = unsafe { OwnedHandle::from_raw_handle(asking) };
    let open_to_all = wide("O:SYG:SYD:(A;;0x1;;;WD)(A;;0x1;;;AC)");
    let mut descriptor = ptr::null_mut();
    // SAFETY: a NUL-terminated text; Windows writes a pointer to memory of its own.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            open_to_all.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    } != 0;
    check(ok, step)?;
    let mapping = GENERIC_MAPPING {
        GenericRead: READ,
        ..Default::default()
    };
    // SAFETY: plain data, written by the call below. It has room for one privilege, and
    // none is asked for.
    let mut used: PRIVILEGE_SET = unsafe { zeroed() };
    let mut length = size_of::<PRIVILEGE_SET>() as u32;
    let (mut granted, mut may) = (0, 0);
    // SAFETY: the descriptor was just made, the token is open, and the rest is live and of
    // the size that is said. The descriptor is freed once, and not used after it.
    let ok = unsafe {
        let ok = AccessCheck(
            descriptor,
            asking.as_raw_handle(),
            READ,
            &mapping,
            &mut used,
            &mut length,
            &mut granted,
            &mut may,
        ) != 0;
        let checked = check(ok, step);
        LocalFree(descriptor);
        checked
    };
    ok.map(|()| may != 0)
}

/// Reads back from the suspended process that it has no privilege but the one every
/// program has, to pass through folders, and that it is an LPAC if it should be.
fn verify_token(process: &OwnedHandle, lockdown: Lockdown) -> Result<(), LockdownError> {
    let token = token_of(process, TOKEN_QUERY | TOKEN_DUPLICATE)?;
    let value = token_value(&token, TokenPrivileges)?;
    let privileges = value.as_ptr().cast::<TOKEN_PRIVILEGES>();
    // SAFETY: the buffer holds a TOKEN_PRIVILEGES: a count and that many entries. It
    // lives as long as `value`.
    let privileges = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*privileges).Privileges).cast::<LUID_AND_ATTRIBUTES>(),
            (*privileges).PrivilegeCount as usize,
        )
    };
    let is_common = |held: &LUID_AND_ATTRIBUTES| {
        (held.Luid.HighPart, held.Luid.LowPart) == (0, CHANGE_NOTIFY_PRIVILEGE)
    };
    if !privileges.iter().all(is_common) {
        return Err(refuse("has privileges"));
    }
    if lockdown == Lockdown::Lpac && opens_what_every_container_may(&token)? {
        return Err(refuse("not an LPAC"));
    }
    Ok(())
}

/// Reads back from the suspended process which container it is in and what it may do.
fn verify(
    process: &OwnedHandle,
    container: PSID,
    permissions: &[Permission],
) -> Result<(), LockdownError> {
    let token = token_of(process, TOKEN_QUERY)?;

    if token_value(&token, TokenIsAppContainer)?[0] as u32 != 1 {
        return Err(refuse("not in an AppContainer"));
    }
    let package = token_value(&token, TokenAppContainerSid)?;
    // SAFETY: the buffer holds a TOKEN_APPCONTAINER_INFORMATION whose SID points
    // into the same buffer, which lives through the comparison.
    let same = unsafe {
        let package =
            (*package.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>()).TokenAppContainer;
        EqualSid(package, container) != 0
    };
    if !same {
        return Err(refuse("in another AppContainer"));
    }
    verify_permissions(&token, permissions)?;
    if token_value(&token, TokenElevation)?[0] as u32 != 0 {
        return Err(refuse("elevated"));
    }
    let label = token_value(&token, TokenIntegrityLevel)?;
    // SAFETY: the buffer holds a TOKEN_MANDATORY_LABEL whose SID points into it;
    // a label SID has at least one sub-authority, and the last is read.
    let level = unsafe {
        let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return Err(refuse("integrity level"));
        }
        *GetSidSubAuthority(sid, u32::from(count) - 1)
    };
    if level > SECURITY_MANDATORY_LOW_RID as u32 {
        return Err(refuse("integrity above low"));
    }
    for restriction in &RESTRICTIONS {
        let flags = mitigation(process, restriction.policy)?;
        if flags & restriction.flags != restriction.expected {
            return Err(refuse(restriction.missing));
        }
    }
    if mitigation(process, ProcessChildProcessPolicy)? & 1 != 1 {
        return Err(refuse("child processes allowed"));
    }
    Ok(())
}

/// Checks that the token has exactly these permissions: each of them, switched on,
/// and no other. Two of the network process's can be missing without anybody noticing,
/// because Windows then only stops asking whether certificates were withdrawn.
fn verify_permissions(
    token: &OwnedHandle,
    permissions: &[Permission],
) -> Result<(), LockdownError> {
    let expected = sids_of(permissions)?;
    let value = token_value(token, TokenCapabilities)?;
    let groups = value.as_ptr().cast::<TOKEN_GROUPS>();
    // SAFETY: the buffer holds a TOKEN_GROUPS: a count and that many entries, whose
    // SIDs point into the same buffer. It lives as long as `value`.
    let granted = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*groups).Groups).cast::<SID_AND_ATTRIBUTES>(),
            (*groups).GroupCount as usize,
        )
    };
    let has = |permission: &Sid| {
        granted.iter().any(|group| {
            // SAFETY: both are valid SIDs, one owned here and one in the buffer.
            let same = unsafe { EqualSid(group.Sid, permission.sid) } != 0;
            same && group.Attributes & SE_GROUP_ENABLED as u32 != 0
        })
    };
    if !expected.iter().all(has) {
        return Err(refuse("a permission is missing"));
    }
    // Every one of them is there, so with as many there is no other.
    if granted.len() != expected.len() {
        return Err(refuse("has a permission too many"));
    }
    Ok(())
}

fn mitigation(
    process: &OwnedHandle,
    policy: PROCESS_MITIGATION_POLICY,
) -> Result<u32, LockdownError> {
    let mut flags = 0u32;
    // SAFETY: each policy asked for is one 32-bit set of flags.
    let ok = unsafe {
        GetProcessMitigationPolicy(process.as_raw_handle(), policy, (&raw mut flags).cast(), 4)
    } != 0;
    check(ok, "read the process's policies")?;
    Ok(flags)
}

/// A process that was started, with the browser's ends of its pipes.
pub struct Started {
    pub child: Child,
    pub to_process: fs::File,
    pub from_process: fs::File,
}

/// A running locked-down process. Dropping it ends the process.
pub struct Child {
    /// The memory check holds it too, until the process has ended.
    process: Arc<Process>,
    #[cfg(feature = "misbehave")]
    container: ContainerDetails,
}

impl Child {
    /// Ends the page process now.
    pub fn kill(&self) {
        self.process.kill();
    }

    /// Why the memory check ended the page process, if it did.
    pub fn ended_by_check(&self) -> Option<Ending> {
        self.process.ended_by_check()
    }

    /// Whether the person sees the page: when memory runs low, the memory check
    /// ends hidden pages first. A page process starts out hidden.
    pub fn set_shown(&self, shown: bool) {
        self.process.set_shown(shown);
    }

    /// The exit code, if the page process ended within `wait_ms`.
    pub fn exit_code(&self, wait_ms: u32) -> Option<u32> {
        // SAFETY: the process handle is open for as long as `self`.
        unsafe {
            if WaitForSingleObject(self.process.handle.as_raw_handle(), wait_ms) != WAIT_OBJECT_0 {
                return None;
            }
            let mut code = 0;
            (GetExitCodeProcess(self.process.handle.as_raw_handle(), &mut code) != 0)
                .then_some(code)
        }
    }

    /// The most memory it has used so far, its own and shared, in bytes. `None` once it has
    /// ended.
    pub fn most_memory(&self) -> Option<u64> {
        self.process.most_memory()
    }

    /// How many processor cycles its threads have used so far. It is at rest for as long as
    /// that stays the same. `None` if Windows does not say.
    pub fn cycles(&self) -> Option<u64> {
        use windows_sys::Win32::System::WindowsProgramming::QueryProcessCycleTime;
        let mut cycles = 0;
        // SAFETY: the process handle is open for as long as `self`, and Windows writes the
        // number that it is given.
        let is_known =
            unsafe { QueryProcessCycleTime(self.process.handle.as_raw_handle(), &mut cycles) };
        (is_known != 0).then_some(cycles)
    }

    /// The memory the page process uses, its own and shared, for tests.
    #[cfg(feature = "misbehave")]
    pub fn memory_for_tests(&self) -> Option<u64> {
        self.process.memory_for_tests()
    }

    /// Whether the memory check still holds the page process, for tests.
    #[cfg(feature = "misbehave")]
    pub fn is_watched_for_tests(&self) -> bool {
        Arc::strong_count(&self.process) > 1
    }

    /// The page process's container, for tests.
    #[cfg(feature = "misbehave")]
    pub fn container_for_tests(&self) -> &ContainerDetails {
        &self.container
    }

    /// The page process's number in Windows, for tests.
    #[cfg(feature = "misbehave")]
    pub fn id_for_tests(&self) -> u32 {
        use windows_sys::Win32::System::Threading::GetProcessId;
        // SAFETY: the process handle is open for as long as `self`.
        unsafe { GetProcessId(self.process.handle.as_raw_handle()) }
    }

    /// Suspends (`true`) or resumes every thread of the page process, so a
    /// test can make it stop answering without a misbehaving page program.
    #[cfg(feature = "misbehave")]
    pub fn suspend_for_tests(&self, suspend: bool) -> std::io::Result<()> {
        use windows_sys::Win32::System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
            Threading::{OpenThread, SuspendThread, THREAD_SUSPEND_RESUME},
        };
        let id = self.id_for_tests();
        // SAFETY: a snapshot of every thread, owned below.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: just made, owned from here on.
        let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
        let mut entry = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        // SAFETY: the snapshot is open and `entry` has its size set.
        let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) } != 0;
        while more {
            if entry.th32OwnerProcessID == id {
                // SAFETY: opens one of the page process's threads; the handle
                // is closed by `OwnedHandle` after it is suspended or resumed.
                unsafe {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    if !thread.is_null() {
                        let thread = OwnedHandle::from_raw_handle(thread);
                        if suspend {
                            SuspendThread(thread.as_raw_handle());
                        } else {
                            ResumeThread(thread.as_raw_handle());
                        }
                    }
                }
            }
            // SAFETY: as for `Thread32First`.
            more = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) } != 0;
        }
        Ok(())
    }

    /// Gives the page process its own handle to `memory`, which it may write
    /// only if `writable`. Returns the handle's number in the page process.
    pub fn give(&self, memory: &SharedMemory, writable: bool) -> std::io::Result<u64> {
        let access = if writable {
            FILE_MAP_READ | FILE_MAP_WRITE
        } else {
            FILE_MAP_READ
        };
        let mut theirs = ptr::null_mut();
        // SAFETY: both handles are open; the new one belongs to the page process
        // and is never used here.
        let ok = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                memory.section.as_raw_handle(),
                self.process.handle.as_raw_handle(),
                &mut theirs,
                access,
                0,
                0,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(theirs as usize as u64)
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Memory the browser makes and shares with one page process. Nobody can open
/// it by name; only a handle given to them reaches it.
pub struct SharedMemory {
    section: OwnedHandle,
    view: *mut u8,
    length: usize,
}

impl SharedMemory {
    pub fn new(length: usize) -> std::io::Result<SharedMemory> {
        if length == 0 {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        // SAFETY: unnamed, backed by the page file, default security, not inherited.
        let section = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                ptr::null(),
                PAGE_READWRITE | SEC_COMMIT,
                (length as u64 >> 32) as u32,
                length as u32,
                ptr::null(),
            )
        };
        if section.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: just made, owned from here on.
        let section = unsafe { OwnedHandle::from_raw_handle(section) };
        // SAFETY: maps the whole section just made.
        let view = unsafe {
            MapViewOfFile(
                section.as_raw_handle(),
                FILE_MAP_READ | FILE_MAP_WRITE,
                0,
                0,
                length,
            )
        };
        if view.Value.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(SharedMemory {
            section,
            view: view.Value.cast(),
            length,
        })
    }

    pub fn len(&self) -> usize {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// Writes `bytes` at `offset`. Panics past the end.
    pub fn write(&mut self, offset: usize, bytes: &[u8]) {
        assert!(
            offset
                .checked_add(bytes.len())
                .is_some_and(|end| end <= self.length)
        );
        // SAFETY: the range was checked to lie inside the view, which is mapped
        // for writing for as long as `self`, and does not overlap `bytes`.
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), self.view.add(offset), bytes.len()) };
    }

    /// Copies the start of the memory into `out`, which must not be longer. The page
    /// process may change it meanwhile: the copy then holds a mix of bytes, which
    /// only affects that page's own picture. No reference to the shared bytes
    /// is ever made, only this copy.
    pub fn copy_to(&self, out: &mut [u8]) {
        assert!(out.len() <= self.length);
        // SAFETY: the view is mapped for at least `out.len()` bytes for as long as `self`;
        // bytes have no invalid values, so whatever the page process wrote is a
        // valid `u8`.
        unsafe { ptr::copy_nonoverlapping(self.view, out.as_mut_ptr(), out.len()) };
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        // SAFETY: the view was mapped in `new` and is unmapped once; the section
        // handle closes after it.
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view.cast(),
            })
        };
    }
}

/// The programs' allocator: the system's, except that a process
/// that cannot get memory ends at once with [`OUT_OF_MEMORY`], so the browser
/// can tell running out of memory from a crash. Its job refuses it memory past
/// [`Program::memory_limit`].
pub struct Allocator;

fn out_of_memory() -> ! {
    // SAFETY: ends this process; nothing is allocated on the way.
    unsafe { TerminateProcess(GetCurrentProcess(), OUT_OF_MEMORY) };
    std::process::abort()
}

// SAFETY: every call is passed unchanged to the system allocator, which keeps
// `GlobalAlloc`'s rules; a null result never returns.
unsafe impl std::alloc::GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        // SAFETY: the caller keeps `alloc`'s rules, as `System` needs.
        let block = unsafe { std::alloc::System.alloc(layout) };
        if block.is_null() {
            out_of_memory();
        }
        block
    }

    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        // SAFETY: as for `alloc`.
        let block = unsafe { std::alloc::System.alloc_zeroed(layout) };
        if block.is_null() {
            out_of_memory();
        }
        block
    }

    unsafe fn realloc(&self, block: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        // SAFETY: `block` came from this allocator, which is `System`'s.
        let moved = unsafe { std::alloc::System.realloc(block, layout, size) };
        if moved.is_null() {
            out_of_memory();
        }
        moved
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: `block` came from this allocator, which is `System`'s.
        unsafe { std::alloc::System.dealloc(block, layout) }
    }
}

/// Makes and maps `bytes` of shared memory of the page process's own, filled
/// in, and never releases it: the misbehaving mode's way past the memory
/// limit that the job does not count. Test builds only.
#[cfg(feature = "misbehave")]
pub fn grow_shared_memory(bytes: usize) -> bool {
    const PIECE: usize = 64 << 20;
    let mut made = 0;
    while made < bytes {
        let Ok(mut memory) = SharedMemory::new(PIECE) else {
            return false;
        };
        for at in (0..PIECE).step_by(4096) {
            memory.write(at, &[1]);
        }
        // Kept mapped until the process ends.
        std::mem::forget(memory);
        made += PIECE;
    }
    true
}

/// How a test launcher's command line asks a program to misbehave.
#[cfg(feature = "misbehave")]
pub const MISBEHAVE: &str = "--misbehave=";

/// How a test launcher's command line names the test server.
#[cfg(feature = "misbehave")]
const TEST_SERVER: &str = "--test-server=";

/// The way to our own test server for a network program in its lockdown.
/// Test builds only.
#[cfg(feature = "misbehave")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestServer {
    /// The name of the [`tunnel`] to it.
    pub tunnel: String,
    /// The certificate of whoever issued the server's.
    pub issuer: Vec<u8>,
}

#[cfg(feature = "misbehave")]
impl TestServer {
    fn written(&self) -> String {
        let issuer = self.issuer.iter().map(|byte| format!("{byte:02x}"));
        format!("{},{}", self.tunnel, issuer.collect::<String>())
    }

    fn read(text: &str) -> Option<TestServer> {
        let (tunnel, issuer) = text.split_once(',')?;
        let digits = issuer.as_bytes().chunks(2);
        let byte = |two: &[u8]| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok();
        Some(TestServer {
            tunnel: tunnel.to_owned(),
            issuer: digits.map(byte).collect::<Option<_>>()?,
        })
    }
}

/// The programs' side: what the browser put on their command line.
pub struct Ends {
    pub from_browser: fs::File,
    pub to_browser: fs::File,
    pub process: u32,
    /// The file it must not be able to open.
    pub sentinel: PathBuf,
    /// How a test asked it to misbehave.
    #[cfg(feature = "misbehave")]
    pub misbehaviour: Option<String>,
    /// The server a test gave it in place of the internet.
    #[cfg(feature = "misbehave")]
    pub test_server: Option<TestServer>,
}

impl Ends {
    /// Whether this process was refused the file it must not open: the Windows error,
    /// or 0 if it could open it. The browser checks the answer before it sends
    /// anything.
    pub fn refused(&self) -> u32 {
        match fs::File::open(&self.sentinel) {
            Ok(_) => 0,
            Err(error) => error.raw_os_error().map_or(u32::MAX, |code| code as u32),
        }
    }

    /// Reads the command line the browser's [`Launcher`] wrote. `None` for any
    /// other: the programs are not meant to be started by hand.
    pub fn from_args(args: &[String]) -> Option<Ends> {
        #[cfg(feature = "misbehave")]
        let (args, test_server) = match args {
            [rest @ .., last] if last.starts_with(TEST_SERVER) => {
                (rest, Some(TestServer::read(&last[TEST_SERVER.len()..])?))
            }
            _ => (args, None),
        };
        #[cfg(feature = "misbehave")]
        let (args, misbehaviour) = match args {
            [rest @ .., last] if last.starts_with(MISBEHAVE) => {
                (rest, Some(last[MISBEHAVE.len()..].to_owned()))
            }
            _ => (args, None),
        };
        let [_, read, write, process, sentinel] = args else {
            return None;
        };
        let handle = |text: &str| text.parse::<usize>().ok().filter(|&n| n != 0);
        let (read, write) = (handle(read)?, handle(write)?);
        let process = process.parse().ok()?;
        // SAFETY: the launcher put exactly these two inherited pipe handles on
        // the command line, and nothing else in this process owns them.
        let (from_browser, to_browser) = unsafe {
            (
                fs::File::from_raw_handle(read as HANDLE),
                fs::File::from_raw_handle(write as HANDLE),
            )
        };
        Some(Ends {
            from_browser,
            to_browser,
            process,
            sentinel: PathBuf::from(sentinel),
            #[cfg(feature = "misbehave")]
            misbehaviour,
            #[cfg(feature = "misbehave")]
            test_server,
        })
    }
}

/// Memory the browser gave the page process, mapped there.
pub struct GivenMemory {
    handle: HANDLE,
    view: *mut u8,
    length: usize,
    writable: bool,
}

impl GivenMemory {
    /// Maps `length` bytes of the memory behind `handle`, a number the browser
    /// sent. `None` if Windows refuses: the handle is not one, or is smaller.
    pub fn map(handle: u64, length: usize, writable: bool) -> Option<GivenMemory> {
        if length == 0 {
            return None;
        }
        let handle = handle as usize as HANDLE;
        let access = if writable {
            FILE_MAP_READ | FILE_MAP_WRITE
        } else {
            FILE_MAP_READ
        };
        // SAFETY: Windows checks the handle and the length; a wrong one fails
        // and maps nothing.
        let view = unsafe { MapViewOfFile(handle, access, 0, 0, length) };
        if view.Value.is_null() {
            return None;
        }
        Some(GivenMemory {
            handle,
            view: view.Value.cast(),
            length,
            writable,
        })
    }

    /// Writes `bytes` at the start. Panics if the memory is read-only or shorter.
    pub fn write(&mut self, bytes: &[u8]) {
        assert!(self.writable && bytes.len() <= self.length);
        // SAFETY: the view is mapped for writing and holds at least `bytes.len()`
        // bytes for as long as `self`.
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), self.view, bytes.len()) };
    }

    /// A copy of `length` bytes from `offset`, or `None` past the end.
    pub fn read(&self, offset: usize, length: usize) -> Option<Vec<u8>> {
        let end = offset.checked_add(length)?;
        if end > self.length {
            return None;
        }
        let mut out = vec![0; length];
        // SAFETY: the range lies inside the view, mapped for as long as `self`;
        // any byte value is a valid `u8`.
        unsafe { ptr::copy_nonoverlapping(self.view.add(offset), out.as_mut_ptr(), length) };
        Some(out)
    }
}

impl Drop for GivenMemory {
    fn drop(&mut self) {
        // SAFETY: the view was mapped in `map` from this handle, which the
        // browser gave this process; both are released once.
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view.cast(),
            });
            CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_memory_reads_back_what_was_written() {
        let mut memory = SharedMemory::new(16).unwrap();
        memory.write(4, b"page");
        let mut out = vec![1; 16];
        memory.copy_to(&mut out);
        assert_eq!(&out[4..8], b"page");
        assert_eq!(&out[..4], &[0; 4]);
        assert!(SharedMemory::new(0).is_err());
    }

    #[test]
    fn every_folder_for_the_programs_is_new() {
        let stages = [new_stage().unwrap(), new_stage().unwrap()];
        let id = std::process::id();
        for stage in &stages {
            assert!(stage.is_dir());
            // The name a browser with this number that crashed could have used.
            assert!(!stage.ends_with(format!("rust-browser-page-{id}-0")));
            fs::remove_dir(stage).unwrap();
        }
        assert_ne!(stages[0], stages[1]);
    }

    #[test]
    fn a_program_refuses_any_other_command_line() {
        for args in [
            vec![],
            vec!["page".to_owned()],
            vec!["page", "x", "8", "1", "s"]
                .into_iter()
                .map(String::from)
                .collect(),
            vec!["page", "0", "8", "1", "s"]
                .into_iter()
                .map(String::from)
                .collect(),
            vec!["page", "4", "8", "one", "s"]
                .into_iter()
                .map(String::from)
                .collect(),
        ] {
            assert!(Ends::from_args(&args).is_none(), "{args:?}");
        }
    }

    #[test]
    fn each_permission_has_the_sid_windows_makes_of_its_name() {
        use windows_sys::Win32::Security::DeriveCapabilitySidsFromName;
        let permissions = Program::Network.permissions();
        let names: Vec<&str> = permissions.iter().map(|p| p.name).collect();
        assert_eq!(
            names,
            [
                "internetClient",
                "registryRead",
                "lpacIdentityServices",
                "lpacEnterprisePolicyChangeNotifications",
            ]
        );
        assert!(Program::Page.permissions().is_empty());
        for (permission, sid) in permissions.iter().zip(sids_of(permissions).unwrap()) {
            let name = wide(permission.name);
            let (mut groups, mut group_count) = (ptr::null_mut(), 0);
            let (mut made, mut made_count) = (ptr::null_mut(), 0);
            // SAFETY: a NUL-terminated name. Windows writes two lists of SIDs, which
            // this test does not free.
            unsafe {
                let ok = DeriveCapabilitySidsFromName(
                    name.as_ptr(),
                    &mut groups,
                    &mut group_count,
                    &mut made,
                    &mut made_count,
                );
                assert!(ok != 0 && made_count == 1, "{permission:?}");
                assert_ne!(EqualSid(*made, sid.sid), 0, "{permission:?}");
            }
        }
    }

    #[test]
    fn a_lockdown_error_names_its_step() {
        let error = LockdownError {
            step: "start the process",
            code: 5,
        };
        assert_eq!(
            error.to_string(),
            "A locked-down process could not be started (start the process, Windows error 5)"
        );
    }
}
