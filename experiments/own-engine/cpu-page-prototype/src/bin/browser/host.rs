//! PROTOTYPE. The browser's side: owns all memory, checks every message and keeps a
//! private copy of each picture. The window only ever paints the private copy.
use crate::launch::*;
use cpu_page_prototype::wire::*;
use std::{
    collections::HashMap,
    mem::{size_of, zeroed},
    ptr,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::DwmFlush, Gdi::*},
    Security::*,
    Storage::FileSystem::*,
    System::{Memory::*, Performance::*, Threading::*},
    UI::WindowsAndMessaging::*,
};

pub const STRIP: i32 = 92;
pub const HANG_AFTER: Duration = Duration::from_secs(5);
const MAX_SIDE: i32 = 16_384;
const MAX_BYTES: usize = 256 << 20;
pub static SHARED_BYTES: AtomicUsize = AtomicUsize::new(0);
pub static SHARED_PEAK: AtomicUsize = AtomicUsize::new(0);

/// Return a buffer to the page only after the screen's next update, so that the page
/// draws at the display's pace and each paint comes early in the display's cycle.
pub static PACED: AtomicBool = AtomicBool::new(true);

pub fn now() -> i64 {
    let mut t = 0;
    unsafe { QueryPerformanceCounter(&mut t) };
    t
}
pub fn ms(ticks: i64) -> f64 {
    let mut f = 0;
    unsafe { QueryPerformanceFrequency(&mut f) };
    ticks as f64 * 1000.0 / f as f64
}

/// One shared buffer. The browser maps it read-only.
struct Section {
    handle: usize,
    view: usize,
    bytes: usize,
}
impl Section {
    fn new(bytes: usize) -> Self {
        unsafe {
            // An empty access list: nobody can open this memory, only use a handle given to them.
            let mut acl = [0u32; 2];
            let acl = acl.as_mut_ptr().cast();
            check(InitializeAcl(acl, 8, ACL_REVISION) != 0, "ACL");
            let mut sd: SECURITY_DESCRIPTOR = zeroed();
            let sd = (&raw mut sd).cast();
            check(InitializeSecurityDescriptor(sd, 1) != 0, "descriptor");
            check(SetSecurityDescriptorDacl(sd, 1, acl, 0) != 0, "access list");
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let kind = PAGE_READWRITE | SEC_COMMIT;
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                &sa,
                kind,
                (bytes >> 32) as u32,
                bytes as u32,
                ptr::null(),
            );
            check(!handle.is_null(), "shared memory");
            let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, bytes).Value;
            check(!view.is_null(), "map shared memory");
            SHARED_PEAK.fetch_max(SHARED_BYTES.fetch_add(bytes, Relaxed) + bytes, Relaxed);
            Self {
                handle: handle as usize,
                view: view as usize,
                bytes,
            }
        }
    }
    fn give(&self, process: &Process) -> Option<u32> {
        let mut theirs = ptr::null_mut();
        let ok = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                self.handle as HANDLE,
                process.handle as HANDLE,
                &mut theirs,
                FILE_MAP_READ | FILE_MAP_WRITE,
                0,
                0,
            )
        };
        (ok != 0).then_some(theirs as usize as u32)
    }
}
impl Drop for Section {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view as *mut _,
            });
            CloseHandle(self.handle as HANDLE);
        }
        SHARED_BYTES.fetch_sub(self.bytes, Relaxed);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Starting,
    Running,
    Hung,
    Crashed(u32),
    Rejected(String),
}
impl Status {
    pub fn alive(&self) -> bool {
        matches!(self, Status::Starting | Status::Running)
    }
}

struct Current {
    generation: u32,
    width: i32,
    height: i32,
    sections: Arc<Vec<Section>>,
    page_owns: Vec<bool>,
}

pub struct State {
    pub status: Status,
    process: Option<Arc<Process>>,
    instance: u32,
    sent: u32,
    received: u32,
    generation: u32,
    current: Option<Current>,
    /// Old sizes whose memory the page process may still have mapped.
    unmapping: Vec<u32>,
    wanted: Option<(i32, i32)>,
    pub buffers: usize,
    pub input_sent: u32,
    input_done: u32,
    wheel: i32,
    animating: bool,
    ping: Option<Instant>,
    last_ping: Instant,
    pub reports: Vec<[u32; 10]>,
    pub frames: u32,
    times: HashMap<u32, i64>,
}

