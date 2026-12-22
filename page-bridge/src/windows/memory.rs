//! The memory check: one thread that watches how much memory locked-down
//! processes use and ends them itself, so that a busy or stopped browser thread
//! never delays it.
//!
//! Every [`INTERVAL`] it reads each process's own and shared memory and ends one
//! over its hard limit. The process's job already refuses it more memory of its
//! own; Windows offers no such wall for shared memory, which is why somebody has
//! to look (decision record 0011).
//!
//! When Windows reports that the computer's memory is running low, the check
//! ends the process that uses the most, a hidden one before the shown one, and
//! goes on with the next as long as that does not help.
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
        atomic::{AtomicBool, Ordering},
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
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2},
            Threading::{
                GetCurrentProcess, GetCurrentThread, SYNCHRONIZATION_SYNCHRONIZE,
                SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL, WaitForSingleObject,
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

/// Windows does not say how much shared memory a process uses, so its hard limit
/// cannot see memory of that kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingReading;

impl fmt::Display for MissingReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("This version of Windows does not report how much shared memory a program uses")
    }
}

impl std::error::Error for MissingReading {}

/// A locked-down process and its job, shared by whoever started it and the
/// memory check.
pub(super) struct Process {
    pub(super) handle: OwnedHandle,
    job: Job,
    memory_limit: u64,
    /// Whether the person sees its page.
    shown: AtomicBool,
    /// Somebody is ending it.
    leaving: AtomicBool,
    /// Why the check ended it, if it did.
    ended: OnceLock<Ending>,
}

