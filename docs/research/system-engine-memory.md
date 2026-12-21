# How much memory the system engine uses for each listed site

Research notes for issue #181, measured 2026-12-21 on the owner's PC. This note gives numbers to set the own engine's memory budget beside; it does not set the budget (issue #188 does). All numbers are MiB (1,048,576 bytes), the median of 3 independent runs with the lowest and highest in brackets.

## Short answer

WebView2 159.0.4402.72, Windows 11, a 1200 x 820 window at scale 1, the page shown on its own (no toolbar view, no extension):

- **Shared cost before any website:** one WebView2 view showing `about:blank` takes **135 MiB private memory** (134-138) across six processes: GPU process 65, browser process 32, the blank page's renderer 18, network, storage and crash reporting together 21. Working set adds up to 287 MiB, but that sum counts shared pages more than once; private working set is 61 MiB.
- **First tab of a site** (the blank page replaced by the site): **+36 to +118 MiB private**. Most is the site's renderer process (23 to 92 MiB) and a GPU process that grows by 29 to 48 MiB once a real page is drawn.
- **Each further tab** (a second tab with the same page, the first now hidden): **+24 to +106 MiB private**, almost all of it the new tab's own renderer (21 to 96 MiB); the GPU process grows by about 5 to 7 MiB and the browser process by about 2.
- **Scripts off barely changes small pages** (within 1 to 5 MiB). Wikipedia is the exception both ways: with scripts off it loads every picture at once (74 pictures instead of 19, because lazy loading is turned off without scripts) and its first tab costs **more** (118 against 97), while a further tab costs less (89 against 106) because no script code is held.
- **Eight different sites in eight tabs:** **508 MiB** private with scripts off (500-527), **535 MiB** with scripts on (522-552). Asking WebView2 to suspend the seven hidden tabs gave back only 3 to 8 MiB.
- **uBlock Origin**, which the real browser runs in every website view, adds about **110 MiB** private to the one-tab Wikipedia total (366 against 256 with scripts off, 345 against 234 with scripts on), mainly its own extension process (70 to 77 MiB) and a larger browser process.

| Site (page) | Scripts | One tab, all processes | First tab adds | Each further tab adds | Site's renderer |
| --- | --- | ---: | ---: | ---: | ---: |
| Wikipedia (Japan) | off | 256 (252-256) | 118 (116-120) | 89 (87-90) | 83 |
| | on | 234 (230-236) | 97 (95-98) | 106 (105-107) | 91 |
| Hacker News (front page) | off | 180 (179-181) | 45 (44-46) | 24 (22-29) | 25 |
| | on | 181 (180-181) | 45 (44-45) | 29 (24-32) | 24 |
| LWN (front page) | off | 185 (184-185) | 49 (48-49) | 31 (29-32) | 24 |
| | on | 185 (183-185) | 49 (49-49) | 31 (30-32) | 24 |
| Project Gutenberg (illustrated book) | off | 250 (249-252) | 114 (113-115) | 39 (39-40) | 92 |
| | on, 5 runs | 249 (248-250) | 114 (113-115) | 42 (40-72) | 92 |
| Project Gutenberg (book page) | off | 180 (180-181) | 44 (44-46) | 34 (31-34) | 25 |
| | on | 181 (181-183) | 43 (43-48) | 29 (28-31) | 26 |
| GOV.UK (front page) | off | 189 (188-192) | 53 (53-54) | 33 (32-33) | 28 |
| | on | 194 (194-194) | 59 (58-59) | 36 (36-36) | 31 |
| Rust blog (Rust 1.100.0 post) | off | 199 (199-199) | 63 (62-63) | 34 (34-37) | 29 |
| | on | 198 (197-198) | 63 (62-63) | 36 (35-36) | 29 |
| lite.cnn.com (front page) | off | 171 (170-174) | 36 (36-37) | 30 (29-31) | 23 |
| | on | 173 (172-174) | 36 (36-37) | 30 (29-32) | 24 |
| danluu.com (slow-device post) | off | 179 (178-180) | 44 (43-44) | 34 (33-36) | 28 |
| | on | 180 (180-180) | 43 (43-45) | 33 (33-36) | 28 |

Private memory (commit charge, `PrivateUsage`) summed over every process WebView2 started for the harness. "One tab" includes the 135 MiB shared cost. "Site's renderer" is the private memory of the renderer process holding the page, with one tab.

## Pages

The addresses are those of the #177 survey of the same sites, so that the two notes describe the same pages. The page is the one served on 2026-12-21; it will change.