/// When each step of a frame ended, in performance counter ticks.
#[derive(Clone, Copy, Default, Debug)]
pub struct Steps {
    pub sent: i64,
    pub page_got: i64,
    pub draw: i64,
    pub drawn: i64,
    pub arrived: i64,
    pub copied: i64,
    pub painted: i64,
}

/// The private copy and what it holds.
#[derive(Default)]
pub struct Picture {
    pub bitmap: usize,
    pub bits: usize,
    pub width: i32,
    pub height: i32,
    pub input: u32,
    pub instance: u32,
    pub generation: u32,
    pub steps: Steps,
    pub painted: u32,
    pub mixed: u32,
}

pub struct Host {
    pub state: Mutex<State>,
    pub picture: Mutex<Picture>,
    pub painted: Condvar,
    pub window: usize,
    pub sandbox: Sandbox,
}

impl Host {
    pub fn new(window: usize, sandbox: Sandbox) -> Self {
        Self {
            state: Mutex::new(State {
                status: Status::Starting,
                process: None,
                instance: 0,
                sent: 0,
                received: 0,
                generation: 0,
                current: None,
                unmapping: vec![],
                wanted: None,
                buffers: 2,
                input_sent: 0,
                input_done: 0,
                wheel: 0,
                animating: false,
                ping: None,
                last_ping: Instant::now(),
                reports: vec![],
                frames: 0,
                times: HashMap::new(),
            }),
            picture: Mutex::default(),
            painted: Condvar::new(),
            window,
            sandbox,
        }
    }

