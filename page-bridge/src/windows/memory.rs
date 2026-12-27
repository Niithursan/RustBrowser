//! The memory check: one thread that watches how much memory locked-down
//! processes use and ends them itself, so that a busy or stopped browser thread
//! never delays it.
//!
//! Every [`INTERVAL`] it reads each process's own and shared memory and ends one
//! over its hard limit. The process's job already refuses it more memory of its
//! own; Windows offers no such wall for shared memory, which is why somebody has
//! to look (decision record 0011). It sees only what Windows counts for the
//! process: shared memory without a handle or a view, which a waiting thread can
//! keep alive, and kernel objects are missing (`SECURITY.md`).
//!
//! When Windows reports that the computer's memory is running low, the check
//! ends the process that uses the most, a hidden one before the shown one, and
//! goes on with the next as long as that does not help. The network process is left
//! out of that choice ([`Program::makes_room`](super::Program::makes_room)).
//!
//! It also remembers the most shared memory each used, for the memory budgets that tests
//! check ([`Process::most_memory`]). A budget never ends a process.
//!
//! The thread keeps each process's handles open until the process has ended, so
//! a handle or process number that Windows uses again can never make it read or
//! end another program. It waits for no lock the browser's threads hold. Without
//! a process to watch it sleeps until there is one.

use super::{Job, LockdownError, SharedMemory, io_error};
use std::{
    fmt,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Wdk::{Foundation::OBJECT_ATTRIBUTES, System::Threading::NtOpenEvent},
    Win32::{
        Foundation::{HANDLE, RtlNtStatusToDosError, UNICODE_STRING, WAIT_OBJECT_0},
        System::{
            JobObjects::TerminateJobObject,
            ProcessStatus::{
                K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
            },
            Threading::{
                GetCurrentProcess, SYNCHRONIZATION_SYNCHRONIZE, SetThreadPriority,
                THREAD_PRIORITY_TIME_CRITICAL, WaitForSingleObject,
            },
        },
    },
};

/// How often the memory of every process is read.
pub const INTERVAL: Duration = Duration::from_millis(10);
/// How long the check waits, after it ended a process, before it ends another
/// one for low memory: ending one that used 1 GiB takes Windows about 0.1 seconds,
/// and the report has to have time to go away.
pub const SETTLE: Duration = Duration::from_secs(1);
/// Windows' event for commit running low: little is left of the memory it can
/// promise to programs, which is the physical memory and the page file.
/// Documented for drivers; anyone may wait for it.
const LOW_MEMORY: &str = "\\KernelObjects\\HighCommitCondition";

/// Why the check ended a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// It used more than its hard limit, shared memory included.
    OverLimit,
    /// Windows reported low memory, and it was the one to go.
    LowMemory,
}

/// Why nobody can say that the hard limit sees all the memory Windows counts for
/// a process. Real sites must not open for either reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingReading {
    /// This Windows leaves shared memory out, as those from before September
    /// 2023 do.
    LeftOut,
    /// The memory could not be read, so it was not checked. This may pass.
    Failed,
}

impl fmt::Display for MissingReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LeftOut => {
                "This version of Windows does not report how much shared memory a program uses"
            }
            Self::Failed => "The memory a program uses could not be read",
        })
    }
}

impl std::error::Error for MissingReading {}

/// A locked-down process and its job, shared by whoever started it and the
/// memory check.
pub(super) struct Process {
    pub(super) handle: OwnedHandle,
    pub(super) job: Job,
    memory_limit: u64,
    /// It may be ended because the computer's memory runs low.
    makes_room: bool,
    /// Whether the person sees its page.
    shown: AtomicBool,
    /// Somebody is ending it.
    leaving: AtomicBool,
    /// Why the check ended it, if it did.
    ended: OnceLock<Ending>,
    /// The most shared memory that any reading found.
    most_shared: AtomicU64,
}

