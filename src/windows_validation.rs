//! Several normal windows in one process: routing, limits, closing and reopening,
//! hand-off, engine restart, toolbar recovery, clearing and session restore; and
//! the password saving and autofill switches across windows and restarts.
use super::*;
use rust_browser::handoff::{Request, Status};
use rust_browser::own_place::{self, InsteadPage, Refusal, WayOn};
use std::path::Path;

/// Per window: tab IDs, addresses, pins and the selected index.
type WindowShape = (Vec<TabId>, Vec<String>, Vec<bool>, usize);
use std::sync::{Arc, Mutex};
use windows::Win32::{
    Foundation::CloseHandle,
    System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess},
};
use windows::core::Interface;
use winit::platform::windows::EventLoopBuilderExtWindows;
use wry::WebViewExtWindows;

fn root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "rust-browser-windows-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    root
}

fn new_app(event_loop: &EventLoop<Event>) -> App {
    App {
        session: None,
        proxy: event_loop.create_proxy(),
        failure: None,
        modifiers: ModifiersState::default(),
        closing: None,
        start: None,
    }
}

fn loaded(window: &WindowState) -> bool {
    window
        .tabs
        .items
        .iter()
        .all(|t| t.url == navigation::HOME || !t.content.state.loading)
}

fn urls(window: &WindowState) -> Vec<String> {
    window.tabs.items.iter().map(|t| t.url.clone()).collect()
}

fn view(page: &Page) -> usize {
    page.engine.web().view.webview().as_raw() as usize
}

/// End this fixture's own content browser process.
fn terminate_engine(session: &Session) -> Result<(), String> {
    let tab = session
        .windows
        .iter()
        .flat_map(|w| w.tabs.items.iter())
        .find(|t| t.url != navigation::HOME)
        .ok_or("No web tab to identify the engine")?;
    // SAFETY: the process ID comes from this fixture's live view and names its own
    // disposable WebView2 browser process; the handle is closed before returning.
    unsafe {
        let mut process = 0;
        tab.content
            .engine
            .web()
            .view
            .webview()
            .BrowserProcessId(&mut process)
            .map_err(|_| "Engine process is unknown")?;
        let handle = OpenProcess(PROCESS_TERMINATE, false, process)
            .map_err(|_| "Engine process could not be opened")?;
        let ended = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);
        ended.map_err(|_| "Engine process could not be ended".to_string())
    }
}

/// How long a step waits for a state before the fixture fails. Reaching the state
/// ends the wait at once, so only a failing run takes this long. GitHub's Windows
/// runners stall WebView2 for up to about 20 seconds at any step.
pub(super) const STALLED: Duration = Duration::from_secs(45);

/// Shared driver: each test supplies its steps as a function of the phase.
struct Probe {
    app: App,
    root: PathBuf,
    url: String,
    phase: u32,
    started: Instant,
    at: Instant,
    limit: Duration,
    failure: Option<String>,
    done: bool,
    log: Vec<String>,
    result: Arc<Mutex<Option<String>>>,
    /// Counts the scripts asked for, so only the latest one's answer fills
    /// `result`: an earlier script's answer arriving late (such as a click's
    /// `null`) must not take the place of the report asked for after it.
    asked: Arc<std::sync::atomic::AtomicU64>,
    marks: Vec<usize>,
    snapshot: Vec<WindowShape>,
    /// Diagnostics while a phase waits: last trace and longest idle-callback gap.
    /// The answer to a hand-off sent through the event loop.
    reply: Option<std::sync::mpsc::Receiver<Status>>,
    steps: fn(&mut Probe, &ActiveEventLoop) -> Result<(), String>,
    /// Start a private window instead of a normal one.
    private: bool,
    /// When the first window's toolbar announced itself (`Command::Ready`).
    /// Steps wait for it: `evaluate_script` runs in whatever document the view
    /// holds, so a script sent before the toolbar page committed ran in the
    /// initial blank document and was lost (PR #168 run 50330524244).
    toolbar_ready: Option<Duration>,
    /// Whether a side view's page has loaded and the browser has handled that.
    side_ready: bool,
    /// Whether the steps have run once (the session and toolbar were ready).
    steps_started: bool,
}

/// Empties `result` for a new script and returns the callback that fills it,
/// unless another script was asked for (or the answer forgotten) meanwhile.
/// Takes the two fields, not the probe, so a session borrowed from the probe
/// can stay in use.
fn answer_slot(
    result: &Arc<Mutex<Option<String>>>,
    asked: &Arc<std::sync::atomic::AtomicU64>,
) -> impl Fn(String) + Send + 'static {
    use std::sync::atomic::Ordering;
    forget_answer(result, asked);
    let id = asked.load(Ordering::SeqCst);
    let (result, asked) = (result.clone(), asked.clone());
    move |value| {
        if asked.load(Ordering::SeqCst) == id {
            *result.lock().unwrap() = Some(value);
        }
    }
}

/// Empties `result`; answers to scripts asked for before are then ignored.
fn forget_answer(result: &Mutex<Option<String>>, asked: &std::sync::atomic::AtomicU64) {
    asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    *result.lock().unwrap() = None;
}

impl Probe {
    fn s(&mut self) -> Result<&mut Session, String> {
        self.app
            .session
            .as_mut()
            .ok_or_else(|| "No session".to_string())
    }
    fn next(&mut self) {
        self.phase += 1;
        self.at = Instant::now();
    }
    fn command(
        &mut self,
        el: &ActiveEventLoop,
        window: usize,
        command: Command,
    ) -> Result<(), String> {
        let id = self.s()?.windows[window].window.id();
        self.app.user_event(el, Event::WindowCommand(id, command));
        Ok(())
    }
    fn window_event(
        &mut self,
        el: &ActiveEventLoop,
        window: usize,
        event: WindowEvent,
    ) -> Result<(), String> {
        let id = self.s()?.windows[window].window.id();
        self.app.window_event(el, id, event);
        Ok(())
    }
}

impl ApplicationHandler<Event> for Probe {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.app.session.is_some() {
            return;
        }
        let start = Start {
            profile: self.root.clone(),
            profile_id: rust_browser::profiles::DEFAULT_ID.into(),
            profiles_root: self.root.clone(),
            private: self.private,
            links: Vec::new(),
            lock: None,
        };
        match Session::create(el, self.app.proxy.clone(), start) {
            Ok(mut s) => {
                s.render_all();
                self.app.session = Some(s)
            }
            Err(_) => {
                self.failure = Some("Windows fixture startup failed".into());
                el.exit();
            }
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.app.window_event(el, id, event)
    }
    fn user_event(&mut self, el: &ActiveEventLoop, event: Event) {
        // Side views, which load the same page, send `SideReady` instead.
        if self.toolbar_ready.is_none()
            && let Event::WindowCommand(id, Command::Ready) = &event
            && self
                .app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.first().is_some_and(|w| w.window.id() == *id))
        {
            self.toolbar_ready = Some(self.started.elapsed());
        }
        let side_ready = matches!(event, Event::SideReady(_));
        self.app.user_event(el, event);
        self.side_ready |= side_ready;
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.app.about_to_wait(el);
        if self.done || self.failure.is_some() {
            // Exit now instead of when the browser's next timer wakes the loop.
            el.set_control_flow(ControlFlow::Poll);
            return;
        }
        if self.started.elapsed() > self.limit {
            self.failure = Some(format!(
                "Windows fixture timed out at phase {} (toolbar ready {:?} after launch)",
                self.phase, self.toolbar_ready
            ));
            el.exit();
            el.set_control_flow(ControlFlow::Poll);
            return;
        }
        let ready = (self.app.session.as_ref().is_some_and(|s| s.ready)
            && self.toolbar_ready.is_some())
            || self.app.closing.is_some();
        if ready && self.phase == 0 && !self.steps_started {
            // Fixed waits in the first phase count from here, not from launch.
            self.steps_started = true;
            self.at = Instant::now();
        }
        if ready {
            let steps = self.steps;
            if let Err(error) = steps(self, el) {
                // When start-up was slow on a CI runner, the times say so.
                self.failure = Some(format!(
                    "{error} (phase {}; toolbar ready {:?} and failed {:?} after launch)",
                    self.phase,
                    self.toolbar_ready,
                    self.started.elapsed()
                ));
                el.exit();
                el.set_control_flow(ControlFlow::Poll);
                return;
            }
        }
        if self.done {
            el.set_control_flow(ControlFlow::Poll);
        } else {
            el.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(25),
            ));
        }
    }
}

/// Run `steps` against an existing profile (a restart of an earlier run).
fn run_in(root: PathBuf, steps: fn(&mut Probe, &ActiveEventLoop) -> Result<(), String>) {
    let _ = drive(root, steps, false);
}

fn run(
    label: &str,
    steps: fn(&mut Probe, &ActiveEventLoop) -> Result<(), String>,
    prepare: impl FnOnce(&Path, &str),
) -> (PathBuf, Vec<String>) {
    let server = super::compat_validation::Server::start();
    let root = root(label);
    prepare(&root, &server.url);
    let private = label.starts_with("private");
    let log = drive_with(root.clone(), steps, private, server);
    (root, log)
}

fn drive(
    root: PathBuf,
    steps: fn(&mut Probe, &ActiveEventLoop) -> Result<(), String>,
    private: bool,
) -> Vec<String> {
    drive_with(
        root,
        steps,
        private,
        super::compat_validation::Server::start(),
    )
}

fn drive_with(
    root: PathBuf,
    steps: fn(&mut Probe, &ActiveEventLoop) -> Result<(), String>,
    private: bool,
    server: super::compat_validation::Server,
) -> Vec<String> {
    let event_loop = EventLoop::<Event>::with_user_event()
        .with_any_thread(true)
        .build()
        .unwrap();
    let mut probe = Probe {
        app: new_app(&event_loop),
        root: root.clone(),
        url: server.url.clone(),
        phase: 0,
        started: Instant::now(),
        at: Instant::now(),
        limit: Duration::from_secs(150),
        failure: None,
        done: false,
        log: Vec::new(),
        result: Arc::new(Mutex::new(None)),
        asked: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        marks: Vec::new(),
        snapshot: Vec::new(),
        reply: None,
        steps,
        private,
        toolbar_ready: None,
        side_ready: false,
        steps_started: false,
    };
    let result = event_loop.run_app(&mut probe);
    let failure = probe.failure.clone();
    let done = probe.done;
    let log = std::mem::take(&mut probe.log);
    drop(probe);
    println!("{}", log.join("\n"));
    assert!(result.is_ok());
    assert!(failure.is_none(), "{failure:?}\n{}", log.join("\n"));
    assert!(done, "Fixture did not finish");
    drop(server);
    log
}

/// Send a hand-off as a second launch would: through the event loop.
fn hand_off(p: &Probe, request: Request) -> Result<std::sync::mpsc::Receiver<Status>, String> {
    let (reply, answer) = std::sync::mpsc::sync_channel(1);
    p.app
        .proxy
        .send_event(Event::HandOff(request, reply))
        .map_err(|_| "Hand-off could not be sent")?;
    Ok(answer)
}
/// The hand-off answer once the browser has given it.
fn answered(p: &mut Probe) -> Result<Option<Status>, String> {
    match p.reply.as_ref().map(|r| r.try_recv()) {
        Some(Ok(status)) => {
            p.reply = None;
            Ok(Some(status))
        }
        Some(Err(std::sync::mpsc::TryRecvError::Empty))
            if p.at.elapsed() < Duration::from_secs(10) =>
        {
            Ok(None)
        }
        _ => Err("The browser never answered a hand-off".into()),
    }
}

/// Routing, toolbar IPC per window, the 8-window limit, closing one window,
/// reopening it, focus-based link hand-off and a "new window" hand-off.
fn routing_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 => {
            // As in the browser: window requests arrive as events, never from
            // the idle callback.
            let proxy = p.app.proxy.clone();
            proxy
                .send_event(Event::Command(Command::NewWindow))
                .map_err(|_| "proxy")?;
            proxy
                .send_event(Event::Command(Command::NewWindow))
                .map_err(|_| "proxy")?;
            p.phase = 20;
            p.at = Instant::now();
        }
        20 if p.app.session.as_ref().is_some_and(|s| s.windows.len() == 3) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows.len() != 3 {
                return Err(format!("Expected 3 windows, found {}", s.windows.len()));
            }
            let ids: Vec<TabId> = s
                .windows
                .iter()
                .flat_map(|w| w.tabs.items.iter().map(|t| t.id))
                .collect();
            let mut unique = ids.clone();
            unique.sort();
            unique.dedup();
            if unique.len() != ids.len() {
                return Err(format!("Tab IDs repeat across windows: {ids:?}"));
            }
            let toolbars: Vec<usize> = s
                .windows
                .iter()
                .map(|w| w.toolbar.webview().as_raw() as usize)
                .collect();
            if toolbars[0] == toolbars[1]
                || toolbars[1] == toolbars[2]
                || toolbars[0] == toolbars[2]
            {
                return Err("Windows share a toolbar view".into());
            }
            p.phase = 1;
            p.at = Instant::now();
        }
        // Let each new window's first tab finish its initial blank load first.
        1 if p.at.elapsed() > Duration::from_secs(2) => {
            for window in 0..3 {
                p.command(el, window, Command::Navigate(format!("{url}?w{window}")))?;
            }
            p.phase = 10;
            p.at = Instant::now();
        }
        10 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows.iter().all(loaded)
                && (0..3).all(|i| {
                    s.windows[i]
                        .tabs
                        .active()
                        .is_some_and(|t| t.url.ends_with(&format!("?w{i}")))
                })
            {
                // A real IPC message from the second window's own toolbar.
                s.windows[1]
                    .toolbar
                    .evaluate_script("window.ipc.postMessage(JSON.stringify({action:'new_tab'}))")
                    .map_err(|_| "Toolbar IPC failed")?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                let found: Vec<Vec<String>> = s.windows.iter().map(urls).collect();
                return Err(format!("Navigation did not stay in its window: {found:?}"));
            }
        }
        11 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let counts: Vec<usize> = s.windows.iter().map(|w| w.tabs.items.len()).collect();
            if counts == [1, 2, 1] {
                p.window_event(el, 2, WindowEvent::Focused(true))?;
                p.reply = Some(hand_off(p, Request::Open(vec![format!("{url}?handed")]))?);
                p.phase = 12;
                p.at = Instant::now();
            } else if p.at.elapsed() > STALLED {
                return Err(format!(
                    "Toolbar IPC did not reach only its window: {counts:?}"
                ));
            }
        }
        12 => {
            if let Some(status) = answered(p)? {
                if status != Status::Accepted {
                    return Err(format!("Hand-off answered {status:?}"));
                }
                let s = p.app.session.as_mut().ok_or("No session")?;
                let found: Vec<Vec<String>> = s.windows.iter().map(urls).collect();
                if !found[2].iter().any(|u| u.ends_with("?handed"))
                    || found[0]
                        .iter()
                        .chain(&found[1])
                        .any(|u| u.ends_with("?handed"))
                {
                    return Err(format!(
                        "A link did not land in the focused window: {found:?}"
                    ));
                }
                p.reply = Some(hand_off(p, Request::NewWindow)?);
                p.phase = 13;
                p.at = Instant::now();
            }
        }
        13 => {
            if let Some(status) = answered(p)? {
                let windows = p.app.session.as_ref().map_or(0, |s| s.windows.len());
                if status != Status::Accepted || windows != 4 {
                    return Err(format!(
                        "New-window hand-off: {status:?}, {windows} windows"
                    ));
                }
                // Four more windows reach the limit; the fifth request is refused.
                for _ in 0..5 {
                    p.app
                        .proxy
                        .send_event(Event::Command(Command::NewWindow))
                        .map_err(|_| "proxy")?;
                }
                p.phase = 3;
                p.at = Instant::now();
            }
        }
        3 if p.at.elapsed() > Duration::from_secs(3) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows.len() != storage::MAX_WINDOWS {
                return Err(format!(
                    "Expected {} windows, found {}",
                    storage::MAX_WINDOWS,
                    s.windows.len()
                ));
            }
            let focused = s.focused_index();
            if !s.windows[focused].notice.contains("At most 8 windows") {
                return Err(format!(
                    "Ninth window was not refused with a notice: {:?}",
                    s.windows[focused].notice
                ));
            }
            // Close the second window, which has two tabs.
            p.window_event(el, 1, WindowEvent::CloseRequested)?;
            let closing = p.app.closing.is_some();
            let s = p.app.session.as_mut().ok_or("No session")?;
            if closing || s.windows.len() != 7 || s.closing_windows.len() != 1 {
                return Err(format!(
                    "Closing one window: closing={closing} windows={} retiring={}",
                    s.windows.len(),
                    s.closing_windows.len()
                ));
            }
            if !s
                .closed_windows
                .first()
                .is_some_and(|w| w.tabs.iter().any(|u| u.ends_with("?w1")))
            {
                return Err("The closed window's tabs were not kept for reopening".into());
            }
            if !s.notice.contains("Reopen closed window") {
                return Err(format!(
                    "No notice after closing a window with tabs: {:?}",
                    s.notice
                ));
            }
            p.next();
        }
        4 if p
            .app
            .session
            .as_ref()
            .is_some_and(|s| s.closing_windows.is_empty()) =>
        {
            if !(p.at.elapsed() > RETIRE_DELAY) {
                return Err("A closed window was destroyed before the retirement delay".into());
            }
            p.app
                .proxy
                .send_event(Event::Command(Command::ReopenClosedWindow))
                .map_err(|_| "proxy")?;
            p.phase = 30;
            p.at = Instant::now();
        }
        30 if p.app.session.as_ref().is_some_and(|s| s.windows.len() == 8) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let last = s.windows.last().map(urls).unwrap_or_default();
            if s.windows.len() != 8 || !last.iter().any(|u| u.ends_with("?w1")) || last.len() != 2 {
                return Err(format!(
                    "Reopened window: {} windows, tabs {last:?}",
                    s.windows.len()
                ));
            }
            p.phase = 5;
            p.at = Instant::now();
        }
        4 if p.at.elapsed() > RETIRE_DELAY + Duration::from_secs(5) => {
            return Err("A closed window was never destroyed".into());
        }
        5 => {
            // The saved session holds every window, the focused one first.
            let s = p.app.session.as_mut().ok_or("No session")?;
            s.persist();
            let saved = s.last_snapshot.borrow().clone().ok_or("Nothing saved")?;
            let focused = s.focused_index();
            if saved.other_windows.len() != 7 || saved.tabs != urls(&s.windows[focused]) {
                return Err(format!(
                    "Saved {} other windows; main {:?}, focused {:?}",
                    saved.other_windows.len(),
                    saved.tabs,
                    urls(&s.windows[focused])
                ));
            }
            p.app.user_event(el, Event::Command(Command::ExitBrowser));
            p.next();
        }
        6 if p.app.session.is_none() => {
            p.log
                .push("windows: routing, limit, close, reopen, hand-off and exit passed".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens several real windows"]
fn native_multiple_windows_routing_limit_close_reopen_and_handoff() {
    let (root, _) = run("routing", routing_steps, |_, _| {});
    // More > Exit kept every window for the next start.
    let snapshot = storage::load(&root.join("session.json")).unwrap();
    assert_eq!(snapshot.other_windows.len(), 7);
    let _ = std::fs::remove_dir_all(root);
}

/// Engine restart keeps every window's tabs; toolbar recovery stays in its window;
/// clearing waits for retired views in two windows.
fn engine_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 => {
            p.app
                .proxy
                .send_event(Event::Command(Command::NewWindow))
                .map_err(|_| "proxy")?;
            p.phase = 20;
            p.at = Instant::now();
        }
        20 if p.app.session.as_ref().is_some_and(|s| s.windows.len() == 2)
            && p.at.elapsed() > Duration::from_secs(2) =>
        {
            p.command(el, 0, Command::Navigate(format!("{url}?a")))?;
            p.command(el, 0, Command::NewTab)?;
            p.command(el, 0, Command::Navigate(format!("{url}?b")))?;
            p.command(el, 1, Command::Navigate(format!("{url}?c")))?;
            p.command(el, 1, Command::NewTab)?;
            p.command(el, 1, Command::Navigate(format!("{url}?d")))?;
            p.command(el, 1, Command::NewTab)?;
            p.command(el, 1, Command::Navigate(format!("{url}?e")))?;
            p.phase = 1;
            p.at = Instant::now();
        }
        1 if p
            .app
            .session
            .as_ref()
            .is_some_and(|s| s.windows.iter().all(loaded))
            && p.at.elapsed() > Duration::from_secs(1) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let first = s.windows[0].tabs.items[0].id;
            s.current = 0;
            s.tabs.pin(first, true);
            let second = s.windows[1].tabs.items[1].id;
            s.current = 1;
            s.tabs.select(second);
            let _ = s.activate();
            p.snapshot = s
                .windows
                .iter()
                .map(|w| {
                    (
                        w.tabs.items.iter().map(|t| t.id).collect(),
                        urls(w),
                        w.tabs.items.iter().map(|t| t.pinned).collect(),
                        w.tabs.active_index(),
                    )
                })
                .collect();
            p.marks = s
                .windows
                .iter()
                .flat_map(|w| w.tabs.items.iter().map(|t| view(&t.content)))
                .collect();
            terminate_engine(s)?;
            p.next();
        }
        2 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let restarted = s.windows.iter().all(|w| w.notice.contains("was restarted"));
            if restarted && s.windows.iter().all(loaded) {
                let now: Vec<WindowShape> = s
                    .windows
                    .iter()
                    .map(|w| {
                        (
                            w.tabs.items.iter().map(|t| t.id).collect(),
                            urls(w),
                            w.tabs.items.iter().map(|t| t.pinned).collect(),
                            w.tabs.active_index(),
                        )
                    })
                    .collect();
                if now != p.snapshot {
                    return Err(format!(
                        "Engine restart changed windows: {:?} vs {:?}",
                        now, p.snapshot
                    ));
                }
                let views: Vec<usize> = s
                    .windows
                    .iter()
                    .flat_map(|w| w.tabs.items.iter().map(|t| view(&t.content)))
                    .collect();
                // Per tab, as in the single-window restart suite: the allocator may
                // give a new view the address another tab's old view had.
                if views.len() != p.marks.len()
                    || views.iter().zip(&p.marks).any(|(new, old)| new == old)
                {
                    return Err(format!(
                        "A window's views were not rebuilt: {views:x?} was {:x?}",
                        p.marks
                    ));
                }
                // A failure reported for the toolbar of the window without focus,
                // so handling it in the focused window would be visible.
                let target = 1 - s.focused_index();
                let marks = [
                    s.windows[0].toolbar.webview().as_raw() as usize,
                    s.windows[1].toolbar.webview().as_raw() as usize,
                    target,
                ];
                let source = s.windows[target].toolbar_source;
                p.marks = marks.to_vec();
                p.app.user_event(
                    el,
                    Event::ToolbarProcess(source, crate::native_activity::Failure::Renderer),
                );
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err("The engine restart did not reach every window".into());
            }
        }
        3 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let (target, other) = (p.marks[2], 1 - p.marks[2]);
            let rebuilt = s.windows[target].toolbar.webview().as_raw() as usize;
            let kept = s.windows[other].toolbar.webview().as_raw() as usize;
            if rebuilt == p.marks[target]
                || kept != p.marks[other]
                || s.windows[other].retired_toolbar.is_some()
            {
                return Err("Toolbar recovery did not stay in its own window".into());
            }
            // Close a tab in the first window now and one in the second window
            // half a retirement delay later, so the closed second window outlives
            // the first window's retired view.
            let a = s.windows[0].tabs.items[1].id;
            p.command(el, 0, Command::CloseTab(a))?;
            p.phase = 31;
            p.at = Instant::now();
        }
        31 if p.at.elapsed() > RETIRE_DELAY / 2 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let b = s.windows[1].tabs.items[2].id;
            p.command(el, 1, Command::CloseTab(b))?;
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows.iter().any(|w| w.retired.is_empty()) {
                return Err("Closed tabs were not retired in both windows".into());
            }
            p.command(
                el,
                0,
                Command::ClearData(rust_browser::privacy::ClearRequest {
                    cookies: true,
                    confirmed: true,
                    ..Default::default()
                }),
            )?;
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.clearing.is_none() || s.windows.len() != 1 || s.closing_windows.len() != 1 {
                return Err(format!(
                    "Clearing: started={} windows={} closing={}",
                    s.clearing.is_some(),
                    s.windows.len(),
                    s.closing_windows.len()
                ));
            }
            // Clearing retires this window's tabs at the same moment it closes the
            // other window, so their delays end together. Keep the closed window
            // longer, as a slower teardown would: clearing must still wait for it.
            s.closing_windows[0].0 = Instant::now() + RETIRE_DELAY * 2;
            p.phase = 4;
            p.at = Instant::now();
        }
        4 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let retiring =
                s.windows.iter().any(|w| !w.retired.is_empty()) || !s.closing_windows.is_empty();
            let native = s.clearing.as_ref().is_some_and(|c| c.started_native);
            if native && retiring {
                return Err(
                    "Engine clearing started while a window still had retired views".into(),
                );
            }
            if s.clearing.is_none() || native {
                if p.at.elapsed() > RETIRE_DELAY * 2 || s.clearing.is_none() {
                    p.log.push(
                        "windows: engine restart, toolbar isolation and clearing passed".into(),
                    );
                    p.done = true;
                    el.exit();
                }
            } else if p.at.elapsed() > STALLED {
                return Err("Engine clearing never started".into());
            }
        }
        _ => {}
    }
    let _ = &p.result;
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; ends only the fixture's own engine process"]
fn native_multiple_windows_engine_restart_toolbar_and_clearing() {
    let (root, _) = run("engine", engine_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Startup restores every saved window; More > Exit saves them again.
fn restore_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let found: Vec<(Vec<String>, usize, Vec<bool>)> = s
                .windows
                .iter()
                .map(|w| {
                    (
                        urls(w),
                        w.tabs.active_index(),
                        w.tabs.items.iter().map(|t| t.pinned).collect(),
                    )
                })
                .collect();
            let expected = vec![
                (
                    vec![format!("{url}?m1"), format!("{url}?m2")],
                    1,
                    vec![true, false],
                ),
                (vec![format!("{url}?o1")], 0, vec![false]),
                (
                    vec![format!("{url}?o2a"), format!("{url}?o2b")],
                    0,
                    vec![false, false],
                ),
            ];
            if found != expected {
                return Err(format!("Restored windows {found:?}, expected {expected:?}"));
            }
            if s.focused_index() != 0 {
                return Err(format!(
                    "The main window was not the focused window after restore: {:?}",
                    s.focus_order
                        .iter()
                        .map(|id| s.windows.iter().position(|w| w.window.id() == *id))
                        .collect::<Vec<_>>()
                ));
            }
            // Every restored window follows the saved vertical-tabs setting (v0.21),
            // with its column beside the toolbar and page, never over them.
            for index in 0..s.windows.len() {
                let views = shown_views_in(s, index);
                if s.windows[index].tabs_view.is_none() || named(&views, "tabs").is_none() {
                    return Err(format!(
                        "Restored window {index} has no tab column: {views:?}"
                    ));
                }
                check_no_overlap_in(s, index, &format!("restored window {index}"))?;
            }
            p.app.user_event(el, Event::Command(Command::ExitBrowser));
            // Hiding the windows lets Windows activate another one, as it does on
            // a foreground desktop. That must not change what Exit saved.
            p.window_event(el, 2, WindowEvent::Focused(true))?;
            p.next();
        }
        1 if p.app.session.is_none() => {
            p.log.push("windows: restore and exit passed".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens several real windows"]
fn native_multiple_windows_restore_and_exit() {
    let (root, _) = run("restore", restore_steps, |root, url| {
        let snapshot = Snapshot {
            tabs: vec![format!("{url}?m1"), format!("{url}?m2")],
            active: 1,
            pinned: vec![true, false],
            other_windows: vec![
                storage::WindowSnapshot {
                    tabs: vec![format!("{url}?o1")],
                    ..Default::default()
                },
                storage::WindowSnapshot {
                    tabs: vec![format!("{url}?o2a"), format!("{url}?o2b")],
                    ..Default::default()
                },
            ],
            settings: rust_browser::settings::Settings {
                vertical_tabs: true,
                ..Default::default()
            },
            ..Snapshot::default()
        };
        storage::save(&root.join("session.json"), &snapshot).unwrap();
    });
    let saved = storage::load(&root.join("session.json")).unwrap();
    assert_eq!(saved.other_windows.len(), 2);
    assert_eq!(saved.tabs.len(), 2);
    assert_eq!(saved.pinned, vec![true, false]);
    assert!(saved.settings.vertical_tabs);
    let _ = std::fs::remove_dir_all(root);
}

/// Every content view's password and autofill settings, then every toolbar's.
fn form_settings(s: &Session) -> Result<(Vec<Forms>, Vec<Forms>), String> {
    let read = |view: &wry::WebView| {
        native_security::forms(view).map_err(|e| format!("Settings unreadable: {e}"))
    };
    let mut pages = Vec::new();
    let mut toolbars = Vec::new();
    for window in &s.windows {
        for tab in &window.tabs.items {
            pages.push(read(&tab.content.engine.web().view)?);
        }
        toolbars.push(read(&window.toolbar)?);
    }
    Ok((pages, toolbars))
}

/// Every content view has `pages` and every toolbar has both off.
fn expect_forms(s: &Session, pages: Forms, step: &str) -> Result<(), String> {
    let (found, toolbars) = form_settings(s)?;
    if found.is_empty() || found.iter().any(|f| *f != pages) {
        return Err(format!("{step}: pages {found:?}, expected {pages:?}"));
    }
    if toolbars.iter().any(|f| *f != Forms::default()) {
        return Err(format!(
            "{step}: a toolbar may save passwords or fill forms: {toolbars:?}"
        ));
    }
    Ok(())
}

use native_security::Forms;
/// "Fill in forms automatically" on. WebView2's own password saving stays off
/// whatever "Save and fill passwords" says: Rust Browser keeps its own logins.
const AUTOFILL: Forms = Forms {
    passwords: false,
    autofill: true,
};

/// The switches start off (WebView2's own default turns autofill on), apply at
/// once to open views, reach new tabs, new windows and views rebuilt after an
/// engine restart, and never reach a toolbar. WebView2's password saving is
/// never on.
fn forms_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.settings.save_passwords || s.settings.autofill {
                return Err("A new profile has a switch on".into());
            }
            expect_forms(s, Forms::default(), "new profile")?;
            p.command(el, 0, Command::Navigate(format!("{url}?form")))?;
            p.command(el, 0, Command::SetSavePasswords(true))?;
            p.command(el, 0, Command::SetAutofill(true))?;
            let s = p.app.session.as_mut().ok_or("No session")?;
            if !s.settings.save_passwords || !s.settings.autofill {
                return Err("The switches were not saved in settings".into());
            }
            expect_forms(s, AUTOFILL, "switched on")?;
            p.command(el, 0, Command::NewTab)?;
            let s = p.app.session.as_mut().ok_or("No session")?;
            expect_forms(s, AUTOFILL, "new tab")?;
            p.app
                .proxy
                .send_event(Event::Command(Command::NewWindow))
                .map_err(|_| "proxy")?;
            p.next();
        }
        1 if p.app.session.as_ref().is_some_and(|s| s.windows.len() == 2) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            expect_forms(s, AUTOFILL, "new window")?;
            p.next();
        }
        2 if p.at.elapsed() > Duration::from_secs(1)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            p.marks = s
                .windows
                .iter()
                .flat_map(|w| w.tabs.items.iter().map(|t| view(&t.content)))
                .collect();
            terminate_engine(s)?;
            p.next();
        }
        3 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let restarted = s.windows.iter().all(|w| w.notice.contains("was restarted"));
            if restarted && s.windows.iter().all(loaded) {
                let views: Vec<usize> = s
                    .windows
                    .iter()
                    .flat_map(|w| w.tabs.items.iter().map(|t| view(&t.content)))
                    .collect();
                if views.len() != p.marks.len()
                    || views.iter().zip(&p.marks).any(|(new, old)| new == old)
                {
                    return Err("The engine restart did not rebuild every view".into());
                }
                expect_forms(s, AUTOFILL, "after engine restart")?;
                p.command(el, 1, Command::SetAutofill(false))?;
                let s = p.app.session.as_mut().ok_or("No session")?;
                expect_forms(s, Forms::default(), "autofill switched off")?;
                p.log
                    .push("forms: switches apply live, to new tabs, windows and restarts".into());
                p.done = true;
                el.exit();
            } else if p.at.elapsed() > STALLED {
                return Err("The engine restart did not finish".into());
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; ends only the fixture's own engine process"]
fn native_passwords_and_autofill_follow_the_switches() {
    let (root, _) = run("forms", forms_steps, |_, _| {});
    // The switches are saved with the other settings.
    let saved = storage::load(&root.join("session.json")).unwrap();
    assert!(saved.settings.save_passwords);
    assert!(!saved.settings.autofill);
    let _ = std::fs::remove_dir_all(root);
}

/// A private window never saves passwords or fills forms, even when its
/// in-memory settings say so, and refuses to change the switches.
fn private_forms_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    if p.phase == 0 && p.at.elapsed() < Duration::from_secs(1) {
        return Ok(());
    }
    let s = p.app.session.as_mut().ok_or("No session")?;
    if p.phase > 0 {
        return private_sign_in(p, el);
    }
    if !s.private {
        return Err("The fixture did not start a private window".into());
    }
    expect_forms(s, Forms::default(), "private window")?;
    if s.command(Command::SetSavePasswords(true)).is_ok()
        || s.command(Command::SetAutofill(true)).is_ok()
    {
        return Err("A private window accepted a password or autofill switch".into());
    }
    // Private windows never import bookmarks.
    if s.command(Command::ImportBookmarks).is_ok()
        || s.library_action(Action::ImportBookmarks(Default::default()))
            .is_ok()
    {
        return Err("A private window accepted a bookmark import".into());
    }
    if s.command(Command::ImportPasswords).is_ok() {
        return Err("A private window accepted a password import".into());
    }
    if !s.toolbar_autofill_clears.is_empty() {
        return Err("A private window ran the toolbar autofill cleanup".into());
    }
    s.settings.save_passwords = true;
    s.settings.autofill = true;
    s.open_tab(navigation::HOME.into())
        .map_err(|e| e.to_string())?;
    expect_forms(s, Forms::default(), "private new tab")?;
    // No website view of a private window carries the login helper.
    if s.tabs
        .items
        .iter()
        .any(|t| t.content.engine.system().is_some_and(|e| e.forms.is_some()))
    {
        return Err("A private window's page has the login helper".into());
    }
    let url = format!("{}login.html", p.url);
    p.command(el, 0, Command::Navigate(url))?;
    p.next();
    Ok(())
}

/// A login submitted in a private window, with saving switched on in memory,
/// is never offered, kept or filled.
fn private_sign_in(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    match p.phase {
        1 if loaded_login(p) => {
            eval_page(p, &submit_login("private-user", "private-secret"))?;
            p.next();
        }
        // The page counted its submission, so a helper would have sent it.
        2 if page_answer(p)?.is_some_and(|v| v == 1) => {
            let file = p.root.join(rust_browser::login_store::FILE);
            let s = p.s()?;
            if s.offer.is_some() || s.offers != 0 {
                return Err("A private window offered to save a login".into());
            }
            if s.login_store().is_ok() || file.exists() {
                return Err("A private window kept a login store".into());
            }
            if s.command(Command::FillLogin("private-user".into())).is_ok() {
                return Err("A private window filled a login".into());
            }
            let login = || crate::ui::LoginId {
                origin: "https://a.test".into(),
                username: "me".into(),
            };
            if s.command(Command::ListLogins { retry: true }).is_ok()
                || s.command(Command::ShowLogin(login())).is_ok()
                || s.command(Command::DeleteLogin(login())).is_ok()
            {
                return Err("A private window listed, showed or deleted a login".into());
            }
            p.log
                .push("forms: private windows never save passwords or forms".into());
            p.done = true;
            el.exit();
        }
        _ if p.at.elapsed() > STALLED => {
            return Err(format!("Private sign-in stalled at phase {}", p.phase));
        }
        _ => {}
    }
    Ok(())
}

/// Fill the fixture's sign-in form as typing would and submit it; answers
/// how many times the page counted a submission.
fn submit_login(username: &str, password: &str) -> String {
    format!(
        "(()=>{{const set=(id,v)=>{{const e=document.getElementById(id);e.value=v;e.dispatchEvent(new Event('input',{{bubbles:true}}))}};set('u',{});set('p',{});document.getElementById('f').requestSubmit();return Number(document.documentElement.dataset.submitted)}})()",
        serde_json::to_string(username).unwrap_or_default(),
        serde_json::to_string(password).unwrap_or_default()
    )
}

/// The active tab shows a sign-in page that finished loading.
fn loaded_login(p: &Probe) -> bool {
    p.app.session.as_ref().is_some_and(|s| {
        s.tabs
            .active()
            .is_some_and(|t| t.url.contains("login") && !t.content.state.loading)
    })
}

/// The answer to the last page or toolbar script, as JSON (`None` until it
/// came).
fn page_answer(p: &Probe) -> Result<Option<serde_json::Value>, String> {
    let Some(text) = p.result.lock().unwrap().clone() else {
        return Ok(None);
    };
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    // Scripts that return JSON text are answered with it as a string.
    Ok(Some(match &value {
        serde_json::Value::String(inner) => serde_json::from_str(inner).unwrap_or(value),
        _ => value,
    }))
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real private window"]
fn native_private_windows_never_save_passwords_or_forms() {
    let (root, _) = run("private-forms", private_forms_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The active tab's login form state: whether the helper found a login form,
/// and the usernames saved for its site.
fn active_forms(p: &Probe) -> Option<(bool, Vec<String>)> {
    let tab = p.app.session.as_ref()?.tabs.active()?;
    Some((tab.content.forms.login, tab.content.forms.logins.clone()))
}

/// The helper world the active tab's page reported from, as a number.
fn active_context(p: &Probe) -> Option<usize> {
    let tab = p.app.session.as_ref()?.tabs.active()?;
    usize::try_from(tab.content.forms.context?).ok()
}

/// The password panel as the toolbar shows it, as JSON; then `then` runs in
/// the toolbar (a click on one of its buttons).
fn password_panel(then: &str) -> String {
    format!(
        "(()=>{{const b=id=>document.getElementById(id);const r={{button:!b('password-button').hidden,open:!b('password-panel').hidden,title:b('password-title').textContent,detail:b('password-detail').textContent,note:b('password-note').textContent,fill:[...b('password-fill').querySelectorAll('button')].map(x=>x.textContent)}};{then};return JSON.stringify(r)}})()"
    )
}

/// The sign-in form's values, as JSON.
const LOGIN_VALUES: &str =
    "JSON.stringify({u:document.getElementById('u').value,p:document.getElementById('p').value})";

/// Ask `script` of the page again every 300 ms until `done` accepts its answer.
fn poll_page(
    p: &mut Probe,
    script: &str,
    done: impl Fn(&serde_json::Value) -> bool,
) -> Result<Option<serde_json::Value>, String> {
    if let Some(answer) = page_answer(p)?
        && done(&answer)
    {
        return Ok(Some(answer));
    }
    let waited = p.at.elapsed().as_millis() as usize;
    if p.marks
        .first()
        .is_none_or(|asked| waited.saturating_sub(*asked) > 300)
    {
        eval_page(p, script)?;
        p.marks = vec![waited];
    }
    Ok(None)
}

/// Rust Browser's own logins on Windows: a new tab's first page already has the
/// helper; a submitted login is offered in the password panel and saved from
/// it, encrypted in the profile; the panel then offers to fill it and fills it
/// when chosen; a login saved as it is is not offered again; "Never for this
/// site" stops offers there but not on another site.
fn logins_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use rust_browser::login_store::{FILE, LoginStore};
    let login = format!("{}login.html", p.url);
    let other = login.replace("127.0.0.1", "localhost");
    let origin = rust_browser::logins::origin(&login).ok_or("Fixture origin")?;
    let offer = |p: &Probe| {
        p.app.session.as_ref().and_then(|s| {
            s.offer
                .as_ref()
                .map(|o| (o.id, o.username.clone(), s.offers))
        })
    };
    if p.at.elapsed() > STALLED {
        return Err(format!(
            "Logins stalled: forms {:?}, offer {:?}, notice {:?}, answer {:?}",
            active_forms(p),
            offer(p),
            p.app.session.as_ref().map(|s| s.notice.clone()),
            p.result.lock().unwrap().clone()
        ));
    }
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            p.command(el, 0, Command::SetSavePasswords(true))?;
            // The view's very first page: the helper must already be there.
            p.command(el, 0, Command::NewTab)?;
            p.command(el, 0, Command::Navigate(login))?;
            p.next();
        }
        1 if loaded_login(p) && active_forms(p).is_some_and(|(found, _)| found) => {
            eval_page(p, &submit_login("me@fixture", "fixture-secret-1"))?;
            p.next();
        }
        2 if offer(p).is_some_and(|(_, user, count)| user == "me@fixture" && count == 1) => {
            eval_toolbar(p, &password_panel("b('password-save').click()"))?;
            p.next();
        }
        3 if offer(p).is_none() && page_answer(p)?.is_some() => {
            let panel = page_answer(p)?.unwrap_or_default();
            if panel["open"] != true
                || panel["title"] != "Save password for 127.0.0.1?"
                || panel["detail"] != "Username: me@fixture"
                || !panel["note"]
                    .as_str()
                    .is_some_and(|n| n.contains("Windows account"))
            {
                return Err(format!("The offer was shown as {panel}"));
            }
            let store = LoginStore::open(&p.root).map_err(|e| e.to_string())?;
            if store
                .password(&origin, "me@fixture")
                .map_err(|e| e.to_string())?
                .as_deref()
                != Some("fixture-secret-1")
            {
                return Err("Save did not keep the login".into());
            }
            let file = std::fs::read(p.root.join(FILE)).map_err(|e| e.to_string())?;
            if String::from_utf8_lossy(&file).contains("fixture-secret-1") {
                return Err("The login store holds a password in plain text".into());
            }
            p.log
                .push("logins: offered in the panel and saved encrypted".into());
            // The reloaded page reports from a helper world of its own.
            p.marks = vec![active_context(p).unwrap_or_default()];
            p.command(el, 0, Command::Reload)?;
            p.next();
        }
        4 if loaded_login(p)
            && active_context(p).is_some_and(|c| Some(&c) != p.marks.first())
            && active_forms(p).is_some_and(|(found, logins)| found && logins == ["me@fixture"]) =>
        {
            p.marks.clear();
            let fill = "b('password-button').click();[...b('password-fill').querySelectorAll('button')].find(x=>x.textContent==='Fill me@fixture')?.click()";
            eval_toolbar(p, &password_panel(fill))?;
            p.next();
        }
        5 if p.marks.is_empty() => {
            let panel = page_answer(p)?;
            if let Some(panel) = panel {
                if panel["fill"] != serde_json::json!(["Fill me@fixture"])
                    || panel["title"] != "Saved for 127.0.0.1"
                {
                    return Err(format!("The fill choices were shown as {panel}"));
                }
                p.marks = vec![0];
                forget_answer(&p.result, &p.asked);
            }
        }
        5 => {
            if poll_page(p, LOGIN_VALUES, |v| {
                v["u"] == "me@fixture" && v["p"] == "fixture-secret-1"
            })?
            .is_some()
            {
                p.log.push("logins: filled when chosen in the panel".into());
                p.marks.clear();
                // The filled login as it is (not offered), then a new one.
                let script = format!(
                    "{};{}",
                    "document.getElementById('f').requestSubmit()",
                    submit_login("second@fixture", "fixture-secret-2")
                );
                eval_page(p, &script)?;
                p.next();
            }
        }
        6 if offer(p).is_some_and(|(_, user, _)| user == "second@fixture") => {
            let (id, _, count) = offer(p).ok_or("offer")?;
            if count != 2 {
                return Err(format!("A saved login was offered again ({count} offers)"));
            }
            p.command(
                el,
                0,
                Command::AnswerPasswordOffer {
                    id,
                    answer: ui::OfferAnswer::Never,
                },
            )?;
            if !p.s()?.settings.password_never_sites.contains(&origin) {
                return Err("Never for this site was not kept".into());
            }
            forget_answer(&p.result, &p.asked);
            eval_page(p, &submit_login("third@fixture", "fixture-secret-3"))?;
            p.next();
        }
        7 if page_answer(p)?.is_some() => {
            p.command(el, 0, Command::Navigate(other))?;
            p.next();
        }
        8 if loaded_login(p)
            && active_forms(p).is_some_and(|(found, _)| found)
            && p.app
                .session
                .as_ref()
                .and_then(|s| s.tabs.active())
                .is_some_and(|t| t.url.contains("localhost")) =>
        {
            eval_page(p, &submit_login("elsewhere@fixture", "fixture-secret-4"))?;
            p.next();
        }
        9 if offer(p).is_some() => {
            let (_, user, count) = offer(p).ok_or("offer")?;
            if user != "elsewhere@fixture" || count != 3 {
                return Err(format!(
                    "After Never for this site: offer for {user}, {count} offers"
                ));
            }
            p.log
                .push("logins: saved ones and never-sites are not offered".into());
            p.command(
                el,
                0,
                Command::ClearData(rust_browser::privacy::ClearRequest {
                    passwords: true,
                    confirmed: true,
                    ..Default::default()
                }),
            )?;
            p.next();
        }
        10 if p.app.session.as_ref().is_some_and(|s| s.clearing.is_none()) => {
            let s = p.s()?;
            if s.offer.is_some() || !s.notice.contains("Saved passwords cleared.") {
                return Err(format!(
                    "Clearing passwords left an offer or said {:?}",
                    s.notice
                ));
            }
            if p.root.join(FILE).exists() {
                return Err("Clearing passwords left the login store".into());
            }
            p.log.push("logins: cleared with browsing data".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_logins_are_offered_saved_and_filled() {
    let (root, _) = run("logins", logins_steps, |_, _| {});
    let saved = storage::load(&root.join("session.json")).unwrap();
    assert!(saved.settings.save_passwords);
    assert_eq!(saved.settings.password_never_sites.len(), 1);
    let _ = std::fs::remove_dir_all(root);
}

/// The site the import fixture's logins belong to: HTTPS, served from a folder
/// by WebView2 itself, so no certificate or network is needed.
const IMPORT_HOST: &str = "import-fixture.test";

/// What Settings shows of the password import, as JSON.
const IMPORT_REPORT: &str = "(()=>{const b=id=>document.getElementById(id);const r=b('password-import-report');return JSON.stringify({shown:!r.hidden&&r.getClientRects().length>0,kind:r.dataset.kind||'',summary:b('password-import-summary').textContent,skipped:[...b('password-import-skipped').children].map(x=>x.textContent),remind:!b('password-import-remind').hidden,saving:b('password-import-saving').textContent,off:!b('password-import-off').hidden,on:b('save-passwords').checked})})()";

/// Choose `file` in Settings: the next file picker answers with it at once.
fn import_through_settings(p: &mut Probe, file: &str) -> Result<(), String> {
    let path = p.root.join("export").join(file);
    p.s()?.picked_passwords = Some(path);
    eval_toolbar(p, "document.getElementById('import-passwords').click()")
}

/// Settings > Import passwords: a CSV is imported into the encrypted store with
/// a counted report, saving and filling turns on, an imported login fills an
/// HTTPS page, the report's button turns saving off again, a second import adds
/// nothing, and a file that is not a passwords file is refused.
fn password_import_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    if p.at.elapsed() > STALLED {
        return Err(format!(
            "The password import stalled: forms {:?}, notice {:?}, answer {:?}",
            active_forms(p),
            p.app.session.as_ref().map(|s| s.notice.clone()),
            p.result.lock().unwrap().clone()
        ));
    }
    match p.phase {
        0 => {
            let s = p.s()?;
            s.settings.password_never_sites = vec!["https://never.test".into()];
            if s.settings.save_passwords {
                return Err("The fixture started with password saving on".into());
            }
            p.command(el, 0, Command::ShowPanel(Panel::Settings))?;
            import_through_settings(p, "passwords.csv")?;
            p.next();
        }
        1 => {
            if let Some(report) = poll_toolbar(p, IMPORT_REPORT, |r| r["shown"] == true)? {
                let expected = serde_json::json!({
                    "shown": true,
                    "kind": "info",
                    "summary": "21 passwords added.",
                    "skipped": [
                        "1 already saved (the saved login was kept)",
                        "1 not for an HTTPS site",
                        "1 for a site set to never save",
                        "1 past the limit of logins for one site",
                        "1 empty or not valid (rows 5)",
                    ],
                    "remind": true,
                    "saving": "Save and fill passwords was turned on, so Rust Browser can fill these logins.",
                    "off": true,
                    "on": true,
                });
                if report != expected {
                    return Err(format!("The report was {report}"));
                }
                let site = p.root.join("site");
                let s = p.s()?;
                if !s.settings.save_passwords || !s.settings.own_logins_explained {
                    return Err("The import did not turn password saving on".into());
                }
                let store = s.login_store().map_err(|e| e.to_string())?;
                let kept = store
                    .password("https://saved.test", "me")
                    .map_err(|e| e.to_string())?;
                if store.list().len() != 22 || kept.as_deref() != Some("kept-secret") {
                    return Err("The import replaced or lost a saved login".into());
                }
                // SAFETY: a live view of this fixture; the strings outlive the call.
                unsafe {
                    s.tabs
                        .active()
                        .ok_or("No tab")?
                        .content
                        .engine
                        .web()
                        .view
                        .webview()
                        .cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3>()
                        .and_then(|view| {
                            view.SetVirtualHostNameToFolderMapping(
                                &windows::core::HSTRING::from(IMPORT_HOST),
                                &windows::core::HSTRING::from(site.as_os_str()),
                                webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY,
                            )
                        })
                        .map_err(|e| format!("The HTTPS page could not be served: {e}"))?;
                }
                p.log
                    .push("password import: counted report in Settings".into());
                p.command(
                    el,
                    0,
                    Command::Navigate(format!("https://{IMPORT_HOST}/login.html")),
                )?;
                p.next();
            }
        }
        2 if loaded_login(p)
            && active_forms(p).is_some_and(|(found, logins)| found && logins == ["me@import"]) =>
        {
            let fill = "b('password-button').click();[...b('password-fill').querySelectorAll('button')].find(x=>x.textContent==='Fill me@import')?.click()";
            eval_toolbar(p, &password_panel(fill))?;
            p.next();
        }
        3 if page_answer(p)?.is_some() => {
            forget_answer(&p.result, &p.asked);
            p.next();
        }
        4 => {
            // The quoted field keeps its comma and doubled quote.
            if poll_page(p, LOGIN_VALUES, |v| {
                v["u"] == "me@import" && v["p"] == "imported,\"secret"
            })?
            .is_some()
            {
                p.marks.clear();
                p.log
                    .push("password import: filled on an HTTPS page".into());
                p.command(el, 0, Command::ShowPanel(Panel::Settings))?;
                eval_toolbar(p, "document.getElementById('password-import-off').click()")?;
                p.next();
            }
        }
        5 => {
            if let Some(report) = poll_toolbar(p, IMPORT_REPORT, |r| r["on"] == false)? {
                if report["off"] != false
                    || report["saving"]
                        != "Save and fill passwords is off, so these logins are kept but not filled."
                    || p.s()?.settings.save_passwords
                {
                    return Err(format!("Turning saving off showed {report}"));
                }
                import_through_settings(p, "passwords.csv")?;
                p.next();
            }
        }
        6 => {
            if let Some(report) = poll_toolbar(p, IMPORT_REPORT, |r| {
                r["summary"] == "No passwords were added."
            })? {
                // Every row that was added before is now already saved.
                if report["skipped"][0] != "22 already saved (the saved login was kept)"
                    || report["on"] != false
                    || report["saving"] != ""
                    || p.s()?
                        .login_store()
                        .map_err(|e| e.to_string())?
                        .list()
                        .len()
                        != 22
                {
                    return Err(format!("A second import showed {report}"));
                }
                p.log
                    .push("password import: a second import adds nothing".into());
                import_through_settings(p, "bookmarks.html")?;
                p.next();
            }
        }
        7 => {
            if let Some(report) = poll_toolbar(p, IMPORT_REPORT, |r| r["kind"] == "error")? {
                if !report["summary"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("This is not a passwords file"))
                    || report["remind"] != false
                {
                    return Err(format!("A wrong file showed {report}"));
                }
                p.log
                    .push("password import: a wrong file is refused".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_passwords_import_from_a_csv_and_fill() {
    let (root, _) = run("password-import", password_import_steps, |root, _| {
        rust_browser::login_store::LoginStore::open(root)
            .unwrap()
            .save("https://saved.test", "me", "kept-secret")
            .unwrap();
        let mut csv = format!(
            "name,url,username,password,note\r\n\
             a,https://{IMPORT_HOST}/login,me@import,\"imported,\"\"secret\",\r\n\
             b,https://saved.test/,me,import-secret-2,\r\n\
             c,http://plain.test/,me,import-secret-3,\r\n\
             d,https://never.test/,me,import-secret-4,\r\n\
             e,https://empty.test/,me,,\r\n"
        );
        for i in 0..21 {
            csv += &format!("f,https://many.test/,user{i},import-secret-5,\r\n");
        }
        std::fs::create_dir(root.join("export")).unwrap();
        std::fs::write(root.join("export/passwords.csv"), csv).unwrap();
        std::fs::write(
            root.join("export/bookmarks.html"),
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>",
        )
        .unwrap();
        std::fs::create_dir(root.join("site")).unwrap();
        std::fs::write(
            root.join("site/login.html"),
            "<!doctype html><title>Sign in</title><form id='f'><input id='u' autocomplete='username'><input id='p' type='password'><button>Sign in</button></form>",
        )
        .unwrap();
    });
    // Nothing the browser itself wrote holds a password or a skipped login.
    let mut files = vec![root.clone()];
    let mut read = 0;
    while let Some(path) = files.pop() {
        let name = path.file_name().unwrap_or_default().to_os_string();
        if path.is_dir() {
            // The export itself, and WebView2's own data.
            if name != "export" && name != "content" && name != "toolbar" {
                files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            }
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        for secret in ["imported,", "import-secret", "plain.test"] {
            assert!(!text.contains(secret), "{} holds {secret}", path.display());
        }
        read += 1;
    }
    assert!(read >= 2, "only {read} files checked");
    let _ = std::fs::remove_dir_all(root);
}

/// What Settings > Passwords shows, as JSON: each row's site, username and
/// password (`null` while hidden), and whether the toolbar holds any of the
/// fixture's passwords.
const LOGIN_LIST: &str = "(()=>{const b=id=>document.getElementById(id);const l=b('logins-list');return JSON.stringify({rows:[...l.children].map(r=>{const p=r.querySelector('.login-password');return [r.querySelector('.title').textContent,r.querySelector('.secondary').textContent,p.hidden?null:p.textContent,r.querySelector('button').textContent]}),shown:l.getClientRects().length>0,status:b('logins-status').textContent,holds:/-secret/.test(document.documentElement.outerHTML+JSON.stringify(savedRows)),focus:!!document.activeElement.closest('#logins-list')})})()";

/// Ask the toolbar for `script`'s answer every 300 ms until `done` accepts it.
fn poll_toolbar(
    p: &mut Probe,
    script: &str,
    done: impl Fn(&serde_json::Value) -> bool,
) -> Result<Option<serde_json::Value>, String> {
    if let Some(answer) = page_answer(p)?
        && answer.is_object()
        && done(&answer)
    {
        p.marks.clear();
        return Ok(Some(answer));
    }
    let waited = p.at.elapsed().as_millis() as usize;
    if waited.saturating_sub(p.marks.first().copied().unwrap_or(0)) > 300 {
        eval_toolbar(p, script)?;
        p.marks = vec![waited];
    }
    Ok(None)
}

/// Settings > Passwords: every login is listed with its password hidden and not
/// sent; an import adds its login to the open list; search narrows it by site or
/// username; Show fetches one password and Hide removes it; Delete removes one
/// login and leaves the others; leaving Settings forgets the list.
fn password_list_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use serde_json::json;
    if p.at.elapsed() > STALLED {
        return Err(format!(
            "The Passwords list stalled: notice {:?}, answer {:?}",
            p.app.session.as_ref().map(|s| s.notice.clone()),
            p.result.lock().unwrap().clone()
        ));
    }
    let click = |row: usize, button: usize| {
        format!(
            "document.getElementById('logins-list').children[{row}].querySelectorAll('button')[{button}].click()"
        )
    };
    let search = |text: &str| {
        format!(
            "(()=>{{const q=document.getElementById('logins-query');q.value='{text}';q.dispatchEvent(new Event('input',{{bubbles:true}}))}})()"
        )
    };
    let hidden = |site: &str, name: &str| json!([site, name, null, "Show"]);
    let local = hidden("http://127.0.0.1:8080", "No username");
    let ann = hidden("alpha.test", "ann");
    let bob = hidden("beta.test:8443", "bob");
    let cy = hidden("gamma.test", "cy");
    match p.phase {
        0 => {
            p.command(el, 0, Command::ShowPanel(Panel::Settings))?;
            p.next();
        }
        1 => {
            let rows = json!([local, ann, bob]);
            if let Some(list) = poll_toolbar(p, LOGIN_LIST, |l| l["rows"] == rows)? {
                if list["shown"] != true
                    || list["holds"] != false
                    || list["status"] != "3 saved passwords"
                {
                    return Err(format!("The list opened as {list}"));
                }
                p.log.push("passwords: listed without passwords".into());
                import_through_settings(p, "passwords.csv")?;
                p.next();
            }
        }
        2 => {
            let rows = json!([local, ann, bob, cy]);
            if poll_toolbar(p, LOGIN_LIST, |l| l["rows"] == rows)?.is_some() {
                p.log.push("passwords: an import updates the list".into());
                eval_toolbar(p, &search("BETA"))?;
                p.next();
            }
        }
        3 => {
            let rows = json!([bob]);
            if let Some(list) = poll_toolbar(p, LOGIN_LIST, |l| l["rows"] == rows)? {
                if list["status"] != "1 of 4 saved passwords matches" {
                    return Err(format!("A site search showed {list}"));
                }
                // An address pasted whole finds its site.
                eval_toolbar(p, &search("https://alpha.test/login"))?;
                p.next();
            }
        }
        4 => {
            let rows = json!([ann]);
            if poll_toolbar(p, LOGIN_LIST, |l| l["rows"] == rows)?.is_some() {
                eval_toolbar(p, &search("CY"))?;
                p.next();
            }
        }
        5 => {
            let rows = json!([cy]);
            if poll_toolbar(p, LOGIN_LIST, |l| l["rows"] == rows)?.is_some() {
                eval_toolbar(p, &search("nobody"))?;
                p.next();
            }
        }
        6 => {
            if poll_toolbar(p, LOGIN_LIST, |l| {
                l["rows"] == json!([]) && l["status"] == "No saved passwords match."
            })?
            .is_some()
            {
                p.log
                    .push("passwords: searched by site and username".into());
                eval_toolbar(p, &search(""))?;
                p.next();
            }
        }
        7 => {
            let rows = json!([local, ann, bob, cy]);
            if poll_toolbar(p, LOGIN_LIST, |l| l["rows"] == rows)?.is_some() {
                eval_toolbar(p, &click(2, 0))?;
                p.next();
            }
        }
        8 => {
            let shown = json!(["beta.test:8443", "bob", "<b>beta-secret\"", "Hide"]);
            let rows = json!([local, ann, shown, cy]);
            if poll_toolbar(p, LOGIN_LIST, |l| l["rows"] == rows)?.is_some() {
                eval_toolbar(p, &click(2, 0))?;
                p.next();
            }
        }
        9 => {
            let rows = json!([local, ann, bob, cy]);
            if poll_toolbar(p, LOGIN_LIST, |l| l["rows"] == rows && l["holds"] == false)?.is_some()
            {
                p.log.push("passwords: shown and hidden again".into());
                // Delete asks first, then Delete password confirms.
                let delete = "(()=>{const d=document.getElementById('logins-list').children[1].querySelectorAll('button')[1];d.focus();d.click();const asked=document.getElementById('confirm-dialog').open;document.getElementById('confirm-ok').click();return JSON.stringify({asked})})()";
                eval_toolbar(p, delete)?;
                p.next();
            }
        }
        10 if page_answer(p)?.is_some() => {
            if page_answer(p)?.is_some_and(|a| a["asked"] != true) {
                return Err("Deleting a login did not ask first".into());
            }
            p.next();
        }
        11 => {
            let rows = json!([local, bob, cy]);
            if let Some(list) = poll_toolbar(p, LOGIN_LIST, |l| l["rows"] == rows)? {
                if list["focus"] != true {
                    return Err(format!("Deleting lost the keyboard's place: {list}"));
                }
                let s = p.s()?;
                let store = s.login_store().map_err(|e| e.to_string())?;
                let kept = store
                    .password("https://beta.test:8443", "bob")
                    .map_err(|e| e.to_string())?;
                if store.list().len() != 3 || kept.as_deref() != Some("<b>beta-secret\"") {
                    return Err("Deleting a login changed another".into());
                }
                p.log.push("passwords: one login deleted".into());
                eval_toolbar(p, &click(0, 0))?;
                p.next();
            }
        }
        12 => {
            if poll_toolbar(p, LOGIN_LIST, |l| l["rows"][0][2] == "local-secret")?.is_some() {
                p.command(el, 0, Command::ClosePanel)?;
                p.next();
            }
        }
        13 => {
            let forgotten = poll_toolbar(p, LOGIN_LIST, |l| {
                l["rows"] == json!([]) && l["holds"] == false
            })?;
            if forgotten.is_some() {
                p.log
                    .push("passwords: forgotten when Settings closes".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_passwords_list_searches_shows_and_deletes() {
    let (root, _) = run("password-list", password_list_steps, |root, _| {
        let mut store = rust_browser::login_store::LoginStore::open(root).unwrap();
        for (origin, username, password) in [
            ("https://beta.test:8443", "bob", "<b>beta-secret\""),
            ("https://alpha.test", "ann", "alpha-secret"),
            ("http://127.0.0.1:8080", "", "local-secret"),
        ] {
            store.save(origin, username, password).unwrap();
        }
        std::fs::create_dir(root.join("export")).unwrap();
        std::fs::write(
            root.join("export/passwords.csv"),
            "url,username,password\r\nhttps://gamma.test/,cy,gamma-secret\r\n",
        )
        .unwrap();
    });
    let left = rust_browser::login_store::LoginStore::open(&root)
        .unwrap()
        .list();
    assert!(
        !left
            .iter()
            .any(|(origin, _)| origin == "https://alpha.test")
    );
    let _ = std::fs::remove_dir_all(root);
}

/// A hostile page cannot reach the login helper: it cannot see or call the
/// helper's channel, so its forged login is never offered; a same-site frame's
/// submitted login is not offered either; and a fill chosen by the user goes
/// to the helper, never to the page's own function of the same name, and
/// never into the frame.
fn login_isolation_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let probe = format!("{}login-probe.html", p.url);
    const FRAME: &str = "document.documentElement.dataset.frameSubmitted||''";
    const REPORT: &str = "JSON.stringify({u:document.getElementById('u').value,p:document.getElementById('p').value,stolen:document.documentElement.dataset.stolen??null,saw:JSON.parse(document.documentElement.dataset.pageSaw||'null'),frame:{u:frames[0].document.getElementById('u').value,p:frames[0].document.getElementById('p').value}})";
    if p.at.elapsed() > STALLED {
        return Err(format!(
            "Isolation stalled: forms {:?}, answer {:?}",
            active_forms(p),
            p.result.lock().unwrap().clone()
        ));
    }
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            p.command(el, 0, Command::SetSavePasswords(true))?;
            p.command(el, 0, Command::Navigate(probe))?;
            p.next();
        }
        1 if loaded_login(p)
            && active_forms(p).is_some_and(|(found, logins)| found && logins == ["saved-user"]) =>
        {
            p.next();
        }
        2 => {
            if poll_page(p, FRAME, |v| v == "yes")?.is_some() {
                p.marks.clear();
                eval_page(p, &submit_login("top-user", "top-secret"))?;
                p.next();
            }
        }
        3 if p.app.session.as_ref().is_some_and(|s| s.offer.is_some()) => {
            let s = p.s()?;
            let (id, user) = s
                .offer
                .as_ref()
                .map(|o| (o.id, o.username.clone()))
                .ok_or("offer")?;
            if user != "top-user" || s.offers != 1 {
                return Err(format!(
                    "A forged or framed login was offered: {user}, {} offers",
                    s.offers
                ));
            }
            p.command(
                el,
                0,
                Command::AnswerPasswordOffer {
                    id,
                    answer: ui::OfferAnswer::NotNow,
                },
            )?;
            let s = p.s()?;
            if s.command(Command::FillLogin("frame-user".into())).is_ok() {
                return Err("A login that is not saved was filled".into());
            }
            s.command(Command::FillLogin("saved-user".into()))
                .map_err(|e| format!("Fill refused: {e}"))?;
            forget_answer(&p.result, &p.asked);
            p.next();
        }
        4 => {
            if let Some(report) = poll_page(p, REPORT, |v| v["u"] == "saved-user")? {
                let saw = &report["saw"];
                for when in ["early", "late"] {
                    let f = &saw[when];
                    if f["binding"] != "undefined"
                        || f["webkit"] != "undefined"
                        || f["called"] != "threw"
                    {
                        return Err(format!("The page reached the helper ({when}): {f}"));
                    }
                }
                if saw["early"]["names"] != serde_json::json!([])
                    || saw["late"]["names"] != serde_json::json!(["rustBrowserFillLogin"])
                {
                    return Err(format!("The page saw the helper's names: {saw}"));
                }
                if report["p"] != "saved-secret" || !report["stolen"].is_null() {
                    return Err(format!("The fill reached the page's own script: {report}"));
                }
                if report["frame"] != serde_json::json!({"u": "frame-user", "p": "frame-secret"}) {
                    return Err(format!("The fill reached the frame: {report}"));
                }
                if p.s()?.offers != 1 {
                    return Err("A later forged login was offered".into());
                }
                p.log
                    .push("logins: pages and frames cannot reach the helper".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_pages_cannot_reach_the_login_helper() {
    let (root, _) = run("login-isolation", login_isolation_steps, |root, url| {
        let origin = rust_browser::logins::origin(url).unwrap();
        rust_browser::login_store::LoginStore::open(root)
            .unwrap()
            .save(&origin, "saved-user", "saved-secret")
            .unwrap();
    });
    let _ = std::fs::remove_dir_all(root);
}

/// What the browser heard from the form helper's world, in order. A static,
/// not a probe field: the callback outlives any borrow of the probe, and each
/// native test runs in its own process.
static HEARD: Mutex<Vec<crate::native_forms::Helper>> = Mutex::new(Vec::new());

/// A stand-in for the form helper: from the top document only, it reports the
/// address, whether it can see the page's own global, and what the page's own
/// script found (written to the document once the page loaded): whether it saw
/// the helper or could call it, and which getters ran in objects it logged.
const HELPER_PROBE: &str = "(()=>{if(window.top!==window)return;window.rustBrowserFormsHelper='helper';const send=rustBrowserForms;const report=()=>send(JSON.stringify({kind:'loaded',href:location.href,pageMarker:typeof window.pageMarker,pageSaw:document.documentElement.dataset.pageSaw??null,cdp:document.documentElement.dataset.cdp??null}));addEventListener('load',()=>setTimeout(report,0),{once:true})})()";

/// The helper's messages so far, parsed; any message that is not the probe's
/// own report fails the test.
fn helper_reports() -> Result<Vec<serde_json::Value>, String> {
    use crate::native_forms::Helper;
    let heard = HEARD.lock().unwrap();
    let mut reports = Vec::new();
    for event in heard.iter() {
        let text = match event {
            Helper::Registered => continue,
            Helper::Refused(why) => {
                return Err(format!(
                    "WebView2 refused the isolated helper ({why}); stop and ask the owner"
                ));
            }
            Helper::Message { text, .. } => text,
        };
        let report: serde_json::Value =
            serde_json::from_str(text).map_err(|_| format!("Unreadable message: {text}"))?;
        // Website views also carry the browser's own helper, whose reports
        // this listener hears too.
        if ["fields", "login", "contact"].contains(&report["kind"].as_str().unwrap_or("")) {
            continue;
        }
        if report["kind"] != "loaded" {
            return Err(format!("The browser received a forged message: {text}"));
        }
        reports.push(report);
    }
    Ok(reports)
}

/// The `count`th report for `address` (other documents, such as the blank
/// one a view starts with, report too), once it came.
fn report_for(address: &str, count: usize) -> Result<Option<serde_json::Value>, String> {
    let reports = helper_reports()?;
    let Some(report) = reports
        .into_iter()
        .filter(|r| r["href"] == address)
        .nth(count - 1)
    else {
        return Ok(None);
    };
    // The helper cannot see the page's world; the page could neither see the
    // helper or its binding nor call it, as it started or after it loaded.
    if report["cdp"] != "[]" {
        return Err(format!("A getter ran in what the page logged: {report}"));
    }
    if report["pageMarker"] != "undefined" {
        return Err(format!("The helper saw the page's global: {report}"));
    }
    let saw: serde_json::Value = report["pageSaw"]
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or_else(|| format!("No page findings: {report}"))?;
    for when in ["early", "late"] {
        let f = &saw[when];
        if f["binding"] != "undefined"
            || f["helper"] != "undefined"
            || f["names"] != serde_json::json!([])
            || f["called"] != "threw"
            || f["calledAgain"] != "threw"
        {
            return Err(format!("The page's world reached the helper ({when}): {f}"));
        }
    }
    Ok(Some(report))
}

/// The form helper runs in its own script world through the DevTools Protocol:
/// it reports on the first load, after a reload and after a move to another
/// site, and the page's own scripts cannot see or call it, nor notice it by
/// logging objects with getters.
fn forms_world_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let first = format!("{}forms-probe.html?first", p.url);
    let other = format!(
        "{}forms-probe.html?other",
        p.url.replace("127.0.0.1", "localhost")
    );
    match p.phase {
        0 => {
            HEARD.lock().unwrap().clear();
            let s = p.s()?;
            crate::native_forms::isolate(
                &s.tabs.items[0].content.engine.web().view,
                HELPER_PROBE,
                |heard| HEARD.lock().unwrap().push(heard),
            )
            .map_err(|e| format!("The isolated helper could not be set up: {e}"))?;
            p.next();
        }
        1 => {
            helper_reports()?;
            if HEARD
                .lock()
                .unwrap()
                .contains(&crate::native_forms::Helper::Registered)
            {
                p.command(el, 0, Command::Navigate(first))?;
                p.next();
            }
        }
        2 => {
            if report_for(&first, 1)?.is_some() {
                p.log.push("forms world: first load reported".into());
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
        }
        3 => {
            if report_for(&first, 2)?.is_some() {
                p.log.push("forms world: reload reported".into());
                p.command(el, 0, Command::Navigate(other))?;
                p.next();
            }
        }
        4 if report_for(&other, 1)?.is_some() => {
            p.log
                .push("forms world: another site reported; the page never reached it".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    if !p.done && p.at.elapsed() > STALLED {
        return Err(format!(
            "No helper report at phase {}: {:?}",
            p.phase,
            HEARD.lock().unwrap()
        ));
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2"]
fn native_form_helper_runs_in_its_own_script_world() {
    let (root, _) = run("forms-world", forms_world_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

fn bookmark_fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/bookmarks")
            .join(name),
    )
    .unwrap()
}

/// The library's folder choices and bookmark rows (their folder paths), as JSON.
const LIBRARY_PATHS: &str = "JSON.stringify({folders:[...document.getElementById('folder-filter').options].map(o=>o.textContent),parents:[...document.getElementById('folder-parent').options].map(o=>o.textContent),rows:[...document.querySelectorAll('#library-results .row .secondary')].map(e=>e.textContent)})";

/// A chosen file's bytes reach the library in one import with a summary; a file
/// that is not an export is refused and changes nothing.
fn import_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let _ = el;
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            p.s()?
                .open_library(Panel::Bookmarks)
                .map_err(|_| "Could not open the bookmarks library")?;
            p.app
                .proxy
                .send_event(Event::BookmarkFile(Ok(Some(bookmark_fixture(
                    "chrome.html",
                )))))
                .map_err(|_| "proxy")?;
            p.next();
        }
        1 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.notice.starts_with("Bookmarks imported") {
                let found: Vec<&str> = s
                    .library_data
                    .bookmarks
                    .iter()
                    .map(|b| b.url.as_str())
                    .collect();
                if found.len() != 3
                    || !s
                        .notice
                        .contains("3 added, 1 skipped as duplicates, 1 refused")
                {
                    return Err(format!("Import: {found:?}, notice {:?}", s.notice));
                }
                let nested = s
                    .library_data
                    .folders
                    .iter()
                    .find(|folder| folder.name == "Work")
                    .is_some_and(|folder| {
                        folder.path.iter().map(String::as_str).collect::<Vec<_>>()
                            == ["Bookmarks bar", "Work"]
                    });
                let guide = s
                    .library_data
                    .bookmarks
                    .iter()
                    .find(|item| item.title == "Guide");
                if !nested
                    || guide.is_none_or(|item| {
                        s.library_data
                            .folders
                            .iter()
                            .find(|folder| Some(folder.id) == item.folder)
                            .is_none_or(|folder| {
                                folder.path.iter().map(String::as_str).collect::<Vec<_>>()
                                    != ["Bookmarks bar", "Work"]
                            })
                    })
                {
                    return Err("The import did not preserve the nested folder path.".into());
                }
                eval_library(p, LIBRARY_PATHS)?;
                p.next();
                p.marks = vec![0];
            } else if p.at.elapsed() > STALLED {
                return Err(format!("The import never finished: {:?}", s.notice));
            }
        }
        // The library view was created in phase 0 and may still be loading, or not
        // yet showing the import, when first asked: ask again until it shows the
        // nested path, and fail if it still does not after 10s.
        2 => {
            let waited = p.at.elapsed();
            let value = p.result.lock().map_err(|_| "Result lock failed")?.take();
            let report = value
                .and_then(|value| serde_json::from_str::<String>(&value).ok())
                .and_then(|inner| serde_json::from_str::<serde_json::Value>(&inner).ok());
            let has = |key: &str, wanted: &dyn Fn(&str) -> bool| {
                report.as_ref().is_some_and(|r| {
                    r[key]
                        .as_array()
                        .is_some_and(|items| items.iter().any(|i| i.as_str().is_some_and(wanted)))
                })
            };
            let work = |option: &str| option == "Bookmarks bar / Work";
            if has("folders", &work)
                && has("parents", &work)
                && has("rows", &|row| {
                    row.starts_with("Bookmarks bar / Work · ")
                        && row.contains("docs.example.com/guide")
                })
            {
                p.marks.clear();
                p.app
                    .proxy
                    .send_event(Event::BookmarkFile(Ok(Some(
                        b"<html>not bookmarks</html>".to_vec(),
                    ))))
                    .map_err(|_| "proxy")?;
                p.next();
            } else if waited > STALLED {
                return Err(format!(
                    "The nested bookmark UI did not render its path: {report:?}"
                ));
            } else {
                // At most one question every 300ms; a lost answer is simply asked again.
                let asked = Duration::from_millis(p.marks.first().copied().unwrap_or(0) as u64);
                if waited.saturating_sub(asked) > Duration::from_millis(300) {
                    eval_library(p, LIBRARY_PATHS)?;
                    p.marks = vec![waited.as_millis() as usize];
                }
            }
        }
        3 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.notice.contains("not an exported bookmarks file") {
                if s.library_data.bookmarks.len() != 3 {
                    return Err("A refused file changed bookmarks".into());
                }
                p.log.push(
                    "import: nested path visible in library; refused file changes nothing".into(),
                );
                p.done = true;
                el.exit();
            } else if p.at.elapsed() > STALLED {
                return Err(format!("A refused file was not explained: {:?}", s.notice));
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_bookmark_import_reaches_the_library() {
    let (root, _) = run("import", import_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Write a 0.19-shaped session file: settings without `toolbar_autofill_cleared`
/// (or with it, when `cleared`), and website password saving on.
/// With `cleared`, the one-time upgrade steps already ran: the toolbar
/// cleanup, and the notice that passwords are now Rust Browser's own.
fn write_019_session(root: &Path, cleared: bool) {
    let mut settings = serde_json::to_value(rust_browser::settings::Settings {
        save_passwords: true,
        toolbar_autofill_cleared: cleared,
        own_logins_explained: cleared,
        ..Default::default()
    })
    .unwrap();
    if !cleared {
        settings
            .as_object_mut()
            .unwrap()
            .remove("toolbar_autofill_cleared");
    }
    let file = serde_json::json!({
        "version": 1,
        "tabs": [navigation::HOME],
        "active": 0,
        "settings": settings,
    });
    std::fs::write(root.join("session.json"), file.to_string()).unwrap();
}

/// Upgrading from 0.19 clears the toolbar profile's form data once, on the
/// toolbar view only, and leaves "Save and fill passwords" on; WebView2's own
/// password saving is off, and the profile is told once that its passwords
/// are now Rust Browser's own.
fn toolbar_cleanup_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let s = p.app.session.as_mut().ok_or("No session")?;
    if s.settings.toolbar_autofill_cleared {
        let toolbar = s.windows[0].toolbar.webview().as_raw() as usize;
        if s.toolbar_autofill_clears != [toolbar] {
            return Err(format!(
                "Cleanup ran {} times, or not on the toolbar view",
                s.toolbar_autofill_clears.len()
            ));
        }
        if !s.settings.save_passwords {
            return Err("The cleanup changed the website password switch".into());
        }
        let page = native_security::forms(&s.tabs.items[0].content.engine.web().view)
            .map_err(|e| e.to_string())?;
        if page.passwords {
            return Err("WebView2 still saves passwords in a website view".into());
        }
        if s.windows[0].notice != crate::app::OWN_LOGINS_NOTICE || !s.settings.own_logins_explained
        {
            return Err(format!(
                "The switch to Rust Browser's own logins was not explained: {:?}",
                s.windows[0].notice
            ));
        }
        p.log.push("toolbar: leftover autofill cleared once".into());
        p.done = true;
        el.exit();
    } else if p.at.elapsed() > STALLED {
        return Err(format!(
            "The toolbar cleanup never finished ({} requests)",
            s.toolbar_autofill_clears.len()
        ));
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_toolbar_autofill_is_cleared_once_on_upgrade() {
    let (root, _) = run("toolbar-cleanup", toolbar_cleanup_steps, |root, _| {
        write_019_session(root, false)
    });
    let saved = storage::load(&root.join("session.json")).unwrap();
    assert!(saved.settings.toolbar_autofill_cleared);
    assert!(saved.settings.save_passwords);
    assert!(saved.settings.own_logins_explained);
    let _ = std::fs::remove_dir_all(root);
}

fn toolbar_cleanup_done_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    if p.at.elapsed() < Duration::from_secs(3) {
        return Ok(());
    }
    let s = p.app.session.as_mut().ok_or("No session")?;
    if !s.toolbar_autofill_clears.is_empty() {
        return Err("The toolbar cleanup ran again after it had finished".into());
    }
    if s.windows[0].notice == crate::app::OWN_LOGINS_NOTICE {
        return Err("The own-logins notice was shown again".into());
    }
    p.done = true;
    el.exit();
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_toolbar_autofill_cleanup_does_not_repeat() {
    let (root, _) = run(
        "toolbar-cleanup-done",
        toolbar_cleanup_done_steps,
        |root, _| write_019_session(root, true),
    );
    let _ = std::fs::remove_dir_all(root);
}

fn marker(letter: char) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/extensions")
        .join(format!("marker-{}", letter.to_ascii_lowercase()))
}

/// Ask the first tab which test markers ran on its page; the answer arrives in
/// `p.result`.
fn read_markers(p: &mut Probe) -> Result<(), String> {
    let s = p.app.session.as_mut().ok_or("No session")?;
    let answer = answer_slot(&p.result, &p.asked);
    s.tabs.items[0]
        .content
        .engine
        .web()
        .view
        .evaluate_script_with_callback(
            "JSON.stringify([document.documentElement.dataset.rbMarkerA||'',document.documentElement.dataset.rbMarkerB||''])",
            answer,
        )
        .map_err(|_| "Page script failed".to_string())
}

fn markers(p: &Probe) -> Option<String> {
    p.result.lock().unwrap().clone()
}

/// Add a test extension as if its folder had been chosen in the dialog.
fn add_marker(p: &mut Probe, letter: char) -> Result<(), String> {
    p.app
        .proxy
        .send_event(Event::Extension(native_extensions::Reply::Folder(Ok(
            Some(marker(letter)),
        ))))
        .map_err(|_| "proxy".into())
}

fn names(s: &Session) -> Vec<(String, &'static str)> {
    s.extension_rows()
        .into_iter()
        .map(|row| (row.name, row.state))
        .collect()
}

const MARKER_A: &str = "Rust Browser test marker A";
const MARKER_B: &str = "Rust Browser test marker B";

/// Add two test extensions from their folders, list them, check both run on a
/// page, turn one off and remove the other; the toolbar profile has neither.
/// Then a second browser process on the same profile must find the same state.
fn extension_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            add_marker(p, 'a')?;
            p.next();
        }
        1 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if names(s) == [(MARKER_A.to_string(), "on")] {
                add_marker(p, 'b')?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!("Adding A: {:?}, notice {:?}", names(s), s.notice));
            }
        }
        2 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if names(s) == [(MARKER_A.to_string(), "on"), (MARKER_B.to_string(), "on")] {
                p.command(el, 0, Command::Navigate(format!("{url}?extensions")))?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!("Adding B: {:?}, notice {:?}", names(s), s.notice));
            }
        }
        3 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            read_markers(p)?;
            p.next();
        }
        4 => {
            if let Some(found) = markers(p) {
                if found != r#""[\"on\",\"on\"]""# {
                    return Err(format!("Both extensions should run on the page: {found}"));
                }
                let s = p.app.session.as_mut().ok_or("No session")?;
                // WebView2's built-in PDF viewer is not the user's extension.
                let builtin = "mhjfbmdgcfjbbpaeojofohoefgiehjai".to_string();
                if s.command(Command::RemoveExtension(builtin.clone())).is_ok()
                    || s.command(Command::SetExtensionEnabled {
                        id: builtin,
                        enabled: false,
                    })
                    .is_ok()
                {
                    return Err("A built-in extension could be removed or turned off".into());
                }
                let a = s.settings.extensions[0].id.clone();
                let b = s.settings.extensions[1].id.clone();
                p.command(
                    el,
                    0,
                    Command::SetExtensionEnabled {
                        id: a,
                        enabled: false,
                    },
                )?;
                p.command(el, 0, Command::RemoveExtension(b))?;
                p.next();
            }
        }
        5 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if names(s) == [(MARKER_A.to_string(), "off")] {
                p.command(el, 0, Command::Reload)?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!(
                    "Turning off and removing: {:?}, notice {:?}",
                    names(s),
                    s.notice
                ));
            }
        }
        6 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            read_markers(p)?;
            p.next();
        }
        7 => {
            if let Some(found) = markers(p) {
                if found != r#""[\"\",\"\"]""# {
                    return Err(format!(
                        "A turned-off or removed extension still ran: {found}"
                    ));
                }
                // The toolbar profile never has the user's extensions.
                let s = p.app.session.as_mut().ok_or("No session")?;
                s.extension_probe = None;
                native_extensions::installed(&s.windows[0].toolbar, s.proxy.clone())?;
                p.next();
            }
        }
        8 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if let Some(found) = s.extension_probe.clone() {
                if let Ok(list) = &found
                    && list
                        .iter()
                        .any(|e| e.name.starts_with("Rust Browser test marker"))
                {
                    return Err(format!(
                        "The toolbar profile has a user extension: {list:?}"
                    ));
                }
                p.log
                    .push(format!("extensions: toolbar profile reported {found:?}"));
                s.extension_added = None;
                // Refused either at once or in WebView2's answer.
                if let Err(message) =
                    native_extensions::add(&s.windows[0].toolbar, &marker('b'), s.proxy.clone())
                {
                    s.extension_added = Some(Err(message));
                }
                p.phase = 80;
                p.at = Instant::now();
            } else if p.at.elapsed() > STALLED {
                return Err("The toolbar profile was never listed".into());
            }
        }
        80 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if let Some(added) = s.extension_added.clone() {
                if added.is_ok() {
                    return Err("WebView2 accepted an extension in the toolbar profile".into());
                }
                p.app.user_event(el, Event::Command(Command::ExitBrowser));
                p.phase = 9;
                p.at = Instant::now();
            } else if p.at.elapsed() > STALLED {
                return Err("Adding to the toolbar profile never answered".into());
            } else if p.at.elapsed() > STALLED {
                return Err("The toolbar profile was never listed".into());
            }
        }
        9 if p.app.session.is_none() => {
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

/// After a restart on the same profile: A is still off, B is still gone, and
/// neither runs on a page.
fn extension_restart_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.extensions_listed {
                if names(s) != [(MARKER_A.to_string(), "off")] {
                    return Err(format!("After restart: {:?}", names(s)));
                }
                p.command(el, 0, Command::Navigate(format!("{url}?restart")))?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err("Extensions were never listed after restart".into());
            }
        }
        1 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            read_markers(p)?;
            p.next();
        }
        2 => {
            if let Some(found) = markers(p) {
                if found != r#""[\"\",\"\"]""# {
                    return Err(format!("After restart an extension ran: {found}"));
                }
                // B is not merely hidden: WebView2 no longer has it installed.
                let s = p.app.session.as_mut().ok_or("No session")?;
                s.extension_probe = None;
                native_extensions::installed(
                    &s.tabs.items[0].content.engine.web().view,
                    s.proxy.clone(),
                )?;
                p.next();
            }
        }
        3 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if let Some(found) = s.extension_probe.clone() {
                let list = found.map_err(|e| format!("Listing after restart failed: {e}"))?;
                let a = list.iter().find(|e| e.name == MARKER_A);
                if !a.is_some_and(|a| !a.enabled) || list.iter().any(|e| e.name == MARKER_B) {
                    return Err(format!("WebView2 after restart: {list:?}"));
                }
                p.log.push("extensions: state kept after restart".into());
                p.done = true;
                el.exit();
            } else if p.at.elapsed() > STALLED {
                return Err("The profile was never listed after restart".into());
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; starts a second test process for the restart"]
fn native_extensions_add_list_disable_remove_and_restart() {
    let (root, _) = run("extensions", extension_steps, |_, _| {});
    let saved = storage::load(&root.join("session.json")).unwrap();
    assert_eq!(saved.settings.extensions.len(), 1);
    assert_eq!(saved.settings.extensions[0].name, MARKER_A);
    // A real restart: a new process on the same profile.
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "app::windows_validation::extension_restart_child",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env("RUST_BROWSER_EXTENSION_ROOT", &root)
        .status()
        .unwrap();
    assert!(
        status.success(),
        "the restarted browser did not keep the extension state"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// Second half of the restart check; run only by the test above.
#[test]
#[ignore = "Started by native_extensions_add_list_disable_remove_and_restart"]
fn extension_restart_child() {
    let root = PathBuf::from(
        std::env::var_os("RUST_BROWSER_EXTENSION_ROOT")
            .expect("run by native_extensions_add_list_disable_remove_and_restart"),
    );
    run_in(root, extension_restart_steps);
}

/// A private window never runs extensions and refuses to add or change them.
/// A private window runs the extensions added in a normal window (marker A,
/// on) but not those turned off (marker B), plus the built-in uBlock Origin,
/// and still refuses to add, remove or change extensions itself.
fn private_extension_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if !s.private {
                return Err("The fixture did not start a private window".into());
            }
            if !s.extensions.iter().any(|e| e.name.contains('A')) {
                if p.at.elapsed() > STALLED {
                    return Err(format!(
                        "The user's extension was not added to the private window: {:?}",
                        s.extensions
                    ));
                }
                return Ok(());
            }
            if s.command(Command::AddExtension).is_ok()
                || s.command(Command::RemoveExtension("a".repeat(32))).is_ok()
                || s.command(Command::SetBuiltInBlocker(false)).is_ok()
            {
                return Err("A private window accepted an extension command".into());
            }
            // A folder chosen in a private window is ignored.
            add_marker(p, 'b')?;
            p.command(el, 0, Command::Navigate(format!("{url}?private")))?;
            p.next();
        }
        1 if p.at.elapsed() > Duration::from_secs(3)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            read_markers(p)?;
            p.next();
        }
        2 => {
            if let Some(found) = markers(p) {
                let s = p.app.session.as_mut().ok_or("No session")?;
                if found != r#""[\"on\",\"\"]""# {
                    return Err(format!(
                        "A private window ran the wrong extensions: {found}, {:?}",
                        s.extensions
                    ));
                }
                // The shield never counts in a private window.
                if s.counts_blocked()
                    || s.tabs.items[0]
                        .content
                        .engine
                        .web()
                        .blocked
                        .count()
                        .is_some()
                {
                    return Err("A private window counts blocked requests".into());
                }
                p.next();
            }
        }
        // Only the built-in uBlock Origin runs, and it blocks.
        3 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.built_in_private.is_some() {
                p.command(el, 0, Command::Navigate(format!("{url}article.html")))?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!(
                    "The built-in ad blocker never started in a private window: {:?}",
                    s.built_in_error
                ));
            }
        }
        4.. => {
            if !ad_blocked(p, el, 4)? {
                return Ok(());
            }
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.settings.extensions.len() != 1 {
                return Err(format!(
                    "A private window kept an extension it was given: {:?}",
                    s.settings.extensions
                ));
            }
            p.log.push(
                "extensions: private windows run the user's extensions and the built-in uBlock Origin"
                    .into(),
            );
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

/// Ask the first tab whether the ad fixture's script was blocked; repeat the
/// load while uBlock Origin may still be reading its filter lists (the first
/// minute after it is added). `step` is the phase that loaded `/article.html`.
fn ad_blocked(p: &mut Probe, el: &ActiveEventLoop, step: u32) -> Result<bool, String> {
    let s = p.app.session.as_mut().ok_or("No session")?;
    if p.phase == step {
        if !s.windows.iter().all(loaded) || !s.tabs.items[0].url.contains("/article.html") {
            return Ok(false);
        }
        let answer = answer_slot(&p.result, &p.asked);
        s.tabs.items[0]
            .content
            .engine
            .web()
            .view
            .evaluate_script_with_callback("document.documentElement.dataset.ad||''", answer)
            .map_err(|_| "Page script failed".to_string())?;
        p.phase += 1;
        return Ok(false);
    }
    let Some(answer) = p.result.lock().unwrap().clone() else {
        return Ok(false);
    };
    if answer == "\"blocked\"" {
        return Ok(true);
    }
    if p.at.elapsed() > Duration::from_secs(60) {
        let s = p.app.session.as_ref().ok_or("No session")?;
        return Err(format!(
            "The ad fixture's script was not blocked: {answer:?} at {} (built-in: {:?}, private: {:?}, listed: {:?})",
            s.tabs.items[0].url,
            s.built_in_state(),
            s.built_in_private,
            s.extensions
        ));
    }
    p.phase = step;
    p.command(el, 0, Command::Reload)?;
    Ok(false)
}

/// The built-in uBlock Origin is added on first start, recorded as built in,
/// blocks what EasyList blocks, and turning it off removes it for good.
fn built_in_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let state = s.built_in_state();
            if let Some(saved) = s.built_in_saved().cloned()
                && state.active
            {
                let folder = s.built_in_folder.join("ublock-origin");
                if saved.version != rust_browser::bundled::VERSION
                    || saved.folder != folder.display().to_string()
                    || saved.name != "uBlock Origin"
                    || !folder.join("manifest.json").is_file()
                {
                    return Err(format!("Unexpected built-in entry: {saved:?}"));
                }
                p.command(el, 0, Command::Navigate(format!("{url}article.html")))?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!(
                    "The built-in ad blocker never started: {:?}, {state:?}",
                    s.built_in_error
                ));
            }
        }
        1 | 2 => {
            if ad_blocked(p, el, 1)? {
                p.phase = 10;
                p.at = Instant::now();
            }
        }
        // uBlock Origin alone starts no counting: WebView2 cannot tell its blocks
        // from other cancelled requests.
        10 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.counts_blocked()
                || s.tabs.items[0]
                    .content
                    .engine
                    .web()
                    .blocked
                    .count()
                    .is_some()
            {
                return Err("The shield counts for the built-in uBlock Origin alone".into());
            }
            p.command(el, 0, Command::SetBuiltInBlocker(false))?;
            p.phase = 3;
            p.at = Instant::now();
        }
        3 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if !s.settings.built_in_blocker && s.built_in_saved().is_none() {
                if s.built_in_state().active {
                    return Err("The built-in ad blocker still shows as on".into());
                }
                // Listing again must not add it back.
                s.refresh_extensions();
                p.command(el, 0, Command::Navigate(format!("{url}article.html?off")))?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err("Turning the built-in ad blocker off did not remove it".into());
            }
        }
        4 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows.iter().all(loaded) && s.tabs.items[0].url.contains("?off") {
                eval_page(p, "document.documentElement.dataset.ad||''")?;
                p.next();
            }
        }
        5 => {
            let Some(answer) = p.result.lock().unwrap().clone() else {
                return Ok(());
            };
            let s = p.app.session.as_mut().ok_or("No session")?;
            if answer != "\"loaded\"" || s.built_in_saved().is_some() || s.built_in_adding {
                return Err(format!("Turned off, the blocker still acted: {answer}"));
            }
            p.log.push(
                "built-in: uBlock Origin added, blocks, and stays off when turned off".into(),
            );
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window and unpacks uBlock Origin"]
fn native_built_in_ublock_origin_blocks_and_turns_off() {
    TEST_BUILT_IN.store(true, std::sync::atomic::Ordering::SeqCst);
    let (root, _) = run("built-in", built_in_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real private window"]
fn native_private_windows_run_extensions_and_the_built_in_blocker() {
    TEST_BUILT_IN.store(true, std::sync::atomic::Ordering::SeqCst);
    let (root, _) = run("private-extensions", private_extension_steps, |root, _| {
        // The normal profile: marker A added and on, marker B added and off.
        let saved = |letter: char, disabled: bool| {
            serde_json::json!({
                "id": letter.to_string().repeat(32),
                "name": format!("Marker {}", letter.to_ascii_uppercase()),
                "version": "1",
                "folder": marker(letter).display().to_string(),
                "disabled": disabled,
            })
        };
        let file = serde_json::json!({
            "version": 1,
            "tabs": [navigation::HOME],
            "active": 0,
            "settings": {"extensions": [saved('a', false), saved('b', true)]},
        });
        std::fs::write(root.join("session.json"), file.to_string()).unwrap();
    });
    let _ = std::fs::remove_dir_all(root);
}

/// Screenshot tool for the layout review (not a gate): the toolbar view in the
/// light and dark themes at 100% and 150%, on the new-tab page (the toolbar view
/// fills the window there) and above a website. Writes PNG files to
/// `RUST_BROWSER_SHOTS` named `<label>-<page>-<theme>-<scale>.png`.
fn screenshot_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    const SHOTS: [(&str, rust_browser::settings::Theme, f64); 4] = [
        ("light", rust_browser::settings::Theme::Light, 1.0),
        ("light", rust_browser::settings::Theme::Light, 1.5),
        ("dark", rust_browser::settings::Theme::Dark, 1.0),
        ("dark", rust_browser::settings::Theme::Dark, 1.5),
    ];
    const PAGES: [&str; 10] = [
        "newtab",
        "website",
        "menu",
        "permission",
        "settings",
        "notice-info",
        "notice-error",
        "clear-confirm",
        "settings-privacy",
        "settings-clear",
    ];
    /// A request shown with made-up values: the toolbar answers a real one the same way.
    // Every render passes through, so the request stays open across the theme changes.
    const FAKE_PROMPT: &str = "if(!window.realRender){window.realRender=window.render;window.render=s=>window.realRender({...s,permission_prompt:{id:999999,tab:0,origin:'https://meet.example.com',capability:'camera'},permission_seconds:52})}";
    const REAL_RENDER: &str =
        "if(window.realRender){window.render=window.realRender;delete window.realRender}";
    let out = PathBuf::from(std::env::var_os("RUST_BROWSER_SHOTS").ok_or("RUST_BROWSER_SHOTS")?);
    let label = std::env::var("RUST_BROWSER_SHOTS_LABEL").unwrap_or_else(|_| "shot".into());
    let url = p.url.clone();
    // Phases: 0 settle; then per page (new tab, website) and per shot: set, capture.
    let index = p.phase as usize;
    if p.at.elapsed() < Duration::from_millis(if index == 0 { 2000 } else { 900 }) {
        return Ok(());
    }
    if index > 2 * SHOTS.len() * PAGES.len() {
        p.done = true;
        el.exit();
        return Ok(());
    }
    if index == 0 {
        p.next();
        return Ok(());
    }
    let step = index - 1;
    let (page, shot, capture) = (
        step / (SHOTS.len() * 2),
        (step / 2) % SHOTS.len(),
        step % 2 == 1,
    );
    let (theme_name, theme, scale) = SHOTS[shot];
    let s = p.app.session.as_mut().ok_or("No session")?;
    let toolbar = s.windows[0].toolbar.webview();
    if !capture {
        if page == 1 && shot == 0 {
            p.command(el, 0, Command::Navigate(format!("{url}?layout")))?;
        }
        if page == 2 && shot == 0 {
            // The menu sidebar over the website.
            let s = p.app.session.as_mut().ok_or("No session")?;
            let _ = s.windows[0]
                .toolbar
                .evaluate_script("document.getElementById('more').click()");
        }
        if page == 3 && shot == 0 {
            // Close the menu; the request opens its own dropdown.
            let s = p.app.session.as_mut().ok_or("No session")?;
            let _ = s.windows[0]
                .toolbar
                .evaluate_script("document.getElementById('more').click()");
            let _ = s.windows[0].toolbar.evaluate_script(FAKE_PROMPT);
        }
        if page == 4 && shot == 0 {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let _ = s.windows[0].toolbar.evaluate_script(REAL_RENDER);
            p.command(el, 0, Command::ShowPanel(Panel::Settings))?;
        }
        if page == 5 && shot == 0 {
            let s = p.app.session.as_mut().ok_or("No session")?;
            s.panel = None;
            let _ = s.activate();
            s.inform("Extension added: uBlock Origin Lite. It can read and change every website you open in normal windows.".into());
        }
        if page == 6 && shot == 0 {
            let s = p.app.session.as_mut().ok_or("No session")?;
            s.notice = "Library database is unavailable. Browsing remains available; check profile access or use the browser version that created this library. Bookmarks, history and remembered permissions cannot be shown until it opens again.".into();
        }
        if page == 7 && shot == 0 {
            // The confirmation for two chosen categories; nothing is cleared.
            p.command(el, 0, Command::ShowPanel(Panel::Settings))?;
            let s = p.app.session.as_mut().ok_or("No session")?;
            s.notice.clear();
            let _ = s.windows[0].toolbar.evaluate_script("setTimeout(()=>{for(const id of ['clear-app-history','clear-cookies'])document.getElementById(id).checked=true;document.getElementById('clear-data').click()},300)");
        }
        if (page == 8 || page == 9) && shot == 0 {
            let section = if page == 8 {
                "settings-privacy"
            } else {
                "settings-clear"
            };
            let s = p.app.session.as_mut().ok_or("No session")?;
            let _ = s.windows[0].toolbar.evaluate_script(&format!(
                "document.getElementById('confirm-dialog').close();document.getElementById('{section}').scrollIntoView({{block:'start'}})"
            ));
        }
        let s = p.app.session.as_mut().ok_or("No session")?;
        s.settings.theme = theme;
        s.last_render.borrow_mut().clear();
        s.render();
        let size = s
            .window
            .inner_size()
            .to_logical::<f64>(s.window.scale_factor());
        let height = if page == 1 {
            s.chrome_height
        } else {
            size.height
        };
        let params = serde_json::json!({ "width": size.width.round() as u32,
            "height": height.round() as u32, "deviceScaleFactor": scale, "mobile": false });
        let toolbar = s.windows[0].toolbar.webview();
        // SAFETY: UI-thread call on this fixture's own toolbar view.
        unsafe {
            toolbar.CallDevToolsProtocolMethod(
                &windows::core::HSTRING::from("Emulation.setDeviceMetricsOverride"),
                &windows::core::HSTRING::from(params.to_string()),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
            )
        }
        .map_err(|_| "Metrics override failed")?;
    } else {
        let name = format!(
            "{label}-{}-{theme_name}-{}.png",
            PAGES[page],
            (scale * 100.0) as u32
        );
        let path = out.join(name);
        // SAFETY: UI-thread call on this fixture's own toolbar view.
        unsafe {
            toolbar.CallDevToolsProtocolMethod(
                &windows::core::HSTRING::from("Page.captureScreenshot"),
                &windows::core::HSTRING::from(r#"{"format":"png"}"#),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, json| {
                    let text = json.to_string();
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
                        && let Some(data) = value["data"].as_str()
                        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data)
                    {
                        let _ = std::fs::write(&path, bytes);
                    }
                    Ok(())
                })),
            )
        }
        .map_err(|_| "Screenshot failed")?;
    }
    p.next();
    Ok(())
}

#[test]
#[ignore = "Layout review tool: writes screenshots to RUST_BROWSER_SHOTS"]
fn layout_screenshots() {
    let (root, _) = run("shots", screenshot_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Screenshot tool for the new-tab page (not a gate): visits and favourites are
/// recorded, then the page is captured in every theme with every background.
/// Writes PNG files to `RUST_BROWSER_SHOTS` named `newtab-<theme>-<background>.png`.
/// `RUST_BROWSER_SHOTS_PICTURE` names a picture for "Your picture".
fn newtab_screenshot_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use rust_browser::settings::{Background, Theme};
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    const THEMES: [(&str, Theme); 5] = [
        ("dark", Theme::Dark),
        ("black", Theme::Black),
        ("slate", Theme::Slate),
        ("plum", Theme::Plum),
        ("light", Theme::Light),
    ];
    const BACKGROUNDS: [(&str, Background); 7] = [
        ("plain", Background::Plain),
        ("glow", Background::Glow),
        ("aurora", Background::Aurora),
        ("dunes", Background::Dunes),
        ("horizon", Background::Horizon),
        ("contours", Background::Contours),
        ("image", Background::Image),
    ];
    let out = PathBuf::from(std::env::var_os("RUST_BROWSER_SHOTS").ok_or("RUST_BROWSER_SHOTS")?);
    let index = p.phase as usize;
    if p.at.elapsed() < Duration::from_millis(if index == 0 { 2000 } else { 1200 }) {
        return Ok(());
    }
    if index == 0 {
        let now = rust_browser::library::now();
        let sites = [
            ("https://www.youtube.com/", "YouTube", 9),
            ("https://github.com/", "GitHub", 7),
            ("https://news.ycombinator.com/", "Hacker News", 5),
            (
                "https://en.wikipedia.org/wiki/Rust_(programming_language)",
                "Rust (programming language) - Wikipedia",
                4,
            ),
            ("https://www.reddit.com/", "Reddit", 3),
            ("https://docs.rs/", "Docs.rs", 2),
        ];
        let mut key = 0;
        for (url, title, visits) in sites {
            for visit in 0..visits {
                key += 1;
                p.command(
                    el,
                    0,
                    Command::Library(Action::Record {
                        key: format!("shot-{key}"),
                        url: url.into(),
                        title: title.into(),
                        timestamp: now - 3600 * (visit + 1) - key,
                    }),
                )?;
            }
        }
        for (title, url) in [
            ("Mail", "https://mail.example.com/"),
            ("Calendar", "https://calendar.example.com/"),
        ] {
            p.command(
                el,
                0,
                Command::AddFavorite {
                    title: title.into(),
                    url: url.into(),
                },
            )?;
        }
        p.command(el, 0, Command::SetShowRecent(true))?;
        p.command(el, 0, Command::Library(Action::Refresh))?;
        if let Some(picture) = std::env::var_os("RUST_BROWSER_SHOTS_PICTURE") {
            let profile = p.s()?.profile.clone();
            rust_browser::wallpaper::choose(&profile, Path::new(&picture))?;
        }
        p.next();
        return Ok(());
    }
    let step = index - 1;
    if step >= THEMES.len() * BACKGROUNDS.len() * 4 {
        p.done = true;
        el.exit();
        return Ok(());
    }
    // Per shot: set, capture the top, scroll to the end, capture the end.
    let (shot, part) = (step / 4, step % 4);
    let (theme_name, theme) = THEMES[shot / BACKGROUNDS.len()];
    let (background_name, background) = BACKGROUNDS[shot % BACKGROUNDS.len()];
    if part == 0 {
        p.command(el, 0, Command::SetTheme(theme))?;
        p.command(el, 0, Command::SetNewtabBackground(background))?;
        let s = p.app.session.as_mut().ok_or("No session")?;
        let _ = s.windows[0]
            .toolbar
            .evaluate_script("document.getElementById('manager').scrollTop=0");
    } else if part == 2 {
        let s = p.app.session.as_mut().ok_or("No session")?;
        let _ = s.windows[0]
            .toolbar
            .evaluate_script("document.getElementById('manager').scrollTop=99999");
    } else {
        let end = if part == 3 { "-end" } else { "" };
        let path = out.join(format!("newtab-{theme_name}-{background_name}{end}.png"));
        let s = p.app.session.as_mut().ok_or("No session")?;
        let toolbar = s.windows[0].toolbar.webview();
        // SAFETY: UI-thread call on this fixture's own toolbar view.
        unsafe {
            toolbar.CallDevToolsProtocolMethod(
                &windows::core::HSTRING::from("Page.captureScreenshot"),
                &windows::core::HSTRING::from(r#"{"format":"png"}"#),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, json| {
                    let text = json.to_string();
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
                        && let Some(data) = value["data"].as_str()
                        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data)
                    {
                        let _ = std::fs::write(&path, bytes);
                    }
                    Ok(())
                })),
            )
        }
        .map_err(|_| "Screenshot failed")?;
    }
    p.next();
    Ok(())
}

#[test]
#[ignore = "Layout review tool: writes new-tab screenshots to RUST_BROWSER_SHOTS"]
fn newtab_screenshots() {
    let (root, _) = run("newtab-shots", newtab_screenshot_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Send one DevTools protocol call to the first window's toolbar.
fn toolbar_cdp(s: &Session, method: &str, params: serde_json::Value) -> Result<(), String> {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    // SAFETY: UI-thread call on this fixture's own toolbar view.
    unsafe {
        s.windows[0].toolbar.webview().CallDevToolsProtocolMethod(
            &windows::core::HSTRING::from(method),
            &windows::core::HSTRING::from(params.to_string()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
        )
    }
    .map_err(|_| format!("DevTools call {method} failed"))
}

/// The layout has no Go button: pressing Enter in the address field still
/// navigates (the form's implicit submission, through Chromium's own key input).
///
/// Enter is sent only once the toolbar has answered the script that fills the
/// field: `evaluate_script` returns before the script runs, and DevTools key
/// input can reach a busy, starting toolbar first, which was then a key press on
/// an empty field (`main` CI on `b6b3796`).
fn enter_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if !loaded(&s.windows[0]) {
                return Ok(());
            }
            let answer = answer_slot(&p.result, &p.asked);
            s.windows[0]
                .toolbar
                .evaluate_script_with_callback(
                    &format!(
                        "(()=>{{if(document.querySelector('#nav button[type=submit]'))return 'go-button';const a=document.getElementById('address');a.focus();a.value={};return document.activeElement===a?'ready':'unfocused';}})()",
                        serde_json::to_string(&format!("{url}?entered")).map_err(|e| e.to_string())?
                    ),
                    answer,
                )
                .map_err(|_| "Address field script failed".to_string())?;
            p.next();
        }
        1 => {
            let Some(answer) = p.result.lock().unwrap().clone() else {
                if p.at.elapsed() > STALLED {
                    return Err("Address field script never answered".into());
                }
                return Ok(());
            };
            match answer.as_str() {
                "\"ready\"" => {}
                "\"go-button\"" => return Err("Go button present".into()),
                other => return Err(format!("Address field not ready: {other}")),
            }
            let s = p.app.session.as_mut().ok_or("No session")?;
            for kind in ["keyDown", "keyUp"] {
                toolbar_cdp(
                    s,
                    "Input.dispatchKeyEvent",
                    serde_json::json!({ "type": kind, "key": "Enter", "code": "Enter",
                        "text": if kind == "keyDown" { "\r" } else { "" },
                        "windowsVirtualKeyCode": 13 }),
                )?;
            }
            p.next();
        }
        2 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.tabs.items[0].url.ends_with("?entered") {
                p.log
                    .push("layout: Enter in the address field navigates".into());
                p.done = true;
                el.exit();
            } else if p.at.elapsed() > STALLED {
                return Err(format!("Enter did not navigate: {}", s.tabs.items[0].url));
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_address_enter_navigates_without_a_go_button() {
    let (root, _) = run("enter", enter_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The address field, its selection and the suggestion list, as JSON.
const SUGGEST_REPORT: &str = "(()=>{const a=document.getElementById('address'),p=document.getElementById('suggest-panel'),rows=[...p.querySelectorAll('[role=option]')];return JSON.stringify({value:a.value,start:a.selectionStart,end:a.selectionEnd,open:!p.hidden,expanded:a.getAttribute('aria-expanded'),rows:rows.map(r=>r.dataset.target),titles:rows.map(r=>r.textContent),focused:document.activeElement===a})})()";

/// Whether the last `SUGGEST_REPORT` found the address field holding the
/// keyboard; asks again until it does. Typing through DevTools goes to whatever
/// element has focus, so text sent before `focusAddress()` ran was lost.
fn address_focused(p: &mut Probe, when: &str) -> Result<bool, String> {
    let Some(r) = answer(p)? else {
        if p.at.elapsed() > STALLED {
            return Err(format!(
                "The toolbar never reported the address field {when}"
            ));
        }
        return Ok(false);
    };
    if r["focused"] == true {
        return Ok(true);
    }
    if p.at.elapsed() > STALLED {
        return Err(format!(
            "The address field never took the keyboard {when}: {r}"
        ));
    }
    eval_toolbar(p, SUGGEST_REPORT)?;
    Ok(false)
}

/// One key through Chromium's own keyboard input, as the user presses it.
fn press_toolbar_key(s: &Session, key: &str, code: i32, text: &str) -> Result<(), String> {
    for kind in ["rawKeyDown", "char", "keyUp"] {
        if kind == "char" && text.is_empty() {
            continue;
        }
        toolbar_cdp(
            s,
            "Input.dispatchKeyEvent",
            serde_json::json!({ "type": kind, "key": key, "code": key,
                "text": if kind == "char" { text } else { "" },
                "windowsVirtualKeyCode": code }),
        )?;
    }
    Ok(())
}

/// Unfinished typing that Enter would refuse, so the list must not offer to search for it.
const LOGIN_DRAFT: &str = "my_name:secret@intranet";

/// Typing the start of a visited site completes it inline, with the added part
/// selected, and lists the matching pages from history under the field; the
/// arrow keys and Enter open a listed page; with the list open, a press on the
/// page closes it and the field shows the page's address again.
fn suggest_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let origin = url::Url::parse(&p.url)
        .map_err(|e| e.to_string())?
        .origin()
        .ascii_serialization();
    let (one, two) = (
        format!("{origin}/suggest/one"),
        format!("{origin}/suggest/two"),
    );
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            let now = rust_browser::library::now();
            // "one" twice, so it lists before "two".
            for (key, url, title, at) in [
                ("s1", &one, "Suggestion one", now - 300),
                ("s2", &one, "Suggestion one", now - 200),
                ("s3", &two, "Suggestion two", now - 100),
            ] {
                p.command(
                    el,
                    0,
                    Command::Library(Action::Record {
                        key: key.into(),
                        url: url.clone(),
                        title: title.into(),
                        timestamp: at,
                    }),
                )?;
            }
            // As Ctrl+L: the toolbar takes the keyboard and selects the address.
            p.command(el, 0, Command::FocusAddress)?;
            // Runs after `focusAddress()`, which was queued first.
            eval_toolbar(p, SUGGEST_REPORT)?;
            p.next();
        }
        1 => {
            if !address_focused(p, "before typing 127")? {
                return Ok(());
            }
            let s = p.app.session.as_mut().ok_or("No session")?;
            for text in ["1", "2", "7"] {
                toolbar_cdp(s, "Input.insertText", serde_json::json!({ "text": text }))?;
            }
            p.next();
        }
        2 if p.at.elapsed() > Duration::from_millis(300) => {
            eval_toolbar(p, SUGGEST_REPORT)?;
            p.next();
        }
        3 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            let host = origin.trim_start_matches("http://");
            let ready = r["open"] == true
                && r["value"] == host
                && r["rows"].as_array().is_some_and(|rows| rows.len() >= 3);
            if !ready {
                if p.at.elapsed() > STALLED {
                    return Err(format!("No completion or list for 127: {r}"));
                }
                eval_toolbar(p, SUGGEST_REPORT)?;
                return Ok(());
            }
            let rows: Vec<&str> = r["rows"]
                .as_array()
                .ok_or("No rows")?
                .iter()
                .filter_map(|v| v.as_str())
                .collect();
            if r["start"] != 3
                || r["end"].as_u64() != Some(host.len() as u64)
                || r["expanded"] != "true"
                || r["focused"] != true
                || rows[0] != format!("{origin}/")
                || rows[1] != one
                || rows[2] != two
            {
                return Err(format!("Unexpected completion or list: {r}"));
            }
            p.log
                .push("suggestions: 127 completes to the visited site and lists its pages".into());
            let s = p.app.session.as_mut().ok_or("No session")?;
            press_toolbar_key(s, "ArrowDown", 40, "")?;
            press_toolbar_key(s, "ArrowDown", 40, "")?;
            press_toolbar_key(s, "Enter", 13, "\r")?;
            p.next();
        }
        4 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.tabs.items[0].url == one && !s.tabs.items[0].content.state.loading {
                p.log
                    .push("suggestions: arrow keys and Enter open a listed page".into());
                p.command(el, 0, Command::FocusAddress)?;
                eval_toolbar(p, SUGGEST_REPORT)?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!(
                    "Enter did not open the picked page: {}",
                    s.tabs.items[0].url
                ));
            }
        }
        5 => {
            if !address_focused(p, "before typing a draft")? {
                return Ok(());
            }
            let s = p.app.session.as_mut().ok_or("No session")?;
            toolbar_cdp(
                s,
                "Input.insertText",
                serde_json::json!({ "text": LOGIN_DRAFT }),
            )?;
            eval_toolbar(p, SUGGEST_REPORT)?;
            p.next();
        }
        // With the list open, a press on the page closes it and ends editing,
        // so the field shows the page's address again.
        6 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            if r["open"] != true || r["value"] != LOGIN_DRAFT {
                if p.at.elapsed() > STALLED {
                    return Err(format!("No list for a typed draft: {r}"));
                }
                eval_toolbar(p, SUGGEST_REPORT)?;
                return Ok(());
            }
            if r["titles"][0] != LOGIN_DRAFT {
                return Err(format!("The list offers to search for a login: {r}"));
            }
            p.next();
        }
        // After `MENU_FOCUS_GRACE`, as a real press would be.
        7 if p.at.elapsed() > Duration::from_millis(700) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            s.tabs.items[0]
                .content
                .engine
                .web()
                .view
                .focus()
                .map_err(|e| e.to_string())?;
            p.next();
        }
        8 if p.at.elapsed() > Duration::from_millis(300) => {
            eval_toolbar(p, SUGGEST_REPORT)?;
            p.next();
        }
        9 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            if r["open"] != false || r["value"] != one.as_str() {
                if p.at.elapsed() > STALLED {
                    return Err(format!("A press on the page kept the draft: {r}"));
                }
                eval_toolbar(p, SUGGEST_REPORT)?;
                return Ok(());
            }
            p.log
                .push("suggestions: a press on the page closes the list and ends editing".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_address_suggestions_complete_and_list() {
    let (root, _) = run("suggest", suggest_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The centre of the first tab's close icon, and whether that point hits the icon
/// itself (not the button's padding around it).
const CLOSE_ICON_POINT: &str = r#"(()=>{const icon=document.querySelector('#tabs .tab .close svg');if(!icon)return JSON.stringify(null);const r=icon.getBoundingClientRect(),x=r.left+r.width/2,y=r.top+r.height/2;const hit=document.elementFromPoint(x,y);return JSON.stringify({x,y,tabs:document.querySelectorAll('#tabs .tab').length,onIcon:!!hit&&icon.contains(hit)})})()"#;

/// One left click through Chromium's own mouse input, so pointer capture and click
/// targeting behave as they do for the user.
fn click_toolbar(s: &Session, x: f64, y: f64) -> Result<(), String> {
    for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
        toolbar_cdp(
            s,
            "Input.dispatchMouseEvent",
            serde_json::json!({ "type": kind, "x": x, "y": y, "button": "left",
                "buttons": buttons, "clickCount": 1 }),
        )?;
    }
    Ok(())
}

/// Regression: a click on the close icon (rather than the padding around it) let
/// the tab capture the pointer for dragging, so the click selected the tab and the
/// user had to click several times before it closed.
fn close_icon_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    match p.phase {
        0 => {
            let first = p.s()?.tabs.items[0].id;
            p.marks = vec![usize::try_from(first).map_err(|_| "Tab ID too large")?];
            p.command(el, 0, Command::NewTab)?;
            p.next();
        }
        1 => {
            if p.s()?.tabs.items.len() == 2 {
                eval_toolbar(p, CLOSE_ICON_POINT)?;
                p.next();
            }
        }
        2 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            // Ask again until the toolbar has drawn both tabs.
            if r.is_null() || r["tabs"] != 2 {
                eval_toolbar(p, CLOSE_ICON_POINT)?;
                return Ok(());
            }
            if r["onIcon"] != true {
                return Err(format!("The point is not on the close icon: {r}"));
            }
            let (x, y) = (
                r["x"].as_f64().ok_or("No x")?,
                r["y"].as_f64().ok_or("No y")?,
            );
            click_toolbar(p.s()?, x, y)?;
            p.next();
        }
        3 => {
            let first = TabId::try_from(p.marks[0]).map_err(|_| "Tab ID too large")?;
            let waited = p.at.elapsed();
            let s = p.s()?;
            if s.tabs.items.len() == 1 && s.tabs.items[0].id != first {
                p.log
                    .push("tabs: one click on the close icon closes the tab".into());
                p.done = true;
                el.exit();
            } else if waited > STALLED {
                return Err(format!(
                    "One click on the close icon did not close the tab ({} tabs, first still open: {})",
                    s.tabs.items.len(),
                    s.tabs.items.iter().any(|t| t.id == first)
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_one_click_on_the_close_icon_closes_the_tab() {
    let (root, _) = run("close-icon", close_icon_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Run `script` in the first window's toolbar; the answer lands in `p.result`.
fn eval_toolbar(p: &mut Probe, script: &str) -> Result<(), String> {
    let s = p.app.session.as_mut().ok_or("No session")?;
    let answer = answer_slot(&p.result, &p.asked);
    s.windows[0]
        .toolbar
        .evaluate_script_with_callback(script, answer)
        .map_err(|_| "Toolbar script failed".to_string())
}

/// The toolbar state the polish defines, as JSON.
const POLISH_REPORT: &str = r#"(()=>{const b=id=>document.getElementById(id);const shown=e=>!!e&&!e.hidden&&e.getClientRects().length>0;const tab=document.querySelector('.tab.active .select');const wc=b('window-controls'),wcr=wc?wc.getBoundingClientRect():{top:-99,right:-99,height:0};return JSON.stringify({reload:shown(b('reload')),stop:shown(b('stop')),status:!!b('status'),address:b('address').title,picker:b('tab-picker').tagName+'|'+b('tab-picker').getAttribute('aria-label'),pickerShown:shown(b('tab-picker')),shortcuts:shown(b('show-shortcuts'))||!!b('show-shortcuts'),captionFlush:shown(wc)&&Math.abs(wcr.top)<=1&&Math.abs(wcr.right-innerWidth)<=1&&wcr.height>=36&&wcr.height<=48&&shown(b('win-minimize'))&&shown(b('win-maximize'))&&shown(b('win-close')),tabTitle:tab?tab.title:'',tabLabel:tab?tab.getAttribute('aria-label'):''})})()"#;

fn polish_report(p: &Probe) -> Result<Option<serde_json::Value>, String> {
    let Some(text) = p.result.lock().unwrap().clone() else {
        return Ok(None);
    };
    let inner: String = serde_json::from_str(&text).map_err(|e| format!("{e}: {text}"))?;
    serde_json::from_str(&inner)
        .map(Some)
        .map_err(|e| format!("{e}: {inner}"))
}

/// The polished toolbar: reload and stop swap places while loading, the status line
/// carries only the message, the shortcuts live in the address tooltip and a menu
/// list, the all-tabs list stays a named native list, and tab tooltips put the
/// state on its own line.
fn polish_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            p.command(el, 0, Command::Navigate(format!("{url}?polish")))?;
            p.next();
        }
        1 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            eval_toolbar(p, POLISH_REPORT)?;
            p.next();
        }
        2 => {
            if let Some(r) = polish_report(p)? {
                let checks = [
                    (
                        r["reload"] == true && r["stop"] == false,
                        "idle shows reload, not stop",
                    ),
                    (r["status"] == false, "there is no status row"),
                    (
                        r["address"]
                            .as_str()
                            .is_some_and(|t| t.contains("Ctrl+L") && t.contains("F7")),
                        "the address tooltip lists shortcuts",
                    ),
                    (
                        r["picker"] == "SELECT|All browser tabs" && r["pickerShown"] == true,
                        "the all-tabs list keeps its name",
                    ),
                    (r["shortcuts"] == true, "the Keyboard shortcuts item exists"),
                    (
                        r["captionFlush"] == true,
                        "window caption controls sit flush at top-right",
                    ),
                ];
                if let Some((_, what)) = checks.iter().find(|(ok, _)| !ok) {
                    return Err(format!("Idle toolbar: {what}: {r}"));
                }
                {
                    let win = &p.s()?.windows[0].window;
                    if win.is_decorated() {
                        return Err("Browser window still has a separate OS title bar".into());
                    }
                    if win.title().contains(env!("CARGO_PKG_VERSION")) {
                        return Err(format!(
                            "Window title still carries version suffix: {}",
                            win.title()
                        ));
                    }
                }
                let s = p.app.session.as_mut().ok_or("No session")?;
                if let Some(tab) = s.tabs.active_mut() {
                    tab.content.state.loading = true;
                    tab.keep_awake = true;
                }
                s.last_render.borrow_mut().clear();
                s.render();
                p.next();
            }
        }
        3 if p.at.elapsed() > Duration::from_millis(300) => {
            eval_toolbar(p, POLISH_REPORT)?;
            p.next();
        }
        4 => {
            if let Some(r) = polish_report(p)? {
                let title = r["tabTitle"].as_str().unwrap_or("");
                if r["reload"] != false || r["stop"] != true {
                    return Err(format!("Loading toolbar should show stop, not reload: {r}"));
                }
                if !title.ends_with("\nKeep awake") || title.contains(" - ") {
                    return Err(format!(
                        "Tab tooltip should put the state on its own line: {title:?}"
                    ));
                }
                if !r["tabLabel"]
                    .as_str()
                    .is_some_and(|l| l.ends_with(", loading"))
                {
                    return Err(format!("A loading tab should say so: {r}"));
                }
                let s = p.app.session.as_mut().ok_or("No session")?;
                if let Some(tab) = s.tabs.active_mut() {
                    tab.content.state.loading = false;
                    tab.keep_awake = false;
                }
                // The shortcuts item opens its list inside the menu.
                if s.windows[0]
                    .toolbar
                    .evaluate_script("document.getElementById('more').click();document.getElementById('show-shortcuts').click()")
                    .is_err()
                {
                    return Err("Menu script failed".into());
                }
                p.next();
            }
        }
        5 if p.at.elapsed() > Duration::from_millis(300) => {
            eval_toolbar(
                p,
                "document.getElementById('show-shortcuts').getAttribute('aria-expanded')+'|'+!document.getElementById('shortcut-list').hidden+'|'+document.querySelectorAll('#shortcut-list li').length+'|'+Math.round(document.getElementById('shortcut-list').getBoundingClientRect().height)",
            )?;
            p.next();
        }
        6 => {
            if let Some(text) = p.result.lock().unwrap().clone() {
                let inner: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                let parts: Vec<&str> = inner.split('|').collect();
                if parts.len() != 4
                    || parts[0] != "true"
                    || parts[1] != "true"
                    || parts[2].parse::<usize>().unwrap_or(0) < 15
                    || parts[3].parse::<usize>().unwrap_or(0) < 120
                {
                    return Err(format!(
                        "Keyboard shortcuts list did not open cleanly: {inner}"
                    ));
                }
                p.log
                    .push("toolbar polish: states, status, shortcuts and tooltips".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_toolbar_polish_states() {
    let (root, _) = run("polish", polish_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Run `script` in the active tab's page; the answer arrives in `p.result`.
fn eval_page(p: &mut Probe, script: &str) -> Result<(), String> {
    let s = p.app.session.as_mut().ok_or("No session")?;
    let answer = answer_slot(&p.result, &p.asked);
    s.tabs
        .active()
        .ok_or("No active tab")?
        .content
        .engine
        .web()
        .view
        .evaluate_script_with_callback(script, answer)
        .map_err(|_| "Page script failed".to_string())
}

/// Ask for notifications from the page; the answer lands in a data attribute.
const ASK_NOTIFICATIONS: &str = "delete document.documentElement.dataset.rbPermission;Notification.requestPermission().then(v=>document.documentElement.dataset.rbPermission=v);'asked'";
/// What the toolbar shows for a pending request, as JSON.
const PROMPT_REPORT: &str = r#"(()=>{const b=id=>document.getElementById(id);return JSON.stringify({open:!b('site-panel').hidden,prompt:!b('permission-prompt').hidden,isolated:b('site-connection-info').hidden,title:b('permission-title').textContent,expiry:b('permission-expiry').textContent,focus:document.activeElement&&document.activeElement.id,hasFocus:document.hasFocus(),remember:b('remember-permission-label').textContent,labelled:b('site-panel').getAttribute('aria-labelledby'),manager:b('manager').hidden})})()"#;
/// A click on Allow the moment the request opens (the second click of a double-click).
const EARLY_ALLOW: &str = "document.getElementById('allow-permission').click()";

/// A website's permission request opens under the site-information badge over the
/// page, never as a full panel; focus starts on "Don't allow" and the toolbar holds
/// the window's keyboard focus; an Allow click in the first half second is ignored;
/// Escape answers "Don't allow"; and Allow reaches the page. A private window says
/// that a remembered choice lasts for that window. WebView2 does not always treat a
/// script's request as made by the user and then denies it without asking, so a
/// request that never reaches a prompt is asked again (a few times at most).
fn permission_prompt_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let pending = |p: &mut Probe| -> Result<bool, String> {
        Ok(p.s()?.permissions.borrow().prompt().is_some())
    };
    let loaded = |p: &Probe| {
        p.app.session.as_ref().is_some_and(|s| {
            s.tabs
                .active()
                .is_some_and(|t| t.url != navigation::HOME && !t.content.state.loading)
        })
    };
    // Two rounds: phases 1-4 answer with Escape, 5-8 with Allow.
    let round = |phase: u32| if phase < 5 { 0 } else { 4 };
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            let url = p.url.clone();
            p.command(el, 0, Command::Navigate(url))?;
            p.next();
        }
        1 | 5 if p.at.elapsed() > Duration::from_millis(800) && loaded(p) => {
            if p.marks.iter().filter(|m| **m != 99).count() > 6 {
                return Err("No notification request reached a prompt".into());
            }
            p.marks.push(p.phase as usize);
            eval_page(p, ASK_NOTIFICATIONS)?;
            p.next();
        }
        2 | 6 => {
            if pending(p)? {
                if p.phase == 6 && !p.marks.contains(&99) {
                    // Too early to count: the request must still be waiting afterwards.
                    p.marks.push(99);
                    let s = p.s()?;
                    s.windows[0]
                        .toolbar
                        .evaluate_script(EARLY_ALLOW)
                        .map_err(|_| "Toolbar script failed")?;
                }
                if p.at.elapsed() > Duration::from_millis(700) {
                    eval_toolbar(p, PROMPT_REPORT)?;
                    p.next();
                }
            } else if p.at.elapsed() > Duration::from_secs(4) {
                // Denied without asking (not user-initiated): reload and ask again.
                let url = p.url.clone();
                p.command(el, 0, Command::Navigate(url))?;
                p.phase = 1 + round(p.phase);
                p.at = Instant::now();
            }
        }
        3 | 7 => {
            let Some(r) = polish_report(p)? else {
                return Ok(());
            };
            let shown = r["open"] == true
                && r["prompt"] == true
                && r["isolated"] == true
                && r["labelled"] == "permission-title"
                && r["manager"] == true
                && r["title"]
                    .as_str()
                    .is_some_and(|t| t.ends_with(" wants to show notifications"))
                && r["expiry"].as_str().is_some_and(|t| t.contains("seconds"))
                && r["focus"] == "deny-permission";
            if !shown || p.s()?.panel.is_some() || !pending(p)? {
                return Err(format!("The request was not shown over the page: {r}"));
            }
            // The page is hidden under the dropdown, so the toolbar must hold keyboard
            // focus for Escape to reach it (checked when the window itself is focused).
            if p.s()?.is_focused() && r["hasFocus"] != true {
                return Err(format!("The toolbar did not take keyboard focus: {r}"));
            }
            let remembered = if p.private {
                "Remember my choice for this site in this window"
            } else {
                "Remember my choice for this site"
            };
            if r["remember"] != remembered {
                return Err(format!("Wrong remember label: {r}"));
            }
            let script = if p.phase == 3 {
                "document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))"
            } else {
                "document.getElementById('allow-permission').click()"
            };
            forget_answer(&p.result, &p.asked);
            let s = p.s()?;
            s.windows[0]
                .toolbar
                .evaluate_script(script)
                .map_err(|_| "Toolbar script failed")?;
            p.next();
        }
        4 | 8 if p.at.elapsed() > Duration::from_millis(300) => {
            if pending(p)? {
                if p.at.elapsed() > Duration::from_secs(5) {
                    return Err("The answer did not reach the request".into());
                }
                return Ok(());
            }
            let answer = p.result.lock().unwrap().clone();
            match answer {
                None => eval_page(
                    p,
                    "document.documentElement.dataset.rbPermission||'pending'",
                )?,
                Some(text) => {
                    let value: String = serde_json::from_str(&text).unwrap_or_default();
                    let expected = if p.phase == 4 { "denied" } else { "granted" };
                    if value == "pending" || value.is_empty() {
                        forget_answer(&p.result, &p.asked);
                        return Ok(());
                    }
                    if value != expected || p.s()?.panel.is_some() {
                        return Err(format!("Expected the page to be {expected}, got {value}"));
                    }
                    if p.phase == 4 {
                        // A fresh page for the second request.
                        let url = p.url.clone();
                        p.command(el, 0, Command::Navigate(format!("{url}?again")))?;
                        p.next();
                    } else {
                        p.log.push(
                            "permission prompt: over the page, Escape denies, Allow allows".into(),
                        );
                        p.done = true;
                        el.exit();
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_permission_prompt_over_the_page() {
    let (root, _) = run("permission-prompt", permission_prompt_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_private_permission_prompt_over_the_page() {
    let (root, _) = run(
        "private-permission-prompt",
        permission_prompt_steps,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(root);
}

/// Whether a view is shown, as WebView2 reports it.
fn view_visible(view: &wry::WebView) -> bool {
    let mut visible = windows::core::BOOL::default();
    // SAFETY: a read-only query on this fixture's own controller.
    unsafe { view.controller().IsVisible(&mut visible) }.is_ok() && visible.as_bool()
}

/// The menu opens as a dropdown under its button. The toolbar spans the window but is
/// clipped to the chrome and the dropdown, so the live page stays shown around it;
/// focusing the page closes the dropdown and removes the clip.
fn sidebar_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            p.command(el, 0, Command::Navigate(format!("{url}?sidebar")))?;
            p.next();
        }
        1 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows[0]
                .toolbar
                .evaluate_script("document.getElementById('more').click()")
                .is_err()
            {
                return Err("Menu script failed".into());
            }
            p.next();
        }
        2 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows[0].menu_open {
                let size = s.window.inner_size();
                let mut bounds = windows::Win32::Foundation::RECT::default();
                // SAFETY: a read-only query on this fixture's own controller.
                unsafe { s.windows[0].toolbar.controller().Bounds(&mut bounds) }
                    .map_err(|e| e.to_string())?;
                if (bounds.bottom - bounds.top) < size.height as i32 - 2 {
                    return Err(format!(
                        "The toolbar does not fill the window: {bounds:?} in {size:?}"
                    ));
                }
                if !view_visible(&s.tabs.items[0].content.engine.web().view) {
                    return Err("The live page was hidden under the dropdown".into());
                }
                check_live_under_dropdown(s)?;
                eval_toolbar(
                    p,
                    "(()=>{const m=document.getElementById('tab-actions').getBoundingClientRect(),b=document.getElementById('more').getBoundingClientRect(),a=JSON.parse(menuArea||'null');return JSON.stringify({under:m.top>=b.bottom&&m.top-b.bottom<12,aligned:Math.abs(m.right-b.right)<=1,inside:m.bottom<=innerHeight&&m.left>=0,full:m.top<=0||m.bottom>=innerHeight-1&&m.height>innerHeight*0.95,narrow:m.width<innerWidth/2,shown:!document.getElementById('tab-actions').hidden,expanded:document.getElementById('more').getAttribute('aria-expanded'),area:!!a&&Math.abs(a.x-m.left)<1&&Math.abs(a.y-m.top)<1&&Math.abs(a.height-m.height)<1})})()",
                )?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err("The menu sidebar never opened".into());
            }
        }
        // A press comes after the menu has been open a moment; focus within
        // `MENU_FOCUS_GRACE` of opening is the browser's own hand-back, not a press.
        3 if p.at.elapsed() > super::MENU_FOCUS_GRACE + Duration::from_millis(200) => {
            if let Some(r) = polish_report(p)? {
                if r["under"] != true
                    || r["aligned"] != true
                    || r["inside"] != true
                    || r["full"] != false
                    || r["narrow"] != true
                    || r["shown"] != true
                    || r["expanded"] != "true"
                {
                    return Err(format!("The menu is not a dropdown under its button: {r}"));
                }
                if r["area"] != true {
                    return Err(format!("The browser was not told where the menu is: {r}"));
                }
                let s = p.app.session.as_mut().ok_or("No session")?;
                let menu = s.windows[0].menu_area.ok_or("No menu area")?;
                let clip = toolbar_clip(s, 0).ok_or("The toolbar is not clipped")?;
                let scale = s.window.scale_factor();
                if (clip.bottom as f64) < (menu.y + menu.height) * scale - 1.0 {
                    return Err(format!("The clip cuts off the menu: {clip:?} {menu:?}"));
                }
                // A press on the page moves focus there, which closes the dropdown.
                s.tabs.items[0]
                    .content
                    .engine
                    .web()
                    .view
                    .focus()
                    .map_err(|e| e.to_string())?;
                p.next();
            }
        }
        4 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if !s.windows[0].menu_open && view_visible(&s.tabs.items[0].content.engine.web().view) {
                let mut bounds = windows::Win32::Foundation::RECT::default();
                // SAFETY: a read-only query on this fixture's own controller.
                unsafe { s.windows[0].toolbar.controller().Bounds(&mut bounds) }
                    .map_err(|e| e.to_string())?;
                if (bounds.bottom - bounds.top) as f64
                    > s.chrome_height * s.window.scale_factor() + 2.0
                {
                    return Err(format!("The toolbar did not shrink back: {bounds:?}"));
                }
                if toolbar_clip(s, 0).is_some() {
                    return Err("The toolbar kept its clip after the menu closed".into());
                }
                p.log.push(
                    "menu: a dropdown under its button over the live page; focusing the page closes it"
                        .into(),
                );
                p.done = true;
                el.exit();
            } else if p.at.elapsed() > STALLED {
                return Err("Focusing the page did not close the dropdown".into());
            }
        }
        _ => {}
    }
    Ok(())
}

/// Read the JSON a toolbar or library script returned, once it has arrived.
fn script_json(p: &Probe) -> Result<Option<serde_json::Value>, String> {
    polish_report(p)
}

const MENU_KEYS: &str = r#"(()=>{const m=document.getElementById('menu-items');const key=k=>document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:k,bubbles:true}));const items=[...m.querySelectorAll('[role^=menuitem]:not(:disabled)')];items[0].focus();const id=()=>document.activeElement.id;key('ArrowDown');const down=id();key('End');const end=id();key('Home');const home=id();key('ArrowUp');const up=id();const awake=document.getElementById('keep-awake-state').textContent;const draft=input.value;input.value='https://login.sub.evil.example:8443/?q=1';updateAddressView();const v=document.getElementById('address-view'),originOk=v.firstChild.firstChild.textContent==='login.sub.'&&v.firstChild.lastChild.textContent==='evil.example:8443'&&v.lastChild.textContent==='/?q=1';input.value=draft;updateAddressView();return JSON.stringify({down,end,home,up,first:items[0].id,second:items[1].id,last:items.at(-1).id,awake,originOk})})()"#;
const SECTION_LINK: &str = r#"(()=>{const before=document.activeElement.id;document.querySelector('#settings-index [data-section=settings-clear]').click();const current=document.querySelector('#settings-index [aria-current=true]')?.dataset.section;const headTop=Math.round(document.querySelector('.manager-head').getBoundingClientRect().top-document.getElementById('manager').getBoundingClientRect().top);return JSON.stringify({before,after:document.activeElement.id,current,headTop})})()"#;
const BOOKMARK_DISCLOSURE: &str = r#"(()=>{const editorHidden=document.getElementById('bookmark-editor').hidden,foldersHidden=document.getElementById('folder-tools').hidden;document.getElementById('toggle-bookmark-form').click();document.getElementById('bookmark-title').value='Kept title';document.getElementById('bookmark-url').value='javascript:alert(1)';document.getElementById('bookmark-form').dispatchEvent(new Event('submit',{cancelable:true}));const retained=!document.getElementById('bookmark-editor').hidden&&document.getElementById('bookmark-title').value==='Kept title'&&document.getElementById('bookmark-url').getAttribute('aria-invalid')==='true'&&document.getElementById('bookmark-form-error').textContent.includes('http');document.getElementById('reset-bookmark').click();document.getElementById('toggle-folder-tools').click();const opened=!document.getElementById('folder-tools').hidden,disabledNew=document.getElementById('remove-folder').disabled;renderLibrary({folders:[{id:7,name:'Work',parent_id:null,path:['Work']}],bookmarks:[],history:[]},'bookmarks');const sel=document.getElementById('edit-folder');sel.value='7';sel.dispatchEvent(new Event('change'));const enabledExisting=!document.getElementById('remove-folder').disabled;document.getElementById('remove-folder').click();const dialog=document.getElementById('confirm-dialog'),confirmOpen=dialog.open,focus=document.activeElement?.id;document.getElementById('confirm-cancel').click();return JSON.stringify({editorHidden,foldersHidden,retained,opened,disabledNew,enabledExisting,confirmOpen,focus,closed:!dialog.open})})()"#;
const CONFIRM_CANCEL: &str = r#"(()=>{const r=document.getElementById('restore-session'),d=document.getElementById('confirm-dialog');if(!r.checked)return JSON.stringify({start:false});r.click();const open=d.open,title=document.getElementById('confirm-title').textContent,focus=document.activeElement.id;document.getElementById('confirm-cancel').click();return JSON.stringify({start:true,open,title,focus,checked:r.checked,closed:!d.open})})()"#;
const CONFIRM_OK: &str = r#"(()=>{const r=document.getElementById('restore-session'),d=document.getElementById('confirm-dialog');const rechecked=r.checked;r.click();const open=d.open,action=document.getElementById('confirm-ok').textContent;document.getElementById('confirm-ok').click();return JSON.stringify({rechecked,open,action,closed:!d.open,checked:r.checked})})()"#;
const CONFIRM_STRANDED: &str = r#"(()=>{document.getElementById('clear-cache').checked=true;document.getElementById('clear-data').click();return JSON.stringify({open:document.getElementById('confirm-dialog').open})})()"#;
const DIALOG_OPEN: &str =
    r#"JSON.stringify({open:document.getElementById('confirm-dialog').open})"#;
const DATE_FILTER: &str = r#"(()=>{const b=document.getElementById('history-dates'),f=document.getElementById('date-fields'),from=document.getElementById('history-from');const before=f.hidden;b.click();const shown=!f.hidden&&b.getAttribute('aria-expanded')==='true';from.value='2026-01-01';from.dispatchEvent(new Event('change'));return JSON.stringify({before,shown,label:b.textContent})})()"#;

/// The interactions the chrome design pass added: the menu's arrow keys, Settings
/// opened at a section from the site-information dropdown and from its own section
/// links, the browser's confirmation (Cancel sends nothing and re-checks the box; the
/// named action runs it; a panel change cancels it), and the history date filter.
fn chrome_interaction_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let wait = |p: &Probe, ms: u64| p.at.elapsed() > Duration::from_millis(ms);
    match p.phase {
        0 if wait(p, 1000) => {
            p.s()?.windows[0]
                .toolbar
                .evaluate_script("document.getElementById('more').click()")
                .map_err(|_| "Toolbar script failed")?;
            p.next();
        }
        1 if wait(p, 400) => {
            eval_toolbar(p, MENU_KEYS)?;
            p.next();
        }
        2 => {
            let Some(r) = script_json(p)? else {
                return Ok(());
            };
            if r["down"] != r["second"]
                || r["end"] != r["last"]
                || r["home"] != r["first"]
                || r["up"] != r["last"]
                || r["last"] != "exit-browser"
                || r["awake"] != "Off"
                || r["originOk"] != true
            {
                return Err(format!("Menu keys or origin split: {r}"));
            }
            // The site-information dropdown's button opens Settings at Privacy & security.
            p.s()?.windows[0]
                .toolbar
                .evaluate_script("document.getElementById('site-settings').click()")
                .map_err(|_| "Toolbar script failed")?;
            p.next();
        }
        3 if wait(p, 600)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.panel == Some(Panel::Settings)) =>
        {
            eval_toolbar(p, SECTION_LINK)?;
            p.next();
        }
        4 => {
            let Some(r) = script_json(p)? else {
                return Ok(());
            };
            if r["before"] != "settings-privacy"
                || r["after"] != "settings-clear"
                || r["current"] != "settings-clear"
                || r["headTop"] != 0
            {
                return Err(format!("Settings sections: {r}"));
            }
            eval_toolbar(p, CONFIRM_CANCEL)?;
            p.next();
        }
        5 => {
            let Some(r) = script_json(p)? else {
                return Ok(());
            };
            if r["start"] != true
                || r["open"] != true
                || r["focus"] != "confirm-cancel"
                || r["closed"] != true
                || r["title"] != "Stop restoring tabs?"
            {
                return Err(format!("Confirmation cancel: {r}"));
            }
            p.next();
        }
        6 if wait(p, 400) => {
            if !p.s()?.settings.restore_session {
                return Err("Cancel changed the setting".into());
            }
            eval_toolbar(p, CONFIRM_OK)?;
            p.next();
        }
        7 => {
            let Some(r) = script_json(p)? else {
                return Ok(());
            };
            // Cancel re-checks the box once the dialog's close event has run.
            if r["rechecked"] != true
                || r["open"] != true
                || r["action"] != "Stop restoring"
                || r["closed"] != true
                || r["checked"] != false
            {
                return Err(format!("Confirmation action: {r}"));
            }
            p.next();
        }
        8 if wait(p, 400) => {
            if p.s()?.settings.restore_session {
                return Err("The confirmed action did not reach the browser".into());
            }
            p.command(el, 0, Command::SetRestoreSession(true))?;
            eval_toolbar(p, CONFIRM_STRANDED)?;
            p.next();
        }
        9 => {
            let Some(r) = script_json(p)? else {
                return Ok(());
            };
            if r["open"] != true {
                return Err(format!("Clear data did not ask first: {r}"));
            }
            p.command(el, 0, Command::ClosePanel)?;
            p.next();
        }
        10 if wait(p, 600) => {
            eval_toolbar(p, DIALOG_OPEN)?;
            p.next();
        }
        11 => {
            let Some(r) = script_json(p)? else {
                return Ok(());
            };
            if r["open"] != false {
                return Err(format!("A confirmation outlived its panel: {r}"));
            }
            p.command(el, 0, Command::ShowPanel(Panel::History))?;
            p.next();
        }
        12 if wait(p, 1500) => {
            eval_library(p, DATE_FILTER)?;
            p.next();
        }
        13 => {
            let Some(r) = script_json(p)? else {
                return Ok(());
            };
            if r["before"] != true || r["shown"] != true || r["label"] != "Filter by date: on" {
                return Err(format!("Date filter: {r}"));
            }
            p.command(el, 0, Command::ShowPanel(Panel::Bookmarks))?;
            p.next();
        }
        14 if wait(p, 800) => {
            eval_library(p, BOOKMARK_DISCLOSURE)?;
            p.next();
        }
        15 => {
            let Some(r) = script_json(p)? else {
                return Ok(());
            };
            if r["editorHidden"] != true
                || r["foldersHidden"] != true
                || r["retained"] != true
                || r["opened"] != true
                || r["disabledNew"] != true
                || r["enabledExisting"] != true
                || r["confirmOpen"] != true
                || r["focus"] != "confirm-cancel"
                || r["closed"] != true
            {
                return Err(format!("Bookmark disclosure and folder confirmation: {r}"));
            }
            p.log.push(
                "chrome interactions: menu keys, settings sections, confirmations, date filter"
                    .into(),
            );
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_chrome_interactions() {
    let (root, _) = run("chrome-interactions", chrome_interaction_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_menu_opens_as_a_dropdown() {
    let (root, _) = run("sidebar", sidebar_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The menu over the new-tab page (a full panel, so there is no page still) leaves
/// the new-tab page visible and dimmed behind the sidebar instead of a blank area.
fn newtab_menu_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let waited = p.at.elapsed();
    match p.phase {
        0 if waited > Duration::from_secs(1) => {
            let s = p.s()?;
            if s.effective_panel() != Some(Panel::NewTab) {
                return Err("The window did not start on the new-tab page".into());
            }
            if s.windows[0]
                .toolbar
                .evaluate_script("document.getElementById('more').click()")
                .is_err()
            {
                return Err("Menu script failed".into());
            }
            p.next();
        }
        1 => {
            if p.s()?.windows[0].menu_open {
                eval_toolbar(
                    p,
                    "(()=>{const b=document.getElementById('menu-backdrop'),h=document.getElementById('newtab-body'),r=h.getBoundingClientRect(),m=document.getElementById('tab-actions').getBoundingClientRect(),x=Math.min(r.left+r.width/2,m.left-20),y=r.top+Math.min(r.height/2,40);return JSON.stringify({backdrop:!b.hidden,background:getComputedStyle(b).backgroundColor,still:!!document.getElementById('menu-snapshot'),home:!h.hidden&&r.width>0&&r.height>0,under:document.elementsFromPoint(x,y).some(e=>h.contains(e)),scrim:getComputedStyle(b,'::after').backgroundColor})})()",
                )?;
                p.next();
            } else if waited > STALLED {
                return Err("The menu sidebar never opened".into());
            }
        }
        2 => {
            if let Some(r) = polish_report(p)? {
                if r["backdrop"] != true
                    || r["still"] != false
                    || r["home"] != true
                    || r["under"] != true
                    || r["background"] != "rgba(0, 0, 0, 0)"
                    || r["scrim"] == "rgba(0, 0, 0, 0)"
                {
                    return Err(format!("The new-tab page is hidden behind the menu: {r}"));
                }
                p.log.push(
                    "menu: the new-tab page stays visible, dimmed, behind the sidebar".into(),
                );
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_menu_keeps_the_new_tab_page_visible() {
    let (root, _) = run("newtab-menu", newtab_menu_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Where every shown view of the first window is on screen (physical pixels):
/// toolbar, active page and the side views. Each view sits in its own host window
/// (its controller's parent), whose screen rectangle is the view's real place.
fn shown_views(s: &Session) -> Vec<(&'static str, windows::Win32::Foundation::RECT)> {
    shown_views_in(s, 0)
}

/// Bounds of every shown view of window `index` (see `shown_views`).
fn shown_views_in(
    s: &Session,
    index: usize,
) -> Vec<(&'static str, windows::Win32::Foundation::RECT)> {
    let w = &s.windows[index];
    let mut views: Vec<(&'static str, &wry::WebView)> = vec![("toolbar", &w.toolbar)];
    if let Some(tab) = w.tabs.active() {
        views.push(("page", &tab.content.engine.web().view));
    }
    if let Some(side) = &w.tabs_view {
        views.push(("tabs", &side.view));
    }
    if let Some(side) = &w.library_view {
        views.push(("library", &side.view));
    }
    views
        .into_iter()
        .filter(|(_, v)| view_visible(v))
        .filter_map(|(name, v)| {
            let mut host = windows::Win32::Foundation::HWND::default();
            let mut r = windows::Win32::Foundation::RECT::default();
            // SAFETY: read-only queries on this fixture's own controller and its host.
            unsafe {
                v.controller().ParentWindow(&mut host).ok()?;
                windows::Win32::UI::WindowsAndMessaging::GetWindowRect(host, &mut r).ok()?;
            }
            Some((name, r))
        })
        .collect()
}

/// No two shown views overlap (the stacking order of the toolbar and page windows
/// is not kept by Windows, so an overlap could hide either).
fn check_no_overlap(s: &Session, step: &str) -> Result<(), String> {
    check_no_overlap_in(s, 0, step)
}

fn check_no_overlap_in(s: &Session, index: usize, step: &str) -> Result<(), String> {
    let views = shown_views_in(s, index);
    // An open dropdown's toolbar spans the page on purpose, clipped to the chrome and
    // the dropdown and raised above the page; only its clip must stay off the page.
    let clipped = toolbar_clip(s, index);
    if s.windows[index].menu_open && s.effective_panel().is_none() && clipped.is_none() {
        return Err(format!("{step}: the dropdown's toolbar is not clipped"));
    }
    for (i, (a, ra)) in views.iter().enumerate() {
        for (b, rb) in &views[i + 1..] {
            if clipped.is_some() && (*a == "toolbar" || *b == "toolbar") {
                continue;
            }
            let x = ra.right.min(rb.right) - ra.left.max(rb.left);
            let y = ra.bottom.min(rb.bottom) - ra.top.max(rb.top);
            if x > 1 && y > 1 {
                return Err(format!("{step}: {a} {ra:?} overlaps {b} {rb:?}"));
            }
        }
    }
    Ok(())
}

/// The bounding box of the toolbar host's window region (relative to the host), or
/// `None` when the toolbar is not clipped.
fn toolbar_clip(s: &Session, index: usize) -> Option<windows::Win32::Foundation::RECT> {
    use windows::Win32::Graphics::Gdi::{GDI_REGION_TYPE, GetWindowRgnBox};
    let mut host = windows::Win32::Foundation::HWND::default();
    let mut r = windows::Win32::Foundation::RECT::default();
    // SAFETY: read-only queries on this fixture's own controller and its host.
    let kind = unsafe {
        s.windows[index]
            .toolbar
            .controller()
            .ParentWindow(&mut host)
            .ok()?;
        GetWindowRgnBox(host, &mut r)
    };
    (kind != GDI_REGION_TYPE(0)).then_some(r)
}

/// While a dropdown is open over a webpage, the page is still shown and running, and
/// the clipped toolbar leaves a point of the page far from the menu (its lower left
/// corner; menus open under the toolbar) uncovered.
fn check_live_under_dropdown(s: &Session) -> Result<(), String> {
    use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};
    let w = &s.windows[0];
    if !w.menu_open || !view_visible(&w.tabs.items[0].content.engine.web().view) {
        return Err("The live page was hidden under the dropdown".into());
    }
    let mut host = windows::Win32::Foundation::HWND::default();
    let mut r = windows::Win32::Foundation::RECT::default();
    // SAFETY: read-only queries on this fixture's own windows; the copied region
    // is created and deleted here.
    unsafe {
        w.toolbar
            .controller()
            .ParentWindow(&mut host)
            .map_err(|e| e.to_string())?;
        windows::Win32::UI::WindowsAndMessaging::GetClientRect(host, &mut r)
            .map_err(|e| e.to_string())?;
        let region = CreateRectRgn(0, 0, 0, 0);
        let kind = GetWindowRgn(host, region);
        let covered = PtInRegion(region, 8, r.bottom - 8).as_bool();
        let _ = DeleteObject(region.into());
        if kind.0 == 0 {
            return Err("The dropdown's toolbar is not clipped".into());
        }
        if covered {
            return Err(format!("The toolbar clip covers the page: {r:?}"));
        }
    }
    Ok(())
}

fn named(
    views: &[(&'static str, windows::Win32::Foundation::RECT)],
    name: &str,
) -> Option<windows::Win32::Foundation::RECT> {
    views.iter().find(|(n, _)| *n == name).map(|(_, r)| *r)
}

/// Run `script` in the first window's library view; the answer lands in `p.result`.
fn eval_library(p: &mut Probe, script: &str) -> Result<(), String> {
    let s = p.app.session.as_mut().ok_or("No session")?;
    let answer = answer_slot(&p.result, &p.asked);
    s.windows[0]
        .library_view
        .as_ref()
        .ok_or("No library view")?
        .view
        .evaluate_script_with_callback(script, answer)
        .map_err(|_| "Library script failed".to_string())
}

/// Bookmarks, history and downloads open beside a live page: the page shrinks,
/// stays visible and still navigates; the column resizes, toggles and gives way to
/// a full panel; nothing overlaps.
fn library_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            p.s()?.windows[0]
                .toolbar
                .evaluate_script("document.getElementById('home-bookmarks').click()")
                .map_err(|_| "New-tab Open bookmarks click failed")?;
            p.phase = 8;
            p.next();
        }
        9 if p.at.elapsed() > Duration::from_millis(800) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let views = shown_views(s);
            // The library column is a view of its own, built on the first
            // press: wait for it to show rather than for a fixed time.
            let (Some(toolbar), Some(library)) =
                (named(&views, "toolbar"), named(&views, "library"))
            else {
                if p.at.elapsed() > STALLED {
                    return Err(format!(
                        "New tab and library should both show side by side: {views:?}"
                    ));
                }
                return Ok(());
            };
            check_no_overlap(s, "library beside new tab")?;
            if named(&views, "page").is_some()
                || (toolbar.right - library.left).abs() > 2
                || s.windows[0].library_panel != Some(Panel::Bookmarks)
            {
                return Err(format!("Library beside new tab is misplaced: {views:?}"));
            }
            p.command(el, 0, Command::CloseLibrary)?;
            p.command(el, 0, Command::Navigate(format!("{url}?library")))?;
            p.phase = 0;
            p.next();
        }
        1 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            p.command(el, 0, Command::ShowPanel(Panel::History))?;
            p.next();
        }
        2 if p.at.elapsed() > Duration::from_millis(800) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            check_no_overlap(s, "library open")?;
            let views = shown_views(s);
            let (page, library) = (named(&views, "page"), named(&views, "library"));
            let (Some(page), Some(library)) = (page, library) else {
                return Err(format!("Page and library should both show: {views:?}"));
            };
            let toolbar = named(&views, "toolbar").ok_or("No toolbar")?;
            if (library.right - toolbar.right).abs() > 2 || (page.right - library.left).abs() > 2 {
                return Err(format!(
                    "The library should sit at the right, beside the page: {views:?}"
                ));
            }
            if s.panel.is_some() || s.windows[0].library_panel != Some(Panel::History) {
                return Err("History did not open in the library column".into());
            }
            eval_library(
                p,
                "JSON.stringify([document.documentElement.dataset.role,document.getElementById('manager').hidden,document.getElementById('manager-title').textContent,getComputedStyle(document.getElementById('chrome')).display])",
            )?;
            p.next();
        }
        3 => {
            let answer = p.result.lock().unwrap().clone();
            if let Some(text) = answer {
                let inner: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                if inner != r#"["library",false,"Browsing history","none"]"# {
                    return Err(format!("The library view shows the wrong part: {inner}"));
                }
                // The page is usable while the library is open.
                p.command(el, 0, Command::Navigate(format!("{url}?beside")))?;
                p.next();
            }
        }
        4 if p.at.elapsed() > Duration::from_secs(1)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if !s.tabs.items[0].url.ends_with("?beside") || s.windows[0].library_panel.is_none() {
                return Err("The page did not navigate beside the library".into());
            }
            p.command(el, 0, Command::SetLibraryWidth(500.0))?;
            p.next();
        }
        5 if p.at.elapsed() > Duration::from_millis(500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let views = shown_views(s);
            let library = named(&views, "library").ok_or("No library")?;
            let want = (500.0 * s.window.scale_factor()).round() as i32;
            if ((library.right - library.left) - want).abs() > 2 {
                return Err(format!("The library did not resize to 500: {views:?}"));
            }
            check_no_overlap(s, "library resized")?;
            // A full panel takes the window; the library comes back after it.
            p.command(el, 0, Command::ShowPanel(Panel::Settings))?;
            p.next();
        }
        6 if p.at.elapsed() > Duration::from_millis(500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let views = shown_views(s);
            if named(&views, "library").is_some() || named(&views, "page").is_some() {
                return Err(format!(
                    "A full panel should hide the page and library: {views:?}"
                ));
            }
            check_no_overlap(s, "full panel")?;
            p.command(el, 0, Command::ClosePanel)?;
            p.next();
        }
        7 if p.at.elapsed() > Duration::from_millis(500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let views = shown_views(s);
            if named(&views, "library").is_none() || named(&views, "page").is_none() {
                return Err(format!(
                    "The library did not return after the full panel: {views:?}"
                ));
            }
            p.command(el, 0, Command::ToggleLibrary)?;
            p.next();
        }
        8 if p.at.elapsed() > Duration::from_millis(500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let views = shown_views(s);
            let page = named(&views, "page").ok_or("No page")?;
            let toolbar = named(&views, "toolbar").ok_or("No toolbar")?;
            if named(&views, "library").is_some() || (page.right - toolbar.right).abs() > 2 {
                return Err(format!(
                    "Closing the library should give the page the width back: {views:?}"
                ));
            }
            p.log.push(
                "library: beside a live page, resized, toggled, gives way to a full panel".into(),
            );
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_library_sidebar_beside_a_live_page() {
    let (root, _) = run("library", library_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

const BLOCKER: &str = "Rust Browser test blocker";

/// The shield panel's state in the first window's toolbar, as JSON.
const SHIELD_REPORT: &str = r#"(()=>{const b=id=>document.getElementById(id);const r=b('shield').getBoundingClientRect(),l=b('location').getBoundingClientRect();return JSON.stringify({open:!b('shield-panel').hidden,expanded:b('shield').getAttribute('aria-expanded'),on:b('shield').dataset.on,badge:b('shield-count').textContent,label:b('shield').getAttribute('aria-label'),state:b('shield-state').textContent,count:b('shield-count-text').hidden?'':b('shield-count-text').textContent,limits:b('shield-limits').textContent,inAddress:r.right<=l.right+1&&r.left>=l.left-1,focus:document.activeElement&&document.activeElement.id})})()"#;

fn shield_report(p: &Probe) -> Result<Option<serde_json::Value>, String> {
    let Some(text) = p.result.lock().unwrap().clone() else {
        return Ok(None);
    };
    let inner: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    serde_json::from_str(&inner)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// The shield counts exactly the requests the test blocker stops on a page, shows
/// that count at the end of the address line and in its dropdown (over the live
/// page), says what it cannot do, closes with Escape, and starts again at zero
/// on the next page.
fn shield_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            // WebView2 writes indexed rules into the folder: use a copy.
            let folder = p.root.join("blocker");
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let source =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/extensions/blocker");
            for name in ["manifest.json", "rules.json"] {
                std::fs::copy(source.join(name), folder.join(name)).map_err(|e| e.to_string())?;
            }
            // Before any extension: nothing is counted and the panel says so.
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.tabs.items[0]
                .content
                .engine
                .web()
                .blocked
                .count()
                .is_some()
            {
                return Err("Pages count before an extension is added".into());
            }
            p.app
                .proxy
                .send_event(Event::Extension(native_extensions::Reply::Folder(Ok(
                    Some(folder),
                ))))
                .map_err(|_| "proxy")?;
            p.next();
        }
        1 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let both = [(BLOCKER.to_string(), "on"), (MARKER_A.to_string(), "on")];
            if names(s) == both {
                p.marks.clear();
                p.command(el, 0, Command::Navigate(format!("{url}shield.html")))?;
                p.next();
            } else if names(s) == [(BLOCKER.to_string(), "on")] && p.marks.is_empty() {
                // A second extension that does not ask to block requests.
                p.marks.push(1);
                add_marker(p, 'a')?;
            } else if p.at.elapsed() > STALLED {
                return Err(format!(
                    "Adding the blocker: {:?}, notice {:?}",
                    names(s),
                    s.notice
                ));
            }
        }
        2 if p.at.elapsed() > Duration::from_secs(1)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let count = s.tabs.items[0].content.engine.web().blocked.count();
            if count == Some(2) {
                // The tab existed before the extension was added; it counts anyway.
                p.log.push("shield: 2 of 2 blocked requests counted".into());
                eval_toolbar(p, "document.getElementById('shield').click()")?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!("The shield counted {count:?}, not 2"));
            }
        }
        3 if p.at.elapsed() > Duration::from_millis(800) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            check_no_overlap(s, "shield dropdown open")?;
            if !s.windows[0].menu_open || !view_visible(&s.tabs.items[0].content.engine.web().view)
            {
                return Err("The shield dropdown should show over the live page".into());
            }
            eval_toolbar(p, SHIELD_REPORT)?;
            p.next();
        }
        4 => {
            let Some(r) = shield_report(p)? else {
                return Ok(());
            };
            let text = |key: &str| r[key].as_str().unwrap_or("").to_string();
            if r["open"] != true
                || text("expanded") != "true"
                || text("on") != "true"
                || text("badge") != "2"
                || r["inAddress"] != true
                || !text("label").contains("2 blocked")
                || !text("state").contains(&format!("Can block requests: {BLOCKER}."))
                || !text("state").contains(&format!(
                    "On, but not asking to block requests: {MARKER_A}."
                ))
                || !text("count").starts_with("2 requests blocked on this page")
                || !text("limits").contains("cannot turn blocking off for one site")
                || text("focus") != "shield-title"
            {
                return Err(format!("The shield panel is wrong: {r}"));
            }
            eval_toolbar(
                p,
                "document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))",
            )?;
            p.next();
        }
        5 if p.at.elapsed() > Duration::from_millis(600) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows[0].menu_open || !view_visible(&s.tabs.items[0].content.engine.web().view) {
                return Err("Closing the dropdown should show the live page again".into());
            }
            check_no_overlap(s, "shield dropdown closed")?;
            eval_toolbar(p, SHIELD_REPORT)?;
            p.next();
        }
        6 => {
            let Some(r) = shield_report(p)? else {
                return Ok(());
            };
            if r["open"] != false || r["focus"] != "shield" {
                return Err(format!(
                    "Escape should close the panel and return focus: {r}"
                ));
            }
            p.command(el, 0, Command::Navigate(format!("{url}?after-shield")))?;
            p.next();
        }
        7 if p.at.elapsed() > Duration::from_secs(1)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let count = s.tabs.items[0].content.engine.web().blocked.count();
            if count != Some(0) {
                return Err(format!(
                    "The count should start again on a new page: {count:?}"
                ));
            }
            eval_toolbar(p, SHIELD_REPORT)?;
            p.next();
        }
        8 => {
            let Some(r) = shield_report(p)? else {
                return Ok(());
            };
            // The toolbar shows the engine's count for this page: none.
            if r["badge"] != ""
                || r["label"].as_str().unwrap_or("").contains("blocked")
                || !r["count"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("0 requests blocked")
            {
                return Err(format!("The shield should show 0 on the new page: {r}"));
            }
            // Turned off, the extension blocks nothing and the shield says so.
            let s = p.app.session.as_mut().ok_or("No session")?;
            let id = s.settings.extensions[0].id.clone();
            p.command(el, 0, Command::SetExtensionEnabled { id, enabled: false })?;
            p.next();
        }
        9 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if names(s) == [(BLOCKER.to_string(), "off"), (MARKER_A.to_string(), "on")] {
                p.command(el, 0, Command::Navigate(format!("{url}shield.html?off")))?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!("Turning the blocker off: {:?}", names(s)));
            }
        }
        10 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let count = s.tabs.items[0].content.engine.web().blocked.count();
            if count != Some(0) {
                return Err(format!("A turned-off extension blocked {count:?}"));
            }
            eval_toolbar(p, SHIELD_REPORT)?;
            p.next();
        }
        11 => {
            let Some(r) = shield_report(p)? else {
                return Ok(());
            };
            // Only an extension that does not ask to block requests is on.
            let state = r["state"].as_str().unwrap_or("");
            if r["on"] != "false"
                || r["badge"] != ""
                || !state.contains("No extension on in this window asks to block requests")
                || !state.contains(MARKER_A)
                || state.contains(BLOCKER)
            {
                return Err(format!("The shield should say no blocker is on: {r}"));
            }
            p.log
                .push("shield: dropdown over the live page, Escape, reset, off".into());
            // The switch in Privacy & security: off removes the listener.
            p.command(el, 0, Command::SetCountBlocked(false))?;
            p.phase = 19;
            p.next();
        }
        20 if p.at.elapsed() > Duration::from_millis(500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let engine = &s.tabs.items[0].content.engine.web();
            if engine.blocked.listening()
                || engine.blocked.count().is_some()
                || s.settings.count_blocked
            {
                return Err("Counting off should remove the listener".into());
            }
            p.command(
                el,
                0,
                Command::Navigate(format!("{url}shield.html?counting-off")),
            )?;
            p.next();
        }
        21 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.tabs.items[0].content.engine.web().blocked.listening() {
                return Err("A page listened with counting off".into());
            }
            eval_toolbar(p, SHIELD_REPORT)?;
            p.next();
        }
        22 => {
            let Some(r) = shield_report(p)? else {
                return Ok(());
            };
            if r["badge"] != ""
                || !r["count"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("Counting blocked requests is off")
            {
                return Err(format!("The shield should say counting is off: {r}"));
            }
            p.command(el, 0, Command::SetCountBlocked(true))?;
            p.next();
        }
        23 if p.at.elapsed() > Duration::from_millis(800) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let engine = &s.tabs.items[0].content.engine.web();
            if !engine.blocked.listening() || engine.blocked.count().is_none() {
                return Err("Counting on again should listen again".into());
            }
            // Removing every extension stops the counting in open pages.
            for id in s
                .settings
                .extensions
                .iter()
                .map(|e| e.id.clone())
                .collect::<Vec<_>>()
            {
                p.command(el, 0, Command::RemoveExtension(id))?;
            }
            p.phase = 11;
            p.next();
        }
        12 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.settings.extensions.is_empty() {
                let count = s.tabs.items[0].content.engine.web().blocked.count();
                if count.is_some() || s.tabs.items[0].content.engine.web().blocked.listening() {
                    return Err(format!(
                        "Counting went on after the last extension: {count:?}"
                    ));
                }
                p.done = true;
                el.exit();
            } else if p.at.elapsed() > STALLED {
                return Err(format!("Removing extensions: {:?}", names(s)));
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_shield_counts_what_an_extension_blocks() {
    let (root, _) = run("shield", shield_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

const POPUP_BLOCKER: &str = "Rust Browser test popup blocker";

/// Run `script` in the first window's extension popup; the answer lands in `p.result`.
fn eval_extension_popup(p: &mut Probe, script: &str) -> Result<(), String> {
    let s = p.app.session.as_mut().ok_or("No session")?;
    let answer = answer_slot(&p.result, &p.asked);
    s.windows[0]
        .extension_popup
        .as_ref()
        .and_then(|popup| popup.view.as_ref())
        .ok_or("No popup view")?
        .evaluate_script_with_callback(script, answer)
        .map_err(|_| "Popup script failed".to_string())
}

/// The popup is open, shown, and fits under the shield inside the window.
fn popup_shown(s: &Session) -> Result<bool, String> {
    let window = &s.windows[0];
    let Some(view) = window
        .extension_popup
        .as_ref()
        .filter(|popup| popup.shown)
        .and_then(|popup| popup.view.as_ref())
    else {
        return Ok(false);
    };
    if !view_visible(view) {
        return Err("A shown popup is not visible".into());
    }
    let bounds = view.bounds().map_err(|e| e.to_string())?;
    let scale = window.window.scale_factor();
    let (at, size) = (
        bounds.position.to_logical::<f64>(scale),
        bounds.size.to_logical::<f64>(scale),
    );
    let room = window.window.inner_size().to_logical::<f64>(scale);
    if at.x < -0.5
        || at.y < window.chrome_height - 60.0
        || at.x + size.width > room.width + 0.5
        || at.y + size.height > room.height + 0.5
    {
        return Err(format!(
            "The popup should hang under the shield inside the window: {at:?} {size:?} in {room:?}"
        ));
    }
    // The fixture popup's body is 300 + 2 * 16 pixels wide and taller than the
    // first height: the view fits its content.
    if (size.width - 332.0).abs() > 2.0 || size.height <= 150.0 {
        return Err(format!("The popup should fit its content: {size:?}"));
    }
    Ok(true)
}

/// The shield opens an extension's own popup over the live page, and that popup
/// acts on the page (not on itself). Escape, a press on the page, a second press
/// on the shield and a tab switch close it; a right-click still shows the details.
fn extension_popup_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    let page = format!("{url}shield.html");
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            // WebView2 writes indexed rules into the folder: use a copy.
            let folder = p.root.join("popup-blocker");
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/extensions/popup-blocker");
            for name in ["manifest.json", "rules.json", "popup.html", "popup.js"] {
                std::fs::copy(source.join(name), folder.join(name)).map_err(|e| e.to_string())?;
            }
            p.app
                .proxy
                .send_event(Event::Extension(native_extensions::Reply::Folder(Ok(
                    Some(folder),
                ))))
                .map_err(|_| "proxy")?;
            p.next();
        }
        1 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if names(s) == [(POPUP_BLOCKER.to_string(), "on")]
                && s.extension_rows().iter().all(|row| row.popup)
            {
                p.command(el, 0, Command::Navigate(page))?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!(
                    "Adding the popup blocker: {:?}, notice {:?}",
                    names(s),
                    s.notice
                ));
            }
        }
        2 if p.at.elapsed() > Duration::from_secs(1)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            eval_toolbar(p, "document.getElementById('shield').click()")?;
            p.next();
        }
        3 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if popup_shown(s)? {
                if s.windows[0].menu_open
                    || !view_visible(&s.tabs.items[0].content.engine.web().view)
                {
                    return Err("The popup should open over the live page, with no dropdown".into());
                }
                eval_extension_popup(p, "document.getElementById('tab').textContent")?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err("The extension popup never showed".into());
            }
        }
        4 => {
            let Some(text) = p.result.lock().unwrap().clone() else {
                return Ok(());
            };
            let seen: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if seen != page {
                return Err(format!(
                    "The popup should act on the page ({page}), not on {seen:?}"
                ));
            }
            p.log.push(format!("extension popup: acts on {seen}"));
            eval_toolbar(
                p,
                "document.getElementById('shield').getAttribute('aria-expanded')",
            )?;
            p.next();
        }
        5 => {
            let Some(expanded) = p.result.lock().unwrap().clone() else {
                return Ok(());
            };
            if expanded != "\"true\"" {
                return Err(format!("The shield should read as expanded: {expanded}"));
            }
            // Escape in the popup closes it.
            eval_extension_popup(
                p,
                "document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}));true",
            )?;
            p.next();
        }
        6 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows[0].extension_popup.is_none() {
                if s.windows[0].retired_popups.is_empty() {
                    return Err("A closed popup should be retired, not destroyed".into());
                }
                eval_toolbar(p, "document.getElementById('shield').click()")?;
                p.next();
            } else if p.at.elapsed() > Duration::from_secs(5) {
                return Err("Escape should close the popup".into());
            }
        }
        7 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if popup_shown(s)? {
                // A press on the page takes the focus from the popup.
                s.tabs.items[0]
                    .content
                    .engine
                    .web()
                    .view
                    .focus()
                    .map_err(|e| e.to_string())?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err("The popup did not open again".into());
            }
        }
        8 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows[0].extension_popup.is_none() {
                p.next();
            } else if p.at.elapsed() > Duration::from_secs(5) {
                return Err("Focusing the page should close the popup".into());
            }
        }
        // Past the grace period a press on the shield opens it again; a second
        // press while it is open closes it.
        9 if p.at.elapsed() > Duration::from_millis(600) => {
            eval_toolbar(p, "document.getElementById('shield').click()")?;
            p.next();
        }
        10 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if popup_shown(s)? {
                eval_toolbar(p, "document.getElementById('shield').click()")?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err("The popup did not open a third time".into());
            }
        }
        11 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.windows[0].extension_popup.is_none() {
                // A right-click shows the shield's details instead.
                eval_toolbar(
                    p,
                    "document.getElementById('shield').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true}));true",
                )?;
                p.next();
            } else if p.at.elapsed() > Duration::from_secs(5) {
                return Err("A second press on the shield should close the popup".into());
            }
        }
        12 if p.at.elapsed() > Duration::from_millis(500) => {
            eval_toolbar(p, SHIELD_REPORT)?;
            p.next();
        }
        13 => {
            let Some(r) = shield_report(p)? else {
                return Ok(());
            };
            let limits = r["limits"].as_str().unwrap_or("");
            if r["open"] != true || !limits.contains(POPUP_BLOCKER) {
                return Err(format!("A right-click should show the details: {r}"));
            }
            eval_toolbar(
                p,
                "closeDropdown(false);document.getElementById('shield').click()",
            )?;
            p.next();
        }
        14 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if popup_shown(s)? {
                // A website the popup opens (`chrome.tabs.create`) opens in a new
                // tab, which closes the popup: it acts on one tab.
                eval_extension_popup(
                    p,
                    &format!("chrome.tabs.create({{url:'{url}shield.html?from-popup'}});true"),
                )?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err("The popup did not open after the details".into());
            }
        }
        15 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let active = s.tabs.active().map(|t| t.url.clone()).unwrap_or_default();
            if s.windows[0].extension_popup.is_none()
                && s.tabs.items.len() == 2
                && active == format!("{url}shield.html?from-popup")
            {
                p.log.push(
                    "extension popup: Escape, page press, shield, new tab close it; links open in a tab"
                        .into(),
                );
                p.done = true;
                el.exit();
            } else if p.at.elapsed() > STALLED {
                return Err(format!(
                    "A website opened from the popup should be a new active tab: {} tabs, active {active}, popup open {}",
                    s.tabs.items.len(),
                    s.windows[0].extension_popup.is_some()
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_shield_opens_the_extension_popup() {
    let (root, _) = run("extension-popup", extension_popup_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Load a page of 300 requests 12 times, alternating between a tab that counts
/// blocked requests and one that does not, and log both load times.
fn shield_cost_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    const ROUNDS: u32 = 12;
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            p.command(el, 0, Command::NewTab)?;
            p.next();
        }
        1 if p.at.elapsed() > Duration::from_secs(1) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let engine = &s.tabs.items[1].content.engine.web();
            native_shield::watch(
                &engine.view,
                engine.blocked.clone(),
                s.proxy.clone(),
                s.tabs.items[1].id,
            )
            .map_err(|e| e.to_string())?;
            p.next();
        }
        n if (2..2 + 2 * ROUNDS).contains(&n)
            && n % 2 == 0
            && p.at.elapsed() > Duration::from_millis(500) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let index = ((n / 2) % 2) as usize;
            let id = s.tabs.items[index].id;
            p.command(el, 0, Command::SelectTab(id))?;
            p.command(el, 0, Command::Navigate(format!("{url}many.html?{n}")))?;
            p.next();
        }
        n if (2..2 + 2 * ROUNDS).contains(&n)
            && n % 2 == 1
            && p.at.elapsed() > Duration::from_millis(200)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let ms = p.at.elapsed().as_millis() as usize;
            p.log.push(format!(
                "{} {ms}",
                if (n / 2) % 2 == 1 {
                    "counting"
                } else {
                    "plain"
                }
            ));
            p.marks.push(ms);
            p.next();
        }
        n if n == 2 + 2 * ROUNDS => {
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Measurement only; run by hand with --nocapture"]
fn native_shield_cost_probe() {
    let (root, _) = run("shield-cost", shield_cost_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Run `script` in window `index`'s tab column; the answer lands in `p.result`.
fn eval_tabs_column(p: &mut Probe, index: usize, script: &str) -> Result<(), String> {
    let s = p.app.session.as_mut().ok_or("No session")?;
    let answer = answer_slot(&p.result, &p.asked);
    s.windows[index]
        .tabs_view
        .as_ref()
        .ok_or("No tab column")?
        .view
        .evaluate_script_with_callback(script, answer)
        .map_err(|_| "Tab column script failed".to_string())
}

fn answer(p: &Probe) -> Result<Option<serde_json::Value>, String> {
    let Some(text) = p.result.lock().unwrap().clone() else {
        return Ok(None);
    };
    let inner: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    serde_json::from_str(&inner)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Drag with the left mouse button inside `view`, from and to points given in its
/// CSS pixels. The messages go only to this fixture's own render widget for the
/// view; no global input or cursor movement is used.
fn drag_in(
    view: &wry::WebView,
    scale: f64,
    from: (f64, f64),
    to: (f64, f64),
) -> Result<(), String> {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, RECT, WPARAM},
        UI::WindowsAndMessaging::{
            EnumChildWindows, GetClassNameW, GetWindowRect, IsWindowVisible, SendMessageW,
            WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
        },
    };
    unsafe extern "system" fn find(hwnd: HWND, state: LPARAM) -> windows::core::BOOL {
        let mut name = [0u16; 128];
        // SAFETY: synchronous enumeration with a live, stack-owned output list.
        unsafe {
            let len = GetClassNameW(hwnd, &mut name) as usize;
            if String::from_utf16_lossy(&name[..len]) == "Chrome_RenderWidgetHostHWND"
                && IsWindowVisible(hwnd).as_bool()
            {
                let mut rect = RECT::default();
                if GetWindowRect(hwnd, &mut rect).is_ok() {
                    (*(state.0 as *mut Vec<(HWND, RECT)>)).push((hwnd, rect));
                }
            }
        }
        windows::core::BOOL(1)
    }
    let point = |(x, y): (f64, f64)| {
        let (x, y) = ((x * scale).round() as i32, (y * scale).round() as i32);
        LPARAM(((x as u16 as u32) | ((y as u16 as u32) << 16)) as isize)
    };
    // SAFETY: the controller, its descendants and the synchronous messages belong
    // only to this disposable fixture; enumeration ends before the list is dropped.
    unsafe {
        let controller = view.controller();
        let mut parent = HWND::default();
        controller
            .ParentWindow(&mut parent)
            .map_err(|e| e.to_string())?;
        let mut place = RECT::default();
        GetWindowRect(parent, &mut place).map_err(|e| e.to_string())?;
        let mut widgets: Vec<(HWND, RECT)> = Vec::new();
        let _ = EnumChildWindows(
            Some(parent),
            Some(find),
            LPARAM(&mut widgets as *mut _ as isize),
        );
        // The column's own widget fills its host window.
        let (hwnd, _) = widgets
            .into_iter()
            .find(|(_, r)| (r.left - place.left).abs() <= 2 && (r.top - place.top).abs() <= 2)
            .ok_or("The tab column's render widget was not found")?;
        const MK_LBUTTON: usize = 1;
        let _ = SendMessageW(hwnd, WM_MOUSEMOVE, Some(WPARAM(0)), Some(point(from)));
        let _ = SendMessageW(
            hwnd,
            WM_LBUTTONDOWN,
            Some(WPARAM(MK_LBUTTON)),
            Some(point(from)),
        );
        for step in 1..=8 {
            let t = f64::from(step) / 8.0;
            let at = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            let _ = SendMessageW(
                hwnd,
                WM_MOUSEMOVE,
                Some(WPARAM(MK_LBUTTON)),
                Some(point(at)),
            );
        }
        let _ = SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(point(to)));
    }
    Ok(())
}

/// The tab column's state, as JSON.
const COLUMN_REPORT: &str = r#"(()=>{const tabs=[...document.querySelectorAll('#tabs .tab')];const rect=e=>{const r=e.getBoundingClientRect();return [r.left,r.top,r.width,r.height]};return JSON.stringify({role:document.documentElement.dataset.role,orientation:document.getElementById('tabs').getAttribute('aria-orientation'),count:tabs.length,titles:tabs.map(t=>t.querySelector('.select').textContent),labels:tabs.map(t=>t.querySelector('.select').getAttribute('aria-label')),rects:tabs.map(rect),nav:getComputedStyle(document.getElementById('nav')).display,focus:document.hasFocus()&&document.activeElement?document.activeElement.getAttribute('role'):null,selected:document.activeElement?document.activeElement.getAttribute('aria-selected'):null})})()"#;

/// The tab column in each window: placed at the left beside the toolbar and page,
/// never over them; the same tab actions, Up and Down keys, focus, pinned tabs
/// and drag reordering; switching it off gives both windows the strip back.
fn vertical_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            p.command(el, 0, Command::Navigate(format!("{url}?first")))?;
            p.command(el, 0, Command::NewTab)?;
            p.command(el, 0, Command::Navigate(format!("{url}?second")))?;
            p.app
                .proxy
                .send_event(Event::Command(Command::NewWindow))
                .map_err(|_| "proxy")?;
            p.next();
        }
        1 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.len() == 2 && s.windows.iter().all(loaded)) =>
        {
            p.command(el, 1, Command::Navigate(format!("{url}?window-two")))?;
            p.command(el, 0, Command::SetVerticalTabs(true))?;
            p.next();
        }
        2 if p.at.elapsed() > Duration::from_millis(1500)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if !s.settings.vertical_tabs {
                return Err("The setting did not change".into());
            }
            for index in 0..2 {
                check_no_overlap_in(s, index, &format!("vertical, window {index}"))?;
                let views = shown_views_in(s, index);
                let (Some(tabs), Some(toolbar), Some(page)) = (
                    named(&views, "tabs"),
                    named(&views, "toolbar"),
                    named(&views, "page"),
                ) else {
                    return Err(format!(
                        "Window {index} should show the column, toolbar and page: {views:?}"
                    ));
                };
                let want = (240.0 * s.windows[index].window.scale_factor()).round() as i32;
                let host = s.windows[index]
                    .window
                    .inner_position()
                    .map_err(|e| e.to_string())?;
                if (tabs.left - host.x).abs() > 2
                    || ((tabs.right - tabs.left) - want).abs() > 2
                    || (toolbar.left - tabs.right).abs() > 2
                    || (page.left - tabs.right).abs() > 2
                {
                    return Err(format!(
                        "Window {index}: the column should sit at the left, 240 wide, beside the toolbar and page: {views:?}"
                    ));
                }
            }
            eval_tabs_column(p, 0, COLUMN_REPORT)?;
            p.next();
        }
        3 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            let s = p.app.session.as_mut().ok_or("No session")?;
            if r["role"] != "tabs"
                || r["orientation"] != "vertical"
                || r["count"] != 2
                || r["nav"] != "none"
            {
                return Err(format!("The column shows the wrong part: {r}"));
            }
            // The strip is gone from the toolbar.
            let active = s.windows[0].tabs.active().map(|t| t.id).ok_or("No tab")?;
            p.marks = vec![active as usize];
            eval_toolbar(
                p,
                "JSON.stringify(getComputedStyle(document.getElementById('tabrow')).display+' '+Math.abs(Math.ceil(document.getElementById('chrome').getBoundingClientRect().height)-innerHeight))",
            )?;
            p.next();
        }
        4 => {
            let Some(text) = p.result.lock().unwrap().clone() else {
                return Ok(());
            };
            // No tab strip, and the toolbar view is as tall as its content (no
            // empty band above the page).
            // The script's JSON string, inside the callback's JSON.
            let outer: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let inner: String = serde_json::from_str(&outer).map_err(|e| e.to_string())?;
            let (display, gap) = inner.split_once(' ').unwrap_or((&inner, "?"));
            if display != "none" || gap.parse::<f64>().map_or(true, |g| g > 2.0) {
                return Err(format!("The toolbar beside the column is wrong: {inner}"));
            }
            // Keyboard: focus moves to the column, and Down selects the next tab.
            p.command(el, 0, Command::FocusTabs)?;
            p.next();
        }
        5 if p.at.elapsed() > Duration::from_millis(500) => {
            eval_tabs_column(p, 0, COLUMN_REPORT)?;
            p.next();
        }
        6 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            if r["focus"] != "tab" || r["selected"] != "true" {
                return Err(format!(
                    "Focus should be on the active tab in the column: {r}"
                ));
            }
            eval_tabs_column(
                p,
                0,
                "document.activeElement.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowDown',bubbles:true}));JSON.stringify(0)",
            )?;
            p.next();
        }
        7 if p.at.elapsed() > Duration::from_millis(500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let before = p.marks[0];
            let now = s.windows[0].tabs.active().map(|t| t.id).ok_or("No tab")?;
            let expected = s
                .tabs
                .items
                .iter()
                .position(|t| t.id as usize == before)
                .map(|i| s.windows[0].tabs.items[(i + 1) % s.windows[0].tabs.items.len()].id);
            if Some(now) != expected {
                return Err(format!(
                    "Down should select the next tab: {before} -> {now}"
                ));
            }
            // Pinned tabs keep their full title in the column.
            p.command(el, 0, Command::PinActive)?;
            p.next();
        }
        8 if p.at.elapsed() > Duration::from_millis(500) => {
            eval_tabs_column(p, 0, COLUMN_REPORT)?;
            p.next();
        }
        9 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            let s = p.app.session.as_mut().ok_or("No session")?;
            let pinned = s
                .tabs
                .items
                .iter()
                .position(|t| t.pinned)
                .ok_or("Nothing pinned")?;
            let title = r["titles"][pinned].as_str().unwrap_or("");
            let label = r["labels"][pinned].as_str().unwrap_or("");
            if title != s.windows[0].tabs.items[pinned].title
                || title.chars().count() <= 5
                || !label.ends_with(", pinned")
            {
                return Err(format!("A pinned tab should show its whole title: {r}"));
            }
            // Unpin, then drag the second tab above the first.
            p.command(el, 0, Command::PinActive)?;
            p.next();
        }
        10 if p.at.elapsed() > Duration::from_millis(500) => {
            eval_tabs_column(p, 0, COLUMN_REPORT)?;
            p.next();
        }
        11 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            let s = p.app.session.as_mut().ok_or("No session")?;
            p.marks = s.windows[0]
                .tabs
                .items
                .iter()
                .map(|t| t.id as usize)
                .collect();
            let rect = |i: usize| -> Result<(f64, f64), String> {
                let a = &r["rects"][i];
                let (x, y, w, h) = (a[0].as_f64(), a[1].as_f64(), a[2].as_f64(), a[3].as_f64());
                match (x, y, w, h) {
                    (Some(x), Some(y), Some(w), Some(h)) => Ok((x + w / 3.0, y + h / 2.0)),
                    _ => Err(format!("No tab rectangle: {r}")),
                }
            };
            let (from, to) = (rect(1)?, rect(0)?);
            let scale = s.windows[0].window.scale_factor();
            let view = &s.windows[0].tabs_view.as_ref().ok_or("No column")?.view;
            drag_in(view, scale, from, to)?;
            p.next();
        }
        12 if p.at.elapsed() > Duration::from_millis(800) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let now: Vec<usize> = s.windows[0]
                .tabs
                .items
                .iter()
                .map(|t| t.id as usize)
                .collect();
            let want = vec![p.marks[1], p.marks[0]];
            if now != want {
                return Err(format!(
                    "Dragging should move the second tab first: {:?} -> {now:?}",
                    p.marks
                ));
            }
            // Page fullscreen with the column and the library open.
            p.command(el, 0, Command::ShowPanel(Panel::History))?;
            p.phase = 19;
            p.next();
        }
        // From a maximized window, as most people browse: full screen must still
        // cover the whole monitor, taskbar included, not just its work area.
        20 if p.at.elapsed() > Duration::from_millis(800) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            s.windows[0].window.set_maximized(true);
            p.phase = 92;
            p.at = Instant::now();
        }
        92 if p.at.elapsed() > Duration::from_millis(800) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if !s.windows[0].window.is_maximized() {
                return Err("The window did not maximize".into());
            }
            let id = s.windows[0].tabs.active().map(|t| t.id).ok_or("No tab")?;
            p.app
                .proxy
                .send_event(Event::Fullscreen(id, true))
                .map_err(|_| "proxy")?;
            p.phase = 21;
            p.at = Instant::now();
        }
        // A fullscreen page (a video) fills the window: the tab column and the
        // library are hidden, and for its first seconds the toolbar shows only a
        // notice naming the site, centred at the top and clipped to it.
        21 if p.at.elapsed() > Duration::from_millis(1500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            check_no_overlap(s, "fullscreen")?;
            let views = shown_views(s);
            let host = s.windows[0]
                .window
                .inner_position()
                .map_err(|e| e.to_string())?;
            let size = s.windows[0].window.inner_size();
            let (width, height) = (size.width as i32, size.height as i32);
            let scale = s.windows[0].window.scale_factor();
            let page = named(&views, "page").ok_or("No page")?;
            let monitor = s.windows[0].window.current_monitor().ok_or("No monitor")?;
            let (screen_at, screen) = (monitor.position(), monitor.size());
            let (window_at, window) = (
                s.windows[0]
                    .window
                    .outer_position()
                    .map_err(|e| e.to_string())?,
                s.windows[0].window.outer_size(),
            );
            if window_at != screen_at
                || window != screen
                || (width, height) != (screen.width as i32, screen.height as i32)
            {
                return Err(format!(
                    "Full screen should cover the whole monitor {screen_at:?} {screen:?}: window {window_at:?} {window:?}, page area {width}x{height}"
                ));
            }
            if s.windows[0].fullscreen.is_none()
                || named(&views, "tabs").is_some()
                || named(&views, "library").is_some()
                || (page.left - host.x).abs() > 2
                || (page.top - host.y).abs() > 2
                || ((page.right - page.left) - width).abs() > 2
                || ((page.bottom - page.top) - height).abs() > 2
            {
                return Err(format!(
                    "A fullscreen page should fill the window: {views:?}"
                ));
            }
            let clip = toolbar_clip(s, 0);
            let notice_ok = named(&views, "toolbar").is_some()
                && clip.is_some_and(|r| {
                    let (w, h) = (f64::from(r.right - r.left), f64::from(r.bottom - r.top));
                    let centre = f64::from(r.left + r.right) / 2.0;
                    w <= 442.0 * scale
                        && (h - 44.0 * scale).abs() <= 3.0
                        && (f64::from(r.top) - 16.0 * scale).abs() <= 2.0
                        && (centre - f64::from(width) / 2.0).abs() <= 2.0
                });
            if !notice_ok {
                return Err(format!(
                    "The toolbar should show only the centred fullscreen notice: {views:?}, clip {clip:?}"
                ));
            }
            eval_toolbar(
                p,
                "JSON.stringify({hidden:document.getElementById('fullscreen-notice').hidden,text:document.getElementById('fullscreen-notice').textContent})",
            )?;
            p.phase = 90;
            p.at = Instant::now();
        }
        90 => {
            let Some(report) = answer(p)? else {
                return Ok(());
            };
            let text = report["text"].as_str().unwrap_or("");
            let s = p.app.session.as_ref().ok_or("No session")?;
            let named_host = s.windows[0]
                .fullscreen_notice
                .as_ref()
                .map(|(_, host)| host.clone())
                .unwrap_or_default();
            let tab_url = s.windows[0]
                .tabs
                .active()
                .map(|t| t.url.clone())
                .unwrap_or_default();
            if report["hidden"] != false
                || named_host != fullscreen_host(&tab_url)
                || !text.starts_with(&named_host)
                || !text.contains("is now full screen")
                || !text.contains("Press Esc to exit")
            {
                return Err(format!(
                    "The fullscreen notice should name the site: {report}"
                ));
            }
            p.next();
        }
        // Once the notice's time is up, the page is all there is.
        91 if p.at.elapsed() > Duration::from_millis(3500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            check_no_overlap(s, "fullscreen after the notice")?;
            let views = shown_views(s);
            if named(&views, "toolbar").is_some() || s.windows[0].fullscreen.is_none() {
                return Err(format!(
                    "After its notice a fullscreen page should be alone: {views:?}"
                ));
            }
            p.log
                .push("fullscreen: page alone, site named for 4 s".into());
            let id = s.windows[0].tabs.active().map(|t| t.id).ok_or("No tab")?;
            p.app
                .proxy
                .send_event(Event::Fullscreen(id, false))
                .map_err(|_| "proxy")?;
            p.phase = 22;
            p.at = Instant::now();
        }
        22 if p.at.elapsed() > Duration::from_millis(1500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            check_no_overlap(s, "after fullscreen")?;
            // Back to the maximized window it was, its work area clear of the taskbar.
            let monitor = s.windows[0].window.current_monitor().ok_or("No monitor")?;
            if s.windows[0].fullscreen.is_some()
                || s.windows[0].window.fullscreen().is_some()
                || !s.windows[0].window.is_maximized()
                || s.windows[0].window.inner_size().height > monitor.size().height
            {
                return Err("Leaving full screen should restore the maximized window".into());
            }
            s.windows[0].window.set_maximized(false);
            let views = shown_views(s);
            if named(&views, "toolbar").is_none()
                || named(&views, "tabs").is_none()
                || named(&views, "library").is_none()
            {
                return Err(format!(
                    "The toolbar, column and library should come back: {views:?}"
                ));
            }
            p.command(el, 0, Command::CloseLibrary)?;
            p.command(el, 1, Command::SetVerticalTabs(false))?;
            p.phase = 12;
            p.next();
        }
        13 if p.at.elapsed() > Duration::from_millis(1500) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            for index in 0..2 {
                check_no_overlap_in(s, index, &format!("horizontal, window {index}"))?;
                let views = shown_views_in(s, index);
                let toolbar = named(&views, "toolbar").ok_or("No toolbar")?;
                let page = named(&views, "page").ok_or("No page")?;
                if named(&views, "tabs").is_some() || (page.left - toolbar.left).abs() > 2 {
                    return Err(format!(
                        "Window {index} should give the page its width back: {views:?}"
                    ));
                }
            }
            if s.settings.vertical_tabs {
                return Err("The setting did not turn off".into());
            }
            eval_toolbar(
                p,
                "JSON.stringify(getComputedStyle(document.getElementById('tabrow')).display)",
            )?;
            p.next();
        }
        14 => {
            let Some(text) = p.result.lock().unwrap().clone() else {
                return Ok(());
            };
            if text == r#""\"none\"""# {
                return Err("The tab strip did not come back".into());
            }
            p.log
                .push("vertical tabs: two windows, keys, focus, pin, drag, off".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_vertical_tabs_in_two_windows() {
    let (root, _) = run("vertical", vertical_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The new-tab tiles, as JSON.
const TILES_REPORT: &str = r#"(()=>{const cards=[...document.querySelectorAll('#favorite-list .favorite-card')];const m=document.getElementById('manager');return JSON.stringify({shown:!document.getElementById('newtab-body').hidden,background:m.dataset.background,image:getComputedStyle(m).backgroundImage,picker:document.getElementById('home-background').value,tiles:cards.map(c=>{const t=c.querySelector('.tile'),i=t&&t.querySelector('img');return {icon:i?i.getAttribute('src').slice(0,22):'',letter:i?'':t.textContent,hidden:t.getAttribute('aria-hidden'),name:c.querySelector('.visit span:last-child').textContent}})})})()"#;

/// Favourite tiles show the icon saved from a visit to their site, or a letter;
/// the background comes from the theme's colours and is saved as a setting.
fn tiles_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        // Start from a settled window, not after a fixed time.
        0 if p.at.elapsed() > Duration::from_secs(1)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let other = url.replace("127.0.0.1", "localhost");
            let s = p.app.session.as_mut().ok_or("No session")?;
            s.command(Command::AddFavorite {
                title: "Tile fixture".into(),
                url: format!("{url}tile.html"),
            })
            .map_err(|e| e.to_string())?;
            s.command(Command::AddFavorite {
                title: "letter fixture".into(),
                url: format!("{other}?letter"),
            })
            .map_err(|e| e.to_string())?;
            p.command(el, 0, Command::Navigate(format!("{url}tile.html")))?;
            p.next();
        }
        1 if p.at.elapsed() > Duration::from_secs(1) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let favorites = &s.settings.favorites;
            if !favorites[0].icon.is_empty() {
                let favicon = &s.windows[0].tabs.items[0].content.state.favicon;
                if favorites[0].icon != *favicon || !favorites[1].icon.is_empty() {
                    return Err("Only the visited site's favourite should keep its icon".into());
                }
                s.settings.validate()?;
                // Another page of the same site, without an icon of its own, must
                // not replace the favourite's icon with the engine's generic one.
                *p.result.lock().unwrap() = Some(favorites[0].icon.clone());
                p.command(el, 0, Command::Navigate(format!("{url}?other-page")))?;
                p.phase = 9;
                p.next();
            } else if p.at.elapsed() > STALLED {
                // Say whether the engine gave the tab an icon at all, or the icon
                // arrived and was not matched to the favourite.
                let tab = &s.windows[0].tabs.items[0];
                return Err(format!(
                    "The favourite never got its site's icon (tab at {}, loading {}, tab icon {} bytes; favourites: {:?})",
                    tab.url,
                    tab.content.state.loading,
                    tab.content.state.favicon.len(),
                    favorites
                        .iter()
                        .map(|f| (f.url.as_str(), f.icon.len()))
                        .collect::<Vec<_>>()
                ));
            }
        }
        10 if p.at.elapsed() > Duration::from_secs(3)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let saved = p.result.lock().unwrap().clone().unwrap_or_default();
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.settings.favorites[0].icon != saved {
                return Err("Another page of the site replaced the favourite's icon".into());
            }
            p.command(el, 0, Command::Home)?;
            p.command(
                el,
                0,
                Command::SetNewtabBackground(rust_browser::settings::Background::Dusk),
            )?;
            p.phase = 1;
            p.next();
        }
        2 if p.at.elapsed() > Duration::from_millis(800) => {
            eval_toolbar(p, TILES_REPORT)?;
            p.next();
        }
        3 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            let tile = |i: usize, key: &str| r["tiles"][i][key].as_str().unwrap_or("").to_string();
            if r["shown"] != true
                || r["background"] != "dusk"
                || r["picker"] != "dusk"
                || !r["image"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("linear-gradient")
                || tile(0, "icon") != "data:image/png;base64,"
                || tile(0, "name") != "Tile fixture"
                || !tile(1, "icon").is_empty()
                || tile(1, "letter") != "L"
                || tile(1, "hidden") != "true"
            {
                return Err(format!("The new-tab tiles are wrong: {r}"));
            }
            let s = p.app.session.as_mut().ok_or("No session")?;
            if s.settings.newtab_background != rust_browser::settings::Background::Dusk {
                return Err("The background was not saved".into());
            }
            p.log
                .push("new tab: icon tile, letter tile, dusk background".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_newtab_tiles_and_background() {
    let (root, _) = run("tiles", tiles_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// A request the blocker stops inside a frame from another site (localhost in a
/// 127.0.0.1 page) is not in the page's count: WebView2 reports such frames'
/// requests to their own DevTools target. The panel says so.
fn shield_frame_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            let folder = p.root.join("blocker");
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let source =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/extensions/blocker");
            for name in ["manifest.json", "rules.json"] {
                std::fs::copy(source.join(name), folder.join(name)).map_err(|e| e.to_string())?;
            }
            p.app
                .proxy
                .send_event(Event::Extension(native_extensions::Reply::Folder(Ok(
                    Some(folder),
                ))))
                .map_err(|_| "proxy")?;
            p.next();
        }
        1 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if names(s) == [(BLOCKER.to_string(), "on")] {
                p.command(el, 0, Command::Navigate(format!("{url}shield-frame.html")))?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!("Adding the blocker: {:?}", names(s)));
            }
        }
        2 if p.at.elapsed() > Duration::from_secs(3)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let answer = answer_slot(&p.result, &p.asked);
            s.tabs.items[0]
                .content
                .engine
                .web()
                .view
                .evaluate_script_with_callback(
                    "document.documentElement.dataset.frame||'none'",
                    answer,
                )
                .map_err(|_| "eval")?;
            p.next();
        }
        3 => {
            if let Some(v) = p.result.lock().unwrap().clone() {
                let s = p.app.session.as_mut().ok_or("No session")?;
                let count = s.tabs.items[0].content.engine.web().blocked.count();
                // The frame loaded and its script was stopped, yet nothing is counted.
                if v != r#""stopped:localhost""# || count != Some(0) {
                    return Err(format!(
                        "Frame from another site: count {count:?}, frame {v}"
                    ));
                }
                p.log
                    .push("shield: a cross-site frame's blocked request is not counted".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_shield_does_not_count_frames_from_other_sites() {
    let (root, _) = run("shield-frame", shield_frame_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The open shield panel, with two extensions listed, in a narrow window: all of
/// it stays inside the toolbar view (scrolling within itself if needed), and the
/// page starts below it.
fn shield_narrow_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            let folder = p.root.join("blocker");
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let source =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/extensions/blocker");
            for name in ["manifest.json", "rules.json"] {
                std::fs::copy(source.join(name), folder.join(name)).map_err(|e| e.to_string())?;
            }
            p.app
                .proxy
                .send_event(Event::Extension(native_extensions::Reply::Folder(Ok(
                    Some(folder),
                ))))
                .map_err(|_| "proxy")?;
            p.next();
        }
        1 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if names(s) == [(BLOCKER.to_string(), "on"), (MARKER_A.to_string(), "on")] {
                let _ = s
                    .window
                    .request_inner_size(winit::dpi::LogicalSize::new(520.0, 700.0));
                p.command(el, 0, Command::Navigate(format!("{url}shield.html")))?;
                p.next();
            } else if names(s) == [(BLOCKER.to_string(), "on")] && p.marks.is_empty() {
                p.marks.push(1);
                add_marker(p, 'a')?;
            } else if p.at.elapsed() > STALLED {
                return Err(format!("Adding extensions: {:?}", names(s)));
            }
        }
        2 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            eval_toolbar(p, "document.getElementById('shield').click()")?;
            p.next();
        }
        3 if p.at.elapsed() > Duration::from_millis(1200) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            check_no_overlap(s, "narrow shield dropdown")?;
            if !s.windows[0].menu_open {
                return Err("The shield dropdown did not open".into());
            }
            eval_toolbar(
                p,
                "(()=>{const panel=document.getElementById('shield-panel').getBoundingClientRect(),chrome=document.getElementById('chrome').getBoundingClientRect(),list=document.getElementById('shield-panel');return JSON.stringify({buttonsBottom:list.querySelector('.dropdown-actions').getBoundingClientRect().bottom,open:!list.hidden,lines:document.getElementById('shield-state').textContent.length+document.getElementById('shield-limits').textContent.length,last:lastChromeHeight,width:innerWidth,height:innerHeight,panelBottom:panel.bottom,chromeBottom:chrome.bottom,scrolls:list.scrollHeight>list.clientHeight,overflow:getComputedStyle(list).overflowY})})()",
            )?;
            p.next();
        }
        4 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            let num = |k: &str| r[k].as_f64().unwrap_or(f64::MAX);
            // Everything of the toolbar, panel included, fits in the toolbar view;
            // a panel taller than its room scrolls within itself, so its buttons
            // are inside the view or reachable by scrolling it.
            let scrollable = r["scrolls"] == true && r["overflow"] == "auto";
            if r["open"] != true
                || (num("buttonsBottom") > num("height") + 1.0 && !scrollable)
                || num("lines") < 200.0
                || num("width") > 700.0
                || num("panelBottom") > num("height") + 1.0
                || num("chromeBottom") > num("height") + 1.0
                || (r["scrolls"] == true && r["overflow"] != "auto")
            {
                let s = p.app.session.as_ref().ok_or("No session")?;
                return Err(format!(
                    "The shield panel is cut off: {r} (chrome height {}, notice {:?})",
                    s.chrome_height, s.notice
                ));
            }
            p.log.push(format!("shield: narrow panel fits {r}"));
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_shield_panel_fits_a_narrow_window() {
    let (root, _) = run("shield-narrow", shield_narrow_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The profile folder a view's WebView2 profile lives in.
fn profile_path(view: &wry::WebView) -> Result<String, String> {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_13;
    let mut path = windows::core::PWSTR::null();
    // SAFETY: read-only queries on a live view of this fixture, on its own thread.
    unsafe {
        view.webview()
            .cast::<ICoreWebView2_13>()
            .and_then(|v| v.Profile())
            .and_then(|p| p.ProfilePath(&mut path))
            .map_err(|e| e.to_string())?;
    }
    Ok(webview2_com::take_pwstr(path))
}

fn side<'a>(s: &'a Session, role: &str) -> Result<&'a wry::WebView, String> {
    let window = &s.windows[0];
    let found = if role == "tabs" {
        &window.tabs_view
    } else {
        &window.library_view
    };
    found
        .as_ref()
        .map(|v| &v.view)
        .ok_or_else(|| format!("No {role} view"))
}

/// The tab and library columns are built like the toolbar: its profile and
/// engine process, no saved passwords or form data, no way to navigate away from
/// their own document. When the toolbar's engine ends, both come back with the
/// toolbar and show the browser's state again.
fn side_restriction_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use super::toolbar_validation::{browser_process, terminate};
    let url = p.url.clone();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            p.command(el, 0, Command::Navigate(format!("{url}?side")))?;
            p.command(el, 0, Command::SetVerticalTabs(true))?;
            p.next();
        }
        1 if p.at.elapsed() > Duration::from_secs(2)
            && p.app
                .session
                .as_ref()
                .is_some_and(|s| s.windows.iter().all(loaded)) =>
        {
            p.command(el, 0, Command::ShowPanel(Panel::History))?;
            p.next();
        }
        2 if p.at.elapsed() > Duration::from_secs(1) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let page = &s.windows[0].tabs.items[0].content.engine.web().view;
            let toolbar = &s.windows[0].toolbar;
            for role in ["tabs", "library"] {
                let view = side(s, role)?;
                let forms = native_security::forms(view).map_err(|e| e.to_string())?;
                if forms != Forms::default() {
                    return Err(format!(
                        "The {role} view saves passwords or forms: {forms:?}"
                    ));
                }
                if profile_path(view)? != profile_path(toolbar)?
                    || profile_path(view)? == profile_path(page)?
                {
                    return Err(format!("The {role} view is not in the toolbar profile"));
                }
                if browser_process(view)? != browser_process(toolbar)?
                    || browser_process(view)? == browser_process(page)?
                {
                    return Err(format!(
                        "The {role} view does not share the toolbar's engine"
                    ));
                }
                // Try to leave the trusted document.
                view.evaluate_script(&format!(
                    "location.href={}",
                    serde_json::to_string(&format!("{url}?escape")).map_err(|e| e.to_string())?
                ))
                .map_err(|_| "Script failed")?;
            }
            p.next();
        }
        3 if p.at.elapsed() > Duration::from_millis(1500) => {
            eval_tabs_column(
                p,
                0,
                "JSON.stringify([location.protocol,location.hash,document.documentElement.dataset.role,typeof window.render])",
            )?;
            p.next();
        }
        4 => {
            let Some(text) = p.result.lock().unwrap().clone() else {
                return Ok(());
            };
            let inner: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if inner != r##"["data:","#tabs","tabs","function"]"## {
                return Err(format!("The tab column navigated away: {inner}"));
            }
            eval_library(
                p,
                "JSON.stringify([location.protocol,location.hash,document.documentElement.dataset.role,typeof window.render])",
            )?;
            p.next();
        }
        5 => {
            let Some(text) = p.result.lock().unwrap().clone() else {
                return Ok(());
            };
            let inner: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if inner != r##"["data:","#library","library","function"]"## {
                return Err(format!("The library column navigated away: {inner}"));
            }
            let s = p.app.session.as_mut().ok_or("No session")?;
            // End the toolbar's engine: the toolbar and both columns go with it.
            // Each trusted view's source number names that build of it (a new view
            // can reuse a dropped view's COM address).
            let w = &s.windows[0];
            p.marks = vec![
                w.toolbar_source as usize,
                w.tabs_view.as_ref().map_or(0, |v| v.source as usize),
                w.library_view.as_ref().map_or(0, |v| v.source as usize),
            ];
            terminate(browser_process(&s.windows[0].toolbar)?)?;
            p.next();
        }
        6 => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let w = &s.windows[0];
            let now = [
                Some(w.toolbar_source as usize),
                w.tabs_view.as_ref().map(|v| v.source as usize),
                w.library_view.as_ref().map(|v| v.source as usize),
            ];
            if now
                .iter()
                .zip(&p.marks)
                .all(|(n, old)| n.is_some_and(|n| n != *old))
            {
                p.next();
            } else if p.at.elapsed() > STALLED {
                return Err(format!(
                    "Not every trusted view was replaced: {now:?} was {:?}",
                    p.marks
                ));
            }
        }
        7 if p.at.elapsed() > Duration::from_secs(2) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            check_no_overlap(s, "after recovery")?;
            let views = shown_views(s);
            if named(&views, "tabs").is_none() || named(&views, "library").is_none() {
                return Err(format!("The columns did not come back: {views:?}"));
            }
            eval_tabs_column(p, 0, COLUMN_REPORT)?;
            p.next();
        }
        8 => {
            let Some(r) = answer(p)? else { return Ok(()) };
            let s = p.app.session.as_mut().ok_or("No session")?;
            if r["role"] != "tabs" || r["count"] != s.windows[0].tabs.items.len() {
                return Err(format!(
                    "The rebuilt tab column does not show the tabs: {r}"
                ));
            }
            eval_library(
                p,
                "JSON.stringify(document.getElementById('manager').hidden?'hidden':document.getElementById('manager-title').textContent)",
            )?;
            p.next();
        }
        9 => {
            let Some(text) = p.result.lock().unwrap().clone() else {
                return Ok(());
            };
            let inner: String = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if inner != r#""Browsing history""# {
                return Err(format!(
                    "The rebuilt library does not show history: {inner}"
                ));
            }
            p.log
                .push("side views: toolbar restrictions, recovered with the toolbar".into());
            p.marks.clear();
            p.next();
        }
        // A tab column that keeps failing is rebuilt a bounded number of times;
        // then the window shows the tab strip again.
        10 if p.at.elapsed() > Duration::from_millis(400) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if let Some(source) = s.windows[0].tabs_view.as_ref().map(|v| v.source) {
                if p.marks.len() > 8 {
                    return Err("The tab column was rebuilt without limit".into());
                }
                p.marks.push(source as usize);
                p.app
                    .proxy
                    .send_event(Event::ToolbarProcess(
                        source,
                        crate::native_activity::Failure::Renderer,
                    ))
                    .map_err(|_| "proxy")?;
                p.at = Instant::now();
            } else {
                p.next();
            }
        }
        11 if p.at.elapsed() > Duration::from_millis(600) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            check_no_overlap(s, "column given up")?;
            let views = shown_views(s);
            let (toolbar, page) = (named(&views, "toolbar"), named(&views, "page"));
            let host = s.windows[0]
                .window
                .inner_position()
                .map_err(|e| e.to_string())?;
            if named(&views, "tabs").is_some()
                || toolbar.is_none_or(|t| (t.left - host.x).abs() > 2)
                || page.is_none_or(|t| (t.left - host.x).abs() > 2)
                || !s.notice.contains("keeps stopping")
            {
                return Err(format!(
                    "After the last rebuild the strip should return: {views:?}, {:?}",
                    s.notice
                ));
            }
            p.log.push(format!(
                "side views: tab column given up after {} more failures",
                p.marks.len()
            ));
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; ends only the fixture's own toolbar processes"]
fn native_side_views_have_the_toolbar_restrictions_and_recover() {
    let (root, _) = run("side-views", side_restriction_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Whole-window screenshots for the v0.21 review (not a gate). Each shown view is
/// captured by its own engine at the emulated scale and the captures are placed at
/// their layout positions with System.Drawing, so 150% needs no display setting.
/// Writes `<label>-<scene>-<theme>-<scale>.png` to `RUST_BROWSER_SHOTS`.
fn window_shot_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use rust_browser::settings::Theme;
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
    // The horizontal new-tab page fills the toolbar view alone; `layout_screenshots`
    // captures it (a whole-window capture of it came out blank).
    const SCENES: [&str; 6] = [
        "website",
        "shield",
        "library",
        "vertical-website",
        "vertical-library",
        "vertical-newtab",
    ];
    const SHOTS: [(&str, Theme, f64); 4] = [
        ("light", Theme::Light, 1.0),
        ("light", Theme::Light, 1.5),
        ("dark", Theme::Dark, 1.0),
        ("dark", Theme::Dark, 1.5),
    ];
    const PER_SCENE: u32 = 1 + 3 * SHOTS.len() as u32;
    // Seven scenes of four shots take longer than a test's usual limit.
    p.limit = Duration::from_secs(400);
    let out = PathBuf::from(std::env::var_os("RUST_BROWSER_SHOTS").ok_or("RUST_BROWSER_SHOTS")?);
    let label = std::env::var("RUST_BROWSER_SHOTS_LABEL").unwrap_or_else(|_| "window".into());
    let url = p.url.clone();
    let wait = if p.phase.is_multiple_of(PER_SCENE) {
        2500
    } else {
        1500
    };
    if p.at.elapsed() < Duration::from_millis(wait) {
        return Ok(());
    }
    let (scene, k) = ((p.phase / PER_SCENE) as usize, p.phase % PER_SCENE);
    if scene >= SCENES.len() {
        p.done = true;
        el.exit();
        return Ok(());
    }
    let name = SCENES[scene];
    type Part = (&'static str, (f64, f64, f64, f64));
    fn parts(s: &Session) -> Vec<Part> {
        let plan = s.current_layout();
        let mut found = vec![("toolbar", plan.toolbar)];
        found.extend(plan.page.map(|r| ("page", r)));
        found.extend(plan.tabs.map(|r| ("tabs", r)));
        found.extend(plan.library.map(|r| ("library", r)));
        found
    }
    fn view(s: &Session, part: &str) -> Option<ICoreWebView2> {
        let w = &s.windows[0];
        match part {
            "toolbar" => Some(w.toolbar.webview()),
            "page" => w
                .tabs
                .active()
                .map(|t| t.content.engine.web().view.webview()),
            "tabs" => w.tabs_view.as_ref().map(|v| v.view.webview()),
            _ => w.library_view.as_ref().map(|v| v.view.webview()),
        }
    }
    fn cdp(
        core: &ICoreWebView2,
        method: &str,
        params: String,
        path: Option<PathBuf>,
    ) -> Result<(), String> {
        // SAFETY: UI-thread call on one of this fixture's own views.
        unsafe {
            core.CallDevToolsProtocolMethod(
                &windows::core::HSTRING::from(method),
                &windows::core::HSTRING::from(params),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |_, json| {
                    if let Some(path) = &path
                        && let Ok(value) =
                            serde_json::from_str::<serde_json::Value>(&json.to_string())
                        && let Some(data) = value["data"].as_str()
                        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data)
                    {
                        let _ = std::fs::write(path, bytes);
                    }
                    Ok(())
                })),
            )
        }
        .map_err(|e| format!("{method}: {e}"))
    }
    if k == 0 {
        // Set the scene up.
        match name {
            "website" => {
                let s = p.app.session.as_mut().ok_or("No session")?;
                s.window
                    .set_window_level(winit::window::WindowLevel::AlwaysOnTop);
                let _ = s
                    .window
                    .request_inner_size(winit::dpi::LogicalSize::new(1280.0, 760.0));
                s.command(Command::AddFavorite {
                    title: "Tile fixture".into(),
                    url: format!("{url}tile.html"),
                })
                .map_err(|e| e.to_string())?;
                s.command(Command::AddFavorite {
                    title: "Library".into(),
                    url: format!("{}?letter", url.replace("127.0.0.1", "localhost")),
                })
                .map_err(|e| e.to_string())?;
                p.command(el, 0, Command::Navigate(format!("{url}tile.html")))?;
                let folder = p.root.join("blocker");
                std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
                let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/extensions/blocker");
                for file in ["manifest.json", "rules.json"] {
                    std::fs::copy(source.join(file), folder.join(file))
                        .map_err(|e| e.to_string())?;
                }
                p.app
                    .proxy
                    .send_event(Event::Extension(native_extensions::Reply::Folder(Ok(
                        Some(folder),
                    ))))
                    .map_err(|_| "proxy")?;
            }
            "shield" => {
                p.command(
                    el,
                    0,
                    Command::SetNewtabBackground(rust_browser::settings::Background::Glow),
                )?;
                p.command(el, 0, Command::Navigate(format!("{url}shield.html")))?;
                let s = p.app.session.as_mut().ok_or("No session")?;
                let _ = s.windows[0]
                    .toolbar
                    .evaluate_script("document.getElementById('shield').click()");
            }
            "library" => {
                let s = p.app.session.as_mut().ok_or("No session")?;
                let _ = s.windows[0]
                    .toolbar
                    .evaluate_script("document.getElementById('shield-close').click()");
                p.command(el, 0, Command::ShowPanel(Panel::History))?;
            }
            "vertical-website" => {
                p.command(el, 0, Command::CloseLibrary)?;
                p.command(el, 0, Command::SetVerticalTabs(true))?;
            }
            "vertical-library" => p.command(el, 0, Command::ShowPanel(Panel::History))?,
            _ => {
                p.command(el, 0, Command::CloseLibrary)?;
                p.command(el, 0, Command::NewTab)?;
            }
        }
        p.next();
        return Ok(());
    }
    let (shot, stage) = (((k - 1) / 3) as usize, (k - 1) % 3);
    let (theme_name, theme, scale) = SHOTS[shot];
    let dir = p.root.join("window-shot");
    let s = p.app.session.as_mut().ok_or("No session")?;
    match stage {
        0 => {
            s.settings.theme = theme;
            s.last_render.borrow_mut().clear();
            for side in [&s.windows[0].tabs_view, &s.windows[0].library_view]
                .into_iter()
                .flatten()
            {
                side.last_render.borrow_mut().clear();
            }
            s.render();
            for (part, (_, _, w, h)) in parts(s) {
                if let Some(core) = view(s, part) {
                    let params = serde_json::json!({ "width": w.round() as u32,
                        "height": h.round() as u32, "deviceScaleFactor": scale, "mobile": false });
                    cdp(
                        &core,
                        "Emulation.setDeviceMetricsOverride",
                        params.to_string(),
                        None,
                    )?;
                }
            }
        }
        1 => {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            for (part, _) in parts(s) {
                if let Some(core) = view(s, part) {
                    cdp(
                        &core,
                        "Page.captureScreenshot",
                        r#"{"format":"png"}"#.into(),
                        Some(dir.join(format!("{part}.png"))),
                    )?;
                }
            }
        }
        _ => {
            let size = s
                .window
                .inner_size()
                .to_logical::<f64>(s.window.scale_factor());
            if size.width < 100.0 || size.height < 100.0 {
                return Err(format!(
                    "{name}: window is {}x{} (minimized: {:?})",
                    size.width,
                    size.height,
                    s.window.is_minimized()
                ));
            }
            let mut draws = Vec::new();
            for (part, (x, y, w, h)) in parts(s) {
                let file = dir.join(format!("{part}.png"));
                if !file.exists() {
                    return Err(format!("{name}: no capture of {part}"));
                }
                draws.push(format!(
                    "@('{}',{},{},{},{})",
                    file.display(),
                    (x * scale).round(),
                    (y * scale).round(),
                    (w * scale).round(),
                    (h * scale).round()
                ));
            }
            let target = out.join(format!(
                "{label}-{name}-{theme_name}-{}.png",
                (scale * 100.0) as u32
            ));
            let script = format!(
                "Add-Type -AssemblyName System.Drawing; $b=New-Object System.Drawing.Bitmap({},{}); $g=[System.Drawing.Graphics]::FromImage($b); foreach($d in @({})){{$i=[System.Drawing.Image]::FromFile($d[0]); $g.DrawImage($i,[int]$d[1],[int]$d[2],[int]$d[3],[int]$d[4]); $i.Dispose()}}; $b.Save('{}',[System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $b.Dispose()",
                (size.width * scale).round(),
                (size.height * scale).round(),
                draws.join(","),
                target.display()
            );
            // A capture may still be being written: try a few times.
            let mut error = String::new();
            for _ in 0..4 {
                let output = std::process::Command::new("powershell")
                    .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                    .output()
                    .map_err(|e| e.to_string())?;
                if output.status.success() {
                    error.clear();
                    break;
                }
                error = String::from_utf8_lossy(&output.stderr)
                    .chars()
                    .take(400)
                    .collect();
                std::thread::sleep(Duration::from_millis(700));
            }
            if !error.is_empty() {
                return Err(format!("{name}: composing failed: {error}"));
            }
            for (part, _) in parts(s) {
                if let Some(core) = view(s, part) {
                    cdp(
                        &core,
                        "Emulation.clearDeviceMetricsOverride",
                        "{}".into(),
                        None,
                    )?;
                }
            }
            p.log.push(format!("wrote {}", target.display()));
        }
    }
    p.next();
    Ok(())
}

#[test]
#[ignore = "Layout review tool: writes whole-window screenshots to RUST_BROWSER_SHOTS"]
fn window_screenshots() {
    let (root, _) = run("window-shots", window_shot_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// A private window takes one setting from the normal profile, read-only: tabs
/// down the side. Nothing else is read (favourites, theme), the switch is refused
/// there, and the normal session file is never written.
fn private_vertical_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            if !s.private {
                return Err("The fixture did not start a private window".into());
            }
            if !s.settings.vertical_tabs
                || !s.settings.favorites.is_empty()
                || s.settings.theme != rust_browser::settings::Settings::default().theme
            {
                return Err(format!(
                    "A private window should take only vertical tabs: {:?}",
                    s.settings
                ));
            }
            if s.command(Command::SetVerticalTabs(false)).is_ok()
                || s.command(Command::SetCountBlocked(false)).is_ok()
            {
                return Err("A private window changed a setting it only reads".into());
            }
            p.next();
        }
        1 if p.at.elapsed() > Duration::from_secs(1) => {
            let s = p.app.session.as_mut().ok_or("No session")?;
            let views = shown_views(s);
            if named(&views, "tabs").is_none() {
                return Err(format!(
                    "The private window should show the tab column: {views:?}"
                ));
            }
            check_no_overlap(s, "private vertical")?;
            p.log
                .push("private: vertical tabs read from the normal profile only".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real private window"]
fn native_private_windows_follow_vertical_tabs_read_only() {
    let (root, _) = run("private-vertical", private_vertical_steps, |root, _| {
        let snapshot = Snapshot {
            settings: rust_browser::settings::Settings {
                vertical_tabs: true,
                theme: rust_browser::settings::Theme::Plum,
                favorites: vec![rust_browser::settings::Favorite {
                    title: "Normal favourite".into(),
                    url: "https://example.com/".into(),
                    icon: String::new(),
                }],
                ..Default::default()
            },
            ..Snapshot::default()
        };
        storage::save(&root.join("session.json"), &snapshot).unwrap();
        std::fs::copy(root.join("session.json"), root.join("session-before.json")).unwrap();
    });
    let before = std::fs::read(root.join("session-before.json")).unwrap();
    let saved = storage::load(&root.join("session.json")).unwrap();
    assert!(saved.settings.vertical_tabs && saved.settings.favorites.len() == 1);
    // Nothing was written to the normal session.
    let after = std::fs::read(root.join("session.json")).unwrap();
    assert_eq!(before, after);
    let _ = std::fs::remove_dir_all(root);
}

/// Going back from a page to the start of a new tab (as the mouse's back button
/// does, inside the page) shows the new-tab page again, not a blank `about:blank`;
/// Forward returns to the page.
fn back_to_new_tab_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    let waited = p.at.elapsed();
    match p.phase {
        0 if p.at.elapsed() > Duration::from_secs(1) => {
            let s = p.s()?;
            if s.tabs.items.len() != 1 || s.tabs.items[0].url != navigation::HOME {
                return Err(format!("Expected one new tab: {:?}", urls(&s.windows[0])));
            }
            // The back entry is the new tab's blank document, so it must have finished
            // loading first: a navigation that starts while it is still loading replaces
            // it instead of adding to the history. A slow machine is not done at 1s.
            if s.tabs.items[0].content.state.loading {
                if p.started.elapsed() > STALLED {
                    return Err("The new tab's blank document did not finish loading".into());
                }
                return Ok(());
            }
            p.command(el, 0, Command::Navigate(format!("{url}?back-home")))?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            let tab = &s.tabs.items[0];
            let loaded = tab.url.ends_with("?back-home") && !tab.content.state.loading;
            // WebView2 reports history changes in an event of their own, separate from
            // the load: wait for the back entry rather than reading it once.
            if loaded && tab.content.state.back {
                // Engine-initiated, like the mouse's back button: no toolbar command.
                tab.content
                    .engine
                    .web()
                    .view
                    .evaluate_script("history.back()")
                    .map_err(|_| "Back script failed".to_string())?;
                p.next();
            } else if waited > STALLED {
                return Err(if loaded {
                    "The page has no back entry to the new tab".into()
                } else {
                    format!("The page did not load: {}", tab.url)
                });
            }
        }
        2 => {
            let s = p.s()?;
            let tab = &s.tabs.items[0];
            if tab.url == navigation::HOME && !tab.content.state.loading {
                if s.effective_panel() != Some(Panel::NewTab) {
                    return Err("The new-tab page is not shown".into());
                }
                if view_visible(&tab.content.engine.web().view) {
                    return Err("The blank page stayed visible over the new-tab page".into());
                }
                if tab.title != "New tab" || !tab.content.state.forward {
                    return Err(format!(
                        "Wrong title or no way forward: {:?} {}",
                        tab.title, tab.content.state.forward
                    ));
                }
                p.command(el, 0, Command::Forward)?;
                p.next();
            } else if waited > STALLED {
                return Err(format!(
                    "Back did not return to the new-tab page: {} ({:?})",
                    tab.url,
                    tab.content.engine.web().view.url()
                ));
            }
        }
        3 => {
            let s = p.s()?;
            let tab = &s.tabs.items[0];
            if tab.url.ends_with("?back-home") && !tab.content.state.loading {
                if s.effective_panel().is_some() || !view_visible(&tab.content.engine.web().view) {
                    return Err("Forward did not show the page again".into());
                }
                p.log.push(
                    "back: the start of a new tab is the new-tab page; Forward returns".into(),
                );
                p.done = true;
                el.exit();
            } else if waited > STALLED {
                return Err(format!("Forward did not return to the page: {}", tab.url));
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_back_to_the_start_of_a_new_tab_shows_the_new_tab_page() {
    let (root, _) = run("back-home", back_to_new_tab_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Records which tab cards the toolbar animates, so the check does not depend on
/// catching a 180 ms animation while it runs.
const RECORD_GROWTH: &str = "window.__grown=[];const animate=Element.prototype.animate;Element.prototype.animate=function(...a){if(this.dataset.tabId)window.__grown.push(this.dataset.tabId);return animate.apply(this,a)}";

/// A tab opened with the + button grows into the strip; tabs already shown do not
/// animate again on later renders, and nothing animates with reduced motion.
fn tab_growth_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let waited = p.at.elapsed();
    match p.phase {
        0 if waited > Duration::from_secs(1) => {
            let s = p.s()?;
            s.windows[0]
                .toolbar
                .evaluate_script(RECORD_GROWTH)
                .map_err(|_| "Record script failed".to_string())?;
            // Windows with animations turned off (CI runners) ask for reduced
            // motion; this part checks the animation itself.
            toolbar_cdp(
                s,
                "Emulation.setEmulatedMedia",
                serde_json::json!({ "features": [{ "name": "prefers-reduced-motion", "value": "no-preference" }] }),
            )?;
            p.next();
        }
        1 if waited > Duration::from_millis(300) => {
            p.command(el, 0, Command::NewTab)?;
            p.next();
        }
        2 if waited > Duration::from_millis(700) => {
            eval_toolbar(p, "JSON.stringify(window.__grown)")?;
            p.next();
        }
        3 => {
            if let Some(grown) = polish_report(p)? {
                let s = p.s()?;
                let new = s.tabs.items.last().ok_or("No tab")?.id;
                if s.tabs.items.len() != 2 || grown != serde_json::json!([new.to_string()]) {
                    return Err(format!("Only the new tab {new:?} should grow: {grown}"));
                }
                toolbar_cdp(
                    s,
                    "Emulation.setEmulatedMedia",
                    serde_json::json!({ "features": [{ "name": "prefers-reduced-motion", "value": "reduce" }] }),
                )?;
                p.next();
            }
        }
        4 if waited > Duration::from_millis(300) => {
            p.command(el, 0, Command::NewTab)?;
            p.next();
        }
        5 if waited > Duration::from_millis(700) => {
            eval_toolbar(p, "JSON.stringify(window.__grown)")?;
            p.next();
        }
        6 => {
            if let Some(grown) = polish_report(p)? {
                let s = p.s()?;
                if s.tabs.items.len() != 3 || grown.as_array().map(Vec::len) != Some(1) {
                    return Err(format!("A tab grew with reduced motion: {grown}"));
                }
                p.log
                    .push("tabs: a new tab grows into place; not with reduced motion".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_new_tabs_grow_into_the_tab_strip() {
    let (root, _) = run("tab-growth", tab_growth_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Right-click the first tab: its menu opens with focus on its first row and acts on
/// that tab, not the selected one. Duplicate opens a copy beside it; Pin pins it;
/// Close other tabs keeps it (and pinned tabs); middle-click closes a tab, a pinned one
/// included. Script results come back as JSON through `polish_report`.
const TAB_MENU_OPEN: &str = "(()=>{const item=document.querySelectorAll('#tabs .tab')[0];item.dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:40,clientY:20}));const m=document.getElementById('tab-menu');return JSON.stringify({open:!m.hidden,focus:document.activeElement.id,pin:document.getElementById('tab-menu-pin').textContent,others:!document.getElementById('tab-menu-others').disabled})})()";
fn tab_menu_click(button: &str) -> String {
    format!(
        "(()=>{{const item=document.querySelectorAll('#tabs .tab')[0];item.dispatchEvent(new MouseEvent('contextmenu',{{bubbles:true,cancelable:true,clientX:40,clientY:20}}));document.getElementById('{button}').click();return JSON.stringify({{closed:document.getElementById('tab-menu').hidden}})}})()"
    )
}
fn middle_click(index: usize) -> String {
    format!(
        "(()=>{{const item=document.querySelectorAll('#tabs .tab')[{index}];item.dispatchEvent(new MouseEvent('auxclick',{{bubbles:true,cancelable:true,button:1}}));return JSON.stringify({{sent:true}})}})()"
    )
}

fn tab_menu_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let waited = p.at.elapsed();
    let url = p.url.clone();
    let tabs = |p: &mut Probe| -> Result<Vec<(String, bool, bool)>, String> {
        let s = p.s()?;
        let active = s.tabs.active().map(|t| t.id);
        Ok(s.tabs
            .items
            .iter()
            .map(|t| (t.url.clone(), t.pinned, Some(t.id) == active))
            .collect())
    };
    match p.phase {
        0 if waited > Duration::from_secs(1) => {
            p.command(el, 0, Command::Navigate(url))?;
            p.command(el, 0, Command::NewTab)?;
            p.command(el, 0, Command::NewTab)?;
            p.next();
        }
        1 if waited > Duration::from_millis(1500) => {
            eval_toolbar(p, TAB_MENU_OPEN)?;
            p.next();
        }
        2 => {
            if let Some(r) = polish_report(p)? {
                if r["open"] != true
                    || r["focus"] != "tab-menu-duplicate"
                    || r["pin"] != "Pin tab"
                    || r["others"] != true
                {
                    return Err(format!("The tab menu opened wrongly: {r}"));
                }
                eval_toolbar(p, &tab_menu_click("tab-menu-duplicate"))?;
                p.next();
            }
        }
        3 if waited > Duration::from_millis(1200) => {
            let t = tabs(p)?;
            // The copy sits right after its source and is selected.
            if t.len() != 4 || t[1].0 != t[0].0 || !t[1].2 {
                return Err(format!("Duplicate went wrong: {t:?}"));
            }
            eval_toolbar(p, &middle_click(3))?;
            p.next();
        }
        4 if waited > Duration::from_millis(800) => {
            let t = tabs(p)?;
            if t.len() != 3 {
                return Err(format!("Middle-click did not close the tab: {t:?}"));
            }
            eval_toolbar(p, &tab_menu_click("tab-menu-pin"))?;
            p.next();
        }
        5 if waited > Duration::from_millis(800) => {
            let t = tabs(p)?;
            // The first tab is pinned; the selected tab stays the copy.
            if !t[0].1 || !t[1].2 {
                return Err(format!("Pin from the tab menu went wrong: {t:?}"));
            }
            eval_toolbar(p, &tab_menu_click("tab-menu-others"))?;
            p.next();
        }
        6 if waited > Duration::from_millis(1200) => {
            let t = tabs(p)?;
            if t.len() != 1 || !t[0].1 || !t[0].2 {
                return Err(format!("Close other tabs went wrong: {t:?}"));
            }
            eval_toolbar(p, &middle_click(0))?;
            p.next();
        }
        7 if waited > Duration::from_millis(1200) => {
            let t = tabs(p)?;
            // Closing the last tab leaves a new, unpinned tab behind.
            if t.len() != 1 || t[0].1 {
                return Err(format!("Middle-click on the pinned tab went wrong: {t:?}"));
            }
            p.log
                .push("tab menu: duplicate, pin, close others; middle-click closes".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_tab_menu_and_middle_click() {
    let (root, _) = run("tab-menu", tab_menu_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

type Rect = windows::Win32::Foundation::RECT;
/// Hit-test answers by edge name, the client area and the window, in screen pixels.
type EdgeHits = (Vec<(&'static str, isize)>, Rect, Rect);

/// What Windows answers `WM_NCHITTEST` with just outside each edge of the client
/// area, inside it, and the client and window rectangles (screen pixels).
fn edge_hits(window: &Window) -> Result<EdgeHits, String> {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::ClientToScreen,
        UI::WindowsAndMessaging::{GetClientRect, GetWindowRect, SendMessageW, WM_NCHITTEST},
    };
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let hwnd = match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => HWND(handle.hwnd.get() as *mut _),
        _ => return Err("No window handle".into()),
    };
    let mut client = RECT::default();
    let mut outer = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: the fixture's own live window, on its own thread.
    unsafe {
        GetClientRect(hwnd, &mut client).map_err(|e| e.to_string())?;
        GetWindowRect(hwnd, &mut outer).map_err(|e| e.to_string())?;
        let _ = ClientToScreen(hwnd, &mut origin);
    }
    let (left, top) = (origin.x, origin.y);
    let (right, bottom) = (left + client.right, top + client.bottom);
    let (mid_x, mid_y) = ((left + right) / 2, (top + bottom) / 2);
    let at = |x: i32, y: i32| {
        let packed = ((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF);
        // SAFETY: as above; WM_NCHITTEST only reads the point.
        unsafe {
            SendMessageW(
                hwnd,
                WM_NCHITTEST,
                Some(WPARAM(0)),
                Some(LPARAM(packed as isize)),
            )
            .0
        }
    };
    let screen = RECT {
        left,
        top,
        right,
        bottom,
    };
    Ok((
        vec![
            ("left", at(left - 2, mid_y)),
            ("right", at(right + 1, mid_y)),
            ("bottom", at(mid_x, bottom + 1)),
            ("bottom-right", at(right + 1, bottom + 1)),
            ("inside", at(mid_x, mid_y)),
        ],
        screen,
        outer,
    ))
}

/// A restored window resizes from its left, right and bottom edges and bottom corner
/// (Windows' invisible borders, outside the page), while the page fills the client
/// area; a maximized window has no borders and its client area is the whole window.
fn window_edges_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    const HTCLIENT: isize = 1;
    const HTLEFT: isize = 10;
    const HTRIGHT: isize = 11;
    const HTBOTTOM: isize = 15;
    const HTBOTTOMRIGHT: isize = 17;
    let waited = p.at.elapsed();
    match p.phase {
        0 if waited > Duration::from_secs(1) => {
            let s = p.s()?;
            let (hits, client, outer) = edge_hits(&s.windows[0].window)?;
            let want = [
                ("left", HTLEFT),
                ("right", HTRIGHT),
                ("bottom", HTBOTTOM),
                ("bottom-right", HTBOTTOMRIGHT),
                ("inside", HTCLIENT),
            ];
            if hits != want {
                return Err(format!("Edges do not resize: {hits:?}"));
            }
            // The caption stays the window's top edge; the borders sit outside the
            // client area on the other three sides.
            if client.top != outer.top
                || client.left <= outer.left
                || client.right >= outer.right
                || client.bottom >= outer.bottom
            {
                return Err(format!(
                    "Unexpected frame: client {client:?}, window {outer:?}"
                ));
            }
            s.windows[0].window.set_maximized(true);
            p.next();
        }
        1 => {
            let s = p.s()?;
            if s.windows[0].window.is_maximized() {
                let (hits, _, _) = edge_hits(&s.windows[0].window)?;
                let size = s.windows[0].window.inner_size();
                let monitor = s.windows[0]
                    .window
                    .current_monitor()
                    .ok_or("No monitor")?
                    .size();
                // Maximized: the page reaches the screen's edges (minus the taskbar),
                // with no resize border left over at the sides.
                if size.width != monitor.width || hits[4].1 != HTCLIENT {
                    return Err(format!(
                        "Maximized window has borders: {size:?} on {monitor:?}, {hits:?}"
                    ));
                }
                p.log
                    .push("window edges: left, right, bottom resize; maximized fills".into());
                p.done = true;
                el.set_control_flow(winit::event_loop::ControlFlow::Poll);
                el.exit();
            } else if waited > STALLED {
                return Err("The window did not maximize".into());
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_window_edges_resize() {
    let (root, _) = run("window-edges", window_edges_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Right-click a bookmarks-bar button (by its label): its menu opens at the pointer
/// with focus on its first row. Reports the menu's shown rows as JSON.
fn bookmark_menu_open(label: &str) -> String {
    format!(
        "(()=>{{const b=[...document.querySelectorAll('#bar-items .bar-item')].find(b=>b.textContent==='{label}');if(!b)return JSON.stringify({{missing:true}});const r=b.getBoundingClientRect();b.dispatchEvent(new MouseEvent('contextmenu',{{bubbles:true,cancelable:true,clientX:r.left+4,clientY:r.bottom}}));const m=document.getElementById('bm-menu'),q=m.getBoundingClientRect();return JSON.stringify({{open:!m.hidden,focus:document.activeElement.id,atPointer:Math.abs(q.left-(r.left+4))<=1&&Math.abs(q.top-r.bottom)<=1,items:[...m.querySelectorAll('button')].filter(x=>!x.hidden).map(x=>x.textContent)}})}})()"
    )
}
/// Click a row of the open bookmark menu.
fn bookmark_menu_click(id: &str) -> String {
    format!(
        "(()=>{{document.getElementById('{id}').click();return JSON.stringify({{menu:!document.getElementById('bm-menu').hidden,editor:!document.getElementById('bm-editor').hidden,title:document.getElementById('bm-editor-title').textContent,name:document.getElementById('bm-name').value,url:document.getElementById('bm-url').value}})}})()"
    )
}
const BOOKMARK_OPEN_ALL: &str = "JSON.stringify({label:document.getElementById('bm-open-all').textContent,off:document.getElementById('bm-open-all').disabled})";
fn bookmark_editor_submit(name: &str) -> String {
    format!(
        "(()=>{{document.getElementById('bm-name').value='{name}';document.getElementById('bm-editor-form').requestSubmit();return JSON.stringify({{closed:document.getElementById('bm-editor').hidden}})}})()"
    )
}

/// The bookmarks bar's right-click menus. A bookmark's menu opens it in a new tab,
/// window or private window, edits and deletes it; a folder's menu opens all its
/// bookmarks in tabs and adds a folder inside it.
fn bookmark_menu_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let waited = p.at.elapsed();
    let url = p.url.clone();
    let link_rows = serde_json::json!([
        "Open in new tab",
        "Open in new window",
        "Open in new private window",
        "Edit bookmark…",
        "Delete bookmark",
        "Copy link",
        "Add bookmark…",
        "Add folder…",
        "Manage bookmarks"
    ]);
    let bar_labels = |p: &mut Probe| -> Result<Vec<String>, String> {
        Ok(p.s()?
            .library_data
            .bar
            .iter()
            .map(|item| match item {
                rust_browser::library::BarItem::Link { title, .. } => title.clone(),
                rust_browser::library::BarItem::Folder { name, .. } => format!("[{name}]"),
            })
            .collect())
    };
    match p.phase {
        0 if waited > Duration::from_secs(1) => {
            let file = format!(
                "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p>\n<DT><H3 PERSONAL_TOOLBAR_FOLDER=\"true\">Bookmarks bar</H3>\n<DL><p><DT><A HREF=\"{url}?bar-link\">Bar link</A>\n<DT><H3>Work</H3><DL><p><DT><A HREF=\"{url}?work-1\">Work one</A><DT><A HREF=\"{url}?work-2\">Work two</A></DL><p></DL><p>\n</DL><p>\n"
            );
            p.app
                .proxy
                .send_event(Event::BookmarkFile(Ok(Some(file.into_bytes()))))
                .map_err(|_| "proxy")?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            if s.notice.starts_with("Bookmarks imported") && !s.library_data.bar.is_empty() {
                p.next();
            } else if waited > STALLED {
                return Err(format!("The bar did not appear: {:?}", s.notice));
            }
        }
        2 if waited > Duration::from_millis(500) => {
            eval_toolbar(p, &bookmark_menu_open("Bar link"))?;
            p.next();
        }
        3 => {
            if let Some(r) = polish_report(p)? {
                if r["open"] != true
                    || r["focus"] != "bm-open-tab"
                    || r["atPointer"] != true
                    || r["items"] != link_rows
                {
                    return Err(format!("The bookmark menu opened wrongly: {r}"));
                }
                eval_toolbar(p, &bookmark_menu_click("bm-open-private"))?;
                p.next();
            }
        }
        4 if waited > Duration::from_millis(500) => {
            let links = super::OPENED_LINKS.with(|o| o.borrow().clone());
            let opened = super::OPENED_PROFILES.with(|o| o.borrow().clone());
            if links != [format!("{url}?bar-link")] || !opened.last().is_some_and(|o| o.1) {
                return Err(format!(
                    "Open in new private window went wrong: {links:?} {opened:?}"
                ));
            }
            eval_toolbar(p, &bookmark_menu_open("Work"))?;
            p.next();
        }
        5 => {
            if let Some(r) = polish_report(p)? {
                let rows = r["items"].as_array().cloned().unwrap_or_default();
                if r["open"] != true
                    || r["focus"] != "bm-edit"
                    || rows.first() != Some(&serde_json::json!("Open all in tabs"))
                    || !rows.contains(&serde_json::json!("Rename folder…"))
                    || !rows.contains(&serde_json::json!("Delete folder…"))
                    || rows.contains(&serde_json::json!("Copy link"))
                {
                    return Err(format!("The folder menu opened wrongly: {r}"));
                }
                eval_toolbar(p, BOOKMARK_OPEN_ALL)?;
                p.next();
            }
        }
        // Open all counts the folder's bookmarks once the browser has read them.
        6 => {
            if let Some(r) = polish_report(p)? {
                if r["label"] == "Open all in tabs (2)" && r["off"] == false {
                    eval_toolbar(p, &bookmark_menu_click("bm-open-all"))?;
                    p.next();
                } else if waited > STALLED {
                    return Err(format!("Open all never counted the folder: {r}"));
                } else {
                    eval_toolbar(p, BOOKMARK_OPEN_ALL)?;
                }
            }
        }
        7 if waited > Duration::from_millis(1200) => {
            let s = p.s()?;
            let urls: Vec<&str> = s.tabs.items.iter().map(|t| t.url.as_str()).collect();
            let active = s.tabs.active().map(|t| t.url.as_str()).unwrap_or_default();
            if urls.len() != 3
                || !urls[1].ends_with("?work-1")
                || !urls[2].ends_with("?work-2")
                || !active.ends_with("?work-1")
            {
                return Err(format!("Open all went wrong: {urls:?}, selected {active}"));
            }
            eval_toolbar(p, &bookmark_menu_open("Bar link"))?;
            p.next();
        }
        8 => {
            if polish_report(p)?.is_some() {
                eval_toolbar(p, &bookmark_menu_click("bm-edit"))?;
                p.next();
            }
        }
        9 => {
            if let Some(r) = polish_report(p)? {
                if r["menu"] != false
                    || r["editor"] != true
                    || r["title"] != "Edit bookmark"
                    || r["name"] != "Bar link"
                    || r["url"] != format!("{url}?bar-link")
                {
                    return Err(format!("The bookmark editor opened wrongly: {r}"));
                }
                eval_toolbar(p, &bookmark_editor_submit("Renamed"))?;
                p.next();
            }
        }
        10 => {
            let labels = bar_labels(p)?;
            if labels.first().map(String::as_str) == Some("Renamed") {
                eval_toolbar(p, &bookmark_menu_open("Renamed"))?;
                p.next();
            } else if waited > STALLED {
                return Err(format!("Edit bookmark did not rename it: {labels:?}"));
            }
        }
        11 => {
            if polish_report(p)?.is_some() {
                eval_toolbar(p, &bookmark_menu_click("bm-add-folder"))?;
                p.next();
            }
        }
        12 => {
            if let Some(r) = polish_report(p)? {
                if r["editor"] != true || r["title"] != "Add folder" || r["name"] != "" {
                    return Err(format!("Add folder opened wrongly: {r}"));
                }
                eval_toolbar(p, &bookmark_editor_submit("Reading"))?;
                p.next();
            }
        }
        // The bookmark is in the bar folder, so the new folder goes there too and
        // shows on the bar after Work.
        13 => {
            let labels = bar_labels(p)?;
            if labels == ["Renamed", "[Work]", "[Reading]"] {
                eval_toolbar(p, &bookmark_menu_open("Renamed"))?;
                p.next();
            } else if waited > STALLED {
                return Err(format!("Add folder went wrong: {labels:?}"));
            }
        }
        14 => {
            if polish_report(p)?.is_some() {
                eval_toolbar(p, &bookmark_menu_click("bm-open-window"))?;
                p.next();
            }
        }
        15 => {
            let s = p.s()?;
            if s.windows.len() == 2 {
                let tab = s
                    .tabs
                    .items
                    .iter()
                    .map(|t| t.url.clone())
                    .collect::<Vec<_>>();
                if tab.len() != 1 || !tab[0].ends_with("?bar-link") {
                    return Err(format!("The new window opened the wrong page: {tab:?}"));
                }
                p.log
                    .push("bookmark menus: private, open all, edit, add folder, new window".into());
                p.done = true;
                el.set_control_flow(winit::event_loop::ControlFlow::Poll);
                el.exit();
            } else if waited > STALLED {
                return Err(format!(
                    "Open in new window did not open one: {}",
                    s.windows.len()
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_bookmark_menus() {
    let (root, _) = run("bookmark-menus", bookmark_menu_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The open folder dropdown: its rows, whether it sits under its button, and
/// whether its first row is the way back.
const FOLDER_REPORT: &str = "(()=>{const p=document.getElementById('folder-panel'),rows=[...p.querySelectorAll('button')],a=[...document.querySelectorAll('#bar-items .bar-item')].find(b=>b.getAttribute('aria-expanded')==='true'),r=p.getBoundingClientRect(),q=a?a.getBoundingClientRect():{bottom:-99,left:-99};return JSON.stringify({rows:rows.map(b=>b.textContent),icons:rows.map(b=>b.querySelector('img')?'img':b.querySelector('.bm-letter')?'letter:'+b.querySelector('.bm-letter').dataset.letter:'svg'),back:!!rows[0]&&rows[0].classList.contains('folder-back'),under:!p.hidden&&r.top>=q.bottom&&r.top-q.bottom<12&&Math.abs(r.left-q.left)<=1,expanded:a?a.getAttribute('aria-expanded'):''})})()";

/// The bookmarks bar's buttons as `{labels, hidden}` JSON (only the shown buttons).
const BAR_REPORT: &str = r#"JSON.stringify({hidden:document.getElementById('bookmarks-bar').hidden,labels:[...document.querySelectorAll('#bar-items .bar-item')].filter(b=>!b.hidden).map(b=>b.textContent),barLinkImg:!!document.querySelector('#bar-items .bar-item img[src^="data:image/png;base64,"]'),noGlobe:!document.querySelector('#bar-items .icon-favicon'),setting:document.getElementById('bookmarks-bar-setting').checked})"#;

/// The toolbar's own measure of its height (as it reports it to the browser), and
/// whether the bookmarks bar is hidden and the notice empty, as JSON.
const SETTLED_REPORT: &str = "JSON.stringify({height:Math.min(320,Math.ceil(document.getElementById('chrome').getBoundingClientRect().height)),bar:document.getElementById('bookmarks-bar').hidden,notice:document.getElementById('notice').textContent})";

/// Imported bookmarks appear on a bar under the address line: the exporting
/// browser's bar folder opened, then the other folders. A link opens in the tab,
/// a folder opens the library column showing it, and the setting hides the bar;
/// the page moves down and back up and nothing overlaps.
fn bar_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    let waited = p.at.elapsed();
    let first = p.marks.first().copied().unwrap_or_default();
    let click = |p: &mut Probe, label: &str| -> Result<(), String> {
        let script = format!(
            "[...document.querySelectorAll('#bar-items .bar-item')].find(b=>b.textContent==={})?.click()",
            serde_json::to_string(label).unwrap()
        );
        p.s()?.windows[0]
            .toolbar
            .evaluate_script(&script)
            .map_err(|_| "Bar click failed".to_string())
    };
    match p.phase {
        // The height before the import is the baseline that the bar must add to and
        // that hiding the bar must return to. Take it only once the toolbar has
        // settled: two measurements of its own height in a row that agree with the
        // height the browser holds, with no bar and no notice. A slow runner can
        // still be mid-layout at a fixed delay.
        0 if waited > Duration::from_millis(500) => {
            let Some(r) = polish_report(p)? else {
                eval_toolbar(p, SETTLED_REPORT)?;
                p.at = Instant::now();
                return Ok(());
            };
            let held = p.s()?.chrome_height as usize;
            let agrees =
                r["height"].as_u64() == Some(held as u64) && r["bar"] == true && r["notice"] == "";
            if !agrees || p.marks.last() != Some(&held) {
                // Not settled yet: remember this height and measure again.
                p.marks = if agrees { vec![held] } else { Vec::new() };
                // A measurement that agrees always gets its confirming second one;
                // only a toolbar that still disagrees runs out of time.
                if !agrees && p.started.elapsed() > STALLED {
                    return Err(format!("The toolbar did not settle: {r} {held}"));
                }
                eval_toolbar(p, SETTLED_REPORT)?;
                p.at = Instant::now();
                return Ok(());
            }
            let file = format!(
                "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p>\n<DT><H3 PERSONAL_TOOLBAR_FOLDER=\"true\">Barre de favoris</H3>\n<DL><p><DT><A HREF=\"{url}?bar-link\" ICON=\"data:image/png;base64,iVBORw0KGgo=\">Bar link</A>\n<DT><H3>Work</H3><DL><p><DT><H3>Deep</H3><DL><p><DT><A HREF=\"{url}?deep\" ICON=\"data:image/png;base64,iVBORw0KGgo=\">Deep link</A></DL><p><DT><A HREF=\"{url}?work\">Work link</A></DL><p></DL><p>\n<DT><H3>Other</H3><DL><p><DT><A HREF=\"{url}?other\">Other link</A></DL><p>\n</DL><p>\n"
            );
            p.app
                .proxy
                .send_event(Event::BookmarkFile(Ok(Some(file.into_bytes()))))
                .map_err(|_| "proxy")?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            if s.notice.starts_with("Bookmarks imported") && s.chrome_height as usize > first {
                eval_toolbar(p, BAR_REPORT)?;
                p.next();
            } else if waited > STALLED {
                return Err(format!(
                    "The bar did not appear: {:?} {} (before: {first})",
                    s.notice, s.chrome_height
                ));
            }
        }
        2 => {
            if let Some(r) = polish_report(p)? {
                if r["hidden"] != false
                    || r["labels"] != serde_json::json!(["Bar link", "Work", "Other"])
                    || r["barLinkImg"] != true
                    || r["noGlobe"] != true
                    || r["setting"] != true
                {
                    return Err(format!("Wrong bookmarks bar: {r}"));
                }
                check_no_overlap(p.s()?, "bar shown")?;
                click(p, "Bar link")?;
                p.next();
            }
        }
        3 => {
            let s = p.s()?;
            if s.tabs.items[0].url.ends_with("?bar-link") && s.effective_panel().is_none() {
                click(p, "Work")?;
                p.next();
            } else if waited > STALLED {
                return Err(format!(
                    "The bar link did not open: {}",
                    s.tabs.items[0].url
                ));
            }
        }
        4 => {
            let s = p.s()?;
            let open = s.windows[0].menu_open && s.windows[0].library_panel.is_none();
            if open
                && s.library_data
                    .menu
                    .as_ref()
                    .is_some_and(|m| m.name == "Work")
            {
                eval_toolbar(p, FOLDER_REPORT)?;
                p.next();
            } else if waited > STALLED {
                return Err("The bar folder did not open as a dropdown".into());
            }
        }
        5 => {
            if let Some(r) = polish_report(p)? {
                if r["rows"] != serde_json::json!(["Deep", "Work link"])
                    || r["icons"] != serde_json::json!(["svg", "letter:W"])
                    || r["under"] != true
                    || r["expanded"] != "true"
                {
                    return Err(format!("Wrong folder dropdown: {r}"));
                }
                check_live_under_dropdown(p.s()?)?;
                eval_toolbar(p, "document.querySelector('#folder-panel button').click()")?;
                p.next();
            }
        }
        6 => {
            let s = p.s()?;
            if s.library_data
                .menu
                .as_ref()
                .is_some_and(|m| m.name == "Deep")
            {
                eval_toolbar(p, FOLDER_REPORT)?;
                p.next();
            } else if waited > STALLED {
                return Err("The subfolder did not open in the dropdown".into());
            }
        }
        7 => {
            if let Some(r) = polish_report(p)? {
                // A way back (named after the open folder), then its bookmark.
                if r["rows"] != serde_json::json!(["Deep", "Deep link"])
                    || r["icons"] != serde_json::json!(["svg", "img"])
                    || r["back"] != true
                {
                    return Err(format!("Wrong subfolder dropdown: {r}"));
                }
                eval_toolbar(
                    p,
                    "[...document.querySelectorAll('#folder-panel button')].at(-1).click()",
                )?;
                p.next();
            }
        }
        8 => {
            let s = p.s()?;
            if s.tabs.items[0].url.ends_with("?deep")
                && !s.windows[0].menu_open
                && view_visible(&s.tabs.items[0].content.engine.web().view)
            {
                p.command(el, 0, Command::SetBookmarksBar(false))?;
                p.next();
            } else if waited > STALLED {
                return Err(format!(
                    "The dropdown bookmark did not open: {}",
                    s.tabs.items[0].url
                ));
            }
        }
        9 => {
            let s = p.s()?;
            if s.chrome_height as usize == first {
                check_no_overlap(s, "bar hidden")?;
                eval_toolbar(p, BAR_REPORT)?;
                p.next();
            } else if waited > STALLED {
                return Err(format!(
                    "The toolbar did not shrink: {} (before: {first})",
                    s.chrome_height
                ));
            }
        }
        10 => {
            if let Some(r) = polish_report(p)? {
                if r["hidden"] != true || r["setting"] != false || p.s()?.settings.bookmarks_bar {
                    return Err(format!("The setting did not hide the bar: {r}"));
                }
                p.log.push(
                    "bar: imported bookmarks on a bar; links, folder dropdowns and the setting work".into(),
                );
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_imported_bookmarks_show_on_the_bookmarks_bar() {
    let (root, _) = run("bookmarks-bar", bar_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The star and site-information dropdowns as JSON.
const STAR_REPORT: &str = "(()=>{const b=id=>document.getElementById(id),p=b('star-panel'),s=b('site-panel'),r=p.getBoundingClientRect(),a=b('bookmark-star').getBoundingClientRect(),t=s.getBoundingClientRect(),c=b('security').getBoundingClientRect();return JSON.stringify({star:!p.hidden,starUnder:r.top>=a.bottom&&r.top-a.bottom<12&&r.right<=innerWidth,marked:b('bookmark-star').dataset.bookmarked,title:b('star-title').textContent,name:b('star-name').value,enabled:!b('star-name').disabled,focus:document.activeElement&&document.activeElement.id,site:!s.hidden,siteUnder:t.top>=c.bottom&&t.top-c.bottom<12&&Math.abs(t.left-c.left)<=1,siteTitle:b('site-title').textContent,siteOrigin:b('site-origin').textContent})})()";

/// Ctrl+D bookmarks the page and opens the star's dropdown to rename it, move it or
/// remove it; the site badge opens connection information under itself. Both show
/// over the live page and close with Escape.
fn star_site_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    let waited = p.at.elapsed();
    let page_bookmarks = |s: &Session| -> Vec<(i64, String)> {
        s.library_data
            .page_bookmark
            .iter()
            .map(|b| (b.id, b.title.clone()))
            .collect()
    };
    match p.phase {
        0 if waited > Duration::from_secs(1) => {
            if p.s()?.tabs.items[0].content.state.loading {
                if p.started.elapsed() > STALLED {
                    return Err("The new tab's blank document did not finish loading".into());
                }
                return Ok(());
            }
            p.command(el, 0, Command::Navigate(format!("{url}?star")))?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            let tab = &s.tabs.items[0];
            if tab.url.ends_with("?star") && !tab.content.state.loading {
                // Ctrl+D reaches the browser as this command.
                p.command(el, 0, Command::BookmarkCurrent)?;
                p.next();
            } else if waited > STALLED {
                return Err(format!(
                    "The page did not load: {} ({})",
                    tab.url, tab.content.state.message
                ));
            }
        }
        2 => {
            let s = p.s()?;
            if s.windows[0].menu_open
                && page_bookmarks(s).len() == 1
                && waited > Duration::from_millis(500)
            {
                if s.windows[0].library_panel.is_some() {
                    return Err("The star opened the library column".into());
                }
                eval_toolbar(p, STAR_REPORT)?;
                p.next();
            } else if waited > STALLED {
                return Err("The star's dropdown did not open with the new bookmark".into());
            }
        }
        3 => {
            if let Some(r) = polish_report(p)? {
                if r["star"] != true
                    || r["starUnder"] != true
                    || r["marked"] != "true"
                    || r["title"] != "Bookmarked"
                    || r["enabled"] != true
                    || r["focus"] != "star-name"
                    || r["name"].as_str().is_none_or(str::is_empty)
                {
                    return Err(format!("Wrong star dropdown: {r}"));
                }
                check_live_under_dropdown(p.s()?)?;
                eval_toolbar(
                    p,
                    "document.getElementById('star-name').value='Renamed star';document.getElementById('star-done').click()",
                )?;
                p.next();
            }
        }
        4 => {
            let s = p.s()?;
            if page_bookmarks(s)
                .first()
                .is_some_and(|(_, t)| t == "Renamed star")
                && !s.windows[0].menu_open
            {
                // Again: the page is already bookmarked; Remove deletes it.
                p.command(el, 0, Command::BookmarkCurrent)?;
                p.next();
            } else if waited > STALLED {
                return Err(format!(
                    "Done did not rename the bookmark: {:?}",
                    page_bookmarks(s)
                ));
            }
        }
        5 if waited > Duration::from_millis(800) => {
            // The toolbar reports the open dropdown back; on a busy machine that can
            // take longer than the first look. Still exactly one bookmark: no copy.
            let s = p.s()?;
            if !s.windows[0].menu_open || page_bookmarks(s).len() != 1 {
                if waited > STALLED {
                    return Err(format!(
                        "The star's dropdown did not open again: open {}, bookmarks {:?}",
                        s.windows[0].menu_open,
                        page_bookmarks(s)
                    ));
                }
                return Ok(());
            }
            eval_toolbar(p, "document.getElementById('star-remove').click()")?;
            p.next();
        }
        6 => {
            let s = p.s()?;
            if page_bookmarks(s).is_empty() && !s.windows[0].menu_open {
                eval_toolbar(p, "document.getElementById('security').click()")?;
                p.next();
            } else if waited > STALLED {
                return Err("Remove did not delete the bookmark".into());
            }
        }
        7 if waited > Duration::from_millis(800) => {
            if !p.s()?.windows[0].menu_open {
                return Err("The site dropdown did not open".into());
            }
            eval_toolbar(p, STAR_REPORT)?;
            p.next();
        }
        8 => {
            if let Some(r) = polish_report(p)? {
                if r["site"] != true
                    || r["siteUnder"] != true
                    || r["star"] != false
                    || r["marked"] != "false"
                    || r["siteTitle"] != "Not encrypted"
                    || !r["siteOrigin"].as_str().is_some_and(|o| url.starts_with(o))
                {
                    return Err(format!("Wrong site dropdown: {r}"));
                }
                eval_toolbar(
                    p,
                    "document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true}))",
                )?;
                p.next();
            }
        }
        9 => {
            let s = p.s()?;
            if !s.windows[0].menu_open
                && s.effective_panel().is_none()
                && view_visible(&s.tabs.items[0].content.engine.web().view)
            {
                p.log
                    .push("dropdowns: star (save, rename, remove) and site information".into());
                p.done = true;
                el.exit();
            } else if waited > STALLED {
                return Err("Escape did not close the site dropdown".into());
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_star_and_site_information_open_as_dropdowns() {
    let (root, _) = run("star-site", star_site_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The profile button, its dropdown and Settings > Profiles as JSON.
const PROFILE_REPORT: &str = "(()=>{const b=id=>document.getElementById(id),btn=b('profile-button'),r=btn.getBoundingClientRect(),m=b('more').getBoundingClientRect(),a=btn.querySelector('.profile-avatar'),panel=b('profile-panel');return JSON.stringify({shown:!btn.hidden&&r.width>0,beforeMenu:r.right<=m.left+1,initial:a?a.textContent:'',color:a?getComputedStyle(a).backgroundColor:'',label:btn.getAttribute('aria-label'),open:!panel.hidden,expanded:btn.getAttribute('aria-expanded'),title:b('profile-title').textContent,others:[...b('profile-others').querySelectorAll('button')].map(x=>x.textContent),rows:[...b('profile-list').querySelectorAll('.row .title')].map(x=>x.textContent)})})()";

/// Profiles from a normal window: the avatar button shows this profile's initial
/// and colour left of the menu; its dropdown lists the other profiles and opens
/// one in its own process; adding, renaming and deleting change the shared list;
/// this window's profile and Default cannot be deleted, and the window title names
/// the profile once there is more than one.
fn profile_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use rust_browser::profiles::{self, COLORS};
    let waited = p.at.elapsed();
    let root = p.root.clone();
    match p.phase {
        // The window learns about the second profile from the shared list after
        // it opens: wait for the title and the button to show it, not a fixed time.
        0 => {
            let s = p.s()?;
            let title = s.last_title.borrow().clone();
            if title.ends_with("Rust Browser - Default") {
                eval_toolbar(p, PROFILE_REPORT)?;
                p.next();
            } else if waited > STALLED {
                return Err(format!("The title does not name the profile: {title}"));
            }
        }
        1 => {
            if let Some(r) = polish_report(p)? {
                if r["shown"] != true
                    || r["beforeMenu"] != true
                    || r["initial"] != "D"
                    || r["color"] != "rgb(14, 111, 124)"
                    || r["label"] != "Profile: Default"
                {
                    if waited > STALLED {
                        return Err(format!("Wrong profile button: {r}"));
                    }
                    eval_toolbar(p, PROFILE_REPORT)?;
                    return Ok(());
                }
                eval_toolbar(p, "document.getElementById('profile-button').click()")?;
                p.next();
            }
        }
        2 => {
            if p.s()?.windows[0].menu_open {
                eval_toolbar(p, PROFILE_REPORT)?;
                p.next();
            } else if waited > STALLED {
                return Err("The profile dropdown did not open".into());
            }
        }
        3 => {
            if let Some(r) = polish_report(p)? {
                if r["open"] != true
                    || r["expanded"] != "true"
                    || r["title"] != "Default"
                    || r["others"] != serde_json::json!(["WWork"])
                {
                    return Err(format!("Wrong profile dropdown: {r}"));
                }
                eval_toolbar(
                    p,
                    "document.querySelector('#profile-others button').click()",
                )?;
                p.next();
            }
        }
        4 => {
            let opened = super::OPENED_PROFILES.with(|o| o.borrow().clone());
            if opened.is_empty() || p.s()?.windows[0].menu_open {
                if waited > STALLED {
                    return Err(format!("Choosing Work did not open it: {opened:?}"));
                }
                return Ok(());
            }
            if opened != [("p2".to_string(), false)] {
                return Err(format!("Choosing Work opened something else: {opened:?}"));
            }
            p.command(
                el,
                0,
                Command::AddProfile {
                    name: Some("  Home ".into()),
                    color: Some(COLORS[2].into()),
                },
            )?;
            p.command(
                el,
                0,
                Command::EditProfile {
                    id: "p2".into(),
                    name: "Office".into(),
                    color: COLORS[5].into(),
                },
            )?;
            // A duplicate name, this window's profile and Default are refused.
            p.command(
                el,
                0,
                Command::AddProfile {
                    name: Some("office".into()),
                    color: None,
                },
            )?;
            let duplicate = p.s()?.notice.clone();
            p.command(el, 0, Command::DeleteProfile("default".into()))?;
            let own = p.s()?.notice.clone();
            if !duplicate.contains("already has that name")
                || !own.contains("Switch to another profile")
            {
                return Err(format!("Refusals were not reported: {duplicate} | {own}"));
            }
            let registry = profiles::load(&root).map_err(|e| e.to_string())?;
            let names: Vec<_> = registry.profiles.iter().map(|p| p.name.as_str()).collect();
            let opened = super::OPENED_PROFILES.with(|o| o.borrow().clone());
            if names != ["Default", "Office", "Home"]
                || registry.get("p3").map(|p| p.color.as_str()) != Some(COLORS[2])
                || opened.last() != Some(&("p3".to_string(), false))
            {
                return Err(format!("Add or edit went wrong: {names:?} {opened:?}"));
            }
            std::fs::create_dir_all(root.join("profiles").join("p2").join("content"))
                .map_err(|e| e.to_string())?;
            p.command(el, 0, Command::DeleteProfile("p2".into()))?;
            p.command(el, 0, Command::ShowPanel(Panel::Settings))?;
            p.next();
        }
        5 => {
            let registry = profiles::load(&root).map_err(|e| e.to_string())?;
            let gone = registry.get("p2").is_none() && !root.join("profiles").join("p2").exists();
            if gone && p.s()?.effective_panel() == Some(Panel::Settings) {
                eval_toolbar(p, PROFILE_REPORT)?;
                p.next();
            } else if waited > STALLED {
                return Err("Deleting Office kept its profile or folder".into());
            }
        }
        6 => {
            if let Some(r) = polish_report(p)? {
                if r["rows"] != serde_json::json!(["Default", "Home"]) {
                    return Err(format!("Settings > Profiles is out of date: {r}"));
                }
                p.log.push(
                    "profiles: button, dropdown, open, add, edit, delete and refusals".into(),
                );
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window"]
fn native_profiles_switch_add_edit_and_delete() {
    let (root, _) = run("profiles", profile_steps, |root, _| {
        rust_browser::profiles::update(root, |r| {
            r.create("Work", rust_browser::profiles::COLORS[1])
        })
        .unwrap();
    });
    let _ = std::fs::remove_dir_all(root);
}

/// What the screen showed at the sample points, `ms` after the capture began.
type Frame = (u128, Vec<u32>);

/// A running screen capture: its stop flag and the thread that returns its frames.
type Capture = (
    Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<Vec<Frame>>,
);
static CAPTURE: Mutex<Option<Capture>> = Mutex::new(None);

/// Screen points (physical pixels) inside the page area of window 0: near the
/// middle and near the bottom corners, where the solid fixture pages have no text.
fn page_points(s: &Session) -> Result<Vec<(i32, i32)>, String> {
    use windows::Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::ClientToScreen,
    };
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let window = &s.windows[0].window;
    let hwnd = match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => HWND(handle.hwnd.get() as *mut _),
        _ => return Err("No window handle".into()),
    };
    let mut origin = POINT::default();
    // SAFETY: a read-only query on this fixture's own window.
    unsafe { ClientToScreen(hwnd, &mut origin) }
        .ok()
        .map_err(|e| e.to_string())?;
    let scale = window.scale_factor();
    // While the new-tab page or a panel shows there is no page area: use the area
    // below the toolbar's chrome, where the page would be.
    let size = window.inner_size().to_logical::<f64>(scale);
    let (x, y, w, h) = s.current_layout().page.unwrap_or((
        0.0,
        s.chrome_height,
        size.width,
        size.height - s.chrome_height,
    ));
    let points: Vec<(i32, i32)> = [(0.5, 0.6), (0.1, 0.9), (0.9, 0.9)]
        .into_iter()
        .map(|(fx, fy)| {
            (
                origin.x + ((x + w * fx) * scale) as i32,
                origin.y + ((y + h * fy) * scale) as i32,
            )
        })
        .collect();
    // The screen is read as shown, so another window over these points would be
    // read instead of the browser's.
    for &(px, py) in &points {
        use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, WindowFromPoint};
        // SAFETY: read-only window queries.
        let root = unsafe { GetAncestor(WindowFromPoint(POINT { x: px, y: py }), GA_ROOT) };
        if root != hwnd {
            return Err(format!(
                "Another window covers the browser at ({px}, {py}); keep the test window in front"
            ));
        }
    }
    Ok(points)
}

/// Start reading `points` off the screen as fast as GDI allows.
fn start_capture(points: Vec<(i32, i32)>) {
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::spawn(move || {
        let mut frames = Vec::new();
        let began = Instant::now();
        // SAFETY: the screen DC is taken and released on this thread only.
        let dc = unsafe { GetDC(None) };
        while !flag.load(std::sync::atomic::Ordering::Relaxed) {
            let colours = points
                .iter()
                // SAFETY: a read of one screen pixel through the DC held above.
                .map(|&(x, y)| unsafe { GetPixel(dc, x, y) }.0)
                .collect();
            frames.push((began.elapsed().as_millis(), colours));
        }
        // SAFETY: releases the DC taken above.
        unsafe { ReleaseDC(None, dc) };
        frames
    });
    *CAPTURE.lock().unwrap() = Some((stop, thread));
}

fn stop_capture() -> Vec<Frame> {
    let Some((stop, thread)) = CAPTURE.lock().unwrap().take() else {
        return Vec::new();
    };
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    thread.join().unwrap_or_default()
}

/// Close colours count as one (anti-aliasing, colour management).
fn same_colour(a: u32, b: u32) -> bool {
    (0..3).all(|i| ((a >> (8 * i)) & 0xff).abs_diff((b >> (8 * i)) & 0xff) <= 12)
}

fn hex(c: u32) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        c & 0xff,
        (c >> 8) & 0xff,
        (c >> 16) & 0xff
    )
}

/// The captured frames as runs of what was shown, and the runs that showed neither
/// what the screen started with nor what it settled on (the flicker).
fn flicker(frames: &[Frame]) -> (Vec<String>, Vec<String>) {
    let (Some(first), Some(last)) = (frames.first(), frames.last()) else {
        return (Vec::new(), vec!["no frames".into()]);
    };
    let matches = |a: &[u32], b: &[u32]| a.iter().zip(b).all(|(&x, &y)| same_colour(x, y));
    let mut runs: Vec<(u128, u128, &[u32], usize)> = Vec::new();
    for (ms, colours) in frames {
        match runs.last_mut() {
            Some(run) if matches(run.2, colours) => {
                run.1 = *ms;
                run.3 += 1;
            }
            _ => runs.push((*ms, *ms, colours, 1)),
        }
    }
    let name = |c: &[u32]| c.iter().map(|&c| hex(c)).collect::<Vec<_>>().join(" ");
    let all = runs
        .iter()
        .map(|(a, b, c, n)| format!("{a}-{b} ms ({n} reads): {}", name(c)))
        .collect();
    let bad = runs
        .iter()
        // Points are read one after another, so a read may catch some points on the
        // old page and some on the new: only a point showing neither is flicker.
        .filter(|(_, _, c, _)| {
            c.iter()
                .zip(first.1.iter().zip(&last.1))
                .any(|(&c, (&a, &b))| !same_colour(c, a) && !same_colour(c, b))
        })
        .map(|(a, b, c, n)| format!("{a}-{b} ms ({n} reads): {}", name(c)))
        .collect();
    (all, bad)
}

const RED: &str = "e01010";
const BLUE: &str = "1030e0";

/// Switching between two loaded tabs, opening a new tab and leaving it, and opening
/// and closing a panel show the old view until the new one is drawn: no frame of
/// anything else (the window's white background, a blank view) in between.
fn flicker_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let solid = |p: &Probe, hex: &str| format!("{}solid.html?{hex}", p.url);
    let settled = |p: &Probe| p.at.elapsed() > Duration::from_millis(800);
    match p.phase {
        0 => {
            p.s()?.window.focus_window();
            let red = solid(p, RED);
            p.command(el, 0, Command::Navigate(red))?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            if s.tabs.items[0].url.contains(RED) && loaded(&s.windows[0]) {
                p.command(el, 0, Command::NewTab)?;
                p.next();
            }
        }
        2 => {
            if p.s()?.tabs.items.len() == 2 && settled(p) {
                let blue = solid(p, BLUE);
                p.command(el, 0, Command::Navigate(blue))?;
                p.next();
            }
        }
        3 => {
            let s = p.s()?;
            if s.tabs.items[1].url.contains(BLUE) && loaded(&s.windows[0]) && settled(p) {
                p.next();
            }
        }
        // Each step: capture from before the command until well after it.
        phase if phase % 2 == 0 => {
            if !settled(p) {
                return Ok(());
            }
            let step = (phase as usize - 4) / 2;
            start_capture(page_points(p.s()?)?);
            std::thread::sleep(Duration::from_millis(50));
            let s = p.s()?;
            let command = match step {
                0 => Command::SelectTab(s.tabs.items[0].id),
                1 | 3 => Command::SelectTab(s.tabs.items[1].id),
                2 => Command::NewTab,
                4 => Command::ShowPanel(Panel::Settings),
                _ => Command::ClosePanel,
            };
            p.command(el, 0, command)?;
            p.next();
        }
        phase => {
            if p.at.elapsed() < Duration::from_millis(1200) {
                return Ok(());
            }
            const STEPS: [&str; 6] = [
                "switch blue -> red",
                "switch red -> blue",
                "new tab over blue",
                "new tab -> blue",
                "Settings over blue",
                "close Settings",
            ];
            let step = (phase as usize - 5) / 2;
            let what = STEPS[step];
            let frames = stop_capture();
            let (runs, bad) = flicker(&frames);
            p.log.push(format!(
                "{what}:
  {}",
                runs.join(
                    "
  "
                )
            ));
            // Every step changes what the page area shows; a capture that ends on
            // its first colour saw the old page stay in front.
            if let (Some(first), Some(last)) = (frames.first(), frames.last())
                && same_colour(first.1[0], last.1[0])
            {
                return Err(format!(
                    "{what} still shows the old page:
{}",
                    p.log.join(
                        "
"
                    )
                ));
            }
            if !bad.is_empty() {
                p.marks.push(step);
                p.log.push(format!("FLICKER in {what}: {}", bad.join("; ")));
            }
            if step + 1 == STEPS.len() {
                p.done = true;
                el.exit();
                if !p.marks.is_empty() {
                    return Err(format!(
                        "Flicker seen:
{}",
                        p.log.join(
                            "
"
                        )
                    ));
                }
            } else {
                p.next();
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "Requires Windows/WebView2; opens a real window and reads the screen"]
fn native_tab_switch_and_new_tab_show_no_flicker() {
    let (root, _) = run("flicker", flicker_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Ask window 0's toolbar for `script`'s value; the answer arrives in `p.result`.
fn ask_toolbar(p: &mut Probe, script: &str) -> Result<(), String> {
    let s = p.app.session.as_mut().ok_or("No session")?;
    let answer = answer_slot(&p.result, &p.asked);
    s.windows[0]
        .toolbar
        .evaluate_script_with_callback(script, answer)
        .map_err(|_| "Toolbar script failed".to_string())
}

/// The toolbar's answer as the text its script returned, once it arrived.
fn toolbar_answer(p: &Probe) -> Option<String> {
    let raw = p.result.lock().unwrap().clone()?;
    serde_json::from_str::<String>(&raw).ok()
}

/// The Start test page's background (`html { background: #f3f1ec }`).
const START_BACKGROUND: [u8; 3] = [0xF3, 0xF1, 0xEC];

/// The selected tab when it is an own-engine tab whose page area shows the
/// Start page's picture.
fn start_page_shown(s: &Session) -> Option<&rust_browser::tabs::Tab<Page>> {
    let tab = s.tabs.active()?;
    let own = tab.content.engine.own()?;
    (!tab.content.state.loading
        && own.area().is_visible()
        && own.area().shown_pixel(4, 4) == Some(START_BACKGROUND))
    .then_some(tab)
}

/// Seam 3, first start: the switch and the Menu item, an own-engine tab on the
/// Start test page with its picture in the page area and an empty address field
/// ready for typing, a bookmark chosen there opening in a new system-engine tab, and
/// the tab-switch handover back to the own-engine tab.
fn own_engine_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let url = p.url.clone();
    let start = test_pages::address(test_pages::START);
    match p.phase {
        0 => {
            if p.s()?.settings.own_engine {
                return Err("A new profile has the own engine on".into());
            }
            p.command(el, 0, Command::NewOwnEngineTab)?;
            let s = p.s()?;
            if s.tabs
                .items
                .iter()
                .any(|t| t.content.engine.own().is_some())
                || !s.notice.contains("Settings > System")
            {
                return Err(format!(
                    "Test pages opened with the switch off: {}",
                    s.notice
                ));
            }
            p.command(el, 0, Command::SetOwnEngine(true))?;
            ask_toolbar(
                p,
                "JSON.stringify([!document.getElementById('own-engine-setting').hidden,document.getElementById('own-engine').checked,!document.getElementById('new-own-engine-tab').hidden])",
            )?;
            p.next();
        }
        1 => match toolbar_answer(p) {
            Some(answer) if answer == "[true,true,true]" => {
                // As a press on the Menu item does: the toolbar sends the command.
                ask_toolbar(p, "document.getElementById('new-own-engine-tab').click()")?;
                p.next();
            }
            Some(answer) => return Err(format!("Switch or Menu item not shown: {answer}")),
            None if p.at.elapsed() > STALLED => {
                return Err("The toolbar never answered".into());
            }
            None => {}
        },
        2 => {
            let s = p.s()?;
            let shown = start_page_shown(s).map(|tab| {
                (
                    tab.id,
                    tab.url.clone(),
                    tab.content.state.url.clone(),
                    tab.title.clone(),
                )
            });
            if let Some((id, address, shown_address, title)) = shown {
                if address != start || shown_address != start {
                    return Err(format!("Own-engine tab at {address}"));
                }
                if title != "Own engine test pages" {
                    return Err(format!("Own-engine tab titled {title:?}"));
                }
                p.marks = vec![id as usize];
                ask_toolbar(
                    p,
                    "JSON.stringify([document.getElementById('address').value,document.getElementById('address').readOnly,document.activeElement.id])",
                )?;
                p.next();
            } else if p.at.elapsed() > STALLED {
                let s = p.s()?;
                let state = s.tabs.active().map(|t| {
                    (
                        t.url.clone(),
                        t.content.state.loading,
                        t.content.state.message.clone(),
                    )
                });
                return Err(format!(
                    "No Start page picture in the page area: {state:?}, {}",
                    s.notice
                ));
            }
        }
        3 => match toolbar_answer(p) {
            Some(answer) if answer == "[\"\",false,\"address\"]" => {
                let saved = Command::OpenSaved {
                    url: format!("{url}?saved"),
                    new_tab: false,
                };
                p.command(el, 0, saved)?;
                let mark = p.marks[0];
                let s = p.s()?;
                let own = s.tabs.items.iter().find(|t| t.id as usize == mark);
                if !own.is_some_and(|t| t.content.engine.own().is_some() && t.url == start) {
                    return Err("The own-engine tab did not keep its engine and page".into());
                }
                let opened = s.tabs.active().ok_or("No selected tab")?;
                if opened.content.engine.system().is_none()
                    || opened.url != format!("{url}?saved")
                    || s.tabs.items.len() != 3
                {
                    return Err(format!(
                        "A bookmark did not open in a new system-engine tab: {}",
                        opened.url
                    ));
                }
                p.next();
            }
            Some(answer) => return Err(format!("Address field: {answer}")),
            None if p.at.elapsed() > STALLED => {
                return Err("The toolbar never answered".into());
            }
            None => {}
        },
        4 if p
            .app
            .session
            .as_ref()
            .is_some_and(|s| loaded(&s.windows[0])) =>
        {
            // Back to the own-engine tab: the website stays above it for the
            // handover, then is hidden.
            let id = p.marks[0] as TabId;
            p.command(el, 0, Command::SelectTab(id))?;
            let s = p.s()?;
            if s.windows[0].outgoing.is_none() {
                return Err("No handover from the website to the own-engine tab".into());
            }
            p.next();
        }
        5 if p
            .app
            .session
            .as_ref()
            .is_some_and(|s| s.windows[0].outgoing.is_none()) =>
        {
            let s = p.s()?;
            if start_page_shown(s).is_none() {
                return Err("The own-engine tab is not shown after the handover".into());
            }
            p.log
                .push("own engine: switch, Menu item, Start page, address and handover".into());
            p.done = true;
            el.exit();
        }
        4 | 5 if p.at.elapsed() > STALLED => {
            let phase = p.phase;
            let s = p.s()?;
            let tabs: Vec<_> = s.windows[0]
                .tabs
                .items
                .iter()
                .map(|t| {
                    (
                        t.url.clone(),
                        if t.content.engine.own().is_some() {
                            "own"
                        } else {
                            "system"
                        },
                        t.content.state.loading,
                        t.content.state.message.clone(),
                    )
                })
                .collect();
            return Err(format!(
                "Phase {} did not finish: tabs {tabs:?}, handover {}",
                phase,
                s.windows[0].outgoing.is_some()
            ));
        }
        _ => {}
    }
    Ok(())
}

/// Seam 3, after a restart: with the switch on (`kept`) the own-engine tab is
/// restored on its page and the switch is then turned off; with it off
/// (`dropped`) the tab is left out and the Menu item is hidden.
fn own_engine_restart_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let kept = std::env::var("RUST_BROWSER_OWN_ENGINE_STAGE").as_deref() == Ok("kept");
    match (p.phase, kept) {
        (0, true) => {
            let s = p.s()?;
            let own = s
                .tabs
                .items
                .iter()
                .filter(|t| t.content.engine.own().is_some())
                .count();
            if own != 1 || s.tabs.items.len() != 3 {
                return Err(format!(
                    "Restored {} tabs, {own} of the own engine",
                    s.tabs.items.len()
                ));
            }
            let id = s
                .tabs
                .items
                .iter()
                .find(|t| t.content.engine.own().is_some())
                .map(|t| t.id)
                .ok_or("No own-engine tab")?;
            p.command(el, 0, Command::SelectTab(id))?;
            p.next();
        }
        (1, true) => {
            if start_page_shown(p.s()?).is_some() {
                p.command(el, 0, Command::SetOwnEngine(false))?;
                // It stays open until the next start.
                if p.s()?
                    .tabs
                    .items
                    .iter()
                    .all(|t| t.content.engine.own().is_none())
                {
                    return Err("Turning the switch off closed the tab".into());
                }
                p.log.push("own engine: restored with the switch on".into());
                p.done = true;
                el.exit();
            } else if p.at.elapsed() > STALLED {
                return Err("The restored own-engine tab never showed its page".into());
            }
        }
        (0, false) => {
            let s = p.s()?;
            if s.tabs.items.len() != 2
                || s.tabs
                    .items
                    .iter()
                    .any(|t| t.content.engine.own().is_some() || test_pages::name(&t.url).is_some())
            {
                return Err("The own-engine tab was not dropped with the switch off".into());
            }
            ask_toolbar(
                p,
                "JSON.stringify([document.getElementById('own-engine').checked,document.getElementById('new-own-engine-tab').hidden])",
            )?;
            p.next();
        }
        (1, false) => match toolbar_answer(p) {
            Some(answer) if answer == "[false,true]" => {
                p.log.push("own engine: dropped with the switch off".into());
                p.done = true;
                el.exit();
            }
            Some(answer) => return Err(format!("Switch or Menu item: {answer}")),
            None if p.at.elapsed() > STALLED => {
                return Err("The toolbar never answered".into());
            }
            None => {}
        },
        _ => {}
    }
    Ok(())
}

/// Restart the browser on `root` in a new test process (an event loop runs once
/// per process), as the ignored test `child` at `stage`.
fn restart_own_engine(root: &Path, child: &str, stage: &str) {
    start_child(&std::env::current_exe().unwrap(), root, child, stage);
}

/// The same with `program`, a copy of this test program.
fn start_child(program: &Path, root: &Path, child: &str, stage: &str) {
    let status = std::process::Command::new(program)
        .args([
            "--exact",
            &format!("app::windows_validation::{child}"),
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env("RUST_BROWSER_OWN_ENGINE_ROOT", root)
        .env("RUST_BROWSER_OWN_ENGINE_STAGE", stage)
        .status()
        .unwrap();
    assert!(status.success(), "the restart ({stage}) failed");
}

/// Seam 3 of the own engine. Needs the page program built
/// (`cargo build -p rust-browser-page`); CI machines run it with
/// `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program; starts two more test processes"]
fn native_own_engine_test_pages_open_restore_and_drop() {
    let (root, _) = run("own-engine", own_engine_steps, |_, _| {});
    let start = Some(test_pages::START.to_string());
    let saved = storage::load(&root.join("session.json")).unwrap();
    assert!(saved.settings.own_engine);
    assert_eq!(saved.test_pages, [None, start.clone(), None]);
    assert_eq!(saved.tabs[1], navigation::HOME);
    restart_own_engine(&root, "own_engine_restart_child", "kept");
    let saved = storage::load(&root.join("session.json")).unwrap();
    assert!(!saved.settings.own_engine);
    assert_eq!(saved.test_pages, [None, start, None]);
    restart_own_engine(&root, "own_engine_restart_child", "dropped");
    let saved = storage::load(&root.join("session.json")).unwrap();
    assert!(saved.test_pages.is_empty());
    assert_eq!(saved.tabs.len(), 2);
    let _ = std::fs::remove_dir_all(root);
}

/// Whether the local diagnostics record holds `code`.
fn recorded(s: &Session, code: rust_browser::diagnostics::Code) -> bool {
    s.diagnostics
        .snapshot()
        .entries
        .iter()
        .any(|entry| entry.code == code)
}

/// The selected own-engine tab showing the stopped page for `cause`: the
/// toolbar page in place of the page area, which holds no picture.
fn stopped_page_shown(
    s: &Session,
    cause: crate::own_tab::Cause,
) -> Option<&rust_browser::tabs::Tab<Page>> {
    let tab = s.tabs.active()?;
    let own = tab.content.engine.own()?;
    (own.stopped() == Some(cause)
        && s.effective_panel() == Some(Panel::Instead)
        && !own.area().is_visible()
        && own.area().shown_pixel(4, 4).is_none()
        && tab.content.state.failed
        && !tab.content.state.loading
        && tab.content.state.message == cause.sentence())
    .then_some(tab)
}

/// What the toolbar page shows of a stopped or refusal page: its texts, every button a
/// person can reach on it, what has the keyboard, and whether all of it is
/// inside the window.
const INSTEAD_PAGE: &str = "(()=>{const text=id=>{const e=document.getElementById(id);return e&&e.offsetParent?e.textContent:null},m=document.getElementById('manager'),buttons=[...m.querySelectorAll('button,a,input,select')].filter(b=>b.offsetParent),inside=e=>{const r=e.getBoundingClientRect();return r.width>0&&r.left>=0&&r.top>=0&&r.right<=innerWidth&&r.bottom<=innerHeight};return JSON.stringify({title:text('instead-title'),reason:text('instead-reason'),hint:text('instead-hint'),address:text('instead-address'),buttons:buttons.map(b=>b.textContent),focus:document.activeElement?.id,fits:m.scrollWidth<=m.clientWidth&&buttons.every(inside)})})()";

/// Whether the toolbar page shows this stopped or refusal page for `address` with
/// the keyboard on `focus`; asks again until it does.
fn instead_page_reads(
    p: &mut Probe,
    page: &InsteadPage,
    address: &str,
    focus: &str,
) -> Result<bool, String> {
    let label = |way: &WayOn| match way {
        WayOn::TryAgain => "Try again",
        WayOn::OpenInSystemEngine => "Open in system engine",
        WayOn::SearchInSystemEngine => "Search in system engine",
        WayOn::GoTo => "Go to",
    };
    let expected = serde_json::json!({
        "title": page.title,
        "reason": page.reason,
        "hint": Some(page.hint).filter(|hint| !hint.is_empty()),
        "address": address,
        "buttons": page.ways.iter().map(label).collect::<Vec<_>>(),
        "focus": focus,
        "fits": true,
    });
    let Some(answer) = toolbar_answer(p) else {
        return Ok(false);
    };
    if serde_json::from_str::<serde_json::Value>(&answer).ok() == Some(expected) {
        return Ok(true);
    }
    if p.at.elapsed() > STALLED {
        return Err(format!("{:?} for {address} reads {answer}", page.title));
    }
    ask_toolbar(p, INSTEAD_PAGE)?;
    Ok(false)
}

/// Whether the toolbar page shows the stopped page for `cause` with the
/// keyboard on `focus`; asks again until it does. Its only button is "Try
/// again": no other engine can open a test page.
fn stopped_page_reads(
    p: &mut Probe,
    cause: crate::own_tab::Cause,
    focus: &str,
) -> Result<bool, String> {
    let page = InsteadPage {
        title: "This test page stopped",
        reason: cause.sentence(),
        hint: "Try again starts it in a new page process.",
        ways: &[WayOn::TryAgain],
    };
    instead_page_reads(p, &page, &test_pages::address(test_pages::START), focus)
}

/// Seam 3: a page process that crashes leaves the stopped page and its code
/// in the diagnostics record; "Try again", pressed with the keyboard, brings the
/// page back in a new page process. Every other cause shows its own sentence,
/// also in a narrow window with vertical tabs. Then a page process that cannot
/// be started (its program moved away) shows the stopped page for a lockdown
/// that could not be set up, and so does each hole in making, confirming and
/// deleting its container.
fn own_engine_stopped_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use crate::own_tab::Cause;
    use page_bridge::{host::Stop, windows::Hole};
    use rust_browser::diagnostics::Code;
    const HOLES: [Hole; 5] = [
        Hole::NameUsed,
        Hole::OtherContainer,
        Hole::FolderHeld(Duration::from_secs(1)),
        Hole::NotDeleted,
        Hole::RegistryLeft,
    ];
    let others = [
        (Cause::BadMessage, Stop::BadMessage("from the page".into())),
        (Cause::BrokenStructure, Stop::BrokenStructure),
        (Cause::OverMemory, Stop::OverMemory),
        (Cause::LowMemory, Stop::LowMemory),
        (Cause::Hung, Stop::Hung),
    ];
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            if let Some(tab) = start_page_shown(s) {
                let own = tab.content.engine.own().ok_or("No own engine")?;
                let number = own.process_number().ok_or("No page process")?;
                own.crash_for_tests();
                p.marks = vec![number as usize];
                p.next();
            }
        }
        2 => {
            let s = p.s()?;
            if stopped_page_shown(s, Cause::Crashed).is_some()
                && recorded(s, Code::PageProcessCrashed)
            {
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        // The keyboard is on the heading; Tab goes to the button and Enter
        // presses it. Find and zoom have nothing to act on.
        3 => {
            if stopped_page_reads(p, Cause::Crashed, "instead-title")? {
                for command in [Command::FindInPage, Command::ZoomIn, Command::ResetZoom] {
                    p.command(el, 0, command)?;
                    let notice = &p.s()?.notice;
                    if notice != "Error: Find, zoom and print require a website page." {
                        return Err(format!("Find or zoom on a stopped page said {notice:?}"));
                    }
                }
                press_toolbar_key(p.s()?, "Tab", 9, "")?;
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        4 => {
            if stopped_page_reads(p, Cause::Crashed, "try-again")? {
                press_toolbar_key(p.s()?, "Enter", 13, "\r")?;
                p.next();
            }
        }
        5 => {
            let crashed = p.marks[0] as u32;
            let s = p.s()?;
            if let Some(tab) = start_page_shown(s) {
                let own = tab.content.engine.own().ok_or("No own engine")?;
                if own.stopped().is_some() || tab.content.state.failed {
                    return Err("The page came back still marked stopped".into());
                }
                if own.process_number() == Some(crashed) {
                    return Err("Try again kept the crashed page process".into());
                }
                own.stop_for_tests(others[0].1.clone());
                p.marks = vec![0];
                p.next();
            }
        }
        // Each other cause in turn, from the third in a narrow window with
        // vertical tabs.
        6 => {
            let (cause, _) = others[p.marks[0]];
            if stopped_page_shown(p.s()?, cause).is_some() {
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        7 => {
            let (cause, _) = others[p.marks[0]];
            if stopped_page_reads(p, cause, "instead-title")? {
                p.marks[0] += 1;
                if p.marks[0] == 2 {
                    p.command(el, 0, Command::SetVerticalTabs(true))?;
                    let _ = p.s()?.windows[0]
                        .window
                        .request_inner_size(winit::dpi::LogicalSize::new(560.0, 420.0));
                }
                if let Some((_, stop)) = others.get(p.marks[0]) {
                    p.s()?
                        .tabs
                        .active()
                        .and_then(|tab| tab.content.engine.own())
                        .ok_or("No own engine")?
                        .stop_for_tests(stop.clone());
                    p.next();
                    p.phase = 6;
                } else {
                    let s = p.s()?;
                    let size = s.windows[0]
                        .window
                        .inner_size()
                        .to_logical::<f64>(s.windows[0].window.scale_factor());
                    if s.current_layout().tabs.is_none() || size.width > 600.0 {
                        return Err(format!("No narrow window with a tab column: {size:?}"));
                    }
                    // F7 goes to the page: here, to its button, also from Settings.
                    p.command(el, 0, Command::ShowPanel(Panel::Settings))?;
                    p.command(el, 0, Command::FocusPage)?;
                    ask_toolbar(p, INSTEAD_PAGE)?;
                    p.next();
                }
            }
        }
        8 => {
            if stopped_page_reads(p, Cause::Hung, "try-again")? {
                ask_toolbar(p, "document.getElementById('try-again').click()")?;
                p.next();
            }
        }
        9 => {
            let s = p.s()?;
            if start_page_shown(s).is_some() {
                let program = s
                    .own_engine
                    .as_ref()
                    .ok_or("No own engine started")?
                    .staged_program();
                // The page process just started runs it, so it cannot be
                // deleted; moved aside, the next start finds no program.
                std::fs::rename(&program, program.with_extension("moved"))
                    .map_err(|e| format!("Could not move the page program: {e}"))?;
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
        }
        10 => {
            let s = p.s()?;
            if let Some(tab) = stopped_page_shown(s, Cause::Lockdown)
                && recorded(s, Code::PageLockdownFailed)
            {
                if tab
                    .content
                    .engine
                    .own()
                    .and_then(|own| own.process_number())
                    .is_some()
                {
                    return Err("A page process runs without its lockdown".into());
                }
                if tab.content.engine.system().is_some() {
                    return Err("The tab fell back to the system engine".into());
                }
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        11 => {
            if stopped_page_reads(p, Cause::Lockdown, "instead-title")? {
                let s = p.s()?;
                let own_engine = s.own_engine.as_ref().ok_or("No own engine started")?;
                own_engine.make_hole(None);
                // The first time round the program is still moved away.
                let program = own_engine.staged_program();
                if !program.exists() {
                    std::fs::rename(program.with_extension("moved"), &program)
                        .map_err(|e| format!("Could not move the page program back: {e}"))?;
                    p.marks = vec![0];
                }
                ask_toolbar(p, "document.getElementById('try-again').click()")?;
                p.next();
            }
        }
        // The page is back: once for each hole, make it and reload.
        12 => {
            let next = p.marks[0];
            let s = p.s()?;
            if start_page_shown(s).is_some() {
                let Some(hole) = HOLES.get(next) else {
                    p.log.push(
                        "own engine: every cause's stopped page, Try again, lockdown not set up, container holes"
                            .into(),
                    );
                    p.done = true;
                    el.exit();
                    return Ok(());
                };
                s.own_engine
                    .as_ref()
                    .ok_or("No own engine started")?
                    .make_hole(Some(*hole));
                p.marks[0] += 1;
                p.command(el, 0, Command::Reload)?;
                p.next();
                p.phase = 10;
            }
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let s = p.s()?;
        let state = s.tabs.active().map(|t| {
            (
                t.url.clone(),
                t.content.state.loading,
                t.content.state.message.clone(),
                t.content.engine.own().map(|own| own.stopped()),
            )
        });
        return Err(format!("Phase {} did not finish: {state:?}", p.phase));
    }
    Ok(())
}

/// A server that counts every connection to it, for the address the test types.
/// It is reached by name, so a connection also follows a lookup.
struct CountedServer {
    page: String,
    connections: Arc<std::sync::atomic::AtomicUsize>,
}

impl CountedServer {
    fn start() -> CountedServer {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = connections.clone();
        // Ends with the test process.
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::spawn(move || {
                    let Ok(mut stream) = stream else { return };
                    let _ = stream.read(&mut [0; 4096]);
                    let page = "<!doctype html><title>Counted page</title><p>Counted";
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                        page.len()
                    );
                });
            }
        });
        CountedServer {
            page: format!("http://localhost:{port}/counted"),
            connections,
        }
    }

    fn connections(&self) -> usize {
        self.connections.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// The server the refusal test types the address of; steps capture nothing.
static COUNTED: std::sync::OnceLock<CountedServer> = std::sync::OnceLock::new();

/// Types `text` into the address field as a person would, then presses Enter once
/// the field holds it. The phases `at` and `at + 1` are the caller's.
fn typed_and_entered(p: &mut Probe, at: u32, text: &str) -> Result<(), String> {
    if p.phase == at {
        let text = serde_json::to_string(text).map_err(|e| e.to_string())?;
        ask_toolbar(
            p,
            &format!(
                "(()=>{{window.focusAddress();const a=document.getElementById('address');a.value={text};return JSON.stringify(document.activeElement===a&&!a.readOnly)}})()"
            ),
        )?;
        p.next();
        return Ok(());
    }
    match toolbar_answer(p).as_deref() {
        Some("true") => {
            press_toolbar_key(p.s()?, "Enter", 13, "\r")?;
            ask_toolbar(p, INSTEAD_PAGE)?;
            p.next();
            Ok(())
        }
        Some(_) => Err("The address field of an own-engine tab takes no text".into()),
        None => Ok(()),
    }
}

/// Whether the toolbar page shows `refusal` for `address` with the keyboard on
/// `focus`, no page process runs for the tab and nothing contacted the counting server;
/// asks again until it does.
fn refusal_page_reads(
    p: &mut Probe,
    refusal: Refusal,
    address: &str,
    focus: &str,
    connections: usize,
) -> Result<bool, String> {
    if !instead_page_reads(p, &refusal.page(), address, focus)? {
        return Ok(false);
    }
    let s = p.s()?;
    let tab = s.tabs.active().ok_or("No selected tab")?;
    let own = tab.content.engine.own().ok_or("The tab changed engine")?;
    if s.effective_panel() != Some(Panel::Instead)
        || own.refused() != Some(refusal)
        || own.process_number().is_some()
        || own.area().is_visible()
        || tab.content.state.loading
    {
        return Err("The refused tab still has its page".into());
    }
    let made = COUNTED.get().map_or(0, |server| server.connections());
    if made != connections {
        return Err(format!(
            "{made} connections instead of {connections} after {address} was refused"
        ));
    }
    Ok(true)
}

/// Seam 4 of the shut opening gate: an address typed into an own-engine tab gives
/// the refusal page and contacts nothing; its button, pressed with the keyboard,
/// opens the address in a new system-engine tab, whose connection the same server
/// does count. The refusal page is an entry of the tab's list. Typed words offer a
/// search, an address suggestion opens in the same tab, and bookmarks, history
/// entries and Home open a system-engine tab.
fn own_engine_typed_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use rust_browser::own_place::Refusal::{GateShut, NotAnAddress};
    const WORDS: &str = "rust web browser";
    let server = COUNTED.get().ok_or("No server")?;
    let page = server.page.as_str();
    let own_id = p.marks.first().map(|id| *id as TabId);
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.next();
        }
        1 => {
            if let Some(tab) = start_page_shown(p.s()?) {
                p.marks = vec![tab.id as usize];
                p.next();
            }
        }
        2 | 3 => typed_and_entered(p, 2, page)?,
        4 => {
            if refusal_page_reads(p, GateShut, page, "instead-title", 0)? {
                let s = p.s()?;
                let tab = s.tabs.active().ok_or("No selected tab")?;
                let state = &tab.content.state;
                if (state.back, state.forward) != (true, false) || tab.title != "localhost" {
                    return Err(format!("Refused tab {:?} without a way back", tab.title));
                }
                // A copy stays in the own engine, also when it is closed and reopened.
                let id = tab.id;
                p.command(el, 0, Command::DuplicateTab(id))?;
                let s = p.s()?;
                let copy = s.tabs.active().ok_or("No copy")?;
                let refused = copy.content.engine.own().and_then(|own| own.refused());
                if copy.id == id || refused != Some(GateShut) {
                    return Err("Duplicate did not copy the refused tab".into());
                }
                p.command(el, 0, Command::CloseActive)?;
                p.command(el, 0, Command::ReopenClosedTab)?;
                let s = p.s()?;
                let copy = s.tabs.active().ok_or("No copy")?;
                let refused = copy.content.engine.own().and_then(|own| own.refused());
                if s.tabs.items.len() != 3 || copy.url != page || refused != Some(GateShut) {
                    return Err("The closed copy did not come back in the own engine".into());
                }
                p.command(el, 0, Command::CloseActive)?;
                if server.connections() != 0 {
                    return Err("Copying or reopening the tab contacted the server".into());
                }
                p.command(el, 0, Command::SelectTab(id))?;
                // Find and zoom have nothing to act on.
                p.command(el, 0, Command::FindInPage)?;
                let notice = &p.s()?.notice;
                if notice != "Error: Find, zoom and print require a website page." {
                    return Err(format!("Find on a refusal page said {notice:?}"));
                }
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        // The copy's tab was another one, so the heading has the keyboard again.
        5 => {
            if refusal_page_reads(p, GateShut, page, "instead-title", 0)? {
                press_toolbar_key(p.s()?, "Tab", 9, "")?;
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        6 => {
            if refusal_page_reads(p, GateShut, page, "open-in-system-engine", 0)? {
                press_toolbar_key(p.s()?, "Enter", 13, "\r")?;
                p.next();
            }
        }
        // The same server sees the system engine come.
        7 => {
            let s = p.s()?;
            let tab = s.tabs.active().ok_or("No selected tab")?;
            if tab.content.engine.system().is_some() && tab.title == "Counted page" {
                if tab.url != page || s.tabs.items.len() != 3 || server.connections() == 0 {
                    return Err(format!("Opened {} in the system engine", tab.url));
                }
                p.marks.truncate(1);
                p.command(el, 0, Command::SelectTab(own_id.ok_or("No tab")?))?;
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        // Back returns to the page before, in a page process again, and Forward
        // to the refusal page.
        8 => {
            if let Some(tab) = start_page_shown(p.s()?) {
                let state = &tab.content.state;
                if (state.back, state.forward, state.failed) != (false, true, false) {
                    return Err("Back left the list or the refusal behind".into());
                }
                p.marks.push(server.connections());
                p.command(el, 0, Command::Forward)?;
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        9 => {
            if refusal_page_reads(p, GateShut, page, "instead-title", p.marks[1])? {
                p.command(el, 0, Command::SetVerticalTabs(true))?;
                let _ = p.s()?.windows[0]
                    .window
                    .request_inner_size(winit::dpi::LogicalSize::new(560.0, 420.0));
                p.next();
            }
        }
        // From one refusal page to another, in a narrow window with a tab column.
        10 | 11 => typed_and_entered(p, 10, WORDS)?,
        12 => {
            if refusal_page_reads(p, NotAnAddress, WORDS, "instead-title", p.marks[1])? {
                let s = p.s()?;
                let scale = s.windows[0].window.scale_factor();
                let size = s.windows[0].window.inner_size().to_logical::<f64>(scale);
                if s.current_layout().tabs.is_none() || size.width > 600.0 {
                    return Err(format!("No narrow window with a tab column: {size:?}"));
                }
                // F7 goes to the page: here, to its button.
                p.command(el, 0, Command::FocusPage)?;
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        13 => {
            let button = "search-in-system-engine";
            if refusal_page_reads(p, NotAnAddress, WORDS, button, p.marks[1])? {
                // What its button sends; the tab closes before its view loads.
                p.command(el, 0, Command::OpenInSystemEngine)?;
                let s = p.s()?;
                let tab = s.tabs.active().ok_or("No selected tab")?;
                let search = "https://www.google.com/search?q=rust+web+browser";
                if tab.content.engine.system().is_none() || tab.url != search {
                    return Err(format!("The search opened {}", tab.url));
                }
                p.command(el, 0, Command::CloseActive)?;
                p.command(el, 0, Command::SelectTab(own_id.ok_or("No tab")?))?;
                // The system engine's visit is in the history: typing finds it.
                ask_toolbar(
                    p,
                    "(()=>{window.focusAddress();const a=document.getElementById('address');a.value='localhost';a.dispatchEvent(new InputEvent('input',{bubbles:true,inputType:'insertText'}));return ''})()",
                )?;
                p.next();
            }
        }
        14 => {
            if toolbar_answer(p).is_some_and(|answer| answer == "picked") {
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            } else if toolbar_answer(p).is_some() {
                let row = serde_json::to_string(page).map_err(|e| e.to_string())?;
                ask_toolbar(
                    p,
                    &format!(
                        "(()=>{{const row=[...document.querySelectorAll('#suggest-panel [role=option]')].find(r=>r.dataset.target==={row}&&/Counted page/.test(r.textContent));row?.click();return row?'picked':''}})()"
                    ),
                )?;
            }
        }
        15 => {
            if refusal_page_reads(p, GateShut, page, "instead-title", p.marks[1])? {
                p.next();
            }
        }
        // The same address again changes nothing on the page, but the keyboard still
        // goes from the field to its heading.
        16 | 17 => typed_and_entered(p, 16, page)?,
        18 => {
            let read = refusal_page_reads(p, GateShut, page, "instead-title", p.marks[1])?;
            if !read {
                return Ok(());
            }
            let before = p.s()?.tabs.items.len();
            let saved = Command::OpenSaved {
                url: page.into(),
                new_tab: false,
            };
            p.command(el, 0, saved)?;
            p.command(el, 0, Command::SelectTab(own_id.ok_or("No tab")?))?;
            p.command(el, 0, Command::Home)?;
            let s = p.s()?;
            let opened: Vec<_> = s.tabs.items[before..]
                .iter()
                .map(|t| (t.url.as_str(), t.content.engine.system().is_some()))
                .collect();
            if opened != [(page, true), (navigation::HOME, true)] {
                return Err(format!("A saved page and Home opened {opened:?}"));
            }
            // The same in a window of its own, which is then closed and reopened.
            p.command(el, 0, Command::NewWindow)?;
            p.next();
        }
        19 => {
            let s = p.s()?;
            if s.windows.len() != 2 || !s.windows.iter().all(loaded) {
                return Ok(());
            }
            for text in [page, WORDS] {
                p.command(el, 1, Command::NewOwnEngineTab)?;
                p.command(el, 1, Command::Navigate(text.into()))?;
            }
            let refused = p.s()?.windows[1].tabs.items.iter().filter(|tab| {
                let own = tab.content.engine.own();
                own.is_some_and(|own| own.refused().is_some())
            });
            if refused.count() != 2 {
                return Err("The second window did not refuse both".into());
            }
            p.command(el, 1, Command::CloseWindow)?;
            p.command(el, 0, Command::ReopenClosedWindow)?;
            // Its tabs come back in the own engine, the refused address too. In the system
            // engine it would load without anyone asking for it.
            let s = p.s()?;
            let reopened = urls(s.windows.last().ok_or("No window")?);
            let start = test_pages::address(test_pages::START);
            let expected = [navigation::HOME, page, start.as_str()];
            if s.windows.len() != 2 || reopened != expected {
                return Err(format!("The reopened window has {reopened:?}"));
            }
            let refused = s.windows[1].tabs.items[1].content.engine.own();
            if refused.and_then(|own| own.refused()) != Some(GateShut) {
                return Err("The reopened address was not refused again".into());
            }
            p.log
                .push("own engine: typed addresses and words refused, ways out, Back".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let answer = toolbar_answer(p);
        // What each tab was asked for, which for words is not its address.
        let tabs = p.s()?.windows[0].tabs.items.iter();
        let tabs: Vec<_> = tabs.map(|tab| tab.content.state.url.clone()).collect();
        return Err(format!(
            "Phase {} did not finish: {tabs:?}, {answer:?}",
            p.phase
        ));
    }
    Ok(())
}

/// Seam 4: what is typed into an own-engine tab while the opening gate is shut.
/// Needs the page program built (`cargo build -p rust-browser-page`); CI machines
/// run it with `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_refuses_typed_addresses() {
    COUNTED.get_or_init(CountedServer::start);
    let (root, _) = run("own-engine-typed", own_engine_typed_steps, |_, _| {});
    // The refused address is saved for the own engine only.
    let saved = storage::load(&root.join("session.json")).unwrap();
    // The window reopened last has the focus, so the first one is among the others.
    let first = &saved.other_windows[0];
    let page = COUNTED.get().unwrap().page.clone();
    assert_eq!(first.own_addresses[1], Some(page));
    assert_eq!(first.tabs[1], navigation::HOME);
    assert_eq!(first.titles[1], "localhost");
    // Words are not written down.
    let start = Some(test_pages::START.to_string());
    assert_eq!(saved.test_pages, [None, None, start]);
    let _ = std::fs::remove_dir_all(root);
}

/// Seam 3: where the keyboard goes when a page stops by itself. Opening the
/// library column gives it the keyboard, and it stays there while the column's
/// page loads and when the page beside it stops; from the hang prompt, which
/// closes, it goes to the stopped page's heading.
fn own_engine_stop_keyboard_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use crate::own_tab::Cause;
    const LIBRARY: &str = "(()=>{const q=document.getElementById('library-query');if(q)q.focus();return JSON.stringify(document.hasFocus()&&document.activeElement===q)})()";
    const HANG: &str = "JSON.stringify(!document.getElementById('hang-panel').hidden)";
    let ask_library = |p: &mut Probe| {
        let answer = answer_slot(&p.result, &p.asked);
        let s = p.app.session.as_ref().ok_or("No session")?;
        let side = s.windows[0].library_view.as_ref().ok_or("No library")?;
        side.view
            .evaluate_script_with_callback(LIBRARY, answer)
            .map_err(|_| "Library script failed".to_string())
    };
    fn own<T>(s: &Session, act: &dyn Fn(&crate::own_tab::OwnTab) -> T) -> Result<T, String> {
        let tab = s.tabs.active().and_then(|tab| tab.content.engine.own());
        tab.map(act).ok_or_else(|| "No own engine".into())
    }
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.next();
        }
        1 => {
            if p.s()?.windows[0].library_view.is_none() {
                if start_page_shown(p.s()?).is_some() {
                    p.command(el, 0, Command::ShowPanel(Panel::History))?;
                }
            } else if p.side_ready {
                // The column's page used to give the keyboard back to the page
                // beside it as it loaded.
                if own(p.s()?, &|own| own.area().is_focused())? {
                    return Err("Loading the library took the keyboard from it".into());
                }
                ask_library(p)?;
                p.next();
            }
        }
        2 => match toolbar_answer(p).as_deref() {
            Some("true") => {
                own(p.s()?, &|own| own.crash_for_tests())?;
                p.next();
            }
            // The browser gave it the keyboard; its page learns so a little later.
            Some(_) => ask_library(p)?,
            None => {}
        },
        3 => {
            if stopped_page_shown(p.s()?, Cause::Crashed).is_some() {
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        // The toolbar page shows it, so anything that moves focus has run.
        4 => {
            if stopped_page_reads(p, Cause::Crashed, "instead-title")? {
                ask_library(p)?;
                p.next();
            }
        }
        5 => match toolbar_answer(p).as_deref() {
            Some("true") => {
                // A library whose own process stops is rebuilt; the keyboard it had
                // goes to the page rather than nowhere.
                let side = p.s()?.windows[0].library_view.as_ref();
                let source = side.ok_or("No library")?.source;
                let stopped = crate::native_activity::Failure::Renderer;
                p.app.user_event(el, Event::ToolbarProcess(source, stopped));
                if crate::native_window::no_keyboard_focus() {
                    return Err("A stopped library took the keyboard with it".into());
                }
                p.command(el, 0, Command::CloseLibrary)?;
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
            // With no focus at all, another program's window was in front.
            Some(_) => {
                return Err(format!(
                    "The stopped page took the keyboard from the library (no focus at all: {})",
                    crate::native_window::no_keyboard_focus()
                ));
            }
            None => {}
        },
        6 => {
            if start_page_shown(p.s()?).is_some() {
                own(p.s()?, &|own| own.suspend_for_tests(true))?;
                p.next();
            }
        }
        7 => {
            if hung_page_shown(p.s()?) {
                ask_toolbar(p, HANG)?;
                p.next();
            }
        }
        8 => match toolbar_answer(p).as_deref() {
            Some("true") => {
                own(p.s()?, &|own| own.crash_for_tests())?;
                p.next();
            }
            Some(_) => ask_toolbar(p, HANG)?,
            None => {}
        },
        9 => {
            if stopped_page_shown(p.s()?, Cause::Crashed).is_some() {
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        10 => {
            let reads = stopped_page_reads(p, Cause::Crashed, "instead-title")?;
            if !reads && p.at.elapsed() > STALLED {
                return Err("The toolbar never described the stopped page".into());
            }
            if !reads {
                return Ok(());
            }
            p.log
                .push("own engine: the keyboard after a page stops by itself".into());
            p.done = true;
            el.exit();
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        return Err(format!(
            "Phase {} did not finish: {:?}",
            p.phase,
            toolbar_answer(p)
        ));
    }
    Ok(())
}

/// Needs the page program built (`cargo build -p rust-browser-page`); CI
/// machines run it with `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_keyboard_after_a_stop() {
    let (root, _) = run(
        "own-engine-stop-keyboard",
        own_engine_stop_keyboard_steps,
        |_, _| {},
    );
    let _ = std::fs::remove_dir_all(root);
}

/// Seam 3 of low memory, which is only simulated: of two own-engine tabs the
/// hidden one loses its page process first, although it uses less, then the
/// shown one. Each has the stopped page with the sentence for this cause, the
/// hidden one once it is selected, and the diagnostics record has its code. A
/// page started again from its stopped page counts as shown: when memory runs
/// low once more, the hidden one goes.
fn own_engine_low_memory_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use crate::own_tab::Cause;
    use rust_browser::diagnostics::Code;
    let causes = |s: &Session| -> Vec<Option<Cause>> {
        let own = s.tabs.items.iter().filter_map(|t| t.content.engine.own());
        own.map(|own| own.stopped()).collect()
    };
    let low_memory = |s: &Session| {
        let own_engine = s.own_engine.as_ref().ok_or("No own engine started")?;
        own_engine.simulate_low_memory(1);
        Ok::<(), String>(())
    };
    // The own-engine tab at `place`, which must not be the selected one.
    let other_tab = |s: &Session, place: usize| {
        let own = |t: &&rust_browser::tabs::Tab<Page>| t.content.engine.own().is_some();
        let tab = s.tabs.items.iter().filter(own).nth(place);
        let id = tab.ok_or("An own-engine tab is missing")?.id;
        if s.tabs.active().is_some_and(|tab| tab.id == id) {
            return Err(format!("Own-engine tab {place} is already selected"));
        }
        Ok(id)
    };
    match p.phase {
        0 | 1 => {
            if p.phase == 0 {
                p.command(el, 0, Command::SetOwnEngine(true))?;
            } else if start_page_shown(p.s()?).is_none() {
                let state = format!("{:?}", causes(p.s()?));
                return waiting_for_own_engine(p, state);
            }
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.next();
        }
        // Both run, the first hidden without its picture: at first, and again
        // after both were started from their stopped pages.
        2 | 10 => {
            let s = p.s()?;
            let gave_up = s.tabs.items.iter().any(|t| {
                t.content
                    .engine
                    .own()
                    .is_some_and(|own| own.with_picture(|p| p.is_none()))
            });
            if start_page_shown(s).is_some() && gave_up && causes(s) == [None, None] {
                low_memory(s)?;
                p.next();
            }
        }
        3 | 11 => {
            let last = p.phase == 11;
            let s = p.s()?;
            if causes(s) == [Some(Cause::LowMemory), None] {
                if start_page_shown(s).is_none() {
                    return Err("The shown page changed with the hidden one".into());
                }
                if last {
                    p.log.push(
                        "own engine: low memory, hidden first, then shown, Try again, hidden first"
                            .into(),
                    );
                    p.done = true;
                    el.exit();
                    return Ok(());
                }
                // A thread of its own keeps the record, after any write to disk.
                if recorded(s, Code::PageProcessLowMemory) {
                    low_memory(s)?;
                    p.next();
                }
            } else if causes(s) != [None, None] {
                return Err(format!("Ended in another order: {:?}", causes(s)));
            }
        }
        // The shown tab's stopped page, then the hidden one's once selected.
        4 | 6 => {
            if stopped_page_shown(p.s()?, Cause::LowMemory).is_some() {
                ask_toolbar(p, INSTEAD_PAGE)?;
                p.next();
            }
        }
        5 => {
            if stopped_page_reads(p, Cause::LowMemory, "instead-title")? {
                let hidden = other_tab(p.s()?, 0)?;
                p.command(el, 0, Command::SelectTab(hidden))?;
                p.next();
            }
        }
        7 => {
            if stopped_page_reads(p, Cause::LowMemory, "instead-title")? {
                ask_toolbar(p, "document.getElementById('try-again').click()")?;
                p.next();
            }
        }
        8 => {
            if start_page_shown(p.s()?).is_some() {
                let second = other_tab(p.s()?, 1)?;
                p.command(el, 0, Command::SelectTab(second))?;
                p.next();
            }
        }
        9 => {
            let stopped = stopped_page_shown(p.s()?, Cause::LowMemory).is_some();
            if stopped {
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
        }
        _ => {}
    }
    let s = p.s()?;
    let state = format!(
        "{:?}, code recorded: {}",
        causes(s),
        recorded(s, Code::PageProcessLowMemory)
    );
    waiting_for_own_engine(p, state)
}

/// Fails once the phase has lasted [`STALLED`], naming `state`.
fn waiting_for_own_engine(p: &Probe, state: String) -> Result<(), String> {
    if p.at.elapsed() > STALLED {
        return Err(format!("Phase {} did not finish: {state}", p.phase));
    }
    Ok(())
}

/// Seam 3 of low memory. Needs the page program built
/// (`cargo build -p rust-browser-page`); CI machines run it with
/// `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_low_memory_ends_hidden_pages_first() {
    let (root, _) = run("own-engine-memory", own_engine_low_memory_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The selected own-engine tab while its page process does not answer: the
/// picture dimmed and kept.
fn hung_page_shown(s: &Session) -> bool {
    s.tabs
        .active()
        .and_then(|tab| tab.content.engine.own())
        .is_some_and(|own| {
            own.hung()
                && own.area().is_dimmed()
                && own.area().shown_pixel(4, 4) == Some(START_BACKGROUND)
        })
}

/// Seam 3 of a page that stops answering: its picture is dimmed under "This
/// page isn't responding"; Wait takes that away for another five seconds; a
/// page that answers again is shown as it was; Close page shows the stopped
/// page for a hang and records its code.
fn own_engine_hang_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use crate::own_tab::Cause;
    use rust_browser::diagnostics::Code;
    const PANEL: &str = "JSON.stringify([!document.getElementById('hang-panel').hidden,document.activeElement&&document.activeElement.id])";
    let own = |s: &Session| {
        s.tabs
            .active()
            .and_then(|tab| tab.content.engine.own())
            .ok_or_else(|| "No own-engine tab".to_string())
            .map(|own| (own.hung(), own.area().is_dimmed()))
    };
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            if let Some(tab) = start_page_shown(s) {
                tab.content
                    .engine
                    .own()
                    .ok_or("No own engine")?
                    .suspend_for_tests(true);
                p.next();
            }
        }
        2 => {
            if hung_page_shown(p.s()?) {
                let waited = p.at.elapsed();
                if waited < Duration::from_secs(4) {
                    return Err(format!("Hung after only {waited:?}"));
                }
                ask_toolbar(p, PANEL)?;
                p.next();
            }
        }
        3 => match toolbar_answer(p) {
            Some(answer) if answer == "[true,\"hang-wait\"]" => {
                ask_toolbar(p, "document.getElementById('hang-wait').click()")?;
                p.marks = vec![0];
                p.next();
            }
            Some(answer) => return Err(format!("No hang prompt with Wait focused: {answer}")),
            None => {}
        },
        // Wait: no longer hung or dimmed and the prompt closed; then, still not
        // answering, hung again five seconds after Wait.
        4 => {
            let (hung, dimmed) = own(p.s()?)?;
            if p.marks[0] == 0 && !hung && !dimmed {
                ask_toolbar(p, PANEL)?;
                p.marks[0] = 1;
            } else if p.marks[0] == 1 {
                match toolbar_answer(p) {
                    Some(answer) if answer.starts_with("[false,") => p.marks[0] = 2,
                    Some(answer) => return Err(format!("The prompt stayed after Wait: {answer}")),
                    None => {}
                }
            } else if p.marks[0] == 2 && hung_page_shown(p.s()?) {
                let waited = p.at.elapsed();
                if waited < Duration::from_millis(4500) {
                    return Err(format!("Hung again only {waited:?} after Wait"));
                }
                let s = p.s()?;
                s.tabs
                    .active()
                    .and_then(|t| t.content.engine.own())
                    .ok_or("No own engine")?
                    .suspend_for_tests(false);
                p.next();
            }
        }
        // Answering again: shown as it was, with no prompt.
        5 => {
            let (hung, dimmed) = own(p.s()?)?;
            if !hung && !dimmed {
                let s = p.s()?;
                s.tabs
                    .active()
                    .and_then(|t| t.content.engine.own())
                    .ok_or("No own engine")?
                    .suspend_for_tests(true);
                p.next();
            }
        }
        6 => {
            if hung_page_shown(p.s()?) {
                ask_toolbar(p, "document.getElementById('hang-close').click()")?;
                p.next();
            }
        }
        7 => {
            let s = p.s()?;
            if stopped_page_shown(s, Cause::Hung).is_some() && recorded(s, Code::PageProcessHung) {
                p.log
                    .push("own engine: hang prompt, Wait, answering again, Close page".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let s = p.s()?;
        let state = s
            .tabs
            .active()
            .and_then(|t| t.content.engine.own())
            .map(|own| (own.hung(), own.area().is_dimmed(), own.stopped()));
        return Err(format!(
            "Phase {} did not finish: {state:?}, {:?}",
            p.phase, p.marks
        ));
    }
    Ok(())
}

/// Seam 3 of a page that stops answering. Needs the page program built
/// (`cargo build -p rust-browser-page`); CI machines run it with
/// `PAGE_LOCKDOWN=appcontainer`. Takes about 20 seconds.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_hang_prompt_wait_and_close() {
    let (root, _) = run("own-engine-hang", own_engine_hang_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Notes when Windows gave the browser's thread a timer message, which it does only when
/// nothing else waits: not even the mouse and keyboard come later.
struct IdleTimer(usize);

static IDLE_AT: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
/// A window being sized, and until when.
static SIZED_UNTIL: Mutex<Option<(isize, Instant)>> = Mutex::new(None);
/// How many timer messages came while Windows ran its loop for sizing a window.
static SIZING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl IdleTimer {
    const PERIOD: Duration = Duration::from_millis(50);

    fn start() -> IdleTimer {
        unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
            let now = Instant::now();
            IDLE_AT.lock().unwrap().push(now);
            let mut thread = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            // SAFETY: reads this thread's state into a structure whose size it is told.
            let read = unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut thread) };
            if read.is_ok() && thread.flags.contains(GUI_INMOVESIZE) {
                SIZING.fetch_add(1, Relaxed);
            }
            let mut sized = SIZED_UNTIL.lock().unwrap();
            if let Some((window, _)) = sized.take_if(|(_, until)| now > *until) {
                // SAFETY: ends the loop that `size_for` started, on its own thread.
                unsafe { SendMessageW(HWND(window as _), WM_CANCELMODE, None, None) };
            }
        }
        IDLE_AT.lock().unwrap().clear();
        SIZING.store(0, Relaxed);
        // SAFETY: a timer of this thread, whose function outlives it.
        IdleTimer(unsafe { SetTimer(None, 0, Self::PERIOD.as_millis() as u32, Some(tick)) })
    }

    /// Has Windows size this window with the keyboard for this long, in the loop of its
    /// own that it also runs while somebody drags an edge.
    fn size_for(window: HWND, long: Duration) {
        *SIZED_UNTIL.lock().unwrap() = Some((window.0 as isize, Instant::now() + long));
        // SAFETY: a message to this thread's own window.
        unsafe {
            PostMessageW(
                Some(window),
                WM_SYSCOMMAND,
                WPARAM(SC_SIZE as usize),
                LPARAM(0),
            )
        }
        .unwrap();
    }

    /// The longest time without one between `since` and now.
    fn longest_wait(since: Instant) -> Duration {
        let ticks = IDLE_AT.lock().unwrap();
        let during = ticks.iter().copied().filter(|at| *at > since);
        let times: Vec<Instant> = std::iter::once(since)
            .chain(during)
            .chain([Instant::now()])
            .collect();
        times.windows(2).map(|t| t[1] - t[0]).max().unwrap()
    }
}

impl Drop for IdleTimer {
    fn drop(&mut self) {
        // SAFETY: the timer started above, on the same thread.
        let _ = unsafe { KillTimer(None, self.0) };
    }
}

/// Seam 3 of a page process that sends titles without end: the browser goes on taking
/// input, and its toolbar still closes the tab.
fn own_engine_flood_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    use crate::title_pace::{Pace, TITLES_SAVED, TITLES_TOLD};
    /// How long the browser is watched under the flood.
    const WATCHED: Duration = Duration::from_secs(2);
    /// Without its turn a timer waits for as long as the flood lasts.
    const TOO_LONG: Duration = Duration::from_secs(2);
    // The number in the last title handled.
    let flooding = |s: &Session| -> Option<usize> {
        let title = &s.tabs.active()?.title;
        title.get(..10)?.parse().ok()
    };
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let wake = p.s()?.network_wake();
            let mut own_engine = crate::own_engine::OwnEngine::new(wake)?;
            own_engine.misbehave("attack");
            p.s()?.own_engine = Some(own_engine);
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.next();
        }
        1 => {
            if let Some(tab) = start_page_shown(p.s()?) {
                let own = tab.content.engine.own().ok_or("No own engine")?;
                own.order_for_tests("flood titles 3000");
                p.next();
            }
        }
        // Nothing comes after the last title, which says that the order was carried out, and it
        // is still the one told and saved.
        2 => {
            const LAST: &str = "flood titles 3000: ";
            let s = p.s()?;
            let is_told = s
                .last_render
                .borrow()
                .contains(&format!("\"title\":\"{LAST}"))
                && s.last_title.borrow().starts_with(LAST);
            let saved = std::fs::read_to_string(s.profile.join("session.json"));
            if is_told && saved.is_ok_and(|saved| saved.contains(LAST)) {
                s.times_told.set(0);
                s.times_saved.set(0);
                let own = s.tabs.active().and_then(|tab| tab.content.engine.own());
                // More than are handled in `STALLED`, but not without end, so that a browser
                // that does nothing else meanwhile fails this test and does not stop it.
                own.ok_or("No own engine")?
                    .order_for_tests("flood titles 4000000");
                let took = p.at.elapsed();
                p.log
                    .push(format!("told and saved the last title after {took:?}"));
                p.next();
            }
        }
        3 => {
            if p.at.elapsed() > WATCHED / 2 {
                // As after a save that failed, which must not end the limit.
                *p.s()?.last_snapshot.borrow_mut() = None;
            }
            if flooding(p.s()?).is_some() && p.at.elapsed() > WATCHED {
                let waited = IdleTimer::longest_wait(p.at);
                p.log.push(format!("longest wait of a timer: {waited:?}"));
                let s = p.s()?;
                let (told, saved) = (s.times_told.get(), s.times_saved.get());
                p.log.push(format!(
                    "told the toolbar {told} times, saved {saved} times"
                ));
                let spent = p.at.elapsed().as_millis();
                let most =
                    |pace: &Pace| (spent / pace.every.as_millis()) as usize + pace.at_once as usize;
                // A few more for each, as something else can change meanwhile.
                if told > most(&TITLES_TOLD) + 3 || saved > most(&TITLES_SAVED) + 3 {
                    return Err(format!(
                        "Told the toolbar {told} times and saved {saved} times in {spent} ms"
                    ));
                }
                if waited > TOO_LONG {
                    return Err(format!("Nothing else was handled for {waited:?}"));
                }
                let at = flooding(p.s()?).ok_or("No flood")?;
                p.marks = vec![at];
                let area = p.s()?.tabs.active().and_then(|t| t.content.engine.own());
                let area = area.ok_or("No own engine")?.area().hwnd();
                // SAFETY: the page area's window, which is this thread's own.
                let window = unsafe { GetParent(area) }.map_err(|e| e.to_string())?;
                IdleTimer::size_for(window, WATCHED / 2);
                p.next();
            }
        }
        // The loop that sizes the window calls no steps, so this comes after it.
        4 => {
            if p.at.elapsed() < WATCHED / 2 {
                return Ok(());
            }
            let handled = flooding(p.s()?).ok_or("No flood")? - p.marks[0];
            let waited = IdleTimer::longest_wait(p.at);
            p.log.push(format!(
                "while the window was sized: {handled} messages, a timer waited {waited:?}"
            ));
            if SIZING.load(Relaxed) < 5 {
                return Err("Windows did not size the window".into());
            }
            if handled < 1000 || waited > TOO_LONG {
                return Err(format!(
                    "{handled} messages handled, a timer waited {waited:?}"
                ));
            }
            let close = "document.querySelector('.tab.active .close').click()";
            ask_toolbar(p, close)?;
            p.next();
        }
        5 => {
            let s = p.s()?;
            let last = flooding(s);
            if s.tabs
                .items
                .iter()
                .all(|t| t.content.engine.own().is_none())
            {
                p.log
                    .push(format!("closed the tab after {:?}", p.at.elapsed()));
                p.done = true;
                el.exit();
            } else if last.is_none() {
                return Err("The flood ended before the tab was closed".into());
            }
        }
        _ => {}
    }
    let waited = IdleTimer::longest_wait(p.at);
    let s = p.s()?;
    let title = s.tabs.active().map(|tab| tab.title.clone());
    let own = s.tabs.active().and_then(|tab| tab.content.engine.own());
    let status = own.and_then(|own| own.status());
    let state = format!("{title:?}, {status:?}, a timer waited {waited:?}");
    waiting_for_own_engine(p, state)
}

/// Seam 3 of a page process that sends without end. Needs the page program built with its
/// test-only modes (`cargo build -p rust-browser-page --features misbehave`); CI machines
/// run it with `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program with test-only modes"]
fn native_own_engine_flood_holds_nothing_up() {
    let _timer = IdleTimer::start();
    let (root, _) = run("own-engine-flood", own_engine_flood_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

use std::sync::atomic::Ordering::Relaxed;
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::SetFocus,
        WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GUI_INMOVESIZE, GUITHREADINFO, GetClientRect,
            GetGUIThreadInfo, GetParent, KillTimer, PostMessageW, SC_SIZE, SendMessageW, SetTimer,
            WINDOW_EX_STYLE, WM_CANCELMODE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
            WM_MOUSEWHEEL, WM_SYSCOMMAND, WS_POPUP, WS_VISIBLE,
        },
    },
};

/// The selected own-engine tab, once its picture fills the page area: the
/// tab, how far the page is scrolled and a number for each row of the picture beside where
/// the scrollbars can be.
fn own_page_rows(s: &Session) -> Option<(&crate::own_tab::OwnTab, f32, Vec<usize>)> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let tab = s.tabs.active()?;
    let own = tab.content.engine.own()?;
    let area = own.area();
    let bar = crate::page_area::scrollbar(s.window.scale_factor());
    let mut client = RECT::default();
    // SAFETY: reads the size of this thread's own window.
    unsafe { GetClientRect(area.hwnd(), &mut client) }.ok()?;
    if tab.content.state.loading || area.shown_size() != (client.right as u32, client.bottom as u32)
    {
        return None;
    }
    let rows = own.with_picture(|picture| {
        let picture = picture?;
        let rows = picture.pixels.chunks(picture.width as usize * 4);
        // The scrollbars do not go with the page.
        let beside_bar = picture.width.saturating_sub(bar) as usize * 4;
        Some(
            rows.take(picture.height.saturating_sub(bar) as usize)
                .map(|row| {
                    let mut hasher = DefaultHasher::new();
                    row[..beside_bar].hash(&mut hasher);
                    hasher.finish() as usize
                })
                .collect(),
        )
    })?;
    Some((own, own.scroll(), rows))
}

/// Whether `lower` shows the same page as `upper`, scrolled `by` CSS pixels
/// further down.
fn rows_moved(upper: &[usize], lower: &[usize], by: f32, scale: f64) -> bool {
    let shift = (f64::from(by) * scale).round() as usize;
    shift > 0 && shift < upper.len() && upper[shift..] == lower[..lower.len() - shift]
}

/// Gives the keyboard to another window and then to the browser window itself,
/// as Windows does when the person comes back to it.
fn go_away_and_back(own: &crate::own_tab::OwnTab) -> Result<(), String> {
    // SAFETY: makes, focuses and destroys a plain window of this thread, then
    // gives the keyboard to the browser's own window.
    unsafe {
        let other = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            windows::core::w!("STATIC"),
            windows::core::w!(""),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            10,
            10,
            None,
            None,
            None,
            None,
        )
        .map_err(|e| e.to_string())?;
        let _ = SetFocus(Some(other));
        let left = !own.area().is_focused();
        let parent = GetParent(own.area().hwnd()).map_err(|e| e.to_string())?;
        let _ = SetFocus(Some(parent));
        let _ = DestroyWindow(other);
        left.then_some(())
            .ok_or_else(|| "The page area kept the keyboard".into())
    }
}

/// Seam 3 of scrolling and resizing: the selected tab's page area has the
/// keyboard; a wheel turn and a key sent to it scroll the page; a shortcut goes
/// to the browser instead; a press on the page, and coming back from another
/// window, give it the keyboard again; a new window size gets a new picture at
/// the same scroll position.
fn own_engine_scroll_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let send = |own: &crate::own_tab::OwnTab, message: u32, wparam: usize| {
        // SAFETY: sends a message to this thread's own window.
        unsafe {
            SendMessageW(
                own.area().hwnd(),
                message,
                Some(WPARAM(wparam)),
                Some(LPARAM(0)),
            );
        }
    };
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let s = p.s()?;
            s.open_own_tab(Place::test_page("boxes"))
                .map_err(|e| e.to_string())?;
            s.activate().map_err(|e| e.to_string())?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            if let Some((own, scroll, rows)) = own_page_rows(s) {
                if scroll != 0.0 || !own.area().is_focused() {
                    return Err(format!(
                        "Opened at {scroll}, focused: {}",
                        own.area().is_focused()
                    ));
                }
                // One notch towards the person.
                send(own, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16);
                p.marks = rows;
                p.next();
            }
        }
        2 => {
            let top = p.marks.clone();
            let s = p.s()?;
            let scale = s.window.scale_factor();
            if let Some((own, scroll, rows)) = own_page_rows(s)
                && rows_moved(&top, &rows, scroll, scale)
            {
                send(own, WM_KEYDOWN, 0x28);
                p.marks = rows;
                p.next();
            }
        }
        3 => {
            let before = p.marks.clone();
            let s = p.s()?;
            let scale = s.window.scale_factor();
            if let Some((own, scroll, rows)) = own_page_rows(s)
                && rows_moved(&before, &rows, 40.0, scale)
            {
                // F6 is the browser's: the address field takes the keyboard.
                send(own, WM_KEYDOWN, 0x75);
                p.marks = vec![scroll as usize];
                p.next();
            }
        }
        4 => {
            let at = p.marks[0];
            let s = p.s()?;
            if let Some((own, scroll, _)) = own_page_rows(s)
                && !own.area().is_focused()
            {
                if scroll as usize != at {
                    return Err("A browser shortcut moved the page".into());
                }
                send(own, WM_LBUTTONDOWN, 1);
                if !own.area().is_focused() {
                    return Err("A press on the page did not give it the keyboard".into());
                }
                // Back in the browser window with a dropdown open, the keyboard
                // goes to the toolbar that shows it, such as the hang prompt.
                go_away_and_back(own)?;
                s.menu_open = true;
                p.window_event(el, 0, WindowEvent::Focused(true))?;
                let s = p.s()?;
                s.menu_open = false;
                let own = s.tabs.active().and_then(|t| t.content.engine.own());
                let own = own.ok_or("No own engine")?;
                if own.area().is_focused() {
                    return Err("The page took the keyboard from an open dropdown".into());
                }
                // Without one, the page area has it again.
                send(own, WM_LBUTTONDOWN, 1);
                send(own, WM_LBUTTONUP, 0);
                go_away_and_back(own)?;
                p.next();
            }
        }
        5 => {
            let s = p.s()?;
            if let Some((own, ..)) = own_page_rows(s)
                && own.area().is_focused()
            {
                let size = s.window.inner_size();
                let _ = s.window.request_inner_size(winit::dpi::PhysicalSize::new(
                    size.width - 90,
                    size.height - 60,
                ));
                p.marks.push(size.width as usize);
                p.next();
            }
        }
        6 => {
            let (at, width) = (p.marks[0], p.marks[1]);
            let s = p.s()?;
            // The window's own frame decides the exact size.
            let resized = (s.window.inner_size().width as usize) < width;
            if let Some((own, scroll, rows)) = own_page_rows(s)
                && resized
            {
                if scroll as usize != at {
                    return Err(format!("Resizing moved the page from {at} to {scroll}"));
                }
                send(own, WM_KEYDOWN, 0x24);
                p.marks = rows;
                p.marks.push(at);
                p.next();
            }
        }
        7 => {
            let mut before = p.marks.clone();
            let at = before.pop().unwrap_or_default();
            let s = p.s()?;
            let scale = s.window.scale_factor();
            if let Some((_, 0.0, rows)) = own_page_rows(s)
                && rows_moved(&rows, &before, at as f32, scale)
            {
                p.log
                    .push("own engine: wheel, keys, shortcut, focus and resize".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let s = p.s()?;
        let state = s
            .tabs
            .active()
            .and_then(|t| t.content.engine.own())
            .map(|own| {
                (
                    own.scroll(),
                    own.area().shown_size(),
                    own.area().is_focused(),
                    own.stopped(),
                )
            });
        return Err(format!("Phase {} did not finish: {state:?}", p.phase));
    }
    Ok(())
}

/// Seam 3 of scrolling and resizing. Needs the page program built
/// (`cargo build -p rust-browser-page`); CI machines run it with
/// `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_scrolls_and_resizes() {
    let (root, _) = run("own-engine-scroll", own_engine_scroll_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Clicks every few pixels down the page area's column at 75 CSS pixels, which
/// crosses the Start page's links: the first link there is followed.
fn click_down_the_column(own: &crate::own_tab::OwnTab, scale: f64) {
    let (_, height) = own.area().shown_size();
    let x = (75.0 * scale) as isize;
    for y in (0..height as isize).step_by(5) {
        for (message, held) in [(WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
            // SAFETY: sends a message to this thread's own window.
            unsafe {
                SendMessageW(
                    own.area().hwnd(),
                    message,
                    Some(WPARAM(held)),
                    Some(LPARAM(y << 16 | x)),
                );
            }
        }
    }
}

/// Seam 3 of links and history: a clicked link opens another test page in the
/// same tab and page process, with its address and title; back returns to where
/// the first page was scrolled to and forward to the second; a link to a
/// website gives a refusal page while the opening gate is shut, and one to anything else
/// opens nothing anywhere and leaves a notice.
fn own_engine_link_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    let start = test_pages::address(test_pages::START);
    let boxes = test_pages::address("boxes");
    /// The selected tab's address, title, and whether it can go back or forward.
    fn place(s: &Session) -> Option<(String, String, bool, bool)> {
        let tab = s.tabs.active()?;
        let state = &tab.content.state;
        (tab.url == state.url).then(|| {
            (
                tab.url.clone(),
                tab.title.clone(),
                state.back,
                state.forward,
            )
        })
    }
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            p.command(el, 0, Command::NewOwnEngineTab)?;
            let s = p.s()?;
            // Low enough for the Start page to scroll.
            let _ = s
                .window
                .request_inner_size(winit::dpi::LogicalSize::new(900.0, 400.0));
            p.next();
        }
        1 => {
            let s = p.s()?;
            let scale = s.window.scale_factor();
            let low = f64::from(s.window.inner_size().height) / scale < 450.0;
            if let Some((own, 0.0, rows)) = own_page_rows(s)
                && low
            {
                // SAFETY: sends a message to this thread's own window.
                unsafe {
                    SendMessageW(
                        own.area().hwnd(),
                        WM_MOUSEWHEEL,
                        Some(WPARAM((-60i16 as u16 as usize) << 16)),
                        Some(LPARAM(0)),
                    );
                }
                p.marks = rows;
                p.next();
            }
        }
        2 => {
            let top = p.marks.clone();
            let s = p.s()?;
            let scale = s.window.scale_factor();
            if let Some((own, scroll, rows)) = own_page_rows(s)
                && rows_moved(&top, &rows, scroll, scale)
            {
                click_down_the_column(own, scale);
                let process = own.process_number().unwrap_or(0) as usize;
                p.marks = vec![process, scroll as usize];
                p.marks.extend(rows);
                p.next();
            }
        }
        3 => {
            let process = p.marks[0];
            let s = p.s()?;
            let at = place(s);
            if let Some((own, scroll, _)) = own_page_rows(s)
                && at.as_ref().is_some_and(|(url, ..)| *url == boxes)
            {
                if own.process_number() != Some(process as u32) || scroll != 0.0 {
                    return Err(format!("The link opened at {scroll} in another process"));
                }
                if at != Some((boxes, "Boxes".into(), true, false)) {
                    return Err(format!("After the link: {at:?}"));
                }
                p.command(el, 0, Command::Back)?;
                if !p
                    .s()?
                    .tabs
                    .active()
                    .is_some_and(|t| t.content.state.loading)
                {
                    return Err("Going back did not show as loading".into());
                }
                p.next();
            }
        }
        4 => {
            let (scrolled, before) = (p.marks[1], p.marks[2..].to_vec());
            let s = p.s()?;
            let at = place(s);
            if let Some((_, scroll, rows)) = own_page_rows(s) {
                if scroll as usize != scrolled || rows != before {
                    return Err(format!(
                        "Back at {scroll}, not {scrolled}, or it looks different"
                    ));
                }
                if at != Some((start, "Own engine test pages".into(), false, true)) {
                    return Err(format!("After going back: {at:?}"));
                }
                p.command(el, 0, Command::Forward)?;
                p.next();
            }
        }
        5 => {
            let s = p.s()?;
            let at = place(s);
            if let Some((own, ..)) = own_page_rows(s) {
                if at != Some((boxes, "Boxes".into(), true, false)) {
                    return Err(format!("After going forward: {at:?}"));
                }
                own.load_for_tests(
                    b"<!DOCTYPE html><title>Elsewhere</title><style>body { margin: 0 } a { font-size: 80px }</style><a href='mailto:someone@example.com'>elsewhere</a>",
                );
                p.next();
            }
        }
        6 => {
            let s = p.s()?;
            let scale = s.window.scale_factor();
            if !place(s).is_some_and(|(_, title, ..)| title == "Elsewhere") {
                return Ok(());
            }
            if let Some((own, ..)) = own_page_rows(s)
                && !own.loading()
            {
                click_down_the_column(own, scale);
                p.marks = vec![s.tabs.items.len(), s.windows.len()];
                p.next();
            }
        }
        7 => {
            let (tabs, windows) = (p.marks[0], p.marks[1]);
            let s = p.s()?;
            if s.notice == own_place::NO_SUCH_LINKS {
                let at = place(s);
                if s.tabs.items.len() != tabs || s.windows.len() != windows {
                    return Err("A refused link opened somewhere else".into());
                }
                if at != Some((boxes, "Elsewhere".into(), true, false)) {
                    return Err(format!("After a refused link: {at:?}"));
                }
                let own = s.tabs.active().and_then(|tab| tab.content.engine.own());
                own.ok_or("No own engine")?.load_for_tests(
                    b"<!DOCTYPE html><title>Website</title><style>body { margin: 0 } a { font-size: 80px }</style><a href='https://example.com/'>website</a>",
                );
                p.next();
            }
        }
        8 => {
            let s = p.s()?;
            let scale = s.window.scale_factor();
            if place(s).is_some_and(|(_, title, ..)| title == "Website")
                && let Some((own, ..)) = own_page_rows(s)
                && !own.loading()
            {
                click_down_the_column(own, scale);
                p.next();
            }
        }
        // A website is refused as if its address had been typed.
        9 => {
            let (tabs, windows) = (p.marks[0], p.marks[1]);
            let s = p.s()?;
            let own = s.tabs.active().and_then(|tab| tab.content.engine.own());
            if own.is_some_and(|own| own.refused() == Some(Refusal::GateShut)) {
                let at = place(s);
                if s.tabs.items.len() != tabs || s.windows.len() != windows {
                    return Err("A link to a website opened somewhere else".into());
                }
                let host = "example.com";
                if at != Some((format!("https://{host}/"), host.into(), true, false))
                    || s.effective_panel() != Some(Panel::Instead)
                {
                    return Err(format!("After a link to a website: {at:?}"));
                }
                p.command(el, 0, Command::Back)?;
                p.next();
            }
        }
        10 => {
            let s = p.s()?;
            let at = place(s);
            if own_page_rows(s).is_some() {
                if at != Some((boxes, "Boxes".into(), true, true)) {
                    return Err(format!("Back from the refusal page: {at:?}"));
                }
                p.log
                    .push("own engine: link, back, forward and refused links".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    let phase = p.phase;
    if phase > 0 && p.at.elapsed() > STALLED {
        let s = p.s()?;
        let own = s.tabs.active().and_then(|t| t.content.engine.own());
        let state = own.map(|own| (own.scroll(), own.area().shown_size(), own.stopped()));
        return Err(format!(
            "Phase {phase} did not finish: {:?}, {state:?}, {}",
            place(s),
            s.notice
        ));
    }
    Ok(())
}

/// Seam 3 of links and history. Needs the page program built
/// (`cargo build -p rust-browser-page`); CI machines run it with
/// `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_links_and_history() {
    let (root, _) = run("own-engine-links", own_engine_link_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Seam 3 of pictures: the Pictures page shows its background picture and a
/// picture in it, which its page process decoded from the files it was sent.
fn own_engine_pictures_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let s = p.s()?;
            s.open_own_tab(Place::test_page("pictures"))
                .map_err(|e| e.to_string())?;
            s.activate().map_err(|e| e.to_string())?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            let title = s.tabs.active().map(|tab| tab.title.clone());
            let scale = s.window.scale_factor();
            if title.as_deref() == Some("Pictures")
                && let Some((own, ..)) = own_page_rows(s)
            {
                own.with_picture(|picture| {
                    let picture = picture.ok_or("No picture")?;
                    // The page's column is 1080 wide and in the middle.
                    let margin = ((f64::from(picture.width) / scale - 1080.0) / 2.0).max(0.0);
                    for (what, x, y, colour) in [
                        ("strip's first part", 8.0, 1.0, [58, 110, 165]),
                        ("strip's second part", 24.0, 1.0, [138, 59, 46]),
                        ("hills' sun", margin + 136.0, 188.0, [252, 244, 212]),
                    ] {
                        let [x, y] = [x, y].map(|at: f64| (at * scale) as usize);
                        let at = (y * picture.width as usize + x) * 4;
                        if picture.pixels.get(at..at + 3) != Some(&colour[..]) {
                            let found = picture.pixels.get(at..at + 3);
                            return Err(format!("The {what} is {found:?}, not {colour:?}"));
                        }
                    }
                    Ok(())
                })?;
                p.log
                    .push("own engine: the Pictures page's pictures".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let s = p.s()?;
        let own = s.tabs.active().and_then(|t| t.content.engine.own());
        let state = own.map(|own| (own.area().shown_size(), own.stopped()));
        return Err(format!(
            "The Pictures page did not show: {state:?}, {}",
            s.notice
        ));
    }
    Ok(())
}

/// Seam 3 of pictures. Needs the page program built
/// (`cargo build -p rust-browser-page`); CI machines run it with
/// `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_shows_the_pictures_page() {
    let (root, _) = run("own-engine-pictures", own_engine_pictures_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Whether the notice bar shows exactly `text`; asks the toolbar again until it
/// does. `p.marks` starts empty for each text.
fn notice_bar_shows(p: &mut Probe, text: &str) -> Result<bool, String> {
    let answer = toolbar_answer(p);
    if !p.marks.is_empty() && answer.as_deref() == Some(text) {
        p.marks.clear();
        return Ok(true);
    }
    if p.marks.is_empty() || answer.is_some() {
        ask_toolbar(p, "document.getElementById('notice').textContent")?;
        p.marks = vec![1];
    }
    Ok(false)
}

/// Seam 3 of partial results: a picture cut short at the drawing limit and a page
/// past the node limit show what they have with a warning, which stays with its
/// tab until it moves to another page.
fn own_engine_limits_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    const TOO_LARGE: &str =
        "This page is too large for the own engine. Only its beginning is shown.";
    const BLUE: [u8; 3] = [0, 0, 255];
    /// Opens `html` in the selected own-engine tab, with a blue background.
    fn open(s: &Session, rest: &str) -> Result<(), String> {
        let tab = s.tabs.active().ok_or("No tab")?;
        let own = tab.content.engine.own().ok_or("No own engine")?;
        let page = "<!DOCTYPE html><title>Limits</title><body style='background: blue'>";
        own.load_for_tests((page.to_owned() + rest).as_bytes());
        Ok(())
    }
    fn shown(s: &Session) -> Option<[u8; 3]> {
        let own = s.tabs.active()?.content.engine.own()?;
        (!own.loading()).then(|| own.area().shown_pixel(4, 4))?
    }
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            p.command(el, 0, Command::NewOwnEngineTab)?;
            p.next();
        }
        1 => {
            if start_page_shown(p.s()?).is_some() {
                let dashed = "<div style='position: absolute; top: 2000px; width: 9998px; \
                              height: 9998px; border: 1px dashed'></div>";
                open(p.s()?, &dashed.repeat(130))?;
                p.marks.clear();
                p.next();
            }
        }
        2 => {
            if shown(p.s()?) == Some(BLUE) && notice_bar_shows(p, TOO_LARGE)? {
                // What the browser says itself goes first.
                let s = p.s()?;
                s.notice = "Said by the browser".into();
                s.render();
                p.next();
            }
        }
        3 => {
            if notice_bar_shows(p, "Said by the browser")? {
                p.command(el, 0, Command::DismissNotice)?;
                p.next();
            }
        }
        4 => {
            if notice_bar_shows(p, TOO_LARGE)? {
                p.command(el, 0, Command::NewTab)?;
                p.next();
            }
        }
        // Another tab has nothing to warn of.
        5 => {
            if notice_bar_shows(p, "")? {
                p.command(el, 0, Command::CycleTab(true))?;
                p.next();
            }
        }
        6 => {
            if notice_bar_shows(p, TOO_LARGE)? {
                // Each is an empty comment.
                open(p.s()?, &"<!>".repeat(2_000_001))?;
                p.next();
            }
        }
        7 => {
            if shown(p.s()?) == Some(BLUE) && notice_bar_shows(p, TOO_LARGE)? {
                // Put away by hand, it does not come back for this page.
                p.command(el, 0, Command::DismissNotice)?;
                p.next();
            }
        }
        8 => {
            if notice_bar_shows(p, "")? {
                let s = p.s()?;
                let tab = s.tabs.active().ok_or("No tab")?;
                let own = tab.content.engine.own().ok_or("No own engine")?;
                if own.stopped().is_some() || own.hung() {
                    return Err(format!("Stopped or hung: {:?}", own.status()));
                }
                let dashed = "<div style='position: absolute; top: 2000px; width: 9998px; \
                              height: 9998px; border: 1px dashed'></div>";
                open(s, &dashed.repeat(130))?;
                p.next();
            }
        }
        9 => {
            if notice_bar_shows(p, TOO_LARGE)? {
                p.command(el, 0, Command::Reload)?;
                p.next();
            }
        }
        // The Start page again, all of it.
        10 => {
            let whole = start_page_shown(p.s()?).is_some() && notice_bar_shows(p, "")?;
            if whole {
                p.log
                    .push("own engine: partial results and their warnings".into());
                p.done = true;
                el.exit();
            }
        }
        _ => {}
    }
    let phase = p.phase;
    if phase > 0 && p.at.elapsed() > Duration::from_secs(60) {
        let answer = toolbar_answer(p);
        let s = p.s()?;
        let own = s.tabs.active().and_then(|t| t.content.engine.own());
        let state = own.map(|own| (own.loading(), own.hung(), own.stopped()));
        return Err(format!(
            "Phase {phase} did not finish: {state:?}, the notice bar shows {answer:?}"
        ));
    }
    Ok(())
}

/// Seam 3 of partial results. Needs the page program built
/// (`cargo build -p rust-browser-page`); CI machines run it with
/// `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_warns_of_partial_results() {
    let (root, _) = run("own-engine-limits", own_engine_limits_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The child window of the browser window that has the point (`x`, `y`) of the
/// page area on screen, the toolbar's clip included: what a click there reaches.
fn window_at(own: &crate::own_tab::OwnTab, x: i32, y: i32) -> windows::Win32::Foundation::HWND {
    use windows::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{ClientToScreen, CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion},
        UI::WindowsAndMessaging::{
            GW_CHILD, GW_HWNDNEXT, GetWindow, GetWindowRect, IsWindowVisible,
        },
    };
    let area = own.area().hwnd();
    // SAFETY: reads this fixture's own windows, topmost first; the copied
    // region is made and deleted here.
    unsafe {
        let mut at = POINT { x, y };
        let _ = ClientToScreen(area, &mut at);
        let parent = GetParent(area).unwrap_or_default();
        let mut next = GetWindow(parent, GW_CHILD);
        while let Ok(child) = next {
            let mut r = RECT::default();
            let _ = GetWindowRect(child, &mut r);
            if IsWindowVisible(child).as_bool()
                && (r.left..r.right).contains(&at.x)
                && (r.top..r.bottom).contains(&at.y)
            {
                let region = CreateRectRgn(0, 0, 0, 0);
                let clipped = GetWindowRgn(child, region).0 != 0;
                let inside = PtInRegion(region, at.x - r.left, at.y - r.top).as_bool();
                let _ = DeleteObject(region.into());
                if !clipped || inside {
                    return child;
                }
            }
            next = GetWindow(child, GW_HWNDNEXT);
        }
    }
    Default::default()
}

/// Seam 3 of an own-engine tab's life among other tabs: it zooms with the
/// commands, the wheel and the Menu's buttons, and at 100% again it is where it was;
/// a hidden tab keeps its page process, awake, but no
/// picture, and comes back as it was without ever showing an empty page in
/// place of the website before it; a dropdown opens over its live page; it
/// fills the window while that is full screen, and a fullscreen website gives
/// way to it.
fn own_engine_life_steps(p: &mut Probe, el: &ActiveEventLoop) -> Result<(), String> {
    const AREA: (f64, f64, f64, f64) = (300.0, 90.0, 200.0, 300.0);
    let url = p.url.clone();
    let (phase, at) = (p.phase, p.at);
    // The page's rows once scrolled, then its page process's number after them.
    let marks = p.marks.clone();
    let rows_before = &marks[..marks.len().saturating_sub(1)];
    /// The own-engine tab and its engine, selected or not.
    fn the_own_tab(s: &Session) -> Result<(TabId, &crate::own_tab::OwnTab), String> {
        s.tabs
            .items
            .iter()
            .find_map(|t| t.content.engine.own().map(|own| (t.id, own)))
            .ok_or_else(|| "No own-engine tab".to_string())
    }
    fn gave_up(own: &crate::own_tab::OwnTab) -> bool {
        own.with_picture(|picture| picture.is_none()) && own.area().shown_size() == (0, 0)
    }
    match p.phase {
        0 => {
            p.command(el, 0, Command::SetOwnEngine(true))?;
            let s = p.s()?;
            s.open_own_tab(Place::test_page("boxes"))
                .map_err(|e| e.to_string())?;
            s.activate().map_err(|e| e.to_string())?;
            p.next();
        }
        1 => {
            let s = p.s()?;
            if let Some((own, scroll, rows)) = own_page_rows(s) {
                if scroll == 0.0 {
                    let down = (-120i16 as u16 as usize) << 16;
                    if marks.is_empty() {
                        // SAFETY: sends a message to this thread's own window.
                        unsafe {
                            SendMessageW(
                                own.area().hwnd(),
                                WM_MOUSEWHEEL,
                                Some(WPARAM(down)),
                                Some(LPARAM(0)),
                            );
                        }
                        p.marks = rows;
                    }
                } else if rows != marks {
                    p.marks = rows;
                    p.next();
                }
            }
        }
        2 => {
            for (command, zoom) in [
                (Command::ZoomIn, 1.1),
                (Command::ZoomIn, 1.25),
                (Command::ZoomOut, 1.1),
                (Command::ResetZoom, 1.0),
            ] {
                let name = format!("{command:?}");
                p.command(el, 0, command)?;
                let (_, own) = the_own_tab(p.s()?)?;
                if own.zoom() != zoom {
                    return Err(format!("{name} made it {}, not {zoom}", own.zoom()));
                }
            }
            let s = p.s()?;
            let (_, own) = the_own_tab(s)?;
            // Ctrl with the wheel is the same command.
            // SAFETY: sends a message to this thread's own window.
            unsafe {
                SendMessageW(
                    own.area().hwnd(),
                    WM_MOUSEWHEEL,
                    Some(WPARAM((120 << 16) | 0x0008)),
                    Some(LPARAM(0)),
                );
            }
            p.next();
        }
        // The page is drawn larger, and the toolbar says how much and offers its buttons.
        3 => {
            const ZOOM_SHOWN: &str = "(()=>{const b=id=>document.getElementById(id);\
                return [b('zoom-level').textContent,b('zoom-row').hidden,b('reset-zoom').textContent,\
                b('zoom-in').disabled,b('zoom-out').disabled,b('reset-zoom').disabled].join()})()";
            let answer = toolbar_answer(p);
            let s = p.s()?;
            let larger = own_page_rows(s).is_some_and(|(.., rows)| rows != marks);
            let zoom = the_own_tab(s)?.1.zoom();
            if zoom == 1.1 && larger {
                if answer.as_deref() == Some("110% (reset),false,110%,false,false,false") {
                    ask_toolbar(p, "document.getElementById('zoom-level').click();'clicked'")?;
                } else {
                    ask_toolbar(p, ZOOM_SHOWN)?;
                }
            } else if zoom == 1.0 && !larger && own_page_rows(s).is_some() {
                let (_, own) = the_own_tab(p.s()?)?;
                let number = own.process_number().ok_or("No page process")?;
                p.marks.push(number as usize);
                p.command(el, 0, Command::SetSuspendDelay(60))?;
                p.command(el, 0, Command::NewTab)?;
                p.command(el, 0, Command::Navigate(url))?;
                p.next();
            }
        }
        4 => {
            let number = marks.last().copied();
            let s = p.s()?;
            let (id, own) = the_own_tab(s)?;
            if loaded(&s.windows[0]) && gave_up(own) {
                // Two minutes later, past the time a hidden website sleeps after.
                if let Some(earlier) = s.started.checked_sub(Duration::from_secs(120)) {
                    s.started = earlier;
                }
                s.background_window();
                let (_, own) = the_own_tab(s)?;
                let awake = s.tabs.items.iter().find(|t| t.id == id);
                let awake = awake.map(|t| t.content.lifecycle.phase);
                if own.area().is_visible()
                    || own.process_number().map(|n| n as usize) != number
                    || own.status() != Some(page_bridge::host::Status::Running)
                    || awake != Some(Phase::Awake)
                {
                    return Err(format!(
                        "A hidden own-engine tab: {:?}, {awake:?}",
                        own.status()
                    ));
                }
                p.command(el, 0, Command::SelectTab(id))?;
                p.next();
            }
        }
        // The website stays in front until there is a picture to show.
        5 => {
            let number = marks.last().copied().ok_or("No page process")?;
            let s = p.s()?;
            let (_, own) = the_own_tab(s)?;
            let covered = s.windows[0].outgoing.is_some();
            // A page that takes longer than the handover lasts may come late.
            let early = at.elapsed() < Duration::from_millis(400);
            if gave_up(own) && !covered && early {
                return Err("The tab was shown without its picture".into());
            }
            if let Some((own, _, rows)) = own_page_rows(s)
                && !covered
            {
                if rows != rows_before {
                    return Err("The page did not come back as it was".into());
                }
                if own.process_number().map(|n| n as usize) != Some(number) {
                    return Err("Another page process shows the page".into());
                }
                let (x, y, width, height) = AREA;
                p.command(el, 0, Command::SetMenuOpen(true))?;
                p.command(
                    el,
                    0,
                    Command::SetMenuArea {
                        x,
                        y,
                        width,
                        height,
                        radius: 8.0,
                    },
                )?;
                p.next();
            }
        }
        // The dropdown is in front of the page, which stays live around it.
        6 => {
            let s = p.s()?;
            let chrome = s.chrome_height;
            let scale = s.window.scale_factor();
            let rows = own_page_rows(s).map(|(.., rows)| rows);
            let (_, own) = the_own_tab(s)?;
            let area = own.area().hwnd();
            let menu = (
                ((AREA.0 + AREA.2 / 2.0) * scale) as i32,
                ((AREA.1 + AREA.3 - 20.0 - chrome) * scale) as i32,
            );
            let (over, beside) = (window_at(own, menu.0, menu.1), window_at(own, 8, 300));
            if over == area || over.is_invalid() || beside != area {
                return Err(format!(
                    "Dropdown over the page: {over:?} at the menu, {beside:?} beside it, page {area:?}"
                ));
            }
            if rows.as_deref() != Some(rows_before) {
                return Err("The page changed under the dropdown".into());
            }
            p.command(el, 0, Command::SetMenuOpen(false))?;
            let s = p.s()?;
            let (id, own) = the_own_tab(s)?;
            if window_at(own, menu.0, menu.1) != own.area().hwnd() {
                return Err("The closed dropdown still covers the page".into());
            }
            p.app
                .proxy
                .send_event(Event::Fullscreen(id, true))
                .map_err(|_| "proxy")?;
            p.next();
        }
        7 | 10 => {
            // Full screen: first the own-engine tab, then the website.
            let s = p.s()?;
            let size = s.window.inner_size();
            let filled = |size: winit::dpi::PhysicalSize<u32>, own: &crate::own_tab::OwnTab| {
                own.area().shown_size() == (size.width, size.height)
            };
            if phase == 7 {
                let (id, own) = the_own_tab(s)?;
                if s.window.fullscreen().is_some()
                    && own_page_rows(s).is_some()
                    && filled(size, own)
                {
                    p.app
                        .proxy
                        .send_event(Event::Fullscreen(id, false))
                        .map_err(|_| "proxy")?;
                    p.next();
                }
            } else if s.window.fullscreen().is_some() {
                let (id, _) = the_own_tab(s)?;
                p.command(el, 0, Command::SelectTab(id))?;
                p.next();
            }
        }
        8 | 11 => {
            let first = phase == 8;
            let s = p.s()?;
            let chrome = (s.chrome_height * s.window.scale_factor()).round();
            let height = f64::from(s.window.inner_size().height) - chrome;
            if let Some((own, ..)) = own_page_rows(s)
                && s.window.fullscreen().is_none()
                && s.windows[0].fullscreen.is_none()
                && (f64::from(own.area().shown_size().1) - height).abs() <= 2.0
            {
                if first {
                    let web = s.tabs.items.iter().find(|t| t.url.starts_with("http"));
                    let web = web.ok_or("No website tab")?.id;
                    p.marks = vec![web as usize];
                    p.command(el, 0, Command::SelectTab(web))?;
                    p.next();
                } else {
                    // Another own-engine tab, then the website again.
                    s.open_own_tab(Place::test_page("start"))
                        .map_err(|e| e.to_string())?;
                    s.activate().map_err(|e| e.to_string())?;
                    p.next();
                }
            }
        }
        12 => {
            let web = marks[0] as TabId;
            let s = p.s()?;
            if start_page_shown(s).is_some() {
                p.command(el, 0, Command::SelectTab(web))?;
                p.next();
            }
        }
        // Switched on before its picture came, a tab leaves the website in front
        // of the next one too.
        13 => {
            let web = marks[0] as TabId;
            let s = p.s()?;
            let owns = s.tabs.items.iter();
            let owns: Vec<(TabId, bool)> = owns
                .filter_map(|t| Some((t.id, gave_up(t.content.engine.own()?))))
                .collect();
            if s.windows[0].outgoing.is_none() && owns.iter().all(|(_, gave_up)| *gave_up) {
                for (id, _) in owns {
                    p.command(el, 0, Command::SelectTab(id))?;
                    let kept = p.s()?.windows[0].outgoing.map(|(_, id)| id);
                    if kept != Some(web) {
                        return Err(format!("Tab {id} is covered by {kept:?}, not {web}"));
                    }
                }
                p.next();
            }
        }
        14 => {
            let s = p.s()?;
            if start_page_shown(s).is_some() && s.windows[0].outgoing.is_none() {
                p.log
                    .push("own engine: zoom, hiding, dropdown and full screen".into());
                p.done = true;
                el.exit();
            }
        }
        9 => {
            let web = marks[0] as TabId;
            let s = p.s()?;
            if s.windows[0].outgoing.is_none() {
                p.app
                    .proxy
                    .send_event(Event::Fullscreen(web, true))
                    .map_err(|_| "proxy")?;
                p.next();
            }
        }
        _ => {}
    }
    if p.phase > 0 && p.at.elapsed() > STALLED {
        let s = p.s()?;
        let (_, own) = the_own_tab(s)?;
        return Err(format!(
            "Phase {phase} did not finish: {:?}, {:?}, {:?}, {}",
            own.area().shown_size(),
            own.scroll(),
            own.status(),
            s.notice
        ));
    }
    Ok(())
}

/// Seam 3 of an own-engine tab's life among other tabs. Needs the page program
/// built (`cargo build -p rust-browser-page`); CI machines run it with
/// `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_zoom_hiding_dropdown_and_fullscreen() {
    let (root, _) = run("own-engine-life", own_engine_life_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// Seam 3 of the stopped page. Needs the page program built
/// (`cargo build -p rust-browser-page`); CI machines run it with
/// `PAGE_LOCKDOWN=appcontainer`.
#[test]
#[ignore = "Requires Windows/WebView2 and the page program"]
fn native_own_engine_stopped_page_and_reload() {
    let (root, _) = run("own-engine-stopped", own_engine_stopped_steps, |_, _| {});
    let _ = std::fs::remove_dir_all(root);
}

/// The restarts of the test above; run only by it.
#[test]
#[ignore = "Started by native_own_engine_test_pages_open_restore_and_drop"]
fn own_engine_restart_child() {
    let root = PathBuf::from(
        std::env::var_os("RUST_BROWSER_OWN_ENGINE_ROOT")
            .expect("run by native_own_engine_test_pages_open_restore_and_drop"),
    );
    run_in(root, own_engine_restart_steps);
}

#[path = "windows_validation/own_copying.rs"]
mod own_copying;
#[path = "windows_validation/own_marking.rs"]
mod own_marking;
#[path = "windows_validation/own_scroll_boxes.rs"]
mod own_scroll_boxes;
#[path = "windows_validation/own_scrollbars.rs"]
mod own_scrollbars;
#[path = "windows_validation/own_sections.rs"]
mod own_sections;
#[path = "windows_validation/own_sites.rs"]
mod own_sites;