| Site | Address |
| --- | --- |
| Wikipedia | https://en.wikipedia.org/wiki/Japan |
| Hacker News | https://news.ycombinator.com/ |
| LWN | https://lwn.net/ |
| Project Gutenberg | https://www.gutenberg.org/cache/epub/1342/pg1342-images.html (Pride and Prejudice, HTML with 164 pictures) and https://www.gutenberg.org/ebooks/1342 (its book page) |
| GOV.UK | https://www.gov.uk/ |
| Rust blog | https://blog.rust-lang.org/2026/11/12/Rust-1.100.0/ |
| lite.cnn.com | https://lite.cnn.com/ |
| danluu.com | https://danluu.com/slow-device/ |

The illustrated Gutenberg book is an extreme: 164 pictures that decode to 439 MiB and a page 168,718 pixels tall. Chromium decodes only the pictures near the screen, so its renderer held 92 MiB, and that fell to 65 MiB within about a minute (see "How long to wait"). The book page is the ordinary Gutenberg page and is listed for that reason.

## Other results

### Working set and private working set

Working set summed over processes counts pages shared between processes (code of the WebView2 DLLs, mostly) once per process, so it overstates; private working set does not, but leaves out memory that is committed and paged out. Median of 3, MiB:

| Site | Scripts | One tab: working set | One tab: private working set | Further tab adds: working set | Further tab adds: private working set |
| --- | --- | ---: | ---: | ---: | ---: |
| `about:blank` only | either | 287 | 61 | | |
| Wikipedia | off / on | 402 / 418 | 138 / 147 | 132 / 148 | 73 / 87 |
| Hacker News | off / on | 329 / 334 | 73 / 74 | 58 / 61 | 15 / 15 |
| LWN | off / on | 331 / 333 | 74 / 75 | 62 / 62 | 17 / 17 |
| Gutenberg, illustrated book | off / on | 402 / 403 | 144 / 144 | 70 / 72 | 26 / 28 |
| Gutenberg, book page | off / on | 334 / 337 | 74 / 77 | 67 / 64 | 20 / 16 |
| GOV.UK | off / on | 331 / 337 | 78 / 80 | 67 / 71 | 20 / 22 |
| Rust blog | off / on | 336 / 339 | 79 / 79 | 65 / 67 | 20 / 21 |
| lite.cnn.com | off / on | 318 / 322 | 71 / 72 | 58 / 58 | 16 / 16 |
| danluu.com | off / on | 329 / 333 | 76 / 78 | 65 / 64 | 20 / 19 |