impl Process {
    /// `memory_limit` is the most memory it may use, its own and shared.
    pub(super) fn new(
        handle: OwnedHandle,
        job: Job,
        memory_limit: u64,
        makes_room: bool,
    ) -> Process {
        Process {
            handle,
            job,
            memory_limit,
            makes_room,
            shown: AtomicBool::new(false),
            leaving: AtomicBool::new(false),
            ended: OnceLock::new(),
            most_shared: AtomicU64::new(0),
        }
    }

    pub(super) fn kill(&self) {
        self.leaving.store(true, Ordering::Relaxed);
        // SAFETY: the job is open for as long as `self`.
        unsafe { TerminateJobObject(self.job.0.as_raw_handle(), 1) };
    }

    /// Ends it for `why`, which is set first: whoever sees it gone sees why.
    fn end(&self, why: Ending) {
        let _ = self.ended.set(why);
        self.kill();
    }

    pub(super) fn ended_by_check(&self) -> Option<Ending> {
        self.ended.get().copied()
    }

    pub(super) fn set_shown(&self, shown: bool) {
        self.shown.store(shown, Ordering::Relaxed);
    }

    /// The most memory it has used so far, its own and shared: what its memory budget is
    /// checked against. Windows keeps the most of its own itself, however short that was; the
    /// most shared memory is that of the check's readings and of one now. The two need not
    /// have been at the same time, so this is never too low for that. `None` once it has ended.
    pub(super) fn most_memory(&self) -> Option<u64> {
        let now = read(self.handle.as_raw_handle()).filter(|_| !self.has_ended())?;
        let shared = self.most_shared.fetch_max(now.shared, Ordering::Relaxed);
        Some(now.most_own.saturating_add(shared.max(now.shared)))
    }

    /// Its own memory and shared memory together, for tests.
    #[cfg(feature = "misbehave")]
    pub(super) fn memory_for_tests(&self) -> Option<u64> {
        read(self.handle.as_raw_handle()).map(Memory::total)
    }

    fn has_ended(&self) -> bool {
        // SAFETY: the process handle is open for as long as `self`.
        unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }
}

/// How much memory a process uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Memory {
    own: u64,
    /// The most it has had of its own since it started.
    most_own: u64,
    /// The shared memory it holds, mapped or not: the browser's pictures and
    /// fonts, and any it made itself.
    shared: u64,
}

impl Memory {
    fn total(self) -> u64 {
        self.own.saturating_add(self.shared)
    }
}

/// Reads how much memory a process uses.
type Read = fn(HANDLE) -> Option<Memory>;

fn read(process: HANDLE) -> Option<Memory> {
    read_into(process, false)
}

/// Reads as a Windows from before September 2023 does: it fills in the older,
/// shorter structure and leaves the shared memory out. Test builds only.
#[cfg(any(test, feature = "misbehave"))]
fn read_as_older_windows(process: HANDLE) -> Option<Memory> {
    read_into(process, true)
}

/// The memory this process has of its own, in bytes: for tests of what a page process can
/// make the browser keep. Test builds only.
#[cfg(feature = "misbehave")]
pub fn own_memory() -> u64 {
    // SAFETY: gives this process's own pseudo-handle, which is always valid.
    let memory = read(unsafe { GetCurrentProcess() });
    memory.expect("this process can read its own memory").own
}

fn read_into(process: HANDLE, older: bool) -> Option<Memory> {
    let size = if older {
        size_of::<PROCESS_MEMORY_COUNTERS_EX>()
    } else {
        size_of::<PROCESS_MEMORY_COUNTERS_EX2>()
    };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size as u32,
        ..Default::default()
    };
    // SAFETY: Windows refuses a handle that is not an open process's. It accepts
    // either longer structure in place of the base one and writes no more than
    // `cb` bytes; `counters` is the longest, and the other is the start of it.
    let ok =
        unsafe { K32GetProcessMemoryInfo(process, (&raw mut counters).cast(), counters.cb) } != 0;
    ok.then_some(Memory {
        own: counters.PrivateUsage as u64,
        most_own: counters.PeakPagefileUsage as u64,
        shared: counters.SharedCommitUsage,
    })
}

