//! PROTOTYPE. Runs every measurement the ticket asks for and prints it.
use crate::{THIS, host::*, launch::*, memory};
use cpu_page_prototype::{engine::Engine, wire::*};
use std::{
    collections::HashSet,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI64, Ordering::Relaxed},
    },
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::DwmFlush, Gdi::*},
    UI::WindowsAndMessaging::*,
};

const MIB: f64 = 1048576.0;
const LONG: Duration = Duration::from_secs(20);

/// Sleep(1) can last far longer than 1 ms, so this gives up its turn instead.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed() < LONG, "timed out: {what}");
        std::thread::yield_now();
    }
}
fn since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}
fn pause(ms: u64) {
    sleep(Duration::from_millis(ms))
}

fn set_size(host: &Host, width: i32, height: i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height + STRIP,
    };
    unsafe {
        AdjustWindowRect(&mut r, WS_OVERLAPPEDWINDOW, 0);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        SetWindowPos(
            host.window as HWND,
            HWND_TOPMOST,
            0,
            0,
            w,
            h,
            SWP_NOACTIVATE,
        );
    }
    assert_eq!(host.page_size(), (width, height), "window size");
}
/// Waits until a picture of the current size has been painted.
fn wait_size(host: &Host, width: i32, height: i32) {
    until("size painted", || {
        let generation = {
            let s = host.state.lock().unwrap();
            assert!(s.status.alive(), "{:?}", s.status);
            if !s.settled() || s.size() != Some((width, height)) {
                return false;
            }
            s.generation()
        };
        let p = host.picture.lock().unwrap();
        p.generation == generation && p.steps.painted != 0
    })
}
fn fresh(host: &Arc<Host>, limit: MemoryLimit) -> f64 {
    let before = host.picture.lock().unwrap().instance;
    let t = Instant::now();
    host.restart(limit);
    until("first picture", || {
        let p = host.picture.lock().unwrap();
        p.instance > before && p.steps.painted != 0
    });
    since(t)
}
fn shared() -> f64 {
    SHARED_BYTES.load(Relaxed) as f64 / MIB
}

