# Keeping page processes apart: a container for each

Prototype for [How are page processes kept apart from each other?](https://github.com/Niithursan/RustBrowser/issues/192), 2026-12-21. Throwaway code, never merged. It answers whether an AppContainer for each page process stops one from reaching another, and what that costs.

`src/win.rs` is `page-bridge/src/windows.rs` from `main` at `f244068` with a settable container name and a hook before the paused process runs. `src/bin/page.rs` stands in for a page process that was taken over: it tries what `src/main.rs` asks for. Run it with `cargo build --release`, then `target/release/iso.exe` (well under a minute). It makes containers named `Iso192.*` and deletes them.

## Results

Measured on Windows 11 Pro build 26300 without administrator rights. LPAC and the standard AppContainer gave the same answers.

| One page process tries to | One shared container (today) | A container each | A container each, deleted while the process is paused |
|---|---|---|---|
| open another page process (write its memory, take its handles, end it, change its access list) | opened | refused (5) | refused (5) |
| find another's named memory | opened | refused (2; 5 by its full path) | refused (2; 5 by its full path) |
| write in its own container folder | written | written | refused (3): there is no folder |
| write in the other's container folder | written (it is the same one) | refused (5) | refused (3): there is no folder |
| write in the temp folder or `LocalLow` | refused (5) | refused (5) | refused (5) |
| open the browser process | refused (5) | refused (5) | refused (5) |

- **Windows needs the container's profile to start a process.** With a container name that has no profile, starting fails with error 2.
- **It does not need it afterwards.** `DeleteAppContainerProfile` succeeded while the process was paused, before any of its code ran. The process then started and answered. The profile's folder and its registry entries under `HKCU\...\AppContainer` were gone; the registry was checked in an earlier version of this program, for a running process.
- **Reliability:** 200 starts, 20 at a time, each with its own container deleted while paused, under each lockdown: no errors, no container left behind. An earlier version also started 200 processes in one container while three threads made and deleted others: no errors.

| Step (LPAC, 50 runs) | Median | Longest |
|---|---|---|
| make a container | 8.0 ms | 15.0 ms |
| start in a new container, to the first answer | 10.1 ms | 14.1 ms |
| delete it | 4.7 ms | 5.5 ms |
| start in the shared container, to the first answer | 6.6 ms | 11.3 ms |

So a container of its own adds about 16 ms to a start. The test program is much smaller than the page program, so the start times themselves do not carry over.

## Not tested

- Windows versions other than build 26300.
- The real page program with a deleted profile.
- A browser crash between making and deleting a container, and clearing up after it.
- Whether a page process without a profile can still write to a registry key, and other places than those in the table.
- A network process: its certificate checks may need the folder.
- Antivirus or another program holding the folder while it is deleted.