/// Checks that Windows reports shared memory, by this process's own reading
/// while it holds some: an older Windows leaves out the shared part without
/// saying so.
fn confirm_reading(read: Read) -> Result<(), MissingReading> {
    const PROBE: usize = 1 << 20;
    let held = SharedMemory::new(PROBE).map_err(|_| MissingReading::Failed)?;
    // SAFETY: gives this process's own pseudo-handle, which is always valid.
    let memory = read(unsafe { GetCurrentProcess() }).ok_or(MissingReading::Failed)?;
    if memory.shared < held.len() as u64 {
        return Err(MissingReading::LeftOut);
    }
    Ok(())
}

/// Windows' report of low memory.
struct LowMemory(OwnedHandle);

impl LowMemory {
    fn open(name: &str) -> Result<LowMemory, LockdownError> {
        let mut text: Vec<u16> = name.encode_utf16().collect();
        let bytes = size_of_val(text.as_slice()) as u16;
        let name = UNICODE_STRING {
            Length: bytes,
            MaximumLength: bytes,
            Buffer: text.as_mut_ptr(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: ptr::null_mut(),
            ObjectName: &name,
            Attributes: 0,
            SecurityDescriptor: ptr::null(),
            SecurityQualityOfService: ptr::null(),
        };
        let mut event = ptr::null_mut();
        // SAFETY: `attributes` points to `name` and that to `text`, which all live
        // through the call; Windows writes a new handle.
        let status = unsafe { NtOpenEvent(&mut event, SYNCHRONIZATION_SYNCHRONIZE, &attributes) };
        if status < 0 {
            return Err(LockdownError {
                step: "listen for low memory",
                // SAFETY: translates a number.
                code: unsafe { RtlNtStatusToDosError(status) },
            });
        }
        // SAFETY: just opened, owned from here on.
        Ok(LowMemory(unsafe { OwnedHandle::from_raw_handle(event) }))
    }

    fn reported(&self) -> bool {
        // SAFETY: the event is open for as long as `self`; waiting for it changes
        // nothing.
        unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == WAIT_OBJECT_0 }
    }
}

/// What the thread and the browser both use.
struct Shared {
    read: Read,
    /// In the last round, the memory of a process could not be read.
    failing: AtomicBool,
    #[cfg(feature = "misbehave")]
    tests: ForTests,
}

impl Shared {
    fn reader(&self) -> Read {
        #[cfg(feature = "misbehave")]
        if self.tests.older_windows.load(Ordering::Relaxed) {
            return read_as_older_windows;
        }
        self.read
    }
}

/// What tests ask of the check, and how often it looked. Test builds only.
#[cfg(feature = "misbehave")]
#[derive(Default)]
struct ForTests {
    /// How many more processes to end as if Windows reported low memory.
    low_memory: std::sync::atomic::AtomicU32,
    older_windows: AtomicBool,
    cost: std::sync::Mutex<Cost>,
}

/// What the check has cost so far. Test builds only.
#[cfg(feature = "misbehave")]
#[derive(Clone, Copy, Debug, Default)]
pub struct Cost {
    /// How often it read every process.
    pub rounds: u64,
    /// The processor cycles its thread used.
    pub cycles: u64,
    /// The longest time between two rounds since the cost was last asked for.
    pub longest_gap: Duration,
    last: Option<Instant>,
}

/// The browser's side of the check. The thread goes on after this is dropped,
/// until the last process it watches has ended.
pub(super) struct MemoryCheck {
    processes: Sender<Watched>,
    shared: Arc<Shared>,
    #[cfg(any(test, feature = "misbehave"))]
    thread: thread::JoinHandle<()>,
}

impl MemoryCheck {
    pub(super) fn start() -> Result<MemoryCheck, LockdownError> {
        MemoryCheck::start_with(read, LOW_MEMORY)
    }

