//! PROTOTYPE for issue #105: the locked-down page process. It must not import
//! user32 or gdi32, because neither loads with Win32k disabled.
#![windows_subsystem = "windows"]
use cpu_page_prototype::{engine::Engine, wire::*};
use std::{ptr, time::Duration};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{
        LibraryLoader::*, Memory::*, Performance::*, Pipes::*, ProcessStatus::*,
        Threading::GetCurrentProcess,
    },
};

// Built into this throwaway program only; never committed or handed out.
static FONT: &[u8] = include_bytes!("C:/Windows/Fonts/segoeui.ttf");

fn now() -> i64 {
    let mut t = 0;
    unsafe { QueryPerformanceCounter(&mut t) };
    t
}
fn own_memory() -> u32 {
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut c).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        (c.PrivateUsage >> 10) as u32
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn open_error(path: &str) -> u32 {
    let path = wide(path);
    unsafe {
        let h = CreateFileW(
            path.as_ptr(),
            GENERIC_READ,
            7,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            GetLastError()
        } else {
            CloseHandle(h);
            0
        }
    }
}
fn load_error(name: &str) -> u32 {
    let name = wide(name);
    unsafe {
        if LoadLibraryW(name.as_ptr()).is_null() {
            GetLastError()
        } else {
            0
        }
    }
}

struct Buffer {
    view: *mut u32,
    handle: HANDLE,
    owned: bool,
}
struct Size {
    generation: u32,
    width: usize,
    height: usize,
    buffers: Vec<Buffer>,
}

struct Page {
    read: HANDLE,
    write: HANDLE,
    instance: u32,
    seq: u32,
}
impl Page {
    fn send_raw(&self, b: &[u8]) {
        let mut n = 0;
        unsafe {
            if WriteFile(
                self.write,
                b.as_ptr(),
                b.len() as u32,
                &mut n,
                ptr::null_mut(),
            ) == 0
            {
                std::process::exit(3)
            }
        }
    }
    fn send(&mut self, kind: u32, generation: u32, payload: &[u32]) {
        self.seq += 1;
        let m = message(kind, self.instance, self.seq, generation, payload);
        self.send_raw(&bytes(&m));
    }
    fn waiting(&self) -> bool {
        let mut n = 0;
        unsafe {
            PeekNamedPipe(
                self.read,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &mut n,
                ptr::null_mut(),
            )
        };
        n as usize >= BYTES
    }
    fn receive(&self) -> Msg {
        let (mut b, mut have) = ([0u8; BYTES], 0);
        while have < BYTES {
            let mut n = 0;
            let ok = unsafe {
                ReadFile(
                    self.read,
                    b[have..].as_mut_ptr(),
                    (BYTES - have) as u32,
                    &mut n,
                    ptr::null_mut(),
                )
            };
            if ok == 0 || n == 0 {
                std::process::exit(0)
            }
            have += n as usize;
        }
        words(&b)
    }
    fn bad_message(&mut self, which: u32, generation: u32, buffer: u32, frame: u32, input: u32) {
        let t = [0; 6];
        let ready = |b: u32, i: u32| {
            let mut p = vec![b, frame, i];
            p.extend(t);
            p
        };
        let mut m = message(
            FRAME_READY,
            self.instance,
            self.seq + 1,
            generation,
            &ready(buffer, input),
        );
        match which {
            0 => m[0] ^= 1,
            1 => m[1] = 9,
            2 => m[3] += 1,
            3 => m[4] += 5,
            4 => m[2] = 77,
            5 => m[6] = 2,
            6 => {
                self.send_raw(&bytes(&m));
                m[4] += 1
            }
            7 => m[5] += 1000,
            8 => m[8] += 1000,
            9 => m[2] = PONG,
            10 => {
                for (i, w) in m.iter_mut().enumerate() {
                    *w = (i as u32 + 1).wrapping_mul(0x9E37_79B1)
                }
            }
            _ => {
                self.send_raw(&bytes(&m)[..31]);
                std::process::exit(0)
            }
        }
        self.send_raw(&bytes(&m));
    }
}

