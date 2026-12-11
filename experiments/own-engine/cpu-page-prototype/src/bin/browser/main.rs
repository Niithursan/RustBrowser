//! PROTOTYPE for issue #105: a window that shows pages drawn by a locked-down process.
//! `browser` to try it by hand, `browser --measure` for the numbers. `--appcontainer`
//! uses a standard AppContainer instead of LPAC.
mod host;
mod launch;
mod measure;
use cpu_page_prototype::{engine::BACKGROUND, wire::*};
use host::*;
use launch::*;
use std::{
    mem::{size_of, zeroed},
    ptr,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, ProcessStatus::*},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

static HOST: OnceLock<Arc<Host>> = OnceLock::new();

const BUTTONS: [&str; 7] = [
    "Hang",
    "Crash",
    "Bad message",
    "Break buffer rule",
    "Scroll by itself",
    "1 or 2 buffers",
    "Start again",
];
const BUTTON: i32 = 132;

fn press(host: &Arc<Host>, button: usize) {
    static BAD: AtomicU32 = AtomicU32::new(0);
    if button == 6 {
        return host.restart(MemoryLimit::None);
    }
    let mut s = host.state.lock().unwrap();
    if !s.status.alive() {
        return;
    }
    match button {
        0 => s.fault(FAULT_HANG, 0),
        1 => s.fault(FAULT_CRASH, 0),
        2 => s.fault(
            FAULT_BAD_MESSAGE,
            BAD.fetch_add(1, Relaxed) % BAD_MESSAGES.len() as u32,
        ),
        3 => s.fault(FAULT_SCRIBBLE, 0),
        4 => {
            let on = !s.animating();
            s.animate(on)
        }
        _ => {
            s.buffers = 3 - s.buffers;
            if let Some(size) = s.size() {
                s.resize(size)
            }
        }
    }
}

/// Own memory and working set, in MiB.
pub fn memory(process: usize) -> (f64, f64) {
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = zeroed();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        K32GetProcessMemoryInfo(process as HANDLE, (&raw mut c).cast(), size);
        (
            c.PrivateUsage as f64 / 1048576.0,
            c.WorkingSetSize as f64 / 1048576.0,
        )
    }
}
pub const THIS: usize = usize::MAX;