    fn start_with(read: Read, low_memory: &str) -> Result<MemoryCheck, LockdownError> {
        let shared = Arc::new(Shared {
            read,
            failing: AtomicBool::new(false),
            #[cfg(feature = "misbehave")]
            tests: ForTests::default(),
        });
        let (processes, new) = mpsc::channel();
        let watcher = Watcher {
            new,
            watched: Vec::new(),
            low_memory: LowMemory::open(low_memory)?,
            not_before: None,
            shared: Arc::clone(&shared),
        };
        let thread = thread::Builder::new()
            .name("memory check".into())
            .spawn(move || watcher.run())
            .map_err(|e| io_error("start the memory check", e))?;
        // A page process may start more threads than the computer has
        // processors; the check must not wait its turn behind them. If it cannot
        // go first, nothing starts, as when it cannot run at all.
        // SAFETY: the thread's handle is open for as long as `thread`.
        let ok =
            unsafe { SetThreadPriority(thread.as_raw_handle(), THREAD_PRIORITY_TIME_CRITICAL) };
        super::check(ok != 0, "let the memory check go first")?;
        Ok(MemoryCheck {
            processes,
            shared,
            #[cfg(any(test, feature = "misbehave"))]
            thread,
        })
    }

    /// Watches `process` from now on. Call it before the process runs.
    pub(super) fn watch(&self, process: &Arc<Process>) -> Result<(), LockdownError> {
        let watched = Watched {
            process: Arc::clone(process),
            used: 0,
        };
        self.processes
            .send(watched)
            .map_err(|_| super::refuse("watch the process's memory"))
    }

    /// Whether the check sees all the memory Windows counts. Tries it each time,
    /// so that a reading that failed once does not count for ever.
    pub(super) fn reading(&self) -> Result<(), MissingReading> {
        confirm_reading(self.shared.reader())?;
        if self.shared.failing.load(Ordering::Relaxed) {
            return Err(MissingReading::Failed);
        }
        Ok(())
    }

    /// Ends the next `times` processes as if Windows reported low memory.
    #[cfg(feature = "misbehave")]
    pub(super) fn simulate_low_memory(&self, times: u32) {
        let tests = &self.shared.tests;
        tests.low_memory.store(times, Ordering::Relaxed);
    }

    /// Reads as an older Windows does from now on.
    #[cfg(feature = "misbehave")]
    pub(super) fn simulate_older_windows(&self) {
        self.shared
            .tests
            .older_windows
            .store(true, Ordering::Relaxed);
    }

    /// What the check has cost so far.
    #[cfg(feature = "misbehave")]
    pub(super) fn cost(&self) -> Cost {
        use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
        let mut cost = self.shared.tests.cost.lock().unwrap();
        // SAFETY: the thread's handle is open for as long as `self`.
        unsafe { QueryThreadCycleTime(self.thread.as_raw_handle(), &mut cost.cycles) };
        let so_far = *cost;
        cost.longest_gap = Duration::ZERO;
        cost.last = None;
        so_far
    }
}

/// A process the thread watches. Dropping it ends the process: the thread lets
/// go of one only once it has ended, so should the thread itself ever fail, none
/// goes on unwatched, also not one still on its way to the thread.
struct Watched {
    process: Arc<Process>,
    /// The memory it used when last read.
    used: u64,
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.process.kill();
    }
}

struct Watcher {
    new: Receiver<Watched>,
    watched: Vec<Watched>,
    low_memory: LowMemory,
    /// No process is ended for low memory before this.
    not_before: Option<Instant>,
    shared: Arc<Shared>,
}

impl Watcher {
    fn run(mut self) {
        loop {
            if self.watched.is_empty() {
                let Ok(first) = self.new.recv() else {
                    return;
                };
                self.watched.push(first);
            }
            self.watched.extend(self.new.try_iter());
            #[cfg(feature = "misbehave")]
            self.count_round();
            self.round();
            // More exact than waiting for a new process with a time limit, which
            // would last until Windows' next clock tick, up to 16 ms.
            thread::sleep(INTERVAL);
        }
    }