/// Pixels that are really on the screen.
fn screen(x: i32, y: i32, w: i32, h: i32) -> Vec<u32> {
    unsafe {
        let dc = GetDC(ptr::null_mut());
        let m = CreateCompatibleDC(dc);
        let b = CreateCompatibleBitmap(dc, w, h);
        let old = SelectObject(m, b);
        BitBlt(m, 0, 0, w, h, dc, x, y, SRCCOPY);
        SelectObject(m, old);
        let mut info = bitmap_info(w, h);
        let mut v = vec![0u32; (w * h) as usize];
        GetDIBits(
            m,
            b,
            0,
            h as u32,
            v.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        DeleteObject(b);
        DeleteDC(m);
        ReleaseDC(ptr::null_mut(), dc);
        v.iter_mut().for_each(|p| *p &= 0xFFFFFF);
        v
    }
}
fn page_origin(host: &Host) -> (i32, i32) {
    let mut p = POINT { x: 0, y: STRIP };
    unsafe { ClientToScreen(host.window as HWND, &mut p) };
    (p.x, p.y)
}

fn at(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn scrolls(host: &Host, n: usize) {
    let mut steps = vec![];
    for _ in 0..n {
        let want = {
            let mut s = host.state.lock().unwrap();
            s.scroll(47);
            s.input_sent
        };
        until("scroll painted", || {
            let p = host.picture.lock().unwrap();
            let done = p.input == want && p.steps.painted != 0;
            if done {
                steps.push(p.steps)
            }
            done
        });
        // The browser counts the input as done just after the paint can already happen.
        until("input done", || host.state.lock().unwrap().idle());
    }
    type Part = (&'static str, fn(&Steps) -> i64);
    let parts: [Part; 6] = [
        ("input reaches page", |s| s.page_got - s.sent),
        ("draw", |s| s.drawn - s.draw),
        ("frame reaches browser", |s| s.arrived - s.drawn),
        ("copy", |s| s.copied - s.arrived),
        ("paint", |s| s.painted - s.copied),
        ("wheel to window, total", |s| s.painted - s.sent),
    ];
    for (name, f) in parts {
        let mut v: Vec<f64> = steps.iter().map(|s| ms(f(s))).collect();
        println!(
            "    {name:<24} median {:7.3}   p95 {:7.3}   worst {:7.3} ms",
            at(&mut v, 0.5),
            at(&mut v, 0.95),
            at(&mut v, 1.0)
        );
    }
}

fn counts(host: &Host) -> (u32, u32, u32) {
    let frames = host.state.lock().unwrap().frames;
    let p = host.picture.lock().unwrap();
    (frames, p.painted, p.mixed)
}
fn free_running(host: &Host, seconds: u64) {
    let a = counts(host);
    let t = Instant::now();
    host.state.lock().unwrap().animate(true);
    sleep(Duration::from_secs(seconds));
    let (b, e) = (counts(host), since(t) / 1000.0);
    host.state.lock().unwrap().animate(false);
    println!(
        "    scrolling by itself: {:.0} frames/s copied, {:.0} painted, {} mixed pictures",
        (b.0 - a.0) as f64 / e,
        (b.1 - a.1) as f64 / e,
        b.2 - a.2
    );
    pause(300);
}

pub fn run(host: &Arc<Host>) {
    println!(
        "mode: {}",
        if host.sandbox.lpac {
            "LPAC"
        } else {
            "AppContainer"
        }
    );
    let (base, base_set) = memory(THIS);
    set_size(host, 1200, 820);
    let first = fresh(host, MemoryLimit::None);
    wait_size(host, 1200, 820);
    let r = host.state.lock().unwrap().reports[0];
    println!(
        "inside the page process: user32 error {}, gdi32 error {}, file open to all packages error {}, private file error {}, Segoe UI font file error {}",
        r[0], r[1], r[2], r[3], r[4]
    );
    println!(
        "page process's own memory: {:.1} MiB before its font library, {:.1} MiB with it",
        r[5] as f64 / 1024.0,
        r[6] as f64 / 1024.0
    );
    println!("start to first picture in the window: {first:.1} ms the first time");
    let mut v: Vec<f64> = (0..10).map(|_| fresh(host, MemoryLimit::None)).collect();
    println!(
        "  10 more times: median {:.1}, worst {:.1} ms",
        at(&mut v, 0.5),
        at(&mut v, 1.0)
    );

    wait_size(host, 1200, 820);
    pause(300);
    let (x, y) = page_origin(host);
    let seen = screen(x, y, 900, 700);
    let own: Vec<u32> = {
        let p = host.picture.lock().unwrap();
        (0..700)
            .flat_map(|r| p.pixels()[r * 1200..][..900].to_vec())
            .collect()
    };
    println!(
        "the screen shows exactly the page's picture, 900x700 pixels: {}",
        seen == own
    );

    const SIZES: [(i32, i32); 3] = [(1200, 820), (1920, 940), (3840, 2160)];
    PACED.store(false, Relaxed);
    for (w, h) in SIZES {
        for buffers in [1, 2] {
            host.state.lock().unwrap().buffers = buffers;
            set_size(host, w, h);
            fresh(host, MemoryLimit::None);
            wait_size(host, w, h);
            println!("\n{w}x{h}, {buffers} shared buffer(s)");
            scrolls(host, 200);
            free_running(host, 3);
            let (own, set) = memory(THIS);
            let page = memory(host.process().unwrap().handle);
            println!(
                "    memory MiB: shared {:.1}; browser own {own:.1} (before any page {base:.1}), working set {set:.1} (before {base_set:.1}); page own {:.1}, working set {:.1}",
                shared(),
                page.0,
                page.1
            );
        }
    }
    println!();
    let mut engine = Engine::new(include_bytes!("C:/Windows/Fonts/segoeui.ttf"));
    for (w, h) in SIZES {
        set_size(host, w, h);
        wait_size(host, w, h);
        println!("{w}x{h} for comparison");
        let (uw, uh) = (w as usize, h as usize);
        engine.layout(uw);
        let mut out = vec![0; uw * uh];
        let mut v: Vec<f64> = (0..210)
            .map(|i| {
                let t = now();
                engine.draw(&mut out, uw, uh, i * 47, i as u32);
                ms(now() - t)
            })
            .collect();
        println!(
            "  the same drawing in an ordinary process: median {:.3} ms",
            at(&mut v[10..], 0.5)
        );
        let p = host.picture.lock().unwrap();
        unsafe {
            let dc = GetDC(ptr::null_mut());
            let (a, b) = (CreateCompatibleDC(dc), CreateCompatibleDC(dc));
            let target = CreateCompatibleBitmap(dc, w, h);
            let (old_a, old_b) = (
                SelectObject(a, p.bitmap as HGDIOBJ),
                SelectObject(b, target),
            );
            let mut v: Vec<f64> = (0..50)
                .map(|_| {
                    let t = now();
                    BitBlt(b, 0, 0, w, h, a, 0, 0, SRCCOPY);
                    GdiFlush();
                    ms(now() - t)
                })
                .collect();
            println!(
                "  BitBlt of the whole picture off screen: median {:.3} ms",
                at(&mut v, 0.5)
            );
            SelectObject(a, old_a);
            SelectObject(b, old_b);
            DeleteObject(target);
            DeleteDC(a);
            DeleteDC(b);
            ReleaseDC(ptr::null_mut(), dc);
        }
    }

    // Tearing: the mark at the left edge must be one colour in every look at the screen.
    set_size(host, 1200, 820);
    fresh(host, MemoryLimit::None);
    wait_size(host, 1200, 820);
    let (x, y) = page_origin(host);
    println!("\ntearing, 5 s of scrolling each");
    // 780 of 820 lines, because Windows 11 rounds the window's lower corners.
    for (name, paced, aligned) in [
        ("control: page standing still", true, false),
        ("as fast as possible", false, false),
        ("paced by the display", true, false),
        ("paced, looking right after a screen update", true, true),
    ] {
        PACED.store(paced, Relaxed);
        let before = counts(host);
        host.state
            .lock()
            .unwrap()
            .animate(!name.starts_with("control"));
        pause(300);
        let (mut looks, mut mixed, mut seen) = (0, 0, HashSet::new());
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(5) {
            if aligned {
                unsafe { DwmFlush() };
            }
            let c = screen(x + 2, y, 1, 780);
            looks += 1;
            if c.iter().any(|p| *p != c[0]) {
                mixed += 1
            }
            seen.insert(c[0]);
        }
        let painted = counts(host).1 - before.1;
        host.state.lock().unwrap().animate(false);
        pause(300);
        println!(
            "  {name}: {painted} pictures painted, {looks} looks at the screen, {} different frames seen, {mixed} looks mixed",
            seen.len()
        );
    }
    PACED.store(false, Relaxed);

    // How long the window's thread keeps anything waiting, from here to the end.
    let (worst, stop) = (
        Arc::new(AtomicI64::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let sampler = {
        let (worst, stop, window) = (worst.clone(), stop.clone(), host.window);
        std::thread::spawn(move || {
            while !stop.load(Relaxed) {
                let t = now();
                let mut r = 0;
                unsafe {
                    SendMessageTimeoutW(window as HWND, WM_NULL, 0, 0, SMTO_NORMAL, 60_000, &mut r)
                };
                worst.fetch_max(now() - t, Relaxed);
                sleep(Duration::from_millis(1));
            }
        })
    };
    let stall = || ms(worst.swap(0, Relaxed));

    fresh(host, MemoryLimit::None);
    wait_size(host, 1200, 820);
    stall();
    pause(1000);
    println!(
        "\nresize\n  window thread at rest: longest wait {:.1} ms",
        stall()
    );
    let resize = |sizes: Vec<(i32, i32)>| {
        stall();
        let mut v: Vec<f64> = sizes
            .into_iter()
            .map(|(w, h)| {
                let t = Instant::now();
                set_size(host, w, h);
                wait_size(host, w, h);
                since(t)
            })
            .collect();
        println!(
            "  one resize until the new size is painted: median {:.1}, worst {:.1} ms; window thread longest wait {:.1} ms",
            at(&mut v, 0.5),
            at(&mut v, 1.0),
            stall()
        );
    };
    resize((0..40).map(|i| (1200 + i * 3, 820 + i)).collect());
    SHARED_PEAK.store(0, Relaxed);
    let (from, t) = (host.state.lock().unwrap().generation(), Instant::now());
    let (mut seed, mut last) = (7u32, (0, 0));
    for _ in 0..200 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        last = (
            400 + ((seed >> 8) % 1400) as i32,
            300 + ((seed >> 16) % 600) as i32,
        );
        set_size(host, last.0, last.1);
    }
    let sweep = since(t);
    let t = Instant::now();
    wait_size(host, last.0, last.1);
    let settle = since(t);
    let (sizes, status) = {
        let s = host.state.lock().unwrap();
        (s.generation() - from, s.status.clone())
    };
    println!(
        "  200 quick resizes in {sweep:.0} ms: last size painted {settle:.1} ms later, {} sizes sent to the page, shared memory peak {:.1} MiB, {:.1} MiB after, window thread longest wait {:.1} ms, {:?}",
        sizes,
        SHARED_PEAK.load(Relaxed) as f64 / MIB,
        shared(),
        stall(),
        status
    );
    set_size(host, 3840, 2160);
    wait_size(host, 3840, 2160);
    println!("  near 4K:");
    resize((1..16).map(|i| (3840 - i * 9, 2160 - i * 7)).collect());

    println!(
        "\nfaults at 1200x820 (hang limit {} s)",
        HANG_AFTER.as_secs()
    );
    set_size(host, 1200, 820);
    let mut faults = vec![
        ("hang while drawing".to_string(), FAULT_HANG, 0),
        ("crash while drawing".into(), FAULT_CRASH, 0),
        (
            "crash after sending a frame".into(),
            FAULT_CRASH_AFTER_FRAME,
            0,
        ),
    ];
    for (i, n) in BAD_MESSAGES.iter().enumerate() {
        faults.push((format!("bad data: {n}"), FAULT_BAD_MESSAGE, i as u32))
    }
    for (name, fault, detail) in faults {
        fresh(host, MemoryLimit::None);
        wait_size(host, 1200, 820);
        pause(150);
        let before = screen(x + 10, y, 890, 700);
        stall();
        let t = Instant::now();
        host.state.lock().unwrap().fault(fault, detail);
        until("fault noticed", || {
            !host.state.lock().unwrap().status.alive()
        });
        let noticed = since(t);
        let t = Instant::now();
        until("process gone", || {
            host.process().unwrap().exit_code(0).is_some()
        });
        let gone = since(t);
        host.redraw();
        pause(150);
        let kept = screen(x + 10, y, 890, 700) == before;
        let wait = stall();
        let status = host.state.lock().unwrap().status.clone();
        let again = fresh(host, MemoryLimit::None);
        println!(
            "  {name:<42} noticed {noticed:7.1} ms, process gone +{gone:.1} ms, picture kept: {kept}, window longest wait {wait:.1} ms, new page {again:.0} ms, {status:?}"
        );
    }
    stall();
    let a = counts(host);
    host.state.lock().unwrap().fault(FAULT_SCRIBBLE, 0);
    sleep(Duration::from_secs(3));
    let b = counts(host);
    let strip = screen(x, y - STRIP + 2, 1100, 4)
        .iter()
        .all(|p| *p == 0x20242A);
    println!(
        "  keeps writing after handing over: {} frames, {} mixed pictures, browser strip untouched: {strip}, window longest wait {:.1} ms, {:?}",
        b.0 - a.0,
        b.2 - a.2,
        stall(),
        host.state.lock().unwrap().status
    );

    println!("\nmemory a hostile page process can take (it stops at 1024 MiB), limit 256 MiB");
    for limit in [MemoryLimit::Process(256 << 20), MemoryLimit::Job(256 << 20)] {
        for (kind, name) in [(0, "ordinary memory"), (1, "its own shared memory")] {
            fresh(host, limit);
            wait_size(host, 1200, 820);
            host.state.lock().unwrap().fault(FAULT_HOG, kind);
            until("hog", || {
                let s = host.state.lock().unwrap();
                s.reports.len() > 1 || !s.status.alive()
            });
            let s = host.state.lock().unwrap();
            println!(
                "  {limit:?}, {name}: {:?} MiB, {:?}",
                s.reports.get(1).map(|r| r[0]),
                s.status
            );
        }
    }
    stop.store(true, Relaxed);
    sampler.join().ok();
    println!("\ndone");
}