    pub fn restart(self: &Arc<Self>, limit: MemoryLimit) {
        let mut guard = self.state.lock().unwrap();
        let s = &mut *guard;
        if let Some(old) = s.process.take() {
            old.kill()
        }
        s.instance += 1;
        (s.sent, s.received, s.input_sent, s.input_done, s.wheel) = (0, 0, 0, 0, 0);
        (s.ping, s.current, s.wanted, s.animating) = (None, None, None, false);
        s.unmapping.clear();
        s.reports.clear();
        s.times.clear();
        s.last_ping = Instant::now();
        s.status = Status::Starting;
        let process = Arc::new(self.sandbox.start(s.instance, limit));
        s.process = Some(process.clone());
        let (host, instance) = (self.clone(), s.instance);
        std::thread::spawn(move || host.read(process, instance));
        s.resize(self.page_size());
    }
    pub fn page_size(&self) -> (i32, i32) {
        let mut r: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(self.window as HWND, &mut r) };
        (r.right, r.bottom - STRIP)
    }
    pub fn redraw(&self) {
        unsafe { InvalidateRect(self.window as HWND, ptr::null(), 0) };
    }
    pub fn process(&self) -> Option<Arc<Process>> {
        self.state.lock().unwrap().process.clone()
    }

    /// Runs on its own thread, so the window's thread never waits for the page process.
    fn read(self: Arc<Self>, process: Arc<Process>, instance: u32) {
        loop {
            let (mut b, mut have) = ([0u8; BYTES], 0);
            while have < BYTES {
                let mut n = 0;
                let left = (BYTES - have) as u32;
                let at = b[have..].as_mut_ptr();
                let ok = unsafe {
                    ReadFile(
                        process.from_page as HANDLE,
                        at,
                        left,
                        &mut n,
                        ptr::null_mut(),
                    )
                };
                if ok == 0 || n == 0 {
                    break;
                }
                have += n as usize;
            }
            let arrived = now();
            let result = match have {
                BYTES => self.handle(&words(&b), instance, arrived),
                0 => Err(None),
                n => Err(Some(format!("message cut off after {n} bytes"))),
            };
            if let Err(problem) = result {
                let code = if problem.is_none() {
                    process.exit_code(2000)
                } else {
                    None
                };
                process.kill();
                let mut s = self.state.lock().unwrap();
                if s.instance == instance && s.status.alive() {
                    s.status = match problem {
                        Some(p) => Status::Rejected(p),
                        None => Status::Crashed(code.unwrap_or(0)),
                    };
                    s.current = None;
                }
                drop(s);
                self.redraw();
                return;
            }
        }
    }

    /// `Err(Some(..))`: the page process broke a rule. `Err(None)`: it is no longer ours.
    fn handle(&self, m: &Msg, instance: u32, arrived: i64) -> Result<(), Option<String>> {
        let bad = |why: &str| Err(Some(why.to_string()));
        let mut guard = self.state.lock().unwrap();
        let s = &mut *guard;
        if s.instance != instance || !s.status.alive() {
            return Err(None);
        }
        if m[0] != MAGIC || m[1] != VERSION {
            return bad("not our message format");
        }
        if m[3] != instance {
            return bad("wrong process number");
        }
        if m[4] != s.received + 1 {
            return bad("wrong message number");
        }
        s.received += 1;
        match m[2] {
            REPORT => {
                if s.reports.len() > 3 {
                    return bad("too many reports");
                }
                s.reports.push(m[6..].try_into().unwrap())
            }
            PONG => {
                if s.ping.take().is_none() {
                    return bad("reply to a question never asked");
                }
            }
            UNMAPPED => {
                let Some(i) = s.unmapping.iter().position(|g| *g == m[5]) else {
                    return bad("let go of a size it did not have");
                };
                s.unmapping.remove(i);
                if let Some(size) = s.wanted.take() {
                    s.resize(size)
                }
            }
            FRAME_READY => {
                let (generation, buffer, input) = (m[5], m[6] as usize, m[8]);
                if input > s.input_sent || input < s.input_done {
                    return bad("an input that was never sent");
                }
                let Some(c) = &mut s.current else {
                    return Err(None);
                };
                if generation != c.generation {
                    // Normal during a resize: the frame was on its way, and its memory is going anyway.
                    if s.unmapping.contains(&generation) {
                        return Ok(());
                    }
                    return bad("a size that was never issued");
                }
                if buffer >= c.page_owns.len() {
                    return bad("no such buffer");
                }
                if !c.page_owns[buffer] {
                    return bad("a buffer it does not own");
                }
                c.page_owns[buffer] = false;
                let (sections, width, height) = (c.sections.clone(), c.width, c.height);
                let sent = s.times.remove(&input).unwrap_or(0);
                drop(guard);

                let mut p = self.picture.lock().unwrap();
                p.copy(sections[buffer].view, width, height);
                let copied = now();
                p.look_for_mixture();
                (p.input, p.instance, p.generation) = (input, instance, generation);
                // The page's own times serve this experiment only; nothing is decided on them.
                p.steps = Steps {
                    sent,
                    page_got: join(m[9], m[10]),
                    draw: join(m[11], m[12]),
                    drawn: join(m[13], m[14]),
                    arrived,
                    copied,
                    painted: 0,
                };
                drop(p);

                let (w, h) = self.page_size();
                let r = RECT {
                    left: 0,
                    top: STRIP,
                    right: w,
                    bottom: STRIP + h,
                };
                unsafe { InvalidateRect(self.window as HWND, &r, 0) };
                if PACED.load(Relaxed) {
                    unsafe { DwmFlush() };
                }

                let mut guard = self.state.lock().unwrap();
                let s = &mut *guard;
                if s.instance != instance {
                    return Err(None);
                }
                s.frames += 1;
                s.input_done = input;
                if s.status == Status::Starting {
                    s.status = Status::Running
                }
                if let Some(c) = s.current.as_mut().filter(|c| c.generation == generation) {
                    c.page_owns[buffer] = true;
                    s.send(RELEASE, generation, &[buffer as u32]);
                }
                s.send_wheel();
            }
            _ => return bad("unknown message kind"),
        }
        Ok(())
    }

    /// Called on a timer by the window's thread. Never waits.
    pub fn tick(&self) {
        let mut s = self.state.lock().unwrap();
        if !s.status.alive() {
            return;
        }
        match s.ping {
            Some(t) if t.elapsed() > HANG_AFTER => {
                s.status = Status::Hung;
                s.current = None;
                if let Some(p) = &s.process {
                    p.kill()
                }
            }
            None if s.last_ping.elapsed() > Duration::from_secs(1) => {
                (s.ping, s.last_ping) = (Some(Instant::now()), Instant::now());
                s.send(PING, 0, &[]);
            }
            _ => {}
        }
    }
}