    fn round(&mut self) {
        let read = self.shared.reader();
        let mut failing = false;
        self.watched.retain(|watched| !watched.process.has_ended());
        for Watched { process, used } in &mut self.watched {
            if process.leaving.load(Ordering::Relaxed) {
                // Once is enough, but none may go on because one call failed.
                process.kill();
                continue;
            }
            let Some(memory) = read(process.handle.as_raw_handle()) else {
                failing |= !process.has_ended();
                continue;
            };
            process
                .most_shared
                .fetch_max(memory.shared, Ordering::Relaxed);
            *used = memory.total();
            if *used > process.memory_limit {
                process.end(Ending::OverLimit);
                self.not_before = Some(Instant::now() + SETTLE);
            }
        }
        self.shared.failing.store(failing, Ordering::Relaxed);
        if self.memory_is_low()
            && self.not_before.is_none_or(|time| Instant::now() >= time)
            && let Some(process) = self.first_to_go()
        {
            process.end(Ending::LowMemory);
            self.not_before = Some(Instant::now() + SETTLE);
            #[cfg(feature = "misbehave")]
            self.count_low_memory();
        }
    }

    /// The process to end when memory runs low.
    fn first_to_go(&self) -> Option<&Process> {
        self.watched
            .iter()
            .filter(|watched| {
                watched.process.makes_room && !watched.process.leaving.load(Ordering::Relaxed)
            })
            .max_by_key(|watched| (!watched.process.shown.load(Ordering::Relaxed), watched.used))
            .map(|watched| &*watched.process)
    }

    fn memory_is_low(&self) -> bool {
        #[cfg(feature = "misbehave")]
        if self.shared.tests.low_memory.load(Ordering::Relaxed) > 0 {
            return true;
        }
        self.low_memory.reported()
    }

    #[cfg(feature = "misbehave")]
    fn count_round(&self) {
        let now = Instant::now();
        let mut cost = self.shared.tests.cost.lock().unwrap();
        cost.rounds += 1;
        if let Some(last) = cost.last.replace(now) {
            cost.longest_gap = cost.longest_gap.max(now - last);
        }
    }

    /// One process fewer to end as if Windows reported low memory.
    #[cfg(feature = "misbehave")]
    fn count_low_memory(&self) {
        let left = &self.shared.tests.low_memory;
        let _ = left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, process::Command};
    use windows_sys::Win32::System::{
        JobObjects::AssignProcessToJobObject,
        Threading::{CREATE_SUSPENDED, CreateEventW, GetThreadPriority, SetEvent},
    };

    const WAIT: Duration = Duration::from_secs(20);

    /// A process that never runs, in a job, with this `limit`.
    fn paused(limit: u64) -> Arc<Process> {
        paused_program(limit, true)
    }

    fn paused_program(limit: u64, makes_room: bool) -> Arc<Process> {
        let child = Command::new("cmd.exe")
            .creation_flags(CREATE_SUSPENDED)
            .spawn()
            .unwrap();
        let (handle, job) = (OwnedHandle::from(child), Job::new(limit).unwrap());
        // SAFETY: both handles are open.
        let ok = unsafe { AssignProcessToJobObject(job.0.as_raw_handle(), handle.as_raw_handle()) };
        assert_ne!(ok, 0);
        Arc::new(Process::new(handle, job, limit, makes_room))
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "never: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_reading_that_failed_is_told_apart_from_one_without_shared_memory() {
        assert_eq!(confirm_reading(read), Ok(()));
        let left_out = Err(MissingReading::LeftOut);
        assert_eq!(confirm_reading(read_as_older_windows), left_out);
        assert_eq!(confirm_reading(|_| None), Err(MissingReading::Failed));
    }