/// Takes memory until refused or at 1 GiB, and returns the MiB it got.
fn hog(shared: bool) -> u32 {
    const STEP: usize = 16 << 20;
    for n in 0..64 {
        unsafe {
            let p = if shared {
                let s = CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    ptr::null(),
                    PAGE_READWRITE,
                    0,
                    STEP as u32,
                    ptr::null(),
                );
                if s.is_null() {
                    return n * 16;
                }
                MapViewOfFile(s, FILE_MAP_WRITE, 0, 0, STEP).Value
            } else {
                VirtualAlloc(ptr::null(), STEP, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE)
            };
            if p.is_null() {
                return n * 16;
            }
            for i in (0..STEP).step_by(4096) {
                p.cast::<u8>().add(i).write_volatile(1)
            }
        }
    }
    1024
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let handle = |s: &str| s.parse::<usize>().unwrap() as HANDLE;
    let mut p = Page {
        read: handle(&a[1]),
        write: handle(&a[2]),
        instance: a[3].parse().unwrap(),
        seq: 0,
    };
    let before = own_memory();
    let mut engine = Engine::new(FONT);
    let with_font = own_memory();
    p.send(
        REPORT,
        0,
        &[
            load_error("user32.dll"),
            load_error("gdi32.dll"),
            open_error(&a[4]),
            open_error(&a[5]),
            open_error("C:\\Windows\\Fonts\\segoeui.ttf"),
            before,
            with_font,
        ],
    );
    let mut size: Option<Size> = None;
    let (mut scroll, mut frame, mut input, mut animate, mut dirty) =
        (0i32, 0u32, 0u32, false, false);
    let mut fault = (0u32, 0u32);
    let mut received = now();
    loop {
        let free = size
            .as_ref()
            .and_then(|s| s.buffers.iter().position(|b| b.owned));
        if !(dirty && free.is_some()) || p.waiting() {
            let m = p.receive();
            received = now();
            match m[2] {
                CONFIGURE => {
                    if let Some(old) = size.take() {
                        for b in old.buffers {
                            unsafe {
                                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                                    Value: b.view.cast(),
                                });
                                CloseHandle(b.handle);
                            }
                        }
                        p.send(UNMAPPED, old.generation, &[]);
                    }
                    let (width, height) = (m[6] as usize, m[7] as usize);
                    let buffers = (0..m[8] as usize)
                        .map(|i| unsafe {
                            let handle = m[9 + i] as usize as HANDLE;
                            let view = MapViewOfFile(
                                handle,
                                FILE_MAP_READ | FILE_MAP_WRITE,
                                0,
                                0,
                                width * height * 4,
                            );
                            if view.Value.is_null() {
                                std::process::exit(4)
                            }
                            Buffer {
                                view: view.Value.cast(),
                                handle,
                                owned: true,
                            }
                        })
                        .collect();
                    engine.layout(width);
                    size = Some(Size {
                        generation: m[5],
                        width,
                        height,
                        buffers,
                    });
                    dirty = true;
                }
                WHEEL => {
                    scroll += m[6] as i32;
                    input = m[7];
                    dirty = true
                }
                RELEASE => {
                    if let Some(s) = size.as_mut().filter(|s| s.generation == m[5]) {
                        s.buffers[m[6] as usize].owned = true
                    }
                }
                PING => p.send(PONG, 0, &[]),
                ANIMATE => {
                    animate = m[6] == 1;
                    dirty |= animate
                }
                FAULT if m[6] == FAULT_HOG => {
                    let got = hog(m[7] == 1);
                    p.send(REPORT, 0, &[got])
                }
                FAULT => {
                    fault = (m[6], m[7]);
                    dirty = true
                }
                _ => std::process::exit(5),
            }
            continue;
        }
        let (s, i) = (size.as_mut().unwrap(), free.unwrap());
        if animate {
            scroll += 8
        }
        scroll = if animate && scroll > engine.height - s.height as i32 {
            0
        } else {
            scroll.clamp(0, (engine.height - s.height as i32).max(0))
        };
        frame += 1;
        let (view, pixels) = (s.buffers[i].view, s.width * s.height);
        let start = now();
        {
            // The browser's view is read-only and this process owns the buffer until FRAME_READY.
            let out = unsafe { std::slice::from_raw_parts_mut(view, pixels) };
            engine.draw(out, s.width, s.height, scroll, frame);
            if matches!(fault.0, FAULT_HANG | FAULT_CRASH) {
                out[pixels / 2..].fill(0xFF00FF)
            }
        }
        match fault.0 {
            FAULT_HANG => loop {
                std::hint::spin_loop()
            },
            FAULT_CRASH => unsafe { ptr::null_mut::<u32>().write_volatile(1) },
            FAULT_BAD_MESSAGE => p.bad_message(fault.1, s.generation, i as u32, frame, input),
            _ => {}
        }
        s.buffers[i].owned = false;
        dirty = animate;
        let generation = s.generation;
        let mut payload = vec![i as u32, frame, input];
        for t in [received, start, now()] {
            payload.extend(split(t))
        }
        p.send(FRAME_READY, generation, &payload);
        match fault.0 {
            FAULT_CRASH_AFTER_FRAME => unsafe { ptr::null_mut::<u32>().write_volatile(1) },
            FAULT_SCRIBBLE => {
                // Breaks the ownership rule on purpose, in a buffer the browser may be copying.
                let at = view as usize;
                std::thread::spawn(move || {
                    for n in 0u32.. {
                        for i in 0..pixels {
                            unsafe {
                                (at as *mut u32)
                                    .add(i)
                                    .write_volatile(n.wrapping_mul(0x9E37_79B1) >> 8)
                            }
                        }
                        if n == u32::MAX {
                            std::thread::sleep(Duration::ZERO)
                        }
                    }
                });
                animate = true;
                dirty = true;
                fault = (0, 0);
            }
            _ => {}
        }
    }
}