impl State {
    /// At most two sizes, one wheel, one ping and two releases wait for the page at a
    /// time, so the pipe's 64 KiB never fills and this write never waits.
    fn send(&mut self, kind: u32, generation: u32, payload: &[u32]) {
        let Some(p) = &self.process else { return };
        self.sent += 1;
        let b = bytes(&message(
            kind,
            self.instance,
            self.sent,
            generation,
            payload,
        ));
        let mut n = 0;
        unsafe {
            WriteFile(
                p.to_page as HANDLE,
                b.as_ptr(),
                BYTES as u32,
                &mut n,
                ptr::null_mut(),
            )
        };
    }
    pub fn resize(&mut self, (width, height): (i32, i32)) {
        let (width, height) = (width.clamp(1, MAX_SIDE), height.clamp(1, MAX_SIDE));
        let bytes = width as usize * height as usize * 4;
        if !self.status.alive() || bytes > MAX_BYTES {
            return;
        }
        let same =
            |c: &Current| (c.width, c.height, c.page_owns.len()) == (width, height, self.buffers);
        if self.current.as_ref().is_some_and(same) {
            self.wanted = None;
            return;
        }
        if !self.unmapping.is_empty() {
            self.wanted = Some((width, height));
            return;
        }
        let Some(process) = self.process.clone() else {
            return;
        };
        let sections: Vec<_> = (0..self.buffers).map(|_| Section::new(bytes)).collect();
        let mut payload = vec![width as u32, height as u32, self.buffers as u32];
        for section in &sections {
            let Some(handle) = section.give(&process) else {
                return;
            };
            payload.push(handle);
        }
        if let Some(old) = self.current.take() {
            self.unmapping.push(old.generation)
        }
        self.generation += 1;
        self.current = Some(Current {
            generation: self.generation,
            width,
            height,
            sections: Arc::new(sections),
            page_owns: vec![true; self.buffers],
        });
        self.send(CONFIGURE, self.generation, &payload);
    }
    pub fn scroll(&mut self, by: i32) {
        if self.status.alive() {
            self.wheel += by;
            self.send_wheel();
        }
    }
    fn send_wheel(&mut self) {
        // One wheel message at a time; turns that arrive meanwhile are added up.
        if self.wheel == 0 || self.input_done < self.input_sent {
            return;
        }
        self.input_sent += 1;
        self.times.insert(self.input_sent, now());
        self.send(WHEEL, 0, &[self.wheel as u32, self.input_sent]);
        self.wheel = 0;
    }
    pub fn animate(&mut self, on: bool) {
        self.animating = on;
        self.send(ANIMATE, 0, &[on as u32])
    }
    pub fn animating(&self) -> bool {
        self.animating
    }
    pub fn fault(&mut self, which: u32, detail: u32) {
        self.send(FAULT, 0, &[which, detail])
    }
    pub fn settled(&self) -> bool {
        self.unmapping.is_empty() && self.wanted.is_none()
    }
    pub fn idle(&self) -> bool {
        self.input_done == self.input_sent
    }
    pub fn generation(&self) -> u32 {
        self.generation
    }
    pub fn size(&self) -> Option<(i32, i32)> {
        self.current.as_ref().map(|c| (c.width, c.height))
    }
}

impl Picture {
    fn copy(&mut self, from: usize, width: i32, height: i32) {
        unsafe {
            if (self.width, self.height) != (width, height) {
                let mut bits = ptr::null_mut();
                let info = bitmap_info(width, height);
                let none = ptr::null_mut();
                let bitmap = CreateDIBSection(none, &info, DIB_RGB_COLORS, &mut bits, none, 0);
                check(!bitmap.is_null(), "private bitmap");
                if self.bitmap != 0 {
                    DeleteObject(self.bitmap as HGDIOBJ);
                }
                (self.bitmap, self.bits) = (bitmap as usize, bits as usize);
                (self.width, self.height) = (width, height);
            }
            // The one place that reads shared memory, once. Another process may be writing
            // to it, so no Rust reference to it is ever made.
            let pixels = width as usize * height as usize;
            ptr::copy_nonoverlapping(from as *const u32, self.bits as *mut u32, pixels);
        }
    }
    pub fn pixels(&self) -> &[u32] {
        let n = self.width as usize * self.height as usize;
        unsafe { std::slice::from_raw_parts(self.bits as *const u32, n) }
    }
    /// For the experiment: the left edge of an honest frame has one colour.
    fn look_for_mixture(&mut self) {
        let width = self.width as usize;
        let p = self.pixels();
        if p.iter().step_by(width).any(|c| *c != p[0]) {
            self.mixed += 1
        }
    }
}
pub fn bitmap_info(width: i32, height: i32) -> BITMAPINFO {
    let mut info: BITMAPINFO = unsafe { zeroed() };
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    info
}