Spreads were within 4 MiB of the median except the Gutenberg further tab (see below). The JSON results also hold `SharedCommitUsage` per process (shared memory a process made, such as the GPU process's surfaces): 40 MiB before any website, 51 to 52 with one site, about 16 to 25 more per further tab.

### Eight sites in eight tabs

One run opened the eight sites one after another, each in a new tab (the earlier ones hidden, as the browser hides background tabs), in three rotated orders. After the eighth, `TrySuspend` was called on the seven hidden tabs.

| | Scripts off | Scripts on |
| --- | ---: | ---: |
| `about:blank` only | 135 (135-135) | 136 (136-137) |
| Eight tabs, private | 508 (500-527) | 535 (522-552) |
| Eight tabs, private working set | 296 (290-298) | 315 (309-321) |
| Eight tabs, working set | 885 (879-887) | 914 (906-923) |
| of which the eight renderers, private | 290 (280-291) | 306 (297-309) |
| of which the GPU process, private | 151 (150-166) | 157 (154-171) |
| of which the browser process, private | 47 (46-47) | 47 (47-48) |
| Seven hidden tabs suspended, private | 505 (497-520) | 527 (515-545) |

What each site added when it arrived, median and range over the three orders (MiB, private; scripts off / on): Wikipedia 109 / 93, Hacker News 20 / 48, LWN 35 / 39, Gutenberg illustrated book 102 / 103, GOV.UK 10 / 11, Rust blog 51 / 50, lite.cnn.com 24 / 23, danluu.com 28 / 28. These depend on the order more than the one-site numbers do (a GOV.UK tab arriving after Gutenberg adds little because the hidden book has just given up decoded pictures, for example), so use the one-site table for budgets.

### How long to wait

Each measurement waits until the page has finished loading and the private memory of all processes together has stayed within 1% (at least 3 MiB) for 10 seconds, at least 15 seconds after the load step and at most 75; every measurement here settled, mostly at 16 seconds. A longer hold, one tab for 3 minutes (private, all processes):

- Wikipedia: 256 at 24 seconds after loading, 246 after 3 minutes (scripts off); 232 then 222 (scripts on).
- Gutenberg illustrated book: 252 at 18 seconds, 221 at 53 seconds, then 218 to 3 minutes, scripts on or off: Chromium drops decoded pictures it no longer needs, after a delay.

So the one-tab numbers are what a reader sees in the first minute; after a few minutes they are up to 10 MiB lower, and up to 34 MiB lower for the picture-heavy book. The same picture dropping explains the Gutenberg further-tab range: when the second tab was measured 42 seconds after the first was hidden, the hidden first tab had already dropped its pictures (+40 MiB); after 24 seconds it had not (+70 MiB). Two extra runs gave one of each.

### uBlock Origin

The real browser adds uBlock Origin 1.77.2 to every website view. The same Wikipedia runs with the copy in `third_party/ublock-origin` added to the harness's profile (3 runs after one to settle its first start):

| | Scripts off | Scripts on |
| --- | ---: | ---: |
| `about:blank` only | 325 (322-338) | 337 (331-374) |
| One Wikipedia tab | 366 (337-366) | 345 (343-370) |
| Further Wikipedia tab adds | 80 (77-81) | 89 (83-97) |

Without it: 135, 256 and 89 (off); 136, 234 and 106 (on). In a one-tab run with uBlock Origin the browser process held about 71 MiB (32 without), the extension's own process 70 to 77 MiB, and the GPU process 81 to 110 MiB. The blank-page number is less steady with uBlock Origin, because the extension is still starting.

### Replayed pages against live pages

Before the replay was set up (see Method), every site was also loaded live in the same harness. The site's renderer then held (private, scripts on, live / replayed median): Wikipedia 94 / 91, Hacker News 24 / 24, LWN 23 / 24, GOV.UK 32 / 31, Rust blog 30 / 29, lite.cnn.com 23 / 24, danluu.com 27 / 28; the illustrated Gutenberg book 108 live (scripts on, first live run) and 92 replayed. The Gutenberg difference was not looked into.

## Method

**Machine:** AMD Ryzen 5 5600 (12 logical processors), 32 GB, NVIDIA GeForce RTX 3060 Ti, Windows 11 Pro 10.0.26300, two 1920 x 1080 displays at 100% (scale 1), the Ultimate Performance power plan. WebView2 Runtime 159.0.4402.72 (Evergreen, the system's). Rust 1.99.1. Other agents were running small builds on the same computer during the runs; spreads stayed within a few MiB and the one outlier (the Gutenberg further tab) was run twice more and explained above.

**Harness:** a small standalone program (source below) built outside the repository with the versions in the browser's `Cargo.lock`: wry 0.57.4, webview2-com 0.39.1, windows 0.62.2, winit 0.30.13. It opens one winit window of 1200 x 820 logical pixels (the browser's default window size), always on top and not activated, on the second display, and builds every view as the browser's `engine.rs` builds a website view: no extra browser arguments (`with_additional_browser_args("")`), autoplay off, zoom keys on, clipboard off, browser extensions enabled, not focused. Each view fills the window. A further tab is a new view in the same window and WebView2 environment, shown while the earlier ones are hidden with `set_visible(false)`, as the browser does. Scripts off is `ICoreWebView2Settings::SetIsScriptEnabled(false)` on the view before its first navigation; a test page showed that page scripts did not run and that `<noscript>` content was shown. The user data folder is a new folder in the scratch directory, one for scripts on and one for scripts off, kept for all runs of that setting (so caches and site storage are warm, as in daily use); the owner's profile was never used.

**What differs from the real browser:** no toolbar view (the browser's toolbar is another WebView2 view, in its own InPrivate profile of the same environment, so it adds at least a renderer process); no uBlock Origin except in its own runs; none of the browser's own scripts and handlers (its form helper in its own script world, permission, download and navigation handlers); the page fills the whole window, where the browser's page area is smaller by the toolbar; tabs sleep only when asked here, where the browser lets hidden tabs sleep after a delay; `--host-resolver-rules` is set during replay (below).

**Counting processes:** once a second the harness lists its own descendants (Toolhelp snapshot; a parent number counts only if the parent is older than the child, so a reused process number cannot join) and reads `GetProcessMemoryInfo` with `PROCESS_MEMORY_COUNTERS_EX2`: `PrivateUsage` (private), `WorkingSetSize`, `PrivateWorkingSetSize` and `SharedCommitUsage`. The harness process itself is left out. Each process's type comes from its command line (`--type`, `--utility-sub-type`, `--extension-process`), and which page each renderer holds from `ICoreWebView2Environment13::GetProcessExtendedInfos`. A measurement is the median of each sum over the last 10 seconds; the per-process figures are the last sample. Only the processes the harness started are counted, so the owner's Edge or browser, if open, is not.

**Settling:** described under "How long to wait".

**Loading without asking the sites again.** Project Gutenberg's terms ask for human users only, Hacker News asks robots to wait 30 seconds between requests, and Wikimedia answers quick repeated requests with 429. So every measured run answered every request from saved copies of the pages, inside WebView2 (`WebResourceRequested` with a response made by `CreateWebResourceResponse`), with `--host-resolver-rules="MAP * ~NOTFOUND"` so that nothing reached the network; an address with no saved copy got a 404 and was recorded. The copies came from the #177 survey's saved responses (every page and the files it requests with scripts off, recorded the same day) and from two recording runs of this harness with scripts on (`WebResourceResponseReceived` and `GetContent`): one load of each site but Gutenberg, and two more of the Wikipedia page in a fresh profile at least 30 seconds apart, because MediaWiki asks for different script bundles on a first visit and a later one. Gutenberg was not loaded again for the measured runs. Recorded responses keep their status and headers except `Content-Encoding`, `Content-Length`, `Transfer-Encoding` and `Set-Cookie`; WebView2 gave 22 of them without a content type, which was added from the survey's copy or the file name. The only requests left unanswered were analytics: Cloudflare's beacon script on danluu.com and Wikimedia's event posts (up to 20 in a run). The live loads before this, and their comparison, are under "Replayed pages against live pages".

**Runs:** each one-site run starts the harness with a new process tree, shows `about:blank` and measures, loads the site in the same view and measures, opens the same address in a second tab and measures. Order: the nine pages rotated between repeats, scripts on and off alternating which goes first. In all, 54 one-site runs, 2 extra Gutenberg runs, 6 eight-tab runs, 4 three-minute holds, 8 uBlock Origin runs (2 discarded as the extension's first start), and 2 warming runs (discarded). Every page loaded with HTTP 200 and was reported `visible` by the page itself.

Example steps for one run (`webview-memory PROFILE OUT.json on|off EXTENSION|- STEP...`):

```text
go=about:blank measure=0 go=https://lwn.net/ measure=1 new=https://lwn.net/ measure=2
go=about:blank measure=0 go=SITE1 measure=1 new=SITE2 measure=2 ... new=SITE8 measure=8 sleep measure=asleep
```

Results are JSON files in the scratch directory (not in the repository), one per run, with every sample of the private sum and each process's figures, type and pages.

## Not verified

- Only this PC, this WebView2 version, scale 1 and a 1200 x 820 window; other sizes, display scales, graphics drivers and the software-only drawing path were not measured. The GPU process is a quarter to a third of every total and is likely to differ most.
- The whole browser (toolbar view, its scripts and uBlock Origin together) was not measured; the toolbar's cost is estimated above only by what it is.
- Pages were not scrolled or clicked; a reader scrolling the Wikipedia article or the book would make Chromium decode more pictures and draw more tiles.
- Memory after more than 3 minutes, and how the browser's own sleeping of hidden tabs (after its delay) changes the eight-tab total, beyond the one `TrySuspend`.
- Replayed pages leave out analytics requests and anything a script asks for only now and then; for Wikipedia with scripts on the replay is of two recorded visits, not of the live site. The live and replayed renderer figures agree within 3 MiB except the Gutenberg book.
- Why scripts off makes Wikipedia load all its pictures was not traced in Chromium's code; the HTML standard's lazy loading steps turn lazy loading off when scripting is disabled ([HTML, "will lazy load element steps"](https://html.spec.whatwg.org/multipage/urls-and-fetching.html#will-lazy-load-element-steps)), which matches the 74 against 19 pictures seen.
- The order of tabs changes what each one adds in the eight-tab runs; only three orders were run.
- `SharedCommitUsage` is reported but not included in the private totals; whether to count it in a budget is for #188.

## Harness source

<details>
<summary><code>Cargo.toml</code> and <code>src/main.rs</code></summary>

```toml
[package]
name = "webview-memory"
version = "0.0.0"
edition = "2024"
publish = false
[dependencies]
wry = "=0.57.4"
winit = "=0.30.13"
webview2-com = "=0.39.1"
serde_json = "1"
windows = { version = "=0.62.2", features = ["Win32_Foundation", "Win32_System_Com", "Win32_UI_Shell", "Win32_System_ProcessStatus", "Win32_System_Threading", "Win32_System_Diagnostics_ToolHelp"] }
[workspace]
```

```rust
//! Measures WebView2's memory. Usage:
//! webview-memory PROFILE OUT.json on|off EXTENSION|- STEP...
//! STEP: go=URL (load in the shown tab), new=URL (load in a new tab, hiding the
//! others), sleep (TrySuspend hidden tabs), measure=NAME (wait until settled, record).
//! RECORD=DIR saves every response. REPLAY=DIR;DIR answers every request from such
//! folders (the first that has the address; otherwise 404) and turns name lookup off,
//! so that nothing reaches the network.
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::{Duration, Instant}};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{Win32::{Foundation::*, System::{Com::IStream, Diagnostics::ToolHelp::*, ProcessStatus::*, Threading::*}, UI::Shell::SHCreateMemStream}, core::{BOOL, HSTRING, Interface, PWSTR}};
use winit::{application::ApplicationHandler, dpi::{LogicalSize, PhysicalPosition}, event::WindowEvent, event_loop::{ActiveEventLoop, ControlFlow, EventLoop}, platform::windows::WindowAttributesExtWindows, window::{Window, WindowId, WindowLevel}};
use wry::{Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

const MIB: f64 = 1048576.0;
const LEAST: Duration = Duration::from_secs(15); // after the last load finished
const MOST: Duration = Duration::from_secs(75);
const WINDOW: usize = 10; // seconds that must be steady

#[link(name = "ntdll")]
unsafe extern "system" { fn NtQueryInformationProcess(p: HANDLE, class: u32, info: *mut u8, len: u32, got: *mut u32) -> i32; }

fn round(x: f64) -> f64 { (x * 100.0).round() / 100.0 }

struct Proc { pid: u32, kind: String, private: f64, working: f64, private_working: f64, shared_commit: f64 }

/// The process's type from its command line (`--type`, `--utility-sub-type`).
fn kind(h: HANDLE) -> String {
    let mut b = vec![0u64; 8192];
    let mut got = 0;
    // ProcessCommandLineInformation: a UNICODE_STRING followed by its text.
    if unsafe { NtQueryInformationProcess(h, 60, b.as_mut_ptr().cast(), (b.len() * 8) as u32, &mut got) } < 0 { return "?".into(); }
    let line = unsafe {
        let len = *(b.as_ptr() as *const u16) as usize / 2;
        String::from_utf16_lossy(std::slice::from_raw_parts((b.as_ptr() as *const u8).add(16) as *const u16, len))
    };
    let arg = |n: &str| line.split_once(n).map(|x| x.1.split([' ', '"']).next().unwrap().to_owned());
    let mut k = arg("--type=").unwrap_or("browser".into());
    if let Some(s) = arg("--utility-sub-type=") { k = format!("{k}:{s}"); }
    if line.contains("--extension-process") { k += ":extension"; }
    k
}

/// Every living descendant of this process. A parent number is trusted only
/// when the parent is older than the child, so reused numbers cannot join.
fn tree() -> Vec<Proc> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).unwrap();
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut all = vec![];
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok { all.push((e.th32ProcessID, e.th32ParentProcessID)); ok = Process32NextW(snap, &mut e).is_ok(); }
        let _ = CloseHandle(snap);
        let born = |h| { let mut t = [FILETIME::default(); 4]; let [a, b, c, d] = &mut t;
            GetProcessTimes(h, a, b, c, d).ok().map(|_| ((a.dwHighDateTime as u64) << 32) | a.dwLowDateTime as u64) };
        let mut known = HashMap::from([(std::process::id(), born(GetCurrentProcess()).unwrap())]);
        let mut out = vec![];
        loop {
            let mut more = false;
            for &(pid, parent) in &all {
                if known.contains_key(&pid) { continue; }
                let Some(&older) = known.get(&parent) else { continue };
                let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { continue };
                if let Some(b) = born(h).filter(|b| *b >= older) {
                    let mut m = PROCESS_MEMORY_COUNTERS_EX2 { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
                    if GetProcessMemoryInfo(h, (&raw mut m).cast(), m.cb).is_ok() {
                        known.insert(pid, b);
                        more = true;
                        out.push(Proc { pid, kind: kind(h), private: m.PrivateUsage as f64 / MIB, working: m.WorkingSetSize as f64 / MIB,
                            private_working: m.PrivateWorkingSetSize as f64 / MIB, shared_commit: m.SharedCommitUsage as f64 / MIB });
                    }
                }
                let _ = CloseHandle(h);
            }
            if !more { return out; }
        }
    }
}

/// Saved responses by address: file, status, headers.
type Store = HashMap<String, (std::path::PathBuf, i32, String)>;
fn store() -> Option<Rc<Store>> {
    let mut all = Store::new();
    for dir in std::env::var("REPLAY").ok()?.split(';') {
        for line in std::fs::read_to_string(format!("{dir}/index.jsonl")).unwrap().lines() {
            let v: Value = serde_json::from_str(line).unwrap();
            all.entry(v["url"].as_str().unwrap().into()).or_insert((format!("{dir}/{}", v["file"].as_str().unwrap()).into(), v["status"].as_i64().unwrap() as i32, v["headers"].as_str().unwrap().into()));
        }
    }
    Some(Rc::new(all))
}

unsafe fn replay(view: &WebView, store: Rc<Store>, shared: Rc<Shared>) -> windows::core::Result<()> { unsafe {
    let (core, env) = (view.webview(), view.environment());
    core.AddWebResourceRequestedFilter(&HSTRING::from("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
    core.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, a| {
        let Some(a) = a else { return Ok(()) };
        let mut u = PWSTR::null(); a.Request()?.Uri(&mut u)?; let u = take_pwstr(u);
        if !u.starts_with("http") { return Ok(()) }
        let r = match store.get(&u) {
            Some((file, status, headers)) => env.CreateWebResourceResponse(SHCreateMemStream(Some(&std::fs::read(file).unwrap())).as_ref(), *status, &HSTRING::from("OK"), &HSTRING::from(headers))?,
            None => { shared.missing.borrow_mut().push(u.chars().take(160).collect()); env.CreateWebResourceResponse(None, 404, &HSTRING::from("Not saved"), &HSTRING::new())? }
        };
        a.SetResponse(&r) })), &mut 0)
} }

unsafe fn record(view: &WebView, dir: String) -> windows::core::Result<()> { unsafe {
    view.webview().cast::<ICoreWebView2_2>()?.add_WebResourceResponseReceived(&WebResourceResponseReceivedEventHandler::create(Box::new(move |_, a| {
        let Some(a) = a else { return Ok(()) };
        let mut u = PWSTR::null(); a.Request()?.Uri(&mut u)?; let u = take_pwstr(u);
        let r = a.Response()?; let mut status = 0; r.StatusCode(&mut status)?;
        let mut headers = String::new();
        let it = r.Headers()?.GetIterator()?; let mut has = BOOL::default(); it.HasCurrentHeader(&mut has)?;
        while has.as_bool() {
            let (mut n, mut v) = (PWSTR::null(), PWSTR::null()); it.GetCurrentHeader(&mut n, &mut v)?;
            let (n, v) = (take_pwstr(n), take_pwstr(v));
            if !["content-encoding", "content-length", "transfer-encoding", "set-cookie"].contains(&n.to_lowercase().as_str()) { headers += &format!("{n}: {v}\r\n"); }
            it.MoveNext(&mut has)?;
        }
        let dir = dir.clone();
        r.GetContent(&WebResourceResponseViewGetContentCompletedHandler::create(Box::new(move |_, s: Option<IStream>| {
            let mut body = vec![];
            if let Some(s) = s { let mut b = vec![0u8; 65536]; loop { let mut n = 0; let _ = s.Read(b.as_mut_ptr().cast(), 65536, Some(&mut n)); if n == 0 { break } body.extend(&b[..n as usize]); } }
            use std::io::Write;
            let file = format!("{}.bin", std::fs::read_dir(&dir).unwrap().count());
            std::fs::write(format!("{dir}/{file}"), body).unwrap();
            writeln!(std::fs::OpenOptions::new().append(true).create(true).open(format!("{dir}/index.jsonl")).unwrap(), "{}", json!({"url": u, "status": status, "headers": headers, "file": file})).unwrap();
            Ok(()) })))
    })), &mut 0)
} }

type Frames = Rc<RefCell<Option<HashMap<u32, Vec<String>>>>>;
#[derive(Default)]
struct Shared { loading: RefCell<bool>, status: RefCell<Value>, facts: RefCell<Option<String>>, extension: RefCell<Option<String>>, missing: RefCell<Vec<String>> }

struct App { store: Option<Rc<Store>>, ctx: WebContext, scripts: bool, extension: String, out: String, steps: Vec<(String, String)>, at: usize, begun: bool,
    window: Option<Window>, tabs: Vec<WebView>, shared: Rc<Shared>, frames: Frames, since: Instant, samples: Vec<Vec<Proc>>, results: Vec<Value>, start: Instant, asked: bool, due: u64 }

const FACTS: &str = "(()=>{const r=performance.getEntriesByType('resource'),n=performance.getEntriesByType('navigation')[0]||{};return {visible:document.visibilityState,ready:document.readyState,width:innerWidth,height:innerHeight,scale:devicePixelRatio,page_height:document.documentElement.scrollHeight,elements:document.getElementsByTagName('*').length,title:document.title,pictures:[...document.images].filter(i=>i.complete&&i.naturalWidth).length,picture_mib:Math.round([...document.images].reduce((s,i)=>s+(i.complete?i.naturalWidth*i.naturalHeight*4:0),0)/10485.76)/100,frames:frames.length,requests:r.length,html_bytes:n.decodedBodySize,ran:document.documentElement.dataset.ran||''}})()";

impl App {
    fn rect(&self) -> Rect { let s = self.window.as_ref().unwrap().inner_size(); Rect { position: PhysicalPosition::new(0, 0).into(), size: s.into() } }
    fn tab(&mut self) {
        let rect = self.rect();
        let view = WebViewBuilder::new_with_web_context(&mut self.ctx).with_additional_browser_args(if self.store.is_some() { "--host-resolver-rules=\"MAP * ~NOTFOUND\"" } else { "" }).with_autoplay(false)
            .with_hotkeys_zoom(true).with_clipboard(false).with_browser_extensions_enabled(true).with_focused(false).with_visible(false)
            .with_bounds(rect).build_as_child(self.window.as_ref().unwrap()).unwrap();
        unsafe {
            let core = view.webview();
            core.Settings().unwrap().SetIsScriptEnabled(self.scripts).unwrap();
            let s = self.shared.clone();
            core.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |_, a| {
                if let Some(a) = a {
                    let mut ok = BOOL::default(); a.IsSuccess(&mut ok)?;
                    let mut code = 0; a.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?.HttpStatusCode(&mut code)?;
                    *s.status.borrow_mut() = json!({"ok": ok.as_bool(), "http": code});
                }
                *s.loading.borrow_mut() = false; Ok(()) })), &mut 0).unwrap();
        }
        if let Some(store) = &self.store { unsafe { replay(&view, store.clone(), self.shared.clone()).unwrap() } }
        if let Ok(dir) = std::env::var("RECORD") { unsafe { record(&view, dir).unwrap() } }
        for t in &self.tabs { t.set_visible(false).unwrap(); }
        view.set_visible(true).unwrap();
        self.tabs.push(view);
    }
    fn go(&self, url: &str) { *self.shared.loading.borrow_mut() = true; self.tabs.last().unwrap().load_url(url).unwrap(); }
    /// Asks WebView2 which frames each process holds, and the shown page for its facts.
    fn ask(&self) {
        *self.frames.borrow_mut() = None; *self.shared.facts.borrow_mut() = None;
        let (f, s) = (self.frames.clone(), self.shared.clone());
        let view = self.tabs.last().unwrap();
        unsafe {
            view.environment().cast::<ICoreWebView2Environment13>().unwrap().GetProcessExtendedInfos(&GetProcessExtendedInfosCompletedHandler::create(Box::new(move |_, list| {
                let mut map = HashMap::new();
                if let Some(list) = list {
                    let mut n = 0; list.Count(&mut n)?;
                    for i in 0..n {
                        let p = list.GetValueAtIndex(i)?; let mut pid = 0; p.ProcessInfo()?.ProcessId(&mut pid)?;
                        let it = p.AssociatedFrameInfos()?.GetIterator()?; let mut names = vec![]; let mut has = BOOL::default(); it.HasCurrent(&mut has)?;
                        while has.as_bool() { let mut u = PWSTR::null(); it.GetCurrent()?.Source(&mut u)?; names.push(take_pwstr(u).chars().take(100).collect()); it.MoveNext(&mut has)?; }
                        map.insert(pid as u32, names);
                    }
                }
                *f.borrow_mut() = Some(map); Ok(()) }))).unwrap();
            view.webview().ExecuteScript(&HSTRING::from(FACTS), &ExecuteScriptCompletedHandler::create(Box::new(move |_, r| { *s.facts.borrow_mut() = Some(r); Ok(()) }))).unwrap();
        }
    }
    fn record(&mut self, name: &str, steady: bool) {
        let last = &self.samples[self.samples.len().saturating_sub(WINDOW)..];
        let median = |f: &dyn Fn(&Vec<Proc>) -> f64| { let mut v: Vec<f64> = last.iter().map(f).collect(); v.sort_by(f64::total_cmp); round(v[v.len() / 2]) };
        let sum = |g: fn(&Proc) -> f64| median(&move |s| s.iter().map(g).sum());
        let frames = self.frames.borrow(); let frames = frames.as_ref().unwrap();
        let list: Vec<Value> = last.last().unwrap().iter().map(|p| json!({"kind": p.kind, "frames": frames.get(&p.pid),
            "private": round(p.private), "working": round(p.working), "private_working": round(p.private_working), "shared_commit": round(p.shared_commit)})).collect();
        let facts: Value = serde_json::from_str(self.shared.facts.borrow().as_ref().unwrap()).unwrap();
        self.results.push(json!({"name": name, "at_seconds": self.start.elapsed().as_secs(), "waited_seconds": self.since.elapsed().as_secs(), "steady": steady, "load": *self.shared.status.borrow(), "page": facts, "not_saved": self.shared.missing.take(),
            "private": sum(|p| p.private), "working": sum(|p| p.working), "private_working": sum(|p| p.private_working), "shared_commit": sum(|p| p.shared_commit),
            "trace_private": self.samples.iter().map(|s| round(s.iter().map(|p| p.private).sum())).collect::<Vec<_>>(), "processes": list}));
        std::fs::write(&self.out, serde_json::to_string_pretty(&json!({"scripts": self.scripts, "extension": self.extension != "-", "scale": self.window.as_ref().unwrap().scale_factor(), "results": self.results})).unwrap()).unwrap();
    }
    fn tick(&mut self, el: &ActiveEventLoop) {
        if self.extension != "-" && self.shared.extension.borrow().is_none() { return; }
        let Some((verb, arg)) = self.steps.get(self.at).cloned() else {
            for t in self.tabs.drain(..) { let _ = unsafe { t.controller().Close() }; }
            return el.exit();
        };
        let now = Instant::now();
        match verb.as_str() {
            "go" => self.go(&arg),
            "new" => { self.tab(); self.go(&arg) }
            "sleep" => for t in &self.tabs[..self.tabs.len() - 1] { unsafe { t.webview().cast::<ICoreWebView2_3>().unwrap().TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, ok| { assert!(ok); Ok(()) }))).unwrap() } },
            "measure" => {
                if !self.begun { (self.begun, self.since, self.asked) = (true, now, false); self.samples.clear(); }
                self.samples.push(tree());
                let waited = self.since.elapsed();
                if *self.shared.loading.borrow() && waited < MOST { if waited > Duration::from_secs(60) { panic!("load did not finish") } self.samples.clear(); return; }
                let totals: Vec<f64> = self.samples.iter().rev().take(WINDOW).map(|s| s.iter().map(|p| p.private + p.shared_commit).sum()).collect();
                let (lo, hi) = totals.iter().fold((f64::MAX, 0f64), |(l, h), x| (l.min(*x), h.max(*x)));
                let steady = totals.len() == WINDOW && hi - lo <= (hi * 0.01).max(3.0);
                if waited < LEAST || !(steady || waited > MOST) { return; }
                if !self.asked { self.asked = true; self.ask(); return; }
                if self.frames.borrow().is_none() || self.shared.facts.borrow().is_none() { return; }
                self.record(&arg, steady); self.begun = false;
            }
            v => panic!("unknown step {v}"),
        }
        self.at += 1;
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        // The browser's own window size; the page area fills it (no toolbar here).
        let w = el.create_window(Window::default_attributes().with_title("WebView2 memory measurement").with_inner_size(LogicalSize::new(1200.0, 820.0))
            .with_position(PhysicalPosition::new(2000, 60)).with_active(false).with_skip_taskbar(false).with_window_level(WindowLevel::AlwaysOnTop)).unwrap();
        self.window = Some(w);
        self.tab();
        if self.extension != "-" {
            let s = self.shared.clone();
            unsafe { self.tabs[0].webview().cast::<ICoreWebView2_13>().unwrap().Profile().unwrap().cast::<ICoreWebView2Profile7>().unwrap().AddBrowserExtension(&HSTRING::from(&self.extension),
                &ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |r, _| { r?; *s.extension.borrow_mut() = Some("added".into()); Ok(()) }))).unwrap() }
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, e: WindowEvent) { if matches!(e, WindowEvent::CloseRequested) { el.exit() } }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.start.elapsed().as_millis() as u64 / 1000 >= self.due { self.due += 1; self.tick(el); }
        el.set_control_flow(ControlFlow::WaitUntil(self.start + Duration::from_secs(self.due)));
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let steps = a[4..].iter().map(|s| { let (v, x) = s.split_once('=').unwrap_or((s, "")); (v.to_owned(), x.to_owned()) }).collect();
    let now = Instant::now();
    let mut app = App { store: store(), ctx: WebContext::new(Some(a[0].clone().into())), out: a[1].clone(), scripts: a[2] == "on", extension: a[3].clone(), steps, at: 0, begun: false, window: None, tabs: vec![],
        shared: Default::default(), frames: Default::default(), since: now, samples: vec![], results: vec![], start: now, asked: false, due: 1 };
    EventLoop::new().unwrap().run_app(&mut app).unwrap();
}
```

</details>