    #[test]
    fn a_process_that_cannot_be_read_is_reported_for_as_long_as_that_lasts() {
        static FAILS: AtomicBool = AtomicBool::new(true);
        // This process can always be read, the one watched only sometimes.
        fn sometimes(process: HANDLE) -> Option<Memory> {
            // SAFETY: a pseudo-handle.
            let own = process == unsafe { GetCurrentProcess() };
            if own || !FAILS.load(Ordering::Relaxed) {
                read(process)
            } else {
                None
            }
        }
        let check = MemoryCheck::start_with(sometimes, LOW_MEMORY).unwrap();
        assert_eq!(check.reading(), Ok(()));
        let process = paused(1 << 30);
        check.watch(&process).unwrap();
        until("the failure is reported", || {
            check.reading() == Err(MissingReading::Failed)
        });
        assert!(!process.has_ended());
        FAILS.store(false, Ordering::Relaxed);
        until("the report ends", || check.reading() == Ok(()));
        process.kill();
    }

    #[test]
    fn a_check_that_fails_ends_every_process_it_was_given() {
        static READING: AtomicBool = AtomicBool::new(false);
        static ALL_SENT: AtomicBool = AtomicBool::new(false);
        fn fails(_: HANDLE) -> Option<Memory> {
            READING.store(true, Ordering::Relaxed);
            until("all are sent", || ALL_SENT.load(Ordering::Relaxed));
            panic!("on purpose");
        }
        let check = MemoryCheck::start_with(fails, LOW_MEMORY).unwrap();
        let [listed, on_its_way] = [(); 2].map(|()| paused(1 << 30));
        check.watch(&listed).unwrap();
        until("it is read", || READING.load(Ordering::Relaxed));
        check.watch(&on_its_way).unwrap();
        ALL_SENT.store(true, Ordering::Relaxed);
        until("the listed one ends", || listed.has_ended());
        until("the other ends", || on_its_way.has_ended());
        until("no more are taken", || check.watch(&listed).is_err());
    }

    #[test]
    fn the_check_goes_before_the_threads_of_a_page_process() {
        let check = MemoryCheck::start().unwrap();
        // SAFETY: the thread's handle is open for as long as `check`.
        let priority = unsafe { GetThreadPriority(check.thread.as_raw_handle()) };
        assert_eq!(priority, THREAD_PRIORITY_TIME_CRITICAL);
    }

    #[test]
    fn a_process_is_ended_while_the_low_memory_event_is_set() {
        let name = format!("RustBrowser.LowMemoryTest.{}", std::process::id());
        let text: Vec<u16> = format!("Global\\{name}\0").encode_utf16().collect();
        // SAFETY: a NUL-terminated name; stays set until told otherwise.
        let event = unsafe { CreateEventW(ptr::null(), 1, 0, text.as_ptr()) };
        assert!(!event.is_null());
        // SAFETY: just made, owned from here on.
        let event = unsafe { OwnedHandle::from_raw_handle(event) };
        let path = format!("\\BaseNamedObjects\\{name}");
        assert!(!LowMemory::open(&path).unwrap().reported());
        let check = MemoryCheck::start_with(read, &path).unwrap();
        let process = paused(1 << 30);
        check.watch(&process).unwrap();
        // The network process, which goes for no page's sake.
        let spared = paused_program(1 << 30, false);
        check.watch(&spared).unwrap();
        thread::sleep(10 * INTERVAL);
        assert_eq!(process.ended_by_check(), None);

        // SAFETY: the event is open.
        assert_ne!(unsafe { SetEvent(event.as_raw_handle()) }, 0);
        assert!(LowMemory::open(&path).unwrap().reported());
        until("it has ended", || process.has_ended());
        assert_eq!(process.ended_by_check(), Some(Ending::LowMemory));
        // Memory is still low and it is the only one left.
        thread::sleep(SETTLE + 10 * INTERVAL);
        assert!(!spared.has_ended());
        assert_eq!(spared.ended_by_check(), None);
        spared.kill();
    }

    #[test]
    fn windows_own_low_memory_event_can_be_opened() {
        // Whether memory is low now is not ours to say; asking must work.
        LowMemory::open(LOW_MEMORY).unwrap().reported();
        let error = LowMemory::open("\\KernelObjects\\NoSuchCondition")
            .err()
            .expect("an event nobody made was opened");
        assert_eq!((error.step, error.code), ("listen for low memory", 2));
    }
}
