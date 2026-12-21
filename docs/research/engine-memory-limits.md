# What can stop a hostile page process from taking memory quickly?

Research for [#180](https://github.com/Niithursan/RustBrowser/issues/180), 2026-12-21. It gives facts and recommendations, not decisions.

Each fact is marked **measured** (on one computer, see [How it was measured](#how-it-was-measured)), **sourced** (with a link) or **estimated**. A *section* is Windows' name for a piece of shared memory. *Commit* is memory Windows has promised to a program, whether or not it was written to; all programs share one limit, which is physical memory plus the page file.

## Short answer

1. **We found no Windows means that fully stops it without administrator rights.** Our job limit stops a page process's own memory at once, but not the shared memory it makes itself.
2. **An undocumented job limit for shared memory exists and works in part.** It refuses to *map* a section past the limit. It does not stop a section that is made and never mapped, or one that is reserved first and committed later. A hostile page process can use either, so it is no wall.
3. **Checking faster is cheap and helps, but cannot win outright.** Reading one page process takes about 0.6 microseconds. Checking every 10 ms instead of every second cuts what can be *written* before the end from about 14 GiB (estimated) to a few hundred MiB. One call of about 20 microseconds can still *reserve* the computer's free commit, but then only for some milliseconds instead of a second.
4. **Chromium and Firefox do not solve this either.** Chromium's limit for a page process is 1 TB; Firefox sets none. Both react when the whole computer runs short.
5. **`SharedCommitUsage` reads correctly from the browser for an LPAC process** on Windows 11 build 26300. Microsoft documents it from the September 2023 updates of Windows 10 22H2 and Windows 11 22H2.
6. **Found on the way, and more serious than memory:** page processes share one AppContainer, so one can open another, write into its memory and hand it sections. This must be closed before two sites are open at once.

Who can do any of this: only a page that has already broken the engine and runs its own machine code in the page process. HTML, CSS or a picture cannot ask for a section; what the engine takes for them is its own memory, which the job limit stops (sourced: `PageAllocator` and `Job::new` in `page-bridge/src/windows.rs`).

## The means

"Works" is for a normal user without administrator rights, against shared memory the page process makes itself.

| Means | Without admin? | From which Windows | Stops shared memory? | Cost and catch |
|---|---|---|---|---|
| Job memory limit (`JOB_OBJECT_LIMIT_JOB_MEMORY`), used today | Yes | [XP](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_extended_limit_information) | **No** (measured: 1,400 MiB with a 1,024 MiB limit). It does stop own memory, copy-on-write pages included | None. Keep it |
| Job *total* memory limit (`JobTotalMemoryLimit`, flag `0x200000`) | Yes (measured) | Undocumented; worked on build 26300 | **Partly.** See the next table | Not in Microsoft's documentation or the 22621 SDK header; could change |
| Job memory notification (`JOB_OBJECT_LIMIT_JOB_MEMORY_HIGH`) | Yes | [Windows 10](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_notification_limit_information_2) for this form | **No.** Documented as "private committed memory"; measured: no message at 256 MiB of shared memory, one at 256 MiB of own memory | None |
| Working set limit in the job | **No**: refused with "privilege not held" (measured) | [XP](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-jobobject_basic_limit_information) | - | - |
| Hard working set limit set by the browser on the process (`SetProcessWorkingSetSizeEx`) | Yes (measured) | [Vista](https://learn.microsoft.com/en-us/windows/win32/api/memoryapi/nf-memoryapi-setprocessworkingsetsizeex) | **No.** It held the process at 63 MiB of physical memory while it took 512 MiB of commit, and the page process **can switch it off itself** (measured) | The pages leave the process but still took free memory in the test; they would then go to the page file |
| AppContainer or LPAC | Yes | In use | **No.** Microsoft's [description](https://learn.microsoft.com/en-us/windows/win32/secauthz/appcontainer-isolation) names no memory limit; measured: sections can be made in both | - |
| Blocking the system call | - | - | **No means found.** The policy we use blocks only Win32k calls. Making sections belongs to the base system calls | A driver could; that needs administrator rights |
| Denying section creation by access rights | - | - | **No.** Microsoft: the handle `CreateFileMapping` returns ["has full access to a new file mapping object"](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-createfilemappinga). An unnamed section has no parent object to deny | Not tested with an emptied default access list |
| Large pages, locked memory | Already denied | - | These need [`SeLockMemoryPrivilege`](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-createfilemappinga), which the page process lacks | - |
| Memory partition (a separate pool of memory for a job) | **No**: `NtCreatePartition` refused with "privilege not held" (measured) | Undocumented | Would, probably | Needs rights we do not have |
| Silo (the job type behind containers) | Not settled: our one plain attempt failed with "invalid parameter" | Undocumented | No memory limit of its own found | - |
| Processor limit for the job | Yes | - | **No** (estimated): taking the commit is one short call | Would slow real pages |
| **The browser reads and ends** (`GetProcessMemoryInfo`), used today once a second | Yes | See [Reading it](#does-sharedcommitusage-read-correctly) | Ends it afterwards | 0.6 microseconds a reading (measured) |
| **Windows' own low-commit events** (`\KernelObjects\HighCommitCondition`, `MaximumCommitCondition`) | Yes: a normal user could open them (measured) | [Vista](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/standard-event-objects) (documented for drivers) | Tells when the *whole computer* is short, whoever caused it | A waiting thread costs almost nothing. Not seen firing here |

### What the undocumented total limit does and does not stop

The field appears in [System Informer's headers](https://github.com/winsiderss/systeminformer/blob/165802f83583b1378a5c6e0bc370a8ef8415504d/phnt/include/ntpsapi.h#L4285-L4294) (`JOBOBJECT_EXTENDED_LIMIT_INFORMATION_V2`), without the flag that turns it on. We found the flag by trying each bit and reading the limit back. All of this is **measured** with a limit of 512 MiB under LPAC:

| The page process | Result |
|---|---|
| makes and maps sections of 64 MiB | Stopped at 448 MiB, error 1455 (commit limit) |
| makes and maps one section of 1,024 MiB, or only 64 MiB of it | Mapping refused; the section itself still exists and takes 1,024 MiB of the computer's commit |
| makes one section of 1,400 MiB and never maps it | **Not stopped** |
| makes a *reserved* section (`SEC_RESERVE`), maps it, then commits it piece by piece | **Not stopped**: 1,024 MiB written |
| makes sections and gives them to another page process | **Not stopped**, 512 MiB with both processes limited to 256 MiB |
| takes its own memory in pieces of 64 MiB | Stopped at 448 MiB |

It also works when set on a running process, and then the job's completion port gets `JOB_OBJECT_MSG_JOB_MEMORY_LIMIT`. Memory the *browser* gives the page process is never refused at handover, but it should count when the page process maps it, so an honest page near the limit could fail to map its picture (that last step is estimated).

## How Chromium and Firefox limit a page process

**Chromium** (at [`c9f2cb45b004`](https://github.com/chromium/chromium/tree/c9f2cb45b004d093540db30199d5554c46abe57f)), sourced:

- A renderer's job limit is ["up to 1 TB"](https://github.com/chromium/chromium/blob/c9f2cb45b004d093540db30199d5554c46abe57f/sandbox/policy/win/sandbox_win.cc#L1106-L1145); most other sandboxed processes get [4 GB](https://github.com/chromium/chromium/blob/c9f2cb45b004d093540db30199d5554c46abe57f/sandbox/constants.h#L14-L20). It is the per-process job limit ([job.cc](https://github.com/chromium/chromium/blob/c9f2cb45b004d093540db30199d5554c46abe57f/sandbox/win/src/job.cc#L57-L62)), so it leaves out shared memory as ours does. The browser [ends the process](https://github.com/chromium/chromium/blob/c9f2cb45b004d093540db30199d5554c46abe57f/sandbox/win/src/broker_services.cc#L200-L210) when the limit is hit.
- Its sandbox design says of excessive memory use that the job ["can (but currently does not) prevent"](https://github.com/chromium/chromium/blob/c9f2cb45b004d093540db30199d5554c46abe57f/docs/design/sandbox.md) it.
- When the computer runs out of commit, it ends *another* process and tries again: a [policy](https://github.com/chromium/chromium/blob/c9f2cb45b004d093540db30199d5554c46abe57f/chrome/browser/performance_manager/policies/termination_target_policy.h) keeps the least important renderer above 100 MB ready as the one to end, so that the browser survives. [Shared memory creation](https://github.com/chromium/chromium/blob/c9f2cb45b004d093540db30199d5554c46abe57f/base/memory/platform_shared_memory_region_win.cc#L118-L150) uses it too, behind a feature switch.

**Firefox** (at [`b5b8c8bc9121`](https://github.com/mozilla-firefox/firefox/tree/b5b8c8bc91218839a01908264908d0899c57e06a)), sourced:

- Content processes get a [job at the strictest level](https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/security/sandbox/win/src/sandboxbroker/sandboxBroker.cpp#L1185-L1234), but `sandboxBroker.cpp` never sets a memory limit.
- The browser waits for Windows' low *physical* memory notification and then checks whether [commit is low](https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/xpcom/base/AvailableMemoryWatcherWin.cpp#L160-L174) ([200 MB](https://github.com/mozilla-firefox/firefox/blob/b5b8c8bc91218839a01908264908d0899c57e06a/modules/libpref/init/StaticPrefList.yaml#L1823-L1826) by default). If so, it frees memory in its own way.

Neither guards against a hostile page process taking memory fast. Our 1 GiB check is already stricter than both.

## How fast, and what does a faster check cost?

**Taking memory**, measured under LPAC, three runs each:

| What | Speed |
|---|---|
| Reserve 1,400 MiB of the computer's commit with one section, nothing written | 16 to 29 microseconds (one earlier run took 525) |
| Write shared memory, 1 thread | 3.8 to 3.9 GiB a second |
| Write shared memory, 8 threads | 13 to 14 GiB a second |
| Own memory up to the job limit, 8 threads | 960 MiB in 14 to 32 ms, then the job stops it |

**Ending it** takes about 1 ms when nothing was written and 85 to 95 ms for 1 GiB of written shared memory. All of it was given back.

**Checking**, with a limit of 256 MiB and 8 threads writing:

| Check every | In use when noticed | Noticed after | Ended after |
|---|---|---|---|
| 100 ms | 1,403 MiB (near the test's own cap of 1,500) | 100 ms | 224 ms |
| 20 ms | 342 MiB | 20 ms | 49 ms |
| 1 ms (really about 1.5 ms) | 265 MiB | 16 ms | 36 ms |
| without pause | 257 MiB | 15 ms | 39 ms |

These are single runs. At this speed the present check could let about 14 GiB be written within its second (estimated; on this 32 GiB computer other programs would be paged out).

**Cost** (measured on one waiting page process): a reading takes 0.6 to 0.7 microseconds. A thread that sleeps and reads used:

| Asked for | Got | Processor cycles a second | Share of one 4 GHz core (estimated) |
|---|---|---|---|
| 100 ms | 10 a second | 0.6 million | under 0.02% |
| 10 ms | 97 a second | 3 to 6 million | 0.1 to 0.15% |
| 1 ms | 660 to 680 a second | 22 to 28 million | 0.6 to 0.7% |

Twenty page processes would add about 12 microseconds a round. Battery use was not measured.

**Today's check can also come late.** It runs in `PageProcess::check`, called from `pump` on the browser's own thread (sourced: `page-bridge/src/host.rs`). If that thread is busy, nobody ends the process.

## Does `SharedCommitUsage` read correctly?

Yes on build 26300. **Measured** from the browser's side, the same under LPAC and a standard AppContainer:

| State of a 256 MiB section in the page process | Reading |
|---|---|
| Handle only, never mapped or written | 256 MiB |
| Mapped, then written | 256 MiB |
| View only, handle closed | 256 MiB |
| Neither | 0 |
| Reserved, nothing committed | 0 |
| Reserved, 128 MiB committed | 128 MiB |
| One 64 MiB section mapped twice | counted once |

So it sees both ways around the total limit. A section handed to another process and closed is counted only for the receiver, and a section two processes hold counts in full for both. The first means a limit per process can be spread over several; the second means a sum counts our shared fonts many times.

**Versions**, sourced: [Windows 10 22H2 or Windows 11 22H2 with the September 2023 update](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex2). On an older Windows our code gets either an error or a zero, and `Child::memory` treats neither as a problem (**estimated** from the code): the check would silently stop counting shared memory.

**An older, documented reading:** [`APP_MEMORY_INFORMATION.TotalCommitUsage`](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/ns-processthreadsapi-app_memory_information), "private plus shared commit", from Windows 10 version 1511. Measured: it also showed 1,025 MiB for a 1,024 MiB section that was never mapped.

The undocumented job counter `JobObjectSharedCommit` always read 0 here and is no use.

## Found on the way

All **measured**:

- **A page process can open another one**, to duplicate handles and to write its memory, under LPAC and AppContainer. Every page process has the same AppContainer (`RustBrowser.PageProcess`). A page that breaks the engine in one tab could therefore take over a page of another site. It could not open the browser process (error 5).
- **Two page processes can share a named section** (`Local\...`), for the same reason: a way for two sites to talk.
- **A page process can write files in its container's own folder** (a 4 KiB test file, removed again). The folder is the same for all page processes and stays after they end. This allows filling the disk and leaving data for another site.

Microsoft says an AppContainer keeps an app from ["influencing, or being influenced by, other application processes"](https://learn.microsoft.com/en-us/windows/win32/secauthz/appcontainer-isolation), so a container for each page process should close all three between sites. That was not tested.

## Recommendations

1. **Give each page process an AppContainer of its own** (or one per site and tab), before real sites open. Decide with it what happens to the container's folder. This is needed for site isolation, and it also stops handing memory to another page process.
2. **Move the memory check to a thread of its own that ends the process itself**, every 10 ms, one thread for all page processes. It should take no locks the browser's thread holds and allocate nothing.
3. **Keep the job limit** as it is for the page process's own memory.
4. **Add a last defence for the whole computer:** wait on the high-commit event and end the page process that uses most, as Chromium does when commit runs out.
5. **Make a wrong reading an error.** The browser gives every page process the fonts as shared memory, so a reading below their size means this Windows does not report it. Then use `TotalCommitUsage`, or do not open the page.
6. **Do not rely on the undocumented total limit.** It adds little against someone who knows its gaps, and could refuse an honest page its picture.
7. **Accept what is left, in writing:** a page that has already broken the engine can hold the computer's free commit for roughly 10 to 20 ms (estimated), or write some hundred MiB, before it ends. Other programs may see a failed allocation in that time. It gains no access to anything.

## Not verified

- Any Windows version other than 11 build 26300, including the oldest we support, and what our code reads there.
- What really happens when a page process takes *all* free commit: whether other programs fail, whether Windows grows the page file, and whether the browser's checking thread still gets to run. Tests stayed under 1.5 GiB.
- Whether separate AppContainers stop page processes from opening each other, and what making and removing many of them costs.
- The low-commit events firing, and how early.
- Section creation with an emptied default access list; silos beyond one attempt; Windows' older pool quotas, which can affect the whole user session and were left alone on purpose.
- Other kernel memory. 200,000 events were allowed under a 64 MiB total limit and took about 15 MiB of commit, seen neither by the job nor by our reading. How far this goes was not tried.
- Checks with many page processes at once, on a busy computer, on battery, or on a slower processor.
- Whether Edge changes Chromium's limits (its source is closed).

## How it was measured

On 2026-12-21, on Windows 11 Pro build 26300 with 32 GiB of memory, without administrator rights. A throwaway program (not in the repository) used an unchanged copy of the lockdown in `page-bridge/src/windows.rs` from `main` at `f244068`, apart from settable job limits and public handles, and ran its own test code as the page process. Each page process first confirmed that it was refused the file it must not open. Every test needed 8 GiB of free memory and commit to start, stopped at 1.5 GiB, ran alone and ended its processes. Other work was running on the computer, so times are approximate.