unsafe fn paint(host: &Host, window: HWND) {
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let dc = BeginPaint(window, &mut ps);
        let mut client: RECT = zeroed();
        GetClientRect(window, &mut client);
        let (right, bottom) = (client.right, client.bottom);
        let fill = |left, top, right, bottom, color: u32| {
            let b = CreateSolidBrush(color);
            FillRect(
                dc,
                &RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
                b,
            );
            DeleteObject(b);
        };
        if ps.rcPaint.bottom > STRIP {
            let mut p = host.picture.lock().unwrap();
            let memory = CreateCompatibleDC(dc);
            let old = SelectObject(memory, p.bitmap as HGDIOBJ);
            // Limited to the page area; a picture of an older size stays at its own scale.
            BitBlt(dc, 0, STRIP, p.width, bottom - STRIP, memory, 0, 0, SRCCOPY);
            SelectObject(memory, old);
            DeleteDC(memory);
            fill(p.width, STRIP, right, bottom, BACKGROUND);
            fill(0, STRIP + p.height, right, bottom, BACKGROUND);
            GdiFlush();
            if p.steps.painted == 0 && p.bitmap != 0 {
                p.steps.painted = now();
                p.painted += 1
            }
            host.painted.notify_all();
        }
        if ps.rcPaint.top < STRIP {
            fill(0, 0, right, STRIP, 0x2A2420);
            SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
            SetBkMode(dc, TRANSPARENT as i32);
            let text = |x, y, color, s: &str| {
                let w: Vec<u16> = s.encode_utf16().collect();
                SetTextColor(dc, color);
                TextOutW(dc, x, y, w.as_ptr(), w.len() as i32);
            };
            for (i, name) in BUTTONS.iter().enumerate() {
                let x = 8 + i as i32 * (BUTTON + 6);
                fill(x, 8, x + BUTTON, 36, 0x4A423C);
                text(x + 8, 15, 0xFFFFFF, name);
            }
            let (status, buffers) = {
                let s = host.state.lock().unwrap();
                (s.status.clone(), s.buffers)
            };
            let last = "The last picture stays below.";
            let (color, line) = match &status {
                Status::Starting => (0xFFFFFF, "Starting the page process".into()),
                Status::Running => (0xA0F0A0, "The page process is running, locked down".into()),
                Status::Hung => (
                    0x80C0FF,
                    format!("The page gave no answer for 5 seconds and was ended. {last}"),
                ),
                Status::Crashed(c) => (
                    0x80C0FF,
                    format!("The page process crashed (code {c:#x}). {last}"),
                ),
                Status::Rejected(why) => (
                    0x80C0FF,
                    format!("The page process broke a rule ({why}) and was ended. {last}"),
                ),
            };
            text(10, 44, color, &line);
            let (st, w, h, mixed) = {
                let p = host.picture.lock().unwrap();
                (p.steps, p.width, p.height, p.mixed)
            };
            let total = if st.sent == 0 || st.painted == 0 {
                String::new()
            } else {
                format!(", wheel to window {:.1}", ms(st.painted - st.sent))
            };
            let page = host.process().map_or(0.0, |p| memory(p.handle).0);
            let line = format!(
                "{w}x{h}    ms: draw {:.1}, copy {:.1}, paint {:.1}{total}    {buffers} shared buffer(s), {:.0} MiB    own memory: browser {:.0}, page {page:.0} MiB    mixed pictures: {mixed}",
                ms(st.drawn - st.draw),
                ms(st.copied - st.arrived),
                ms((st.painted - st.copied).max(0)),
                SHARED_BYTES.load(Relaxed) as f64 / 1048576.0,
                memory(THIS).0,
            );
            text(10, 66, 0xD0D0D0, &line);
        }
        EndPaint(window, &ps);
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(host) = HOST.get() else {
            return DefWindowProcW(window, message, w, l);
        };
        match message {
            WM_PAINT => paint(host, window),
            WM_ERASEBKGND => return 1,
            WM_SIZE => {
                if w as u32 != SIZE_MINIMIZED {
                    host.state.lock().unwrap().resize(host.page_size());
                    host.redraw()
                }
            }
            WM_MOUSEWHEEL => host
                .state
                .lock()
                .unwrap()
                .scroll(-((w >> 16) as i16 as i32)),
            WM_LBUTTONDOWN => {
                let (x, y) = (l as i16 as i32, (l >> 16) as i16 as i32);
                let b = (x - 8) / (BUTTON + 6);
                if (8..36).contains(&y) && x >= 8 && (b as usize) < BUTTONS.len() {
                    press(host, b as usize);
                    host.redraw()
                }
            }
            WM_TIMER => {
                host.tick();
                let r = RECT {
                    left: 0,
                    top: 0,
                    right: 10_000,
                    bottom: STRIP,
                };
                InvalidateRect(window, &r, 0);
            }
            // Lets --measure make a window larger than the screen.
            WM_GETMINMAXINFO => {
                (*(l as *mut MINMAXINFO)).ptMaxTrackSize = POINT { x: 9000, y: 9000 }
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(window, message, w, l),
        }
        0
    }
}

fn main() {
    let has = |a: &str| std::env::args().any(|x| x == a);
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = wide("RustBrowserCpuPagePrototype");
        let instance = GetModuleHandleW(ptr::null());
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            ..zeroed()
        });
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("PROTOTYPE - CPU page from a locked-down process").as_ptr(),
            WS_OVERLAPPEDWINDOW,
            40,
            20,
            1216,
            820 + STRIP + 39,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        check(!window.is_null(), "window");
        let host = Arc::new(Host::new(
            window as usize,
            Sandbox::new(!has("--appcontainer")),
        ));
        HOST.set(host.clone()).ok();
        ShowWindow(window, SW_SHOW);
        SetTimer(window, 1, 250, None);
        if has("--measure") {
            let host = host.clone();
            std::thread::spawn(move || {
                let run = std::panic::AssertUnwindSafe(|| measure::run(&host));
                if std::panic::catch_unwind(run).is_err() {
                    println!("MEASURE FAILED")
                }
                PostMessageW(host.window as HWND, WM_CLOSE, 0, 0);
            });
        } else {
            host.restart(MemoryLimit::None);
        }
        let mut m: MSG = zeroed();
        while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if let Some(p) = host.process() {
            p.kill();
            p.exit_code(2000);
        }
        host.sandbox.clean();
    }
}