impl Process {
    /// `memory_limit` is the most memory it may use, its own and shared.
    pub(super) fn new(handle: OwnedHandle, job: Job, memory_limit: u64) -> Process {
        Process {
            handle,
            job,
            memory_limit,
            shown: AtomicBool::new(false),
            leaving: AtomicBool::new(false),
            ended: OnceLock::new(),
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

    /// Its own memory and shared memory together, for tests.
    #[cfg(feature = "misbehave")]
    pub(super) fn memory(&self) -> Option<u64> {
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
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        ..Default::default()
    };
    // SAFETY: Windows refuses a handle that is not an open process's; `counters`
    // is the larger structure its `cb` names, which the function accepts in place
    // of the base one.
    let ok =
        unsafe { K32GetProcessMemoryInfo(process, (&raw mut counters).cast(), counters.cb) } != 0;
    ok.then_some(Memory {
        own: counters.PrivateUsage as u64,
        shared: counters.SharedCommitUsage,
    })
}

/// Reads as a Windows from before September 2023 does: it fills in the older,
/// shorter structure and leaves the shared memory out. Test builds only.
#[cfg(any(test, feature = "misbehave"))]
fn read_as_older_windows(process: HANDLE) -> Option<Memory> {
    use windows_sys::Win32::System::ProcessStatus::PROCESS_MEMORY_COUNTERS_EX;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
    // SAFETY: as in `read`; the shorter structure is the start of the longer one.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            process,
            (&raw mut counters).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    } != 0;
    ok.then_some(Memory {
        own: counters.PrivateUsage as u64,
        shared: counters.SharedCommitUsage,
    })
}

/// Checks that Windows reports shared memory, by this process's own reading
/// while it holds some: an older Windows fails or leaves out the shared part
/// without saying so.
fn confirm_reading(read: Read) -> Result<(), MissingReading> {
    const PROBE: usize = 1 << 20;
    let held = SharedMemory::new(PROBE).map_err(|_| MissingReading)?;
    // SAFETY: gives this process's own pseudo-handle, which is always valid.
    let memory = read(unsafe { GetCurrentProcess() }).ok_or(MissingReading)?;
    if memory.shared < held.len() as u64 {
        return Err(MissingReading);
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
#[derive(Default)]
struct Shared {
    /// A reading was missing.
    missing: AtomicBool,
    #[cfg(feature = "misbehave")]
    tests: ForTests,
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
    processes: Sender<Arc<Process>>,
    shared: Arc<Shared>,
    #[cfg(feature = "misbehave")]
    thread: thread::JoinHandle<()>,
}

impl MemoryCheck {
    pub(super) fn start() -> Result<MemoryCheck, LockdownError> {
        let shared = Arc::new(Shared::default());
        let missing = confirm_reading(read).is_err();
        shared.missing.store(missing, Ordering::Relaxed);
        let low_memory = LowMemory::open(LOW_MEMORY)?;
        let (processes, new) = mpsc::channel();
        let watcher = Watcher {
            new,
            watched: Watched(Vec::new()),
            low_memory,
            not_before: None,
            shared: Arc::clone(&shared),
        };
        let handle = thread::Builder::new()
            .name("memory check".into())
            .spawn(move || watcher.run())
            .map_err(|e| io_error("start the memory check", e))?;
        #[cfg(not(feature = "misbehave"))]
        drop(handle);
        Ok(MemoryCheck {
            processes,
            shared,
            #[cfg(feature = "misbehave")]
            thread: handle,
        })
    }

    /// Watches `process` from now on. Call it before the process runs.
    pub(super) fn watch(&self, process: &Arc<Process>) -> Result<(), LockdownError> {
        self.processes
            .send(Arc::clone(process))
            .map_err(|_| super::refuse("watch the page process's memory"))
    }

    /// Whether every reading so far had the shared memory in it.
    pub(super) fn reading(&self) -> Result<(), MissingReading> {
        if self.shared.missing.load(Ordering::Relaxed) {
            Err(MissingReading)
        } else {
            Ok(())
        }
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
        let missing = confirm_reading(read_as_older_windows).is_err();
        self.shared.missing.store(missing, Ordering::Relaxed);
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

/// The processes the thread watches. It empties the list only as they end;
/// should the thread itself ever fail, none may go on unwatched.
struct Watched(Vec<(Arc<Process>, u64)>);

impl Drop for Watched {
    fn drop(&mut self) {
        for (process, _) in &self.0 {
            process.kill();
        }
    }
}

struct Watcher {
    new: Receiver<Arc<Process>>,
    /// Each with the memory it used when last read.
    watched: Watched,
    low_memory: LowMemory,
    /// No process is ended for low memory before this.
    not_before: Option<Instant>,
    shared: Arc<Shared>,
}

impl Watcher {
    fn run(mut self) {
        // A page process may start more threads than the computer has
        // processors; the check must not wait its turn behind them.
        // SAFETY: this thread's own pseudo-handle.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
        loop {
            if self.watched.0.is_empty() {
                let Ok(process) = self.new.recv() else {
                    return;
                };
                self.watched.0.push((process, 0));
            }
            while let Ok(process) = self.new.try_recv() {
                self.watched.0.push((process, 0));
            }
            self.round();
            // More exact than waiting for a new process with a time limit, which
            // would last until Windows' next clock tick, up to 16 ms.
            thread::sleep(INTERVAL);
        }
    }

    fn round(&mut self) {
        let read = self.reader();
        self.watched.0.retain(|(process, _)| !process.has_ended());
        for (process, used) in &mut self.watched.0 {
            if process.leaving.load(Ordering::Relaxed) {
                // Once is enough, but none may go on because one call failed.
                process.kill();
                continue;
            }
            let Some(memory) = read(process.handle.as_raw_handle()) else {
                self.shared.missing.store(true, Ordering::Relaxed);
                continue;
            };
            *used = memory.total();
            if *used > process.memory_limit {
                process.end(Ending::OverLimit);
                self.not_before = Some(Instant::now() + SETTLE);
            }
        }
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
            .0
            .iter()
            .filter(|(process, _)| !process.leaving.load(Ordering::Relaxed))
            .max_by_key(|(process, used)| (!process.shown.load(Ordering::Relaxed), *used))
            .map(|(process, _)| &**process)
    }

    fn memory_is_low(&self) -> bool {
        #[cfg(feature = "misbehave")]
        if self.shared.tests.low_memory.load(Ordering::Relaxed) > 0 {
            return true;
        }
        self.low_memory.reported()
    }

    #[cfg(not(feature = "misbehave"))]
    fn reader(&self) -> Read {
        read
    }

    #[cfg(feature = "misbehave")]
    fn reader(&self) -> Read {
        let tests = &self.shared.tests;
        let now = Instant::now();
        let mut cost = tests.cost.lock().unwrap();
        cost.rounds += 1;
        if let Some(last) = cost.last.replace(now) {
            cost.longest_gap = cost.longest_gap.max(now - last);
        }
        if tests.older_windows.load(Ordering::Relaxed) {
            read_as_older_windows
        } else {
            read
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

    #[test]
    fn a_reading_without_the_shared_memory_is_missing() {
        assert_eq!(confirm_reading(read), Ok(()));
        assert_eq!(confirm_reading(read_as_older_windows), Err(MissingReading));
        assert_eq!(confirm_reading(|_| None), Err(MissingReading));
    }

    #[test]
    fn windows_low_memory_report_can_be_waited_for() {
        // Whether memory is low now is not ours to say; asking must work.
        LowMemory::open(LOW_MEMORY).unwrap().reported();
        let error = LowMemory::open("\\KernelObjects\\NoSuchCondition")
            .err()
            .expect("an event nobody made was opened");
        assert_eq!((error.step, error.code), ("listen for low memory", 2));
    }
}
